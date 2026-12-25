//! Whether what a subtest runs can fail it, for all that is known: its own
//! body, and the functions that it calls or is handed over as
//! ([`super::subtest_bodies`]), each where it is written. Only what surely
//! reaches nothing is held against a subtest.

use super::ScannedFile;
use super::inert::Span;
use super::subtest_bodies::{Body, Follow, Runs};
use super::subtest_checks::{
    BUILT_IN, BUILT_IN_METHODS, BUILT_IN_OBJECTS, Call, Code, Helpers, NO_CHECKS, OF_HANDLES, Says,
    Value, is_support, sounds_like_a_check,
};
use super::subtests::{FileCode, can_skip, has_word, read_code};
use crate::dataflow::nearest::Definitions;
use crate::index::SymbolIndex;
use crate::language::Language;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};

/// Functions and calls looked at for one subtest at most; with more it is not
/// known.
const MOST_FUNCTIONS: usize = 200;
const MOST_CALLS: usize = 4_000;
/// The same for all subtests of a project.
pub(super) const MOST_OF_ALL: usize = 4_000_000;

/// What finds the function that a name stands for.
pub(super) struct Lookup<'c> {
    pub definitions: &'c Definitions<'c>,
    /// What the calls of each file do.
    pub index: &'c SymbolIndex,
}

pub(super) struct Judge<'c, 'f> {
    pub files: &'f [ScannedFile],
    /// What the files say that were read, by their place.
    pub codes: &'c [OnceCell<FileCode<'f>>],
    pub by_path: HashMap<&'f str, usize>,
    /// The places of the assertions that count, in the files that have tags,
    /// in order.
    pub credited: HashMap<usize, Vec<usize>>,
    /// The functions are looked up when one is first asked for.
    pub lookup: &'c dyn Fn() -> Lookup<'c>,
    pub found: OnceCell<Lookup<'c>>,
    pub left: Cell<usize>,
    /// Go: the files of each directory, and the variables that another file
    /// than their own gives something to.
    pub packages: OnceCell<HashMap<&'f str, Vec<usize>>>,
    pub changed: RefCell<HashMap<(usize, String), bool>>,
}

/// Code that a subtest runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Part {
    file: usize,
    span: Span,
    /// The function around it, whose names it knows.
    within: Span,
    is: Is,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Is {
    /// The call or block of the subtest itself, which the analysis read as a
    /// part of the test.
    Own,
    /// A function that it runs.
    Function,
    /// One that is called to make what it runs. What that is given is
    /// followed, too.
    Maker,
    /// One of what is tested: an error that it raises is no check of it.
    Tested,
}

/// What is known of a subtest.
#[derive(Debug, Clone, Copy)]
pub(super) struct Known {
    /// `None` where its body was not found.
    pub checks: Option<bool>,
    pub only_holds: bool,
    /// What it runs can skip it.
    pub may_skip: bool,
}

/// The subtest that is asked about.
#[derive(Clone, Copy)]
pub(super) struct Of<'a, 'f> {
    pub file: usize,
    pub span: Span,
    /// Those directly in it.
    pub inner: &'a [Span],
    pub body: &'a Body<'f>,
    /// The test it is in, and the row of a table that the tag is on.
    pub test: Span,
    pub row: Option<Span>,
}

