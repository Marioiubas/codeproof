//! Whether the test can still fail by a failure that was caught and kept: in a
//! list, a counter, a flag, a variable, a status text, a value given back.
//!
//! The rule: it can if a failure of the test follows from what was kept. Each
//! place that reads it, or what is made of it, is followed to the statement it
//! stands in, a whole `if` or loop where it is in the head:
//!
//! - an assertion, a `throw` or a call that fails by what it is given, around
//!   that place, or something in the statement that always fails (`fail()`, an
//!   exit that is not zero): the assertion earns full credit;
//! - a function of the same file that is given it and plainly fails by it
//!   (`own.rs`): full credit as well;
//! - another function that is given it, called there or named for something else
//!   to call (`errors.forEach(this::report)`): that cannot be told, and the test
//!   earns no more than `traced`;
//! - else what the statement gives a value to is followed in the same way, and
//!   so is the function that gives it back;
//! - nothing of this, so that it is only printed, logged, counted or left: the
//!   failure is lost, and the assertion earns nothing.

use super::*;
use crate::dataflow::helpers::js_callee_asserts;

/// What becomes of a failure, the better for the test the later.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reaches {
    Nothing,
    /// A helper gives it back to the one that called it.
    Given,
    CannotTell,
    Test,
}

/// A statement, or in one an assertion, a `throw` or a call that fails by what
/// it is given.
struct Part {
    span: Span,
    /// The part around it.
    up: Option<usize>,
    /// What fails, in a statement.
    asks: bool,
    /// A statement that runs one thing or another.
    branches: bool,
    /// The function it is in, by its start.
    own: usize,
}

/// A call of `name`, or one that runs it.
struct Call<'t> {
    node: Node<'t>,
    name: &'t str,
    /// The name as it is given to what runs it.
    handed: Option<Node<'t>>,
    /// It is known to do nothing with a failure.
    known: bool,
}

