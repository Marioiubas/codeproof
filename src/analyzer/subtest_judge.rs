//! Whether what a subtest runs can fail it: its own body, and the functions
//! that it calls or is handed over as ([`super::subtest_bodies`]), each where
//! it is written.
//!
//! The rule has three answers, [`Checks`]. *Found*: a check was seen, an
//! assertion, a failure through the test's handle, or a helper that throws.
//! *Nothing*, which refuses the subtest: every call that it reaches is
//! followed to one definition or is on a short list of what surely fails no
//! test, none of them throws, ends the run or asserts, and the test's handle
//! goes nowhere that was not followed. All between is *unknown*, and says
//! what was not followed; the report has it as a limitation.
//!
//! What is test code is what it is for whole tests
//! ([`crate::index::is_judged_as_test_code`]). All else is what is tested: that
//! it throws, or that something in it cannot be followed, is no check, as a
//! test that only calls it is none. Where the tests give it their handle or its
//! name says that it checks, a throw in it is unknown.

use super::ScannedFile;
use super::inert::Span;
use super::subtest_bodies::{Body, Follow, Runs};
use super::subtest_checks::{Call, Code, Helpers, Says, Value};
use super::subtest_names as names;
use super::subtests::{Checks, FileCode, Unread, can_skip, has_word, read_code};
use crate::dataflow::helpers::says_it_checks;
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
    /// Each function that it is given is followed where it is called: that
    /// it runs one says nothing more.
    given: bool,
    /// The tests gave it their handle, or its name says that it checks: when
    /// it is tested, what fails in it can be there for them.
    said: bool,
    /// Go: a call that gives it no handle and that is certain to check
    /// nothing, as for a whole test: its `l.Errorf` is that of a logger.
    plain: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Is {
    /// The call or block of the subtest itself, which the analysis read as a
    /// part of the test.
    Own,
    /// A function of the tests that it runs.
    Function,
    /// One of what is tested.
    Tested,
}

/// What a call does to the subtest, beyond what it runs that is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Does {
    /// It is a check.
    Checks,
    Nothing,
    Unknown,
}

