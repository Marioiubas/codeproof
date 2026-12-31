//! Which function of the file a call means, and by which parameter it fails.
//!
//! A kept failure that is given to a function counts in full only where this is
//! plain: one definition can be meant, and nothing else in the file has its name
//! (an import, a variable, a parameter, a string as in `patch("m.report")`); it
//! has no decorator; and it throws, exits, calls `fail` or asserts something of
//! the parameter (more than that it is there) under no condition, or under one
//! that says no more than that the parameter holds something (`if es`,
//! `!es.isEmpty()`, `for e in es`). A `try`, a `with` and a closure are not
//! looked into, and nothing counts behind what may leave the function.

use super::kept::{called, exits, is_list, is_same, last_of, message, says_so};
use super::*;
use crate::dataflow::references::parameters;

/// What a condition says of `P` that holds something.
const HOLDS: &[&str] = &[
    "P",
    "P.length",
    "P.length>0",
    "P.length!==0",
    "P.length!=0",
    "P.size",
    "P.size>0",
    "P.size()>0",
    "P.size!=0",
    "P.size()!=0",
    "!P.isEmpty()",
    "!P.empty?",
    "P.any?",
    "P.isNotEmpty()",
    "P!=null",
    "P!==null",
    "P!=undefined",
    "P!==undefined",
    "PisnotNone",
    "P!=[]",
    "P>0",
    "P!=0",
    "P!==0",
    "len(P)",
    "len(P)>0",
    "len(P)!=0",
    "len(P)>=1",
    "bool(P)",
    "P!=nil",
    "!P.is_empty()",
    "P.Any()",
    "P.Count>0",
    "P.Count!=0",
];
/// The same of Ruby's `unless`.
const EMPTY: &[&str] = &["P.empty?", "P.nil?", "P.none?"];
/// What a loop goes over that runs for each of `P`.
const EACH: &[&str] = &["P", "Por[]", "P||[]", "P??[]", "enumerate(P)"];
/// What only holds other statements.
const HOLDERS: &str = "function_body constructor_body control_structure_body statements expression_statement parenthesized_expression";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Own {
    /// Where its name is known, and the class it is a member of.
    known: Span,
    class: Option<usize>,
    /// `async`: it fails only for the one that awaits it.
    pub(super) waits: bool,
    /// It fails whatever it is given.
    pub(super) always: bool,
    /// It prints or logs, and does nothing else.
    pub(super) prints: bool,
    /// Its parameters, and whether it fails by each.
    by: Vec<(String, bool)>,
}

/// The functions of a file, by their names.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Functions {
    all: HashMap<String, Vec<Own>>,
    /// The classes in document order, each with the one around it.
    classes: Vec<(Span, Option<usize>)>,
}

/// Where the walk is.
#[derive(Clone, Copy)]
struct In {
    known: Span,
    class: Option<usize>,
    /// Directly in the class.
    member: bool,
    decorated: bool,
}

impl Own {
    /// Whether it fails by the parameter at `at`, or of that name.
    pub(super) fn fails_by(&self, at: usize, name: Option<&str>) -> bool {
        let of = match name {
            Some(name) => self.by.iter().find(|(n, _)| n == name),
            None => self.by.get(at),
        };
        self.always || of.is_some_and(|(_, fails)| *fails)
    }
}