/// What the walk notes for [`Follow`], in document order.
#[derive(Default)]
pub(super) struct Parts<'t> {
    all: Vec<Part>,
    /// The parts around what is read.
    open: Vec<usize>,
    /// Calls that end the run as failed: `sys.exit(1)`.
    exits: Vec<usize>,
    /// Calls that do not ask.
    calls: Vec<Call<'t>>,
    /// Where a function gives a value back, and where that function starts.
    gives: Vec<(usize, usize)>,
    /// The bodies of closures that are an expression, and those.
    values: HashMap<usize, usize>,
    /// `return`, `break` and `continue`.
    jumps: Vec<usize>,
    /// The functions of the body, by where they start: the name, empty where
    /// something else may run it, none where it is given to what is around it;
    /// and the end.
    functions: HashMap<usize, (Option<&'t str>, usize)>,
    /// What is declared, a loop goes over or a closure is given: where, its
    /// name, and up to where it is known.
    names: Vec<(usize, &'t str, usize)>,
    /// Python: generator expressions that nothing goes through where they stand.
    lazy: Vec<Span>,
}

/// Calls that only make a value of what they are given or are called on, or run
/// a function for each part of it.
const PLAIN: &str = "len str repr list tuple set dict frozenset sorted reversed sum min max any all bool int float format join map filter zip enumerate range iter isinstance type getattr dumps stringify keys values entries items string boolean number array from isarray isempty isnotempty isblank isnotblank empty size count length tostring tolist totypedarray toarray jointostring stream collect joining foreach each filternotnull flatmap mapnotnull trim strip lower upper replace split first last get at slice concat includes contains indexof some every reduce sort reverse find of aslist valueof getmessage getclass getname getsimplename append extend copy then catch finally allsettled resolve now time strftime isoformat runcatching getornull exceptionornull pop popleft appendleft let also apply run with oneach catch_unwind spawn unwrap_or unwrap_or_else unwrap_or_default map_err is_err is_ok err isnull nonnull";
/// Those of them that run a function they are given by its name.
const RUNS: &str = "map filter foreach each flatmap mapnotnull some every reduce then catch finally let also apply run with oneach ifpresent";
/// Those that may do so only for the one that asks for what they give, and what
/// asks for it: around the call in Python, behind it in Java and Kotlin.
const LAZY: &str = "map filter flatmap mapnotnull oneach";
const AROUND: &str = "list tuple set frozenset sorted sum min max any all join deque dict in";
const BEHIND: &str = "toList toSet toArray toMutableList collect forEach";
/// Calls that give the same back in another form: nothing for nothing.
const SAME: &str = "len size count length str string tostring list tolist tuple join joinedtostring jointostring format get first getmessage";
/// Those that fail by what they are given.
const ASKS: &str = "done next cb callback exit _exit exitprocess abort panic flunk iferror unreachable resume_unwind raise throw rethrow reject skip skiptest should verify expect checkstate checkargument checkthat adderror addfailure completeexceptionally unwrap";
/// Those of Kotlin.
const KOTLIN_ASKS: &str = "check require checknotnull requirenotnull error getorthrow";
/// How the name of an assertion starts, or of what goes on until one holds.
const STARTS: &[&str] = &[
    "assert",
    "expect_",
    "refute",
    "must_",
    "wait",
    "until",
    "eventually",
    "poll",
];

/// The name of what is called, in full: Java and Ruby name the method alone.
pub(super) fn called<'s>(n: Node<'_>, source: &'s str) -> Option<&'s str> {
    let f = callee(n)?;
    let on = n.child_by_field_name("object");
    let on = on.or_else(|| n.child_by_field_name("receiver"));
    let from = on.map_or(f.start_byte(), |on| on.start_byte());
    let mut start = from.max(f.end_byte().saturating_sub(SHORT));
    while !source.is_char_boundary(start) {
        start += 1;
    }
    source.get(start..f.end_byte())
}

/// The last part of a name, in lower case.
pub(super) fn last_of(name: &str) -> String {
    let last = name.rsplit(['.', ':']).next().unwrap_or(name);
    last.trim().trim_end_matches('!').to_ascii_lowercase()
}

/// `load().then().catch` of `load(2).then((v) => assert.equal(v, 2)).catch`:
/// what a step is given is not what is called.
fn without_given(name: &str) -> Cow<'_, str> {
    if !name.contains(')') {
        return Cow::Borrowed(name);
    }
    let (mut out, mut within) = (String::new(), 0);
    for c in name.chars() {
        match c {
            '(' => {
                within += 1;
                if within == 1 {
                    out.push_str("()");
                }
            }
            ')' if within > 0 => within -= 1,
            // It starts within what a step is given.
            ')' => out.clear(),
            _ if within == 0 => out.push(c),
            _ => {}
        }
    }
    Cow::Owned(out)
}

/// Whether the call `n` of `name` fails by what it is given.
pub(super) fn asks(n: Node<'_>, name: &str, r: &Reader<'_, '_>, voice: &Voice) -> bool {
    if let Some(v) = r.helpers.verdict(n) {
        return v.asserts || r.helpers.asserts_at(name, n);
    }
    says_so(name, r.family, voice) || r.helpers.asserts_at(&without_given(name), n)
}

/// Whether a call of `name` is an assertion going by that.
pub(super) fn says_so(name: &str, family: Family, voice: &Voice) -> bool {
    let name = &*without_given(name);
    let (lower, last) = (name.to_ascii_lowercase(), last_of(name));
    let is = |all: &str| words(all).any(|w| w == last);
    let root = lower.split(['.', '(', ' ']).next().unwrap_or("");
    STARTS.iter().any(|w| last.starts_with(w))
        || matches!(root, "assert" | "expect" | "chai")
        || [".should", ".assert", "expect("]
            .iter()
            .any(|w| lower.contains(w))
        || is(ASKS)
        || (family == Family::Kotlin && is(KOTLIN_ASKS))
        || (family == Family::JavaScript && js_callee_asserts(name))
        || lower == "t.error"
        || voice.names_failure(name)
}

/// Whether the call `n` of `name` ends the run, and as failed: `sys.exit(0)`
/// says that all is well.
pub(super) fn exits(n: Node<'_>, name: &str, source: &str) -> Option<bool> {
    matches!(&*last_of(name), "exit" | "_exit" | "exitprocess")
        .then(|| arguments(n, source).first().is_some_and(|a| a != "0"))
}