/// What is known of a subtest.
#[derive(Debug, Clone)]
pub(super) struct Known {
    pub checks: Checks,
    /// The same without its own subtests, when it has some.
    pub outside: Option<Checks>,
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
        let part = Part {
            file: of.file,
            span: of.span,
            within: of.test,
            is: Is::Own,
            given: false,
            said: false,
            plain: false,
        };
        let all = self.count(of.file, of.span);
        match of.body {
            Body::Here => {
                let checks = |without: &[Span]| self.checks(helpers, vec![part], without, of.row);
                let outside = || {
                    let within: usize = of.inner.iter().map(|s| self.count(of.file, *s)).sum();
                    match all > within {
                        true => Checks::Found,
                        false => checks(of.inner),
                    }
                };
                Known {
                    checks: match all {
                        0 => checks(&[]),
                        _ => Checks::Found,
                    },
                    outside: (!of.inner.is_empty()).then(outside),
                    may_skip: false,
                }
            }
            Body::Given(what) => {
                let code = &self.code(of.file).code;
                let mut runs = Follow::all(code, of.row, what);
                let (parts, checks) = self.resolve(helpers, &part, of.span, &mut runs);
                let can_skip = |p: &Part| {
                    let source = &self.files[p.file].source;
                    source.get(p.span.0..p.span.1).is_some_and(can_skip)
                };
                let may_skip = parts.iter().any(can_skip);
                let judge = |without: &[Span]| {
                    let checks = match checks {
                        true => Checks::Found,
                        false => self.checks(helpers, parts.clone(), without, of.row),
                    };
                    match checks {
                        Checks::Found => Checks::Found,
                        _ if runs.open => Checks::Unknown(Unread::Body),
                        other => other,
                    }
                };
                let inner = match &parts[..] {
                    [part] => self.subtests_in(part),
                    _ => Vec::new(),
                };
                Known {
                    checks: judge(&[]),
                    outside: (!inner.is_empty()).then(|| judge(&inner)),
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
    fn function(
        &self,
        helpers: &Helpers<'f>,
        (path, (from, to)): (&str, (u32, u32)),
    ) -> Option<Part> {
        let file = *self.by_path.get(path)?;
        Some(self.part(helpers, file, (from as usize, to as usize)))
    }

    fn part(&self, helpers: &Helpers<'f>, file: usize, span: Span) -> Part {
        Part {
            file,
            span,
            within: span,
            is: match helpers.is_test_code(file) {
                true => Is::Function,
                false => Is::Tested,
            },
            given: false,
            said: false,
            plain: false,
        }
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
    fn resolve(
        &self,
        helpers: &Helpers<'f>,
        from: &Part,
        call: Span,
        runs: &mut Runs<'c>,
    ) -> (Vec<Part>, bool) {
        let file = from.file;
        let path = &self.files[file].rel_path;
        let place = |s: Span| (s.0 as u32, s.1 as u32);
        let (mut out, mut made) = (Vec::new(), Vec::new());
        let said = from.is == Is::Tested && from.said;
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
                // A closure can call what the function around it was given.
                given: from.given && inside,
                said,
                plain: false,
            });
        }
        for name in &runs.outer {
            runs.open |= self.is_changed(file, name);
        }
        for (name, at) in &runs.named {
            let known = at.and_then(|at| self.verdict(file, at));
            checks |= known == Some(true);
            let found = self.lookup().definitions.named(path, place(call), name);
            match found.and_then(|d| self.function(helpers, d)) {
                Some(part) => out.push(Part {
                    said: said || says_it_checks(name),
                    ..part
                }),
                None => match self.variable_of_package(file, name) {
                    Some(part) => out.push(part),
                    None => runs.open = true,
                },
            }
        }
        for at in &runs.called {
            checks |= self.verdict(file, *at) == Some(true);
            let found = self.lookup().definitions.called(path, place(*at));
            match found.and_then(|d| self.function(helpers, d)) {
                Some(part) => made.push(Part { said, ..part }),
                None => runs.open = true,
            }
        }
        // What those are given was followed with them.
        let given = !runs.open;
        out.extend(made.into_iter().map(|part| Part { given, ..part }));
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
            given: false,
            said: false,
            plain: false,
        })
    }

    /// Whether one of `open` can fail the subtest, without what is at
    /// `without` in the file of the first.
    fn checks(
        &self,
        helpers: &Helpers<'f>,
        mut open: Vec<Part>,
        without: &[Span],
        row: Option<Span>,
    ) -> Checks {
        let first = open.first().map(|p| p.file);
        let of_row = first.filter(|_| row.is_some());
        let mut done: HashSet<Part> = HashSet::new();
        let mut left = MOST_CALLS;
        // The first thing that is not known.
        let mut unknown: Option<Unread> = None;
        while let Some(part) = open.pop() {
            if !done.insert(part) {
                continue;
            }
            if done.len() > MOST_FUNCTIONS {
                return Checks::Unknown(Unread::TooMuch);
            }
            let without = match Some(part.file) == first {
                true => without,
                false => &[],
            };
            let out = |at: usize| {
                let i = without.partition_point(|s| s.1 <= at);
                without.get(i).is_some_and(|s| s.0 <= at)
            };
            let within = |all: &[usize]| {
                let from = all.partition_point(|t| *t < part.span.0);
                let mut of = all[from..].iter().take_while(|t| **t < part.span.1);
                of.find(|t| !out(**t)).copied()
            };
            // The body itself was judged by the analysis.
            if part.is != Is::Own {
                let inner: usize = (without.iter())
                    .filter(|s| part.span.0 <= s.0 && s.1 <= part.span.1)
                    .map(|s| self.count(part.file, *s))
                    .sum();
                if self.count(part.file, part.span) > inner {
                    return Checks::Found;
                }
            }
            let code = &self.code(part.file).code;
            let source = &self.files[part.file].source;
            let mut note = |at: usize| {
                unknown.get_or_insert_with(|| Unread::Within(called(source, at)));
            };
            let asserts = within(&code.asserts).filter(|_| part.is != Is::Own);
            let throws = within(&code.throws);
            match part.is {
                // An `assert` there can be one of the tests' (`helpers.py`).
                Is::Tested => {
                    if let Some(at) = asserts.or(throws.filter(|_| part.said)) {
                        note(at);
                    }
                }
                _ if throws.or(asserts).is_some() => return Checks::Found,
                _ => {}
            }
            if let Some(at) = within(&code.loose) {
                note(at);
            }
            let from = code.fields.partition_point(|(at, _)| *at < part.span.0);
            let kept = code.fields[from..].iter();
            let mut kept = kept.take_while(|(at, _)| *at < part.span.1);
            if let Some((at, _)) = kept.find(|(at, ty)| !out(*at) && !helpers.is_type(ty)) {
                note(*at);
            }
            let from = code.calls.partition_point(|c| c.at < part.span.0);
            let calls = code.calls[from..].iter().take_while(|c| c.at < part.span.1);
            for c in calls.filter(|c| !out(c.at)) {
                left -= 1;
                let of_all = self.left.get();
                if left == 0 || of_all == 0 {
                    return Checks::Unknown(Unread::TooMuch);
                }
                self.left.set(of_all - 1);
                let row = row.filter(|_| of_row == Some(part.file));
                match self.does(helpers, &part, code, c, row, &mut open) {
                    Does::Checks => return Checks::Found,
                    Does::Unknown => note(c.at),
                    Does::Nothing => {}
                }
            }
        }
        unknown.map_or(Checks::Nothing, Checks::Unknown)
    }

    /// What the call `c` does to the subtest. What it runs that is known is
    /// added to `open`.
    fn does(
        &self,
        helpers: &Helpers<'f>,
        part: &Part,
        code: &'c Code<'f>,
        c: &'c Call<'f>,
        row: Option<Span>,
        open: &mut Vec<Part>,
    ) -> Does {
        let (own, tested) = (part.is == Is::Own, part.is == Is::Tested);
        let language = self.files[part.file].language;
        let go = language == Language::Go;
        let call = (c.at, c.end);
        let bare = c.root == c.name && c.unnamed.is_none();
        let params = part.given.then_some(part.span.0);
        let follow = |mut runs: Runs<'c>| {
            let (found, checks) = self.resolve(helpers, part, call, &mut runs);
            (found, checks, !runs.open)
        };
        // What it is given can be run: `rows.forEach(check)`.
        let (found, _, all_known) = follow(Follow::of(code, row, params, &c.args, true));
        open.extend(found);
        let given_handle = (c.given.iter()).any(|g| code.is_handle(g) || *g == "self");
        // `must.NoErr(err)`, `Checks.left(6)`
        let of_checks = c.direct && !bare && says_it_checks(c.root);
        let said =
            tested && part.said || !tested && (given_handle || of_checks || says_it_checks(c.name));
        let given = |found: Vec<Part>| {
            let of = found.into_iter();
            of.map(move |p| Part {
                given: p.given || all_known,
                said: p.said || said,
                ..p
            })
        };
        // An assertion that the analysis did not credit in the subtest itself
        // is none; and what fails there in another way was not seen by it.
        let check = match (own, tested) {
            (true, _) => Does::Nothing,
            (_, true) => Does::Unknown,
            _ => Does::Checks,
        };
        let fails = match own || tested {
            true => Does::Unknown,
            false => Does::Checks,
        };
        let text = self.files[part.file].source.get(c.at..c.end).unwrap_or("");
        if let Some(of) = &c.unnamed {
            let runs = Follow::of(code, row, params, std::slice::from_ref(of), false);
            let (found, checks, known) = follow(runs);
            open.extend(given(found));
            return found_or(checks, known);
        }
        // The last argument is what `t.Run` and `t.Cleanup` run.
        let runs_known = || {
            let last = c.args.last().map(std::slice::from_ref);
            last.is_some_and(|last| follow(Follow::of(code, row, params, last, true)).2)
        };
        if go && !bare && names::fails_go_test(c) && (part.plain || tested && !part.said) {
            return Does::Nothing;
        }
        if code.is_handle(c.root) && !bare {
            return match () {
                _ if go && names::fails_go_test(c) || !go && names::is_script_assertion(c.name) => {
                    match own {
                        true => Does::Nothing,
                        // The call that gave it the test's was a check.
                        false if code.small.contains(c.root) => Does::Unknown,
                        false => Does::Checks,
                    }
                }
                _ if go && names::runs_what_it_gets(c.name) => found_or(false, runs_known()),
                _ if go && names::is_harmless_of_handle(c, false) => Does::Nothing,
                _ if !go && names::NO_HANDLE_CHECKS.contains(&c.name) => Does::Nothing,
                _ if go && names::is_go_assertion(c.name) => check,
                _ => Does::Unknown,
            };
        }
        if own && matches!(c.root, "assert" | "expect" | "require" | "should") || c.vain {
            return Does::Nothing;
        }
        if c.alias {
            return check;
        }
        let value = (!c.made && !c.root.is_empty())
            .then(|| code.value_of(c.root, part.within, c.at))
            .flatten();
        if bare && let Some(Value::Function(span)) = value {
            open.push(Part {
                span,
                is: if own { Is::Function } else { part.is },
                given: all_known,
                ..*part
            });
            return Does::Nothing;
        }
        // `run(t)`, `tt.run(t)`: what a variable or a field holds.
        let held = !c.made && code.holders.contains(c.name) && value.is_some();
        if bare || held && c.direct {
            let member = (!bare).then_some(c.name);
            if let Some(runs) = Follow::name(code, row, params, c.root, member, c.at) {
                let (found, checks, known) = follow(runs);
                open.extend(given(found));
                return found_or(checks, known);
            }
        }
        if held || bare && value.is_some() {
            return Does::Unknown;
        }
        let checks = self.verdict(part.file, call) == Some(true);
        if checks && !tested {
            return Does::Checks;
        }
        if let Some(found) = self.called(helpers, part.file, call) {
            // It has to be seen there what becomes of the handle.
            let kept = !given_handle || self.code(found.file).code.takes_handle(found.span);
            // What it gives on may be a handle that it was given.
            let gives_on = c.given.iter().any(|g| code.parameters.contains(g));
            let plain = go
                && !given_handle
                && (part.plain || part.is == Is::Own || !gives_on)
                && self.verdict(part.file, call) == Some(false);
            open.extend(given(vec![Part { plain, ..found }]));
            return found_or(
                false,
                kept && (go || !given_handle || found.is != Is::Tested),
            );
        }
        if checks {
            return Does::Unknown;
        }
        // `e.execute()`
        if c.direct
            && names::is_of_a_function(c.name)
            && let Some(runs) = Follow::name(code, row, params, c.root, None, c.at)
        {
            let (found, checks, known) = follow(runs);
            open.extend(given(found));
            return found_or(checks, known);
        }
        if names::ends_the_run(language, c, text) {
            return match tested && !part.said {
                true => Does::Nothing,
                false => fails,
            };
        }
        let of_suite = go && code.suites.contains(c.root);
        let package = go && value.is_none() && !bare;
        let packages = package.then(|| helpers.packages(part.file));
        let package = packages.as_ref().and_then(|p| p.get(c.root));
        let holds_handle = matches!(value, Some(Value::Other(true)));
        if go && package.is_none() && !bare {
            if names::fails_go_test(c) || of_suite && names::is_go_assertion(c.name) {
                return match of_suite || holds_handle {
                    true => fails,
                    false => Does::Unknown,
                };
            }
            if holds_handle && names::is_go_assertion(c.name) {
                return fails;
            }
            if of_suite && c.name == "Run" {
                return found_or(false, runs_known());
            }
            if of_suite && names::is_harmless_of_handle(c, true) {
                return Does::Nothing;
            }
        }
        // What cannot be followed in what is tested is no check of the tests,
        // unless it asserts: `checks.js` may be there for them.
        if tested {
            let asserts = names::of_a_library(language, c).unwrap_or(true);
            let harmless = names::is_harmless(language, c)
                || c.made
                || !names::may_be_for_tests(&self.files[part.file].rel_path);
            return found_or(false, !given_handle && !asserts && harmless);
        }
        if c.made {
            let of_tests = helpers.is_class_of_tests(c.name) && !helpers.makes_plainly(c.name);
            return found_or(false, !given_handle && !of_tests);
        }
        let declared = helpers.can_fail(c.name);
        match names::of_a_library(language, c) {
            Some(true) if declared.is_none() => return fails,
            None if declared.is_none() => return Does::Unknown,
            _ => {}
        }
        if given_handle || holds_handle {
            return Does::Unknown;
        }
        if let Some(std) = package.copied()
            && (std || declared.is_none())
        {
            let may_panic = c.name.starts_with("Must") || c.name.starts_with("Panic");
            return found_or(false, std && !may_panic);
        }
        // One of several functions of the project, all of them tested.
        if let Some(all) = helpers.product(c.name) {
            let part = |(file, span)| self.part(helpers, file, span);
            open.extend(given(all.into_iter().map(part).collect()));
            return Does::Nothing;
        }
        if declared.is_some() {
            return found_or(false, declared == Some(Says::Nothing));
        }
        let harmless = names::is_harmless(language, c) || go && bare && helpers.is_type(c.name);
        found_or(
            false,
            harmless && (all_known || !names::runs_what_it_gets(c.name)),
        )
    }

    fn called(&self, helpers: &Helpers<'f>, file: usize, at: Span) -> Option<Part> {
        let path = &self.files[file].rel_path;
        let at = (at.0 as u32, at.1 as u32);
        self.function(helpers, self.lookup().definitions.called(path, at)?)
    }
}

/// What a call does whose functions are looked into: they are all `known`,
/// or one `checks` something.
fn found_or(checks: bool, known: bool) -> Does {
    match (checks, known) {
        (true, _) => Does::Checks,
        (_, true) => Does::Nothing,
        _ => Does::Unknown,
    }
}

/// What the text at `at` calls, for people: `flow.Seq`.
fn called(source: &str, at: usize) -> String {
    let rest = source.get(at..).unwrap_or("");
    let ends = ['(', ')', '{', '}', ',', '\n', ';', '='];
    let end = rest.find(ends).unwrap_or(rest.len());
    let text: String = rest[..end].trim().chars().take(60).collect();
    text.trim_end_matches([',', ')', '}']).to_string()
}