impl<'c, 'f: 'c> Judge<'c, 'f> {
    pub fn known(&self, helpers: &Helpers<'f>, of: Of<'c, 'f>) -> Known {
        let own = |span: Span| Part {
            file: of.file,
            span,
            within: of.test,
            is: Is::Own,
        };
        match of.body {
            Body::Here => {
                let parts = vec![own(of.span)];
                let can = |without: &[Span]| self.can_check(helpers, parts.clone(), without, of);
                let all = self.count(of.file, of.span);
                let within: usize = of.inner.iter().map(|s| self.count(of.file, *s)).sum();
                Known {
                    checks: Some(all > 0 || can(&[])),
                    only_holds: !of.inner.is_empty() && all == within && !can(of.inner),
                    may_skip: false,
                }
            }
            Body::Given(what) => {
                let code = &self.code(of.file).code;
                let mut runs = Follow::all(code, of.row, what);
                let part = own(of.span);
                let (parts, checks) = self.resolve(&part, of.span, &mut runs);
                let can_skip = |p: &Part| {
                    let source = &self.files[p.file].source;
                    source.get(p.span.0..p.span.1).is_some_and(can_skip)
                };
                let may_skip = parts.iter().any(can_skip);
                let can = checks || self.can_check(helpers, parts.clone(), &[], of);
                let mut only_holds = false;
                if let ([part], false) = (&parts[..], runs.open) {
                    let inner = self.subtests_in(part);
                    only_holds =
                        !inner.is_empty() && !self.can_check(helpers, parts.clone(), &inner, of);
                }
                Known {
                    checks: match (can, runs.open) {
                        (true, _) => Some(true),
                        (false, true) => None,
                        (false, false) => Some(false),
                    },
                    only_holds,
                    may_skip,
                }
            }
        }
    }

    fn code(&self, file: usize) -> &'c FileCode<'f> {
        self.codes[file].get_or_init(|| read_code(&self.files[file]))
    }

    /// How many assertions that count stand in `span`.
    fn count(&self, file: usize, (from, to): Span) -> usize {
        let Some(all) = self.credited.get(&file) else {
            return 0;
        };
        all.partition_point(|s| *s < to) - all.partition_point(|s| *s < from)
    }

    /// The outermost subtests in a function.
    fn subtests_in(&self, part: &Part) -> Vec<Span> {
        let all = &self.code(part.file).spans;
        let from = all.partition_point(|(s, _)| s.0 < part.span.0);
        let mut out: Vec<Span> = Vec::new();
        for (s, _) in all[from..].iter().take_while(|(s, _)| s.0 < part.span.1) {
            if out.last().is_none_or(|l| l.1 <= s.0) {
                out.push(*s);
            }
        }
        out
    }

    fn lookup(&self) -> &Lookup<'c> {
        self.found.get_or_init(self.lookup)
    }

    /// The function that a definition is.
    fn function(&self, (path, (from, to)): (&str, (u32, u32))) -> Option<Part> {
        let file = *self.by_path.get(path)?;
        let span = (from as usize, to as usize);
        let tested = self.files[file].language != Language::Go && !is_support(path);
        Some(Part {
            file,
            span,
            within: span,
            is: if tested { Is::Tested } else { Is::Function },
        })
    }

    /// What the call at `at` of `file` is known to do: whether it checks
    /// something.
    fn verdict(&self, file: usize, at: Span) -> Option<bool> {
        let all = self
            .lookup()
            .index
            .verdicts
            .get(&self.files[file].rel_path)?;
        Some(all.get(&(at.0 as u32, at.1 as u32))?.asserts)
    }

    /// Finds what `runs` names, seen from the call at `call` in `from`.
    /// Whether one of them is known to check something.
    fn resolve(&self, from: &Part, call: Span, runs: &mut Runs<'c>) -> (Vec<Part>, bool) {
        let file = from.file;
        let path = &self.files[file].rel_path;
        let place = |s: Span| (s.0 as u32, s.1 as u32);
        let mut out = Vec::new();
        let mut checks = false;
        for span in &runs.here {
            let inside = from.within.0 <= span.0 && span.1 <= from.within.1;
            out.push(Part {
                file,
                span: *span,
                within: if inside { from.within } else { *span },
                is: match from.is {
                    Is::Tested => Is::Tested,
                    _ => Is::Function,
                },
            });
        }
        for name in &runs.outer {
            runs.open |= self.is_changed(file, name);
        }
        for (name, at) in &runs.named {
            let known = at.and_then(|at| self.verdict(file, at));
            checks |= known == Some(true);
            let found = self.lookup().definitions.named(path, place(call), name);
            match found.and_then(|d| self.function(d)) {
                Some(part) => out.push(part),
                None => match self.variable_of_package(file, name) {
                    Some(part) => out.push(part),
                    None => runs.open = true,
                },
            }
        }
        for at in &runs.called {
            checks |= self.verdict(file, *at) == Some(true);
            let found = self.lookup().definitions.called(path, place(*at));
            match found.and_then(|d| self.function(d)) {
                Some(part) if part.is == Is::Function => {
                    out.push(Part {
                        is: Is::Maker,
                        ..part
                    });
                }
                Some(part) => out.push(part),
                None => runs.open = true,
            }
        }
        (out, checks)
    }

    /// Go: the other files of the package.
    fn beside(&self, file: usize) -> impl Iterator<Item = usize> + '_ {
        let dir = |i: usize| {
            let path = self.files[i].rel_path.as_str();
            path.rsplit_once('/').map_or("", |(d, _)| d)
        };
        let of = self.packages.get_or_init(|| {
            let mut out: HashMap<&str, Vec<usize>> = HashMap::new();
            for (i, f) in self.files.iter().enumerate() {
                if f.language == Language::Go {
                    out.entry(dir(i)).or_default().push(i);
                }
            }
            out
        });
        let go = self.files[file].language == Language::Go;
        let all = go.then(|| of.get(dir(file))).flatten();
        all.into_iter()
            .flatten()
            .copied()
            .filter(move |i| *i != file)
    }

    /// Whether another file of the package may give a variable something.
    fn is_changed(&self, file: usize, name: &str) -> bool {
        let key = (file, name.to_string());
        if let Some(known) = self.changed.borrow().get(&key) {
            return *known;
        }
        let changed = self.beside(file).any(|i| {
            let source = &self.files[i].source;
            has_word(source, name) && self.code(i).code.values.changes(name)
        });
        self.changed.borrow_mut().insert(key, changed);
        changed
    }

    /// Go: a function that a variable of another file of the package holds.
    fn variable_of_package(&self, file: usize, name: &str) -> Option<Part> {
        if name.contains('.') {
            return None;
        }
        let mut found = self.beside(file).filter_map(|i| {
            if !has_word(&self.files[i].source, name) {
                return None;
            }
            let code = self.code(i);
            Some((i, code.code.values.function(name)?))
        });
        let (i, span) = found.next()?;
        if found.next().is_some() || self.is_changed(i, name) {
            return None;
        }
        Some(Part {
            file: i,
            span,
            within: span,
            is: Is::Function,
        })
    }

    /// Whether one of `open`, without what is at `without` in the file of the
    /// first, can fail the subtest for all that is known.
    fn can_check(
        &self,
        helpers: &Helpers<'f>,
        mut open: Vec<Part>,
        without: &[Span],
        of: Of<'_, '_>,
    ) -> bool {
        let first = open.first().map(|p| p.file);
        let mut done: HashSet<Part> = HashSet::new();
        let mut left = MOST_CALLS;
        while let Some(part) = open.pop() {
            if !done.insert(part) {
                continue;
            }
            if done.len() > MOST_FUNCTIONS {
                return true;
            }
            let without = if Some(part.file) == first {
                without
            } else {
                &[]
            };
            let out = |at: usize| {
                let i = without.partition_point(|s| s.1 <= at);
                without.get(i).is_some_and(|s| s.0 <= at)
            };
            let within = |all: &[usize]| {
                let from = all.partition_point(|t| *t < part.span.0);
                let mut of = all[from..].iter().take_while(|t| **t < part.span.1);
                of.any(|t| !out(*t))
            };
            // The body itself was judged by the analysis.
            if part.is != Is::Own {
                let inner: usize = (without.iter())
                    .filter(|s| part.span.0 <= s.0 && s.1 <= part.span.1)
                    .map(|s| self.count(part.file, *s))
                    .sum();
                if self.count(part.file, part.span) > inner {
                    return true;
                }
            }
            let code = &self.code(part.file).code;
            if part.is != Is::Tested && within(&code.throws)
                || part.is != Is::Own && within(&code.asserts)
            {
                return true;
            }
            let from = code.calls.partition_point(|c| c.at < part.span.0);
            let calls = code.calls[from..].iter().take_while(|c| c.at < part.span.1);
            for c in calls.filter(|c| !out(c.at)) {
                left -= 1;
                let of_all = self.left.get();
                if left == 0 || of_all == 0 {
                    return true;
                }
                self.left.set(of_all - 1);
                let row = of.row.filter(|_| part.file == of.file);
                if self.fails_at(helpers, &part, code, c, row, &mut open) {
                    return true;
                }
            }
        }
        false
    }

    /// Whether the call `c` can fail the subtest. What it runs that is known
    /// is added to `open`.
    fn fails_at(
        &self,
        helpers: &Helpers<'f>,
        part: &Part,
        code: &'c Code<'f>,
        c: &'c Call<'f>,
        row: Option<Span>,
        open: &mut Vec<Part>,
    ) -> bool {
        let own = part.is == Is::Own;
        let tested = part.is == Is::Tested;
        let call = (c.at, c.end);
        let go = helpers.language == Language::Go;
        let closure = |span: Span| Part {
            span,
            is: if own { Is::Function } else { part.is },
            ..*part
        };
        if tested {
            // Only what it asserts itself is a check.
            if matches!(c.root, "assert" | "expect") && !c.vain {
                return true;
            }
            open.extend(self.called(part.file, call));
            return false;
        }
        if c.unnamed {
            return true;
        }
        let value = |name: &str| code.value_of(name, part.within, c.at);
        // A function that is handed on: `rows.forEach(check)`.
        for name in &c.given {
            match value(name) {
                Some(Value::Function(at)) => open.push(closure(at)),
                None => {
                    let Some(says) = helpers.can_fail(name) else {
                        continue;
                    };
                    if let Some(found) = self.named(part.file, call, name) {
                        open.push(found);
                    } else if says == Says::Fails {
                        return true;
                    }
                }
                _ => {}
            }
        }
        let bare = c.root == c.name;
        let is_handle = code.handles.contains(c.root);
        if is_handle && !bare {
            // In a closure the analysis may not have seen it run.
            let fails = ["Error", "Fatal", "Fail"];
            let script = !own && !go && !NO_HANDLE_CHECKS.contains(&c.name);
            return !own && fails.iter().any(|f| c.name.starts_with(f)) || script;
        }
        if matches!(c.root, "assert" | "expect" | "require" | "should") {
            // Judged by the analysis where they stand.
            if own {
                return false;
            }
            if c.vain {
                return false;
            }
        }
        if !own && c.vain {
            return false;
        }
        let of_suite = code.suites.contains(c.root);
        if of_suite && c.name == "Run" {
            return false;
        }
        let of = value(c.root);
        if bare {
            match of {
                Some(Value::Function(at)) => {
                    open.push(closure(at));
                    return false;
                }
                // `return func(t *testing.T) { run(t) }`
                Some(Value::Given) if part.is == Is::Maker => return false,
                // `refund := quiet(testRefund)`
                Some(_) => return !self.runs_known(part, code, c, None, row, open),
                None => {}
            }
        } else if code.holders.contains(c.name) && of.is_some() {
            return !c.direct || !self.runs_known(part, code, c, Some(c.name), row, open);
        }
        let given_handle = c
            .given
            .iter()
            .any(|g| code.handles.contains(g) || *g == "self");
        let of_test = c.root == "self" && !NO_CHECKS.contains(&c.name);
        let holds_handle = matches!(of, Some(Value::Other(true)));
        // Go's functions fail no test but through its handle, or by a panic.
        if go && !(given_handle || holds_handle || of_suite) {
            if !own && (bare && c.name == "panic" || ends_the_run(c)) {
                return true;
            }
            // `g.kit.Balance(3)`: what holds it is not always seen.
            if !bare && helpers.holds_a_check(c.name) {
                return true;
            }
            // One of the tests' own, which may panic.
            if helpers.can_fail(c.name).is_some()
                && let Some(found) = self.called(part.file, call)
                && helpers.packages(found.file).contains("testing")
            {
                open.push(found);
            }
            return false;
        }
        let known = helpers.can_fail(c.name);
        if known.is_some() && helpers.language != Language::Python {
            match self.verdict(part.file, call) {
                Some(true) => return true,
                Some(false) => return false,
                None => {}
            }
            if let Some(found) = self.called(part.file, call) {
                open.push(found);
                return false;
            }
        }
        match known {
            Some(Says::Fails | Says::Unknown) => return true,
            Some(Says::Nothing) => return false,
            None => {}
        }
        if go && of_suite && !own {
            // `s.Equal(3, n)`, `s.Require().NoError(err)`
            return !OF_HANDLES.contains(&c.name) && !OF_SUITES.contains(&c.name);
        }
        given_handle
            || of_test
            || sounds_like_a_check(c.name)
            || holds_handle
            // From a library: what it does is not known.
            || bare && !BUILT_IN.contains(&c.name)
            // Go's would need the handle, which it was not given.
            || !bare
                && !go
                && c.root != "subtests"
                && !NO_CHECKS.contains(&c.name)
                && !BUILT_IN_OBJECTS.contains(&c.root)
                && !BUILT_IN_METHODS.contains(&c.name)
    }

    fn called(&self, file: usize, at: Span) -> Option<Part> {
        let path = &self.files[file].rel_path;
        let at = (at.0 as u32, at.1 as u32);
        self.function(self.lookup().definitions.called(path, at)?)
    }

    fn named(&self, file: usize, at: Span, name: &'c str) -> Option<Part> {
        let path = &self.files[file].rel_path;
        let at = (at.0 as u32, at.1 as u32);
        self.function(self.lookup().definitions.named(path, at, name)?)
    }

    /// Whether all is known that `refund(t)` or `tt.run(t)` runs, by what the
    /// variable holds: if so, that is added to `open`.
    fn runs_known(
        &self,
        part: &Part,
        code: &'c Code<'f>,
        c: &'c Call<'f>,
        member: Option<&str>,
        row: Option<Span>,
        open: &mut Vec<Part>,
    ) -> bool {
        let Some(mut runs) = Follow::name(code, row, c.root, member, c.at) else {
            return false;
        };
        let (found, checks) = self.resolve(part, (c.at, c.end), &mut runs);
        open.extend(found);
        !checks && !runs.open
    }
}

/// Go: `log.Fatal(…)`, `os.Exit(1)`.
fn ends_the_run(c: &Call<'_>) -> bool {
    c.root == "log" && (c.name.starts_with("Fatal") || c.name.starts_with("Panic"))
        || c.root == "os" && c.name == "Exit"
}

/// Methods of the context of a JavaScript test that check nothing.
#[rustfmt::skip]
const NO_HANDLE_CHECKS: &[&str] = &[
    "test", "it", "only", "skip", "todo", "subtest", "before", "after", "beforeEach", "afterEach",
    "diagnostic", "plan", "runOnly", "waitFor", "comment",
];

/// Methods of testify's suites that check nothing.
const OF_SUITES: &[&str] = &["T", "SetT", "SetS", "Require", "Assert", "Suite", "Run"];