pub(super) fn is_list(kind: &str) -> bool {
    matches!(
        kind,
        "argument_list" | "arguments" | "call_suffix" | "value_arguments"
    )
}

/// What a call is given.
fn given_to(n: Node<'_>) -> Vec<Node<'_>> {
    let list = |n| named(n).into_iter().find(|c| is_list(c.kind()));
    list(n).map_or_else(Vec::new, |l| named(list(l).unwrap_or(l)))
}

pub(super) fn is_same(name: &str) -> bool {
    let last = last_of(name);
    words(SAME).any(|w| w == last)
}

/// Python: whether something goes through all that the value at `at` gives.
fn is_read(at: usize, source: &str) -> bool {
    let before = source[..at].trim_end();
    let before = before.strip_suffix('(').unwrap_or(before);
    let around = before.rsplit(|c: char| !c.is_alphanumeric()).next();
    words(AROUND).any(|w| Some(w) == around)
}

/// Whether the call `n` of `name` runs what it is given there and then.
fn runs_all(n: Node<'_>, name: &str, source: &str, family: Family) -> bool {
    let is = |all: &str, w: Option<&str>| w.is_some_and(|w| words(all).any(|k| k == w));
    let sequence = ["asSequence", "sequence", "stream", "flow"];
    match family {
        _ if !is(LAZY, Some(&last_of(name))) => true,
        Family::JavaScript | Family::Ruby => true,
        Family::Kotlin if !sequence.iter().any(|w| name.contains(w)) => true,
        Family::Python => is_read(n.start_byte(), source),
        _ => {
            let behind = source[n.end_byte()..].trim_start().strip_prefix('.');
            is(BEHIND, behind.and_then(|t| words(t).next()))
        }
    }
}

/// The functions that a call runs and is given by their names: `this::report`,
/// `rethrow`.
fn handed<'t>(n: Node<'t>, source: &str) -> Vec<Node<'t>> {
    let last = called(n, source).map(last_of).unwrap_or_default();
    if !words(RUNS).any(|w| w == last) {
        return Vec::new();
    }
    let is_name = |a: &Node<'_>| {
        short(*a, source).is_some_and(|t| {
            t.starts_with(|c: char| c.is_alphabetic() || "_$:".contains(c))
                && t.chars().all(|c| c.is_alphanumeric() || "_$.:".contains(c))
        })
    };
    // `map(str, errors)`: Python has what it goes through behind it.
    let most = if n.kind() == "call" { 1 } else { 2 };
    let all = given_to(n).into_iter().take(most);
    all.filter(is_name).collect()
}

fn adds(name: &str) -> bool {
    let last = last_of(name);
    words(ADDS).any(|w| w == last)
}

/// `all` of `errors.forEach(all::addSuppressed)`.
pub(super) fn added_to<'t>(n: Node<'t>, source: &str) -> Option<Node<'t>> {
    let mut all = handed(n, source).into_iter();
    let mut to = all.find(|a| adds(node_text(*a, source)))?;
    while node_text(to, source).contains("::") {
        to = to.named_child(0)?;
    }
    Some(to)
}

/// Where the text starts that an assertion only shows when it fails.
pub(super) fn message(n: Node<'_>, source: &str) -> Option<usize> {
    if n.kind() == "assert_statement" {
        return n.named_child(1).map(|m| m.start_byte());
    }
    let last = last_of(called(n, source)?);
    let of_one =
        "assert ok asserttrue assertfalse assertnull assertnotnull assertisnone istrue isfalse";
    let of_one = words(of_one).any(|w| w == last);
    let of_two = last.starts_with("assert") || last.ends_with("equal") || last.ends_with("equals");
    let list = n.child_by_field_name("arguments");
    let given = list.filter(|_| of_one || of_two).map(named)?;
    given.get(2 - usize::from(of_one)).map(|m| m.start_byte())
}

