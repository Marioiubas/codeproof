//! Angular and AngularJS: the promises a test runs to their end without
//! awaiting them.
//!
//! `waitForAsync`, `async` and `fakeAsync` of `@angular/core/testing` run the
//! function they are given in a zone that waits for its promises and fails
//! with them. AngularJS settles its promises in a digest
//! (`$httpBackend.flush()`, `$rootScope.$digest()`), which throws what a
//! callback threw. A `.then` in the first, or followed by the second, is
//! waited for; so is one in a function of the file that is called so.

use super::inert::is_function;
use super::node_text;
use crate::walk::{Links, preorder_with};
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

/// Outside every function.
const NONE: usize = usize::MAX;

/// How many functions around a call are looked at.
const DEPTH: usize = 64;

#[derive(Default)]
struct Function<'s> {
    around: usize,
    name: Option<&'s str>,
    /// Given, itself or through `inject(…)`, to a zone.
    zone: bool,
    /// Given to `it`, `beforeEach` or their like: runs by itself.
    unit: bool,
    /// Runs before each test.
    before: bool,
    /// Where the last digest in it ends.
    digest: usize,
}

/// The promises of a file that are waited for in this way.
#[derive(Default)]
pub(super) struct Flushed<'s> {
    functions: Vec<Function<'s>>,
    /// The innermost function around each call, by the call's id.
    within: HashMap<usize, usize>,
    /// Calls of a function by its bare name: where, and in which function.
    called: HashMap<&'s str, Vec<(usize, usize)>>,
    /// Functions whose every call is known to be waited for or not.
    known: HashMap<usize, bool>,
    /// Functions given to a zone by name.
    zoned: HashSet<&'s str>,
    /// `afterEach` makes a digest.
    after_each: bool,
    /// Where the last digest of the file ends.
    last: usize,
}

struct Digest {
    end: usize,
    function: usize,
    /// It is one of AngularJS by its own words.
    sure: bool,
    after: bool,
}

#[derive(Clone, Copy)]
struct At {
    function: usize,
    zone: bool,
    unit: bool,
    before: bool,
    after: bool,
}