impl Functions {
    pub(crate) fn read(root: Node<'_>, source: &str, family: Family) -> Self {
        let mut out = Self::default();
        // Where a name is that is only called, given to a call or declared.
        let mut plain = HashSet::new();
        let mut others: HashSet<&str> = HashSet::new();
        let mut decorator = usize::MAX;
        let top = In {
            known: (0, usize::MAX),
            class: None,
            member: false,
            decorated: false,
        };
        let ends_in = |n: Node<'_>| {
            let text = tail(n, source);
            let last = words(text).last().filter(|w| text.ends_with(w))?;
            Some(n.end_byte() - last.len())
        };
        preorder_with(root, top, |n, at: &In| {
            let (kind, start) = (n.kind(), n.start_byte());
            if n.child_count() == 0 {
                let text = node_text(n, source);
                if kind.contains("identifier") && !plain.contains(&start) {
                    others.insert(text);
                } else if kind.contains("string_") {
                    others.extend(text.rsplit(['.', ':', '#']).next());
                }
                return None;
            }
            plain.extend(callee(n).and_then(ends_in));
            if is_list(kind) || kind.ends_with("_reference") {
                plain.extend(named(n).into_iter().filter_map(ends_in));
            } else if kind == "value_argument" {
                plain.extend(named(n).last().and_then(|a| ends_in(*a)));
            } else if kind == "decorator" {
                decorator = n.end_byte();
            }
            let mut inner = In {
                decorated: kind == "decorated_definition",
                ..*at
            };
            let value = n.child_by_field_name("value");
            let value = value.filter(|v| is_closure(*v, source));
            let function = if is_function(kind) { Some(n) } else { value };
            if let Some(f) = function
                && let Some(name) = n.child_by_field_name("name")
            {
                let behind = source.get(decorator..start);
                let decorated = at.decorated || behind.is_some_and(|t| t.trim().is_empty());
                let mut own = Own::read(f, name, source, family, decorated);
                own.known = at.known;
                own.class = at.class.filter(|_| at.member);
                let of = out.all.entry(node_text(name, source).to_string());
                of.or_default().push(own);
                plain.insert(name.start_byte());
            }
            if kind.ends_with("class_body")
                || matches!(kind, "class_definition" | "object" | "class")
                || matches!(kind, "declaration_list" | "enum_body" | "interface_body")
            {
                out.classes.push((span(n), at.class));
                inner.class = Some(out.classes.len() - 1);
                inner.member = true;
            } else if is_function(kind) || is_closure(n, source) {
                inner.known = span(n);
                inner.member = false;
            } else if is_block(kind) {
                inner.known = span(n);
            }
            Some(inner)
        });
        out.all.retain(|name, _| !others.contains(name.as_str()));
        out
    }

    /// The one function that a call of `name` at `p` can mean: `self.report` is
    /// that of the same class.
    pub(super) fn means(&self, name: &str, p: usize, family: Family) -> Option<&Own> {
        let (own, name) = own_name(name);
        let all = self.all.get(name)?;
        let mut class = self
            .classes
            .partition_point(|(s, _)| s.0 <= p)
            .checked_sub(1);
        while let Some(i) = class.filter(|i| self.classes[*i].0.1 <= p) {
            class = self.classes[i].1;
        }
        // `tell(es)` may be `this.tell(es)`.
        let bare = !matches!(family, Family::Python | Family::JavaScript);
        let mut meant = all.iter().filter(|f| match f.class {
            Some(_) => (own || bare) && f.class == class,
            None => !own && f.known.0 <= p && p < f.known.1,
        });
        meant.next().filter(|_| meant.next().is_none())
    }
}

/// The name without `self.`, and whether it had that.
fn own_name(name: &str) -> (bool, &str) {
    let own = ["this.", "self.", "cls.", "this::"];
    let own = own.iter().find_map(|o| name.strip_prefix(o));
    let bare = name.trim_start_matches("::");
    (own.is_some(), own.unwrap_or(bare))
}