impl<'t> Parts<'t> {
    /// Reads one node of the body.
    pub(super) fn read(&mut self, n: Node<'t>, at: &At, r: &Reader<'t, '_>, voice: &Voice) {
        let (source, kind, start) = (r.source, n.kind(), n.start_byte());
        while (self.open.last()).is_some_and(|i| self.all[*i].span.1 <= start) {
            self.open.pop();
        }
        if !n.is_named() {
            return;
        }
        let given = |to: Node<'_>| words(source.get(start..to.start_byte()).unwrap_or(""));
        let body = n.child_by_field_name("body");
        if is_function(kind) {
            let name = n.child_by_field_name("name");
            let name = name.filter(|_| !at.in_class && !at.decorated);
            let name = name.map_or("", |name| node_text(name, source));
            self.functions.insert(start, (Some(name), n.end_byte()));
        } else if is_closure(n, source) {
            let end = n.end_byte();
            self.functions.entry(start).or_insert((None, end));
            if let Some(body) = body.filter(|b| !is_block(b.kind())) {
                self.values.insert(body.id(), start);
            }
            let first = body.or_else(|| n.named_child(1)).unwrap_or(n);
            let own = given(first).take(8).chain(["it"]);
            self.names
                .extend(own.map(|name| (start, name, n.end_byte())));
        } else if let Some((name, _)) = super::super::idle::binding(n, source)
            && stored(n, source).is_none()
        {
            self.names.push((start, name, at.block));
        } else if let Some((over, _)) = super::super::idle::loop_over(n, source) {
            let own = given(over).take(8);
            self.names
                .extend(own.map(|name| (start, name, n.end_byte())));
        }
        if at.logged || logs(n, source) {
            return;
        }
        if kind == "generator_expression" && !is_read(start, source) {
            let within = (self.lazy.last()).is_some_and(|s| start < s.1);
            self.lazy.extend((!within).then(|| span(n)));
        }
        let branches = IFS.contains(&kind);
        let value = self.values.remove(&n.id());
        let statement = at.statement
            || at.line.is_some()
            || value.is_some()
            || branches
            || LOOPS.contains(&kind)
            || kind.ends_with("_statement");
        let mut asked = match kind {
            "throw_statement" | "throw_expression" | "raise_statement" | "assert_statement"
            | "retry" => true,
            "jump_expression" => node_text(n, source).starts_with("throw"),
            "infix_expression" => {
                (n.child(1)).is_some_and(|o| node_text(o, source).starts_with("should"))
            }
            // `errors.should.be.empty;`
            "member_expression" => at.bare && tail(n, source).contains(".should."),
            _ => false,
        };
        if let Some(name) = called(n, source) {
            let last = last_of(name);
            let exits = exits(n, name, source);
            let zero = exits == Some(false);
            asked = asks(n, name, r, voice) && !zero;
            if exits == Some(true) {
                self.exits.push(start);
            }
            let empty = (r.helpers.verdict(n)).is_some_and(|v| !v.fails && !v.asserts);
            let is = |all: &str, last: &str| words(all).any(|w| w == last);
            let plain = is(PLAIN, &last) || stored(n, source).is_some();
            let given = handed(n, source).into_iter();
            let mut given: Vec<_> = given.map(|a| (node_text(a, source), Some(a))).collect();
            given.retain(|(name, _)| {
                !only_writes(name) && !is(PLAIN, &last_of(name)) && !adds(name)
            });
            asked |= given.iter().any(|(name, _)| asks(n, name, r, voice))
                && runs_all(n, name, source, r.family);
            if !asked {
                let all = given.into_iter().chain([(name, None)]);
                self.calls.extend(all.map(|(name, handed)| Call {
                    node: n,
                    name,
                    handed,
                    known: handed.is_none() && (empty || plain || zero),
                }));
            }
        } else if kind.contains("assignment")
            && let Some(to) = n.child_by_field_name("left")
            && is(to, source, "process.exitCode")
            && !is(n, source, "process.exitCode = 0")
        {
            self.exits.push(start);
        }
        let jumps = ["return", "break", "continue", "next"];
        if jumps.iter().any(|w| kind.starts_with(w)) {
            self.jumps.push(start);
        }
        // The last line of a lambda in Kotlin is its value.
        let last = at.line.is_some_and(|last| start >= last);
        if last || value.is_some() || kind.starts_with("return") && n.named_child_count() > 0 {
            self.gives.push((start, value.unwrap_or(at.own)));
        }
        for (what, asks) in [(statement, false), (asked, true)] {
            if what {
                self.all.push(Part {
                    span: span(n),
                    up: self.open.last().copied(),
                    asks,
                    branches,
                    own: at.own,
                });
                self.open.push(self.all.len() - 1);
            }
        }
    }