/// Reads a file; nothing when it uses neither.
pub(super) fn read<'s>(links: &Links<'_>, source: &'s str) -> Flushed<'s> {
    let mut f = Flushed::default();
    if !["waitForAsync", "fakeAsync", "async", ".flush", ".$"]
        .iter()
        .any(|w| source.contains(w))
    {
        return f;
    }
    let mut zones: HashSet<&'s str> = ["waitForAsync", "fakeAsync"].into();
    // The file is about AngularJS: it names one of its services.
    let mut services = false;
    let mut flushes: Vec<Digest> = Vec::new();
    let top = At {
        function: NONE,
        zone: false,
        unit: false,
        before: false,
        after: false,
    };
    preorder_with(links.root(), top, |n, at: &At| {
        let mut at = *at;
        let text = |n: Node<'_>| node_text(n, source).trim();
        match n.kind() {
            "import_specifier" | "pair_pattern" => {
                let (name, local) = if n.kind() == "import_specifier" {
                    ("name", "alias")
                } else {
                    ("key", "value")
                };
                if let Some(name) = n.child_by_field_name(name)
                    && matches!(text(name), "waitForAsync" | "fakeAsync" | "async")
                {
                    zones.insert(text(n.child_by_field_name(local).unwrap_or(name)));
                }
            }
            // `const { async } = require("@angular/core/testing")`.
            "shorthand_property_identifier_pattern" if text(n) == "async" => {
                zones.insert("async");
            }
            "identifier" | "string_fragment" => {
                services |= matches!(
                    text(n).trim_matches('_'),
                    "$httpBackend" | "$timeout" | "$interval" | "$rootScope" | "$injector"
                );
            }
            "call_expression" => {
                f.within.insert(n.id(), at.function);
                let Some(callee) = n.child_by_field_name("function") else {
                    return Some(at);
                };
                let method = callee.child_by_field_name("property").map_or("", text);
                let first = text(callee);
                let first = first
                    .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
                    .next()
                    .unwrap_or("");
                if callee.kind() == "identifier" {
                    f.called
                        .entry(first)
                        .or_default()
                        .push((n.start_byte(), at.function));
                }
                if (callee.kind() == "identifier" && zones.contains(first))
                    || matches!(method, "waitForAsync" | "fakeAsync")
                {
                    at.zone = true;
                    let mut w = n.walk();
                    let given = n.child_by_field_name("arguments");
                    f.zoned.extend(
                        given
                            .into_iter()
                            .flat_map(|g| g.named_children(&mut w).collect::<Vec<_>>())
                            .filter(|a| a.kind() == "identifier")
                            .map(text),
                    );
                }
                if matches!(
                    first,
                    "it" | "fit"
                        | "xit"
                        | "test"
                        | "specify"
                        | "before"
                        | "beforeEach"
                        | "beforeAll"
                        | "after"
                        | "afterEach"
                        | "afterAll"
                ) {
                    at.unit = true;
                    at.before = first.starts_with("before");
                    at.after = first == "afterEach";
                }
                let receiver = callee.child_by_field_name("object").map_or("", text);
                let service = receiver
                    .rsplit('.')
                    .next()
                    .is_some_and(|r| r.starts_with('$'));
                if matches!(method, "$digest" | "$apply" | "flush") {
                    flushes.push(Digest {
                        end: n.end_byte(),
                        function: at.function,
                        sure: service || method != "flush",
                        after: at.after,
                    });
                }
            }
            kind if is_function(kind)
                || matches!(
                    kind,
                    "arrow_function" | "function_expression" | "generator_function"
                ) =>
            {
                let name = n.child_by_field_name("name").or_else(|| {
                    links
                        .parent(n)
                        .filter(|p| p.kind() == "variable_declarator")
                        .and_then(|p| p.child_by_field_name("name"))
                });
                let name = name.map(text);
                if let Some(own) = name {
                    zones.remove(own);
                }
                let zone = at.zone || f.functions.get(at.function).is_some_and(|o| o.zone);
                f.functions.push(Function {
                    around: at.function,
                    name,
                    zone,
                    unit: at.unit,
                    before: at.before,
                    digest: 0,
                });
                at = At {
                    function: f.functions.len() - 1,
                    zone: false,
                    unit: false,
                    before: false,
                    after: at.after,
                };
            }
            _ => {}
        }
        Some(at)
    });
    flushes.retain(|d| d.sure || services);
    // What `afterEach` settles is settled for every test.
    f.after_each = flushes.iter().any(|d| d.after);
    f.last = flushes.iter().map(|d| d.end).max().unwrap_or(0);
    f.spread(flushes.iter().map(|d| (d.end, d.function)).collect());
    f
}

impl Flushed<'_> {
    /// Notes each digest for the functions around it, and each call of a
    /// function that makes one as another.
    fn spread(&mut self, mut digests: Vec<(usize, usize)>) {
        let mut told = HashSet::new();
        while let Some((end, within)) = digests.pop() {
            let mut i = within;
            for _ in 0..DEPTH {
                let Some(f) = self.functions.get_mut(i) else {
                    break;
                };
                f.digest = f.digest.max(end);
                if let Some(name) = f.name
                    && told.insert(name)
                {
                    digests.extend(self.called.get(name).into_iter().flatten());
                }
                if f.unit {
                    break;
                }
                i = f.around;
            }
        }
    }

    /// Whether something waits for the promises that `call` leaves.
    pub(super) fn waits(&mut self, call: Node<'_>) -> bool {
        match self.within.get(&call.id()) {
            Some(&within) => self.waited(call.start_byte(), within),
            None => false,
        }
    }

    fn waited(&mut self, at: usize, within: usize) -> bool {
        let mut i = within;
        for _ in 0..DEPTH {
            let Some(f) = self.functions.get(i) else {
                return false;
            };
            if f.zone || f.digest > at || f.name.is_some_and(|n| self.zoned.contains(n)) {
                return true;
            }
            if f.unit {
                return self.after_each || (f.before && self.last > at);
            }
            let around = f.around;
            if let Some(name) = f.name {
                if let Some(known) = self.known.get(&i) {
                    return *known;
                }
                // One that calls itself adds nothing.
                self.known.insert(i, false);
                let calls: Vec<(usize, usize)> = self
                    .called
                    .get(name)
                    .into_iter()
                    .flatten()
                    .take(256)
                    .copied()
                    .collect();
                let waited = self.known.len() < DEPTH * DEPTH
                    && calls
                        .into_iter()
                        .any(|(at, within)| within != i && self.waited(at, within));
                self.known.insert(i, waited);
                if waited {
                    return true;
                }
            }
            i = around;
        }
        false
    }
}