/// Which of the parameters at `places` the assertion `n` is about. That one is
/// there (`assert es`, `assertNotNull(es)`) does not count.
fn asserted(
    n: Node<'_>,
    source: &str,
    voice: &Voice,
    places: &HashMap<&str, usize>,
    holds: &dyn Fn(Node<'_>) -> bool,
) -> Option<usize> {
    let mut end = n.end_byte();
    if n.kind() == "assert_statement" {
        end = n.named_child(0).filter(|c| !holds(*c))?.end_byte();
    } else {
        let name = match n.kind() {
            "infix_expression" => node_text(n.child(1)?, source),
            _ => called(n, source)?,
        };
        let last = last_of(name);
        let there = ["not", "defined", "truthy", "instance", "type", "exist"];
        let is_there = there.iter().any(|w| last.contains(w));
        if is_there || !says_so(name, voice.family?, voice) {
            return None;
        }
        let is_true = last.ends_with("true") || matches!(&*last, "assert" | "ok" | "that");
        let args = n.child_by_field_name("arguments").filter(|_| is_true);
        if args.is_some_and(|a| named(a).into_iter().any(holds)) {
            return None;
        }
    }
    let end = message(n, source).map_or(end, |from| from.min(end));
    let text = source.get(n.start_byte()..end)?;
    words(text).find_map(|w| places.get(w).copied())
}

impl Own {
    fn read(f: Node<'_>, name: Node<'_>, source: &str, family: Family, decorated: bool) -> Self {
        let head = source.get(f.start_byte()..name.start_byte());
        let head = head.unwrap_or_else(|| words(super::head(f, source)).next().unwrap_or(""));
        // `*es` is a list of whatever is given.
        let rest = |p: &str| {
            let before = source[..place(p, source)].trim_end();
            ["*", ".", "vararg"].iter().any(|w| before.ends_with(w))
        };
        let given = parameters(f, source).into_iter();
        let given: Vec<&str> = given
            .map(|p| if p.is_empty() || rest(p) { "" } else { p })
            .collect();
        let mut own = Self {
            known: (0, 0),
            class: None,
            waits: words(head).any(|w| w == "async"),
            always: false,
            prints: false,
            by: given.iter().map(|p| ((*p).to_string(), false)).collect(),
        };
        if let Some(body) = super::super::stored::body_of(f).filter(|_| !decorated) {
            own.follow(body, &given, source, family);
        }
        own
    }

    /// Reads the statements of the body in their order.
    fn follow(&mut self, body: Node<'_>, given: &[&str], source: &str, family: Family) {
        let places = given.iter().enumerate().filter(|(_, p)| !p.is_empty());
        let places: HashMap<&str, usize> = places.map(|(i, p)| (*p, i)).collect();
        let says = |n: Node<'_>, all: &[&str]| {
            let text = short(n, source)?;
            let i = words(text).find_map(|w| places.get(w).copied())?;
            let said: String = text.chars().filter(|c| !c.is_whitespace()).collect();
            let bare = said.strip_prefix('(').and_then(|t| t.strip_suffix(')'));
            let is = |part: &str| all.iter().any(|t| t.replace('P', given[i]) == part);
            let said = bare.unwrap_or(&said);
            said.split("&&").all(is).then_some(i)
        };
        let voice = Voice::of(body, source, family);
        // A generator runs nothing where it is called.
        let (mut runs, mut writes, mut other) = (true, false, false);
        preorder_with(body, (), |n, ()| {
            let kind = n.kind();
            runs &= !kind.starts_with("yield");
            let does = [
                "assign", "throw", "raise", "assert", "global", "update", "infix",
            ];
            other |= n.is_named() && does.iter().any(|w| kind.contains(w))
                || kind.starts_with("return") && n.named_child_count() > 0
                || kind.starts_with("jump")
                || voice.fails(n, true, None, source).is_some();
            if let Some(name) = called(n, source) {
                let log = only_writes(name);
                writes |= log;
                other |= !log && !is_same(name);
            }
            (!is_function(kind) && !is_closure(n, source)).then_some(())
        });
        if !runs {
            return;
        }
        self.prints = writes && !other;
        // Each with the parameter that holds something there; and what is only
        // asked whether the function may be left there.
        let mut todo: Vec<(Node<'_>, Option<usize>, bool)> = vec![(body, None, false)];
        while let Some((n, about, passed)) = todo.pop() {
            let kind = n.kind();
            if kind.contains("comment") {
                continue;
            }
            if passed {
                if may_leave(n, source, &places) {
                    return;
                }
                continue;
            }
            let exits = called(n, source).is_some_and(|name| exits(n, name, source) == Some(true));
            if exits || voice.fails(n, true, None, source).is_some() {
                if words(super::head(n, source)).any(|w| w.contains("Skip") || w.contains("Abort"))
                {
                    return;
                }
                match about {
                    None => {
                        self.always = true;
                        return;
                    }
                    Some(i) => self.by[i].1 = true,
                }
                continue;
            }
            let holds = |c: Node<'_>| says(c, HOLDS).is_some();
            let asks = asserted(n, source, &voice, &places, &holds);
            if let Some(i) = asks.filter(|i| about.is_none_or(|a| a == *i)) {
                self.by[i].1 = true;
                continue;
            }
            if is_block(kind) || words(HOLDERS).any(|k| k == kind) {
                todo.extend(named(n).into_iter().rev().map(|c| (c, about, false)));
                continue;
            }
            let (on, then, other) = if IFS.contains(&kind) {
                let (then, other) = branches(n);
                let on = n.child_by_field_name("condition");
                (on.and_then(|c| says(c, HOLDS)), then, other)
            } else if kind.starts_with("unless") {
                let on = n.child_by_field_name("condition");
                let then = n.child_by_field_name("consequence");
                let then = then.or_else(|| n.child_by_field_name("body"));
                let other = n.child_by_field_name("alternative");
                (
                    on.and_then(|c| says(c, EMPTY)),
                    then,
                    other.into_iter().collect(),
                )
            } else if kind.contains("for") && callee(n).is_none() {
                let over = super::super::idle::loop_over(n, source);
                let on = over.and_then(|(over, _)| says(over, EACH));
                let body = n.child_by_field_name("body");
                (on, body.or_else(|| named(n).pop()), Vec::new())
            } else {
                (None, None, Vec::new())
            };
            match then.filter(|_| on.is_some() && about.is_none_or(|a| Some(a) == on)) {
                Some(then) => {
                    todo.extend(other.into_iter().map(|c| (c, on, true)));
                    todo.push((then, on, false));
                }
                None => todo.push((n, about, true)),
            }
        }
    }
}

/// Whether the function may end within `n`, or a parameter be given another
/// value or be emptied.
fn may_leave(n: Node<'_>, source: &str, places: &HashMap<&str, usize>) -> bool {
    let mut leaves = false;
    let given = |name: &str| words(name).next().is_some_and(|w| places.contains_key(w));
    preorder_with(n, (), |n, ()| {
        let kind = n.kind();
        let jumps = ["return", "break", "continue", "next"];
        leaves |= jumps.iter().any(|w| kind.starts_with(w))
            || kind == "jump_expression" && !brief(n, source).starts_with("throw")
            || super::super::idle::binding(n, source).is_some_and(|(name, _)| given(name))
            || stored(n, source).is_some_and(|(to, _)| given(brief(to, source)))
            || called(n, source).is_some_and(|name| {
                let last = last_of(name);
                let empties = ["clear", "pop", "remove", "splice", "shift"];
                exits(n, name, source).is_some()
                    || given(name) && empties.iter().any(|w| last.starts_with(w))
                    || ["skip", "assume", "abort"]
                        .iter()
                        .any(|w| last.starts_with(w))
            });
        (!leaves && !is_function(kind) && !is_closure(n, source)).then_some(())
    });
    leaves
}