    /// Notes that `value` is what `name` is given.
    pub(super) fn bound(&mut self, name: &'t str, value: Node<'t>, source: &str) {
        if is_closure(value, source) {
            let of = (Some(name), value.end_byte());
            self.functions.insert(value.start_byte(), of);
        }
    }

    /// The variables that are declared here.
    pub(super) fn declared(&self) -> impl Iterator<Item = &'t str> {
        self.names.iter().map(|(_, name, _)| *name)
    }

    /// Where what gives a failure back, by the names in `giving`, is called.
    pub(super) fn calls(&self, giving: &HashSet<&str>) -> Vec<usize> {
        let of = self.calls.iter().filter(|c| {
            words(c.name)
                .last()
                .is_some_and(|name| giving.contains(name))
        });
        of.map(|c| c.node.start_byte()).collect()
    }

    /// The innermost part around what is at `p`.
    fn around(&self, p: usize) -> Option<usize> {
        let mut i = self.all.partition_point(|x| x.span.0 <= p).checked_sub(1);
        while let Some(at) = i.filter(|i| self.all[*i].span.1 <= p) {
            i = self.all[at].up;
        }
        i
    }
}

/// How many places a failure is followed to: beyond, it cannot be told.
const FAR: usize = 256;

/// Those of a list in document order that are in `within` and not in `but`.
fn of<T>(all: &[T], within: Span, but: Span, at: impl Fn(&T) -> usize) -> impl Iterator<Item = &T> {
    let from = all.partition_point(|x| at(x) < within.0);
    let end = all.partition_point(|x| at(x) < within.1).max(from);
    let holds = move |x: &&T| !(but.0..but.1).contains(&at(x));
    all[from..end].iter().filter(holds)
}

/// Follows a failure from the handler that caught it.
pub(super) struct Follow<'f, 't> {
    source: &'t str,
    found: &'f Found<'t>,
    family: Family,
    /// Where the function starts that is read, and whether it is a helper: who
    /// calls that sees what it gives back.
    top: usize,
    in_helper: bool,
    /// Whether nothing comes of what is there: it never runs, or its own
    /// failure is lost.
    lost: &'f dyn Fn(usize) -> bool,
    /// The functions of the file.
    functions: &'f dyn Fn() -> Arc<own::Functions>,
    /// The variables still to follow, from where to where, and the places.
    names: Vec<(&'t str, usize, usize)>,
    places: Vec<usize>,
}

impl<'f, 't> Follow<'f, 't> {
    pub(super) fn new(
        source: &'t str,
        found: &'f Found<'t>,
        (family, top, in_helper): (Family, usize, bool),
        lost: &'f dyn Fn(usize) -> bool,
        functions: &'f dyn Fn() -> Arc<own::Functions>,
    ) -> Self {
        Self {
            source,
            found,
            family,
            top,
            in_helper,
            lost,
            functions,
            names: Vec::new(),
            places: Vec::new(),
        }
    }

    pub(super) fn reaches(mut self, g: &Guarded<'t>) -> Reaches {
        let (f, handler) = (self.found, g.handler);
        let parts = &f.parts;
        let mut asked = of(&parts.all, handler, NONE, |x| x.span.0).filter(|x| x.asks);
        // Ruby's `raise` is a name alone.
        let mut fails = of(&f.fails, handler, NONE, |x| x.at);
        if !g.any && (asked.any(|x| !(self.lost)(x.span.0)) || fails.any(|x| !(self.lost)(x.at))) {
            return Reaches::Test;
        }
        let around = parts.around(g.by.0).map(|i| &parts.all[i]);
        let own = around.map_or(self.top, |x| x.own);
        // What a function of the test's own stores may be read above it.
        let from = if own == self.top { handler.1 } else { 0 };
        let stores = g.stores(f).filter(|s| s.of.is_none());
        self.names
            .extend(stores.map(|s| (s.name, from, usize::MAX)));
        let error = g.error.filter(|_| !g.any);
        self.names.extend(error.map(|e| (e, handler.0, handler.1)));
        let best = self.leaves(handler, g.code, own);
        if self.family == Family::Kotlin {
            // `val ok = try { … } catch (e: Throwable) { false }`
            self.places.push(g.by.0);
        }
        let (best, read) = self.run(best, handler, g.code, g.by.0);
        // Whatever stands last is a value there, which is not followed.
        let implicit = matches!(self.family, Family::Ruby | Family::Rust);
        match read && implicit {
            true => best.max(Reaches::CannotTell),
            false => best,
        }
    }

    /// Follows what the call at `p` gives.
    pub(super) fn given(mut self, p: usize) -> Reaches {
        self.places.push(p);
        self.run(Reaches::Nothing, NONE, (p, p + 1), usize::MAX).0
    }

    /// Follows the names and the places, and says whether there was any.
    fn run(&mut self, mut best: Reaches, handler: Span, code: Span, by: usize) -> (Reaches, bool) {
        let parts = &self.found.parts;
        let (mut seen, mut known) = (HashSet::new(), HashSet::new());
        let mut read = false;
        while best < Reaches::Test {
            let Some(p) = self.places.pop() else {
                let Some(name) = self.names.pop() else { break };
                if known.insert(name) {
                    self.places.extend(self.found.reads(name.0, name.1, name.2));
                }
                continue;
            };
            if known.len() + seen.len() > FAR {
                return (Reaches::CannotTell, true);
            }
            let inside = handler.0 <= p && p < handler.1;
            read |= !inside && p != by;
            let mut i = parts.around(p);
            while let Some(part) = i.map(|i| &parts.all[i]).filter(|x| x.asks) {
                if !(self.lost)(part.span.0) {
                    return (Reaches::Test, true);
                }
                i = part.up;
            }
            let Some(part) = i.map(|i| &parts.all[i]) else {
                continue;
            };
            // `if (e.code === "ECONNREFUSED")`: it goes nowhere.
            if !(part.branches && inside) && seen.insert(part.span) {
                let but = match parts.functions.get(&p) {
                    _ if p == by => (code.0, handler.1),
                    Some((_, end)) => (p, *end),
                    None => code,
                };
                best = best.max(self.statement(part, p, but, handler));
            }
        }
        (best, read)
    }

    /// What follows from a statement that asks what was kept, but for `but`.
    fn statement(&mut self, part: &Part, p: usize, but: Span, handler: Span) -> Reaches {
        let (f, parts, s) = (self.found, &self.found.parts, part.span);
        let mut fails = of(&f.fails, s, but, |x| x.at);
        let mut exits = of(&parts.exits, s, but, |x| *x);
        if fails.any(|x| !(self.lost)(x.at)) || exits.any(|x| !(self.lost)(*x)) {
            return Reaches::Test;
        }
        // `report()`, where that is what is followed.
        let mut best = Reaches::Nothing;
        let unknown = of(&parts.calls, s, but, |x| x.node.start_byte()).filter(|x| !x.known);
        for c in unknown.take(FAR) {
            if place(c.name, self.source) == p && !c.name.contains('.') {
                continue;
            }
            match self.own(c, p, part.own) {
                Reaches::Test if !(self.lost)(c.node.start_byte()) => return Reaches::Test,
                Reaches::Nothing => continue,
                _ => {}
            }
            let line = c.node.start_position().row + 1;
            super::super::stored::TOLD.with_borrow_mut(|all| {
                all.entry(line).or_insert_with(|| c.name.to_string());
            });
            best = Reaches::CannotTell;
        }
        for x in of(&f.stores, s, but, |x| x.at).take(FAR) {
            match x.of {
                // What the handler gives a field is asked for by its name.
                Some(_) if handler.0 <= x.at && x.at < handler.1 => {}
                Some(_) => best = best.max(Reaches::CannotTell),
                None => self.names.push((x.name, s.0, usize::MAX)),
            }
        }
        let names = of(&parts.names, s, but, |x| x.0).take(FAR);
        self.names
            .extend(names.map(|(at, name, to)| (*name, *at, *to)));
        best.max(self.leaves(s, but, part.own))
    }

    /// What follows from the call `c`, in the function that starts at `within`,
    /// if it runs a function of the file: that one may fail by what is read at
    /// `p`, or do no more than print.
    fn own(&self, c: &Call<'_>, p: usize, within: usize) -> Reaches {
        let functions = (self.functions)();
        match functions.means(c.name, c.node.start_byte(), self.family) {
            Some(own) if own.prints => Reaches::Nothing,
            Some(own) if self.fails_by(own, c, p, within) => Reaches::Test,
            _ => Reaches::CannotTell,
        }
    }

    fn fails_by(&self, own: &own::Own, c: &Call<'_>, p: usize, within: usize) -> bool {
        let (n, source) = (c.node, self.source);
        let lazy = &self.found.parts.lazy;
        let around = lazy
            .partition_point(|s| s.0 <= n.start_byte())
            .checked_sub(1);
        if around.is_some_and(|i| n.start_byte() < lazy[i].1) {
            return false;
        }
        if let Some(name) = c.handed {
            let runs = called(n, source).unwrap_or("");
            let later = ["reduce", "then", "catch", "finally"].contains(&&*last_of(runs));
            // `map(boom, errors)`; `errors.map(boom)`
            let there = match self.family {
                Family::Python => p >= name.end_byte(),
                _ => p < name.start_byte(),
            };
            return there
                && !later
                && !own.waits
                && own.fails_by(0, None)
                && runs_all(n, runs, source, self.family);
        }
        if own.waits {
            let before = source[..n.start_byte()].trim_end();
            let returned = self.family == Family::JavaScript && within == self.top;
            let awaited = before.ends_with("await") || returned && before.ends_with("return");
            if !awaited || source[n.end_byte()..].trim_start().starts_with('.') {
                return false;
            }
        }
        // `if errors: stop("some failed")`
        if own.always {
            return true;
        }
        let given = given_to(n);
        let Some(at) = given
            .iter()
            .position(|a| span(*a).0 <= p && p < a.end_byte())
        else {
            return false;
        };
        let parts = named(given[at]);
        let wraps = ["keyword_argument", "value_argument", "argument"].contains(&given[at].kind());
        let value = *parts.last().filter(|_| wraps).unwrap_or(&given[at]);
        let name = parts.first().filter(|n| wraps && n.id() != value.id());
        let is_place = [
            "identifier",
            "attribute",
            "member",
            "field_access",
            "navigation",
        ]
        .iter()
        .any(|k| value.kind().contains(k));
        (is_place || called(value, source).is_some_and(is_same))
            && own.fails_by(at, name.map(|n| node_text(*n, source)))
    }

    /// What follows where a function is left within `s`: what comes behind it
    /// does not run, and who called it has its value.
    fn leaves(&mut self, s: Span, but: Span, own: usize) -> Reaches {
        let (f, parts) = (self.found, &self.found.parts);
        let mut best = Reaches::Nothing;
        if of(&parts.jumps, s, but, |x| *x).next().is_some() {
            let behind = of(&f.fails, (s.1, usize::MAX), NONE, |x| x.at).take(FAR);
            for x in behind.filter(|x| x.own == own && !(self.lost)(x.at)) {
                best = best.max(match x.within.0 <= s.0 && s.1 <= x.within.1 {
                    true => Reaches::Test,
                    false => Reaches::CannotTell,
                });
            }
        }
        for (_, own) in of(&parts.gives, s, but, |x| x.0).take(FAR) {
            match parts.functions.get(own) {
                _ if *own == self.top && self.in_helper => best = best.max(Reaches::Given),
                _ if *own == self.top && self.family == Family::Rust => best = Reaches::Test,
                _ if *own == self.top => {}
                Some((Some(""), _)) => best = best.max(Reaches::CannotTell),
                Some((Some(name), end)) => {
                    self.names.push((name, 0, *own));
                    self.names.push((name, *end, usize::MAX));
                }
                _ => self.places.push(*own),
            }
        }
        best
    }
}

const NONE: Span = (0, 0);
