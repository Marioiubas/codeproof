//! Whether what a subtest runs can fail it: its own body, and the functions
//! that it calls or is handed over as ([`super::subtest_bodies`]), each where
//! it is written.
//!
//! The rule has three answers, [`Checks`]. *Found*: something that it runs is
//! an assertion that counts, by the reading that whole tests get
//! ([`super::reading`]); nothing else is a check. *Nothing*, which refuses the
//! subtest: every call that it reaches is followed to one definition or is on
//! a short list of what surely fails no test, none of them throws, ends the
//! run or asserts, but where that cannot fail the test, and the test's handle
//! goes nowhere that was not followed. All between is *unknown*, and says
//! what was not followed; the report has it as a limitation. So a `throw` or a
//! `t.Errorf` that the reading does not know is never a check: where it can
//! run, the answer is unknown. So is it for a check that is only in an object
//! that the tests hand to the tested code ([`super::subtest_fakes`]), in a
//! function that nobody is seen to call, or on something not seen to be the
//! test's handle; and for an object of which it is not certain that it holds no
//! check ([`super::subtest_held`], [`super::subtest_certain`]).
//!
//! A name that is bound to one definition of the project is that definition,
//! however it was bound: imported, required and taken apart, given another
//! name, held by a constant or a method of an instance. Where the file does not
//! say in full what a name holds, [`Definitions`] are asked for that one. Only
//! a name that has none here (a package from outside, a computed name) or more
//! than one is unknown.
//!
//! What is test code is what it is for whole tests
//! ([`crate::index::is_judged_as_test_code`]). All else is what is tested: that
//! it throws, or that something in it cannot be followed, is no check, as a
//! test that only calls it is none. Where the tests give it their handle or its
//! name says that it checks, a throw in it is unknown.

use super::ScannedFile;
use super::inert::Span;
use super::reading::Reading;
use super::subtest_bodies::{Body, Expr, Follow, Runs};
use super::subtest_changes::{FILE, Nested};
use super::subtest_checks::{Call, Code, Helpers, Says, Value};
use super::subtest_fakes as fakes;
use super::subtest_held::{Start, Use};
use super::subtest_names as names;
use super::subtests::{Checks, FileCode, Unread, can_skip, has_word, read_code};
use crate::dataflow::helpers::says_it_checks;
use crate::dataflow::nearest::Definitions;
use crate::index::SymbolIndex;
use crate::language::Language;
use crate::walk::count;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Functions and calls looked at for one subtest at most; with more it is not
/// known.
const MOST_FUNCTIONS: usize = 200;
pub(super) const MOST_CALLS: usize = 4_000;
/// The same for all tagged subtests of a file together: each has an equal
/// share, so that what is said of one does not depend on those before it.
pub(super) const MOST_OF_FILE: usize = 500_000;

/// What finds the function that a name stands for.
pub(super) struct Lookup<'c> {
    pub definitions: &'c Definitions<'c>,
}

/// A part of a file, what is around it, and what it does with a handle.
type Place = (usize, Span, Span, Gives, Option<Span>);

/// What a part may hand to someone.
#[derive(Default)]
pub(super) struct Handed {
    parts: Vec<Part>,
    /// Where it names something of which it is not known what it holds
    /// ([`super::subtest_held`]).
    unknown: Vec<usize>,
}

pub(super) struct Judge<'c, 'f> {
    pub files: &'f [ScannedFile],
    /// What the files say that were read, by their place.
    pub codes: &'c [OnceCell<FileCode<'f>>],
    pub by_path: HashMap<&'f str, usize>,
    /// What the reading of the tests says of each file, and what reads it.
    pub readings: &'c [OnceCell<Option<Reading>>],
    pub read: &'c dyn Fn(&ScannedFile) -> Option<Reading>,
    /// What the calls of each file do.
    pub index: &'c SymbolIndex,
    /// Whether a function asserts by itself, or by one that does.
    pub asserts: RefCell<HashMap<(usize, Span, Gives, bool), bool>>,
    /// What a part of a file may hand to someone, by where it stands and what
    /// is around it.
    pub handed: RefCell<HashMap<Place, Rc<Handed>>>,
    /// The functions are looked up when one is first asked for.
    pub lookup: &'c dyn Fn() -> Lookup<'c>,
    pub found: OnceCell<Lookup<'c>>,
    /// How many calls are followed for one subtest.
    pub share: Cell<usize>,
    pub depth: Cell<usize>,
    /// The subtest that is asked about is the row of a table: what stands in
    /// another row says nothing of it.
    pub by_row: Cell<bool>,
    /// Go: the files of each directory, and the variables that another file
    /// than their own gives something to.
    pub packages: OnceCell<HashMap<&'f str, Vec<usize>>>,
    pub changed: RefCell<HashMap<(usize, String), bool>>,
    /// For a call of a file, and a place in it: where the nearest call begins,
    /// from there outwards, that loses what is in it.
    pub lost: RefCell<HashMap<(usize, usize, usize), Option<usize>>>,
    /// What the names of the tests hold ([`super::subtest_certain`]).
    pub links: super::subtest_certain::Found<'f>,
}

/// Code that a subtest runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Part {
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
    /// By a call for which whole tests are not credited: a check in it is none
    /// for certain.
    weak: bool,
    gives: Gives,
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

/// What becomes of what a function gives back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Gives {
    /// It is not seen that anything in it is run.
    Nothing,
    /// It is a function that is run: `t.Run("refund", refunds(900))`. Of an
    /// object with functions nobody knows which are.
    Function,
    /// A method of it is called where it is given back:
    /// `expectLedger(ledger).toHaveLeft(6)`.
    Object,
    /// Go: and nothing else is done with it: `check.New(t).Left(6)`. Its
    /// methods are followed there, and it is handed to nobody.
    Receiver,
}

/// What a call does to the subtest that the reading of its file did not
/// count, beyond what it runs that is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Does {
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
        self.by_row.set(of.row.is_some());
        let part = Part {
            file: of.file,
            span: of.span,
            within: of.test,
            is: Is::Own,
            given: false,
            said: false,
            plain: false,
            weak: false,
            gives: Gives::Nothing,
        };
        match of.body {
            Body::Here => {
                let checks = |without: &[Span]| self.checks(helpers, vec![part], without, of.row);
                Known {
                    checks: checks(&[]),
                    outside: (!of.inner.is_empty()).then(|| checks(of.inner)),
                    may_skip: false,
                }
            }
            Body::Given(what) => {
                let code = &self.code(of.file).code;
                let mut runs = Follow::all(code, of.row, what);
                let mut parts = self.resolve(helpers, &part, of.span, &mut runs);
                // `run: quick ? check : skip`
                let doubt = runs.doubt && of.row.is_some();
                parts.iter_mut().for_each(|p| p.weak |= doubt);
                let can_skip = |p: &Part| {
                    let source = &self.files[p.file].source;
                    source.get(p.span.0..p.span.1).is_some_and(can_skip)
                };
                let may_skip = parts.iter().any(can_skip);
                let judge =
                    |without: &[Span]| match self.checks(helpers, parts.clone(), without, of.row) {
                        Checks::Found => Checks::Found,
                        _ if runs.open => Checks::Unknown(Unread::Body),
                        other => other,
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

    pub fn code(&self, file: usize) -> &'c FileCode<'f> {
        self.codes[file].get_or_init(|| read_code(&self.files[file]))
    }

    /// What the reading of the tests says of a file; `None` when it could not
    /// be read.
    pub fn reading(&self, file: usize) -> Option<&'c Reading> {
        let read = || (self.read)(&self.files[file]);
        self.readings[file].get_or_init(read).as_ref()
    }

    /// The first check in a part, but in what `out` leaves aside: an assertion
    /// that counts. `Err` is one that may not be: in a function that is handed
    /// to one that does not run it, or that is only given back; or a call to a
    /// helper for which whole tests are credited, though what the helper has
    /// is no check by itself, as where it only looks at an error it caught.
    fn check_in(
        &self,
        helpers: &Helpers<'f>,
        part: &Part,
        row: Option<Span>,
        out: &dyn Fn(usize) -> bool,
    ) -> Option<Result<usize, usize>> {
        let file = part.file;
        let all = self.reading(file)?.places(part.span);
        let code = &self.code(file).code;
        let mut doubtful = None;
        let mut calls = Vec::new();
        for at in all.iter().copied().filter(|at| !out(*at)) {
            let from = code.calls.partition_point(|c| c.at < at);
            let mut here = code.calls[from..].iter().take_while(|c| c.at == at);
            // `c.run()` checks what the function in its row does, which is
            // followed; not what one in another row does.
            if let Some(runs) = here.clone().find_map(|c| self.of_row(part, c, row)) {
                if runs.open {
                    doubtful.get_or_insert(at);
                }
                continue;
            }
            let asserts = |c: &&Call<'_>| self.verdict(file, (at, c.end)) == Some(true);
            // `e.execute()`: what a parameter holds was followed with it.
            let runs_given = |c: &&Call<'_>| {
                c.direct && names::is_of_a_function(c.name) && self.is_given(code, part, c)
            };
            // `gw.charge(4)`, where a function of the tests has that name.
            let by_name = |c: &&Call<'_>| {
                let of = || self.called(helpers, file, (at, c.end));
                // `refund(9, 5) shouldBe 4` begins with a call that is none.
                self.is_by_name(helpers, file, c) && of().is_none_or(|p| p.is != Is::Tested)
            };
            if let Some(c) = here.clone().find(asserts).or(here.clone().find(by_name)) {
                calls.push((at, c));
            } else if here.any(|c| runs_given(&c) || self.fails_another(part, c))
                || self.is_lost(helpers, part, at)
            {
                doubtful.get_or_insert(at);
            } else {
                return Some(Ok(at));
            }
        }
        for (at, c) in calls {
            let is = match self.called(helpers, file, (at, c.end)) {
                Some(of) => self.asserts(helpers, &of),
                // Which one it is, is not known.
                None => !self.is_by_name(helpers, file, c) || self.is_check(helpers, c.name),
            };
            if is && !self.is_lost(helpers, part, at) {
                return Some(Ok(at));
            }
            doubtful.get_or_insert(at);
        }
        doubtful.map(Err)
    }

    /// What a call runs that is a function of a table's row, or that the
    /// function around it was given, when a row is asked about.
    fn of_row(&self, part: &Part, c: &'c Call<'f>, row: Option<Span>) -> Option<Runs<'c>> {
        let code = &self.code(part.file).code;
        if !self.by_row.get() || c.made || c.alias || c.root.is_empty() || c.unnamed.is_some() {
            return None;
        }
        let bare = c.root == c.name;
        // `c.want.should.equal(2)`, `t.equal(…)`
        let is_theirs = !bare && !code.holders.contains(c.name);
        let through = names::is_of_a_function(c.name);
        if code.is_handle(c.root) && !bare || is_theirs && !through {
            return None;
        }
        let whole = match &c.whole {
            // `c.run.call(null)`
            Some(Expr::Member(of, ..)) if is_theirs => Some(&**of),
            Some(whole) => Some(whole),
            None if bare || c.direct => None,
            None => return None,
        };
        let member = (!bare && !is_theirs).then_some(c.name);
        let params = part.given.then_some(part.span.0);
        let mut runs = Follow::row(code, row, params, (c.root, member, c.at), whole)?;
        // `if (c.name !== "full refund") c.run()`
        let text = self.files[part.file].source.get(c.at..c.end)?;
        let called = text.split('(').next().unwrap_or(text);
        let called = called.trim_end_matches("?.").trim();
        runs.doubt |= code.is_decided(part.span, c.at, called);
        Some(runs)
    }

    /// Whether a call can only count for its name, which a function of the
    /// tests has, and not because it is an assertion of a library or of a
    /// test's handle.
    fn is_by_name(&self, helpers: &Helpers<'f>, file: usize, c: &Call<'_>) -> bool {
        let language = self.files[file].language;
        let of_handle = || {
            self.code(file).code.is_handle(c.root)
                && match language {
                    Language::Go => names::fails_go_test(c) || names::is_go_assertion(c.name),
                    _ => names::is_script_assertion(c.name),
                }
        };
        helpers.functions_of_tests(c.name).next().is_some()
            && names::of_a_library(language, c) == Some(false)
            && !of_handle()
    }

    /// Whether every function of the project that has a name is one of the tests
    /// that asserts, so that it is a check whichever of them is called:
    /// `f.has("a", 1)`, where `f` is what a helper gave. What is tested has
    /// nothing of that name, nor has the library of the language.
    fn is_check(&self, helpers: &Helpers<'f>, name: &'f str) -> bool {
        if let Some(known) = self.links.checks.borrow().get(name) {
            return *known;
        }
        let go = helpers.language == Language::Go;
        let theirs = |f: usize| {
            let held = self.held(f);
            let of = held.functions.iter().filter(|g| g.name == Some(name));
            let of: Vec<Span> = of.map(|g| g.value.span).collect();
            let asserts = |s: &Span| self.asserts(helpers, &self.part(helpers, f, *s));
            !of.is_empty() && of.iter().all(asserts)
        };
        // Asked once, whatever row it is asked for.
        let by_row = self.by_row.replace(false);
        let is = (go || !names::BUILT_IN_METHODS.contains(&name))
            && !helpers.is_of_tested(name)
            && helpers.functions_of_tests(name).all(theirs);
        self.by_row.set(by_row);
        self.links.checks.borrow_mut().insert(name, is);
        is
    }

    /// Go: whether an assertion is made on something that is not seen to be the
    /// handle of a test: `assert.Equal(&recorder{}, 6, n)`.
    fn fails_another(&self, part: &Part, c: &Call<'_>) -> bool {
        let file = &self.files[part.file];
        if file.language != Language::Go {
            return false;
        }
        let made = &self.code(part.file).code.made;
        let held_by = |name: &str, is: &dyn Fn(&str) -> bool| {
            let mut of = made.variables(name, part.within);
            of.any(|s| is(file.source.get(s.0..s.1).unwrap_or("")))
        };
        // `tt := &testing.T{}`: it fails, and nobody looks at it.
        let by_hand = |s: &str| {
            let words = ["testing.T{", "new(testing.T)"];
            s == "testing.T" || words.iter().any(|w| s.contains(w))
        };
        if c.direct && names::fails_go_test(c) && held_by(c.root, &by_hand) {
            return true;
        }
        if !matches!(c.root, "assert" | "require") {
            return false;
        }
        let text = file.source.get(c.at..c.end).unwrap_or("");
        let first = text.split_once('(').map_or("", |(_, args)| args);
        let first = first.split([',', ')']).next().unwrap_or("").trim();
        let code = &self.code(part.file).code;
        let has_handle = |of: &str| {
            let mut words = of.split(|c: char| !c.is_alphanumeric() && c != '_');
            words.any(|w| code.is_handle(w) || code.suites.contains(w))
        };
        if first.contains(['{', '&']) {
            return !has_handle(first);
        }
        // `m := &recorder{}`, but not `tb := wrap{t}`.
        let is_other = matches!(
            code.value_of(first, part.within, c.at),
            Some(Value::Other(false))
        );
        is_other && !code.is_handle(first) && held_by(first, &|s| !has_handle(s))
    }

    /// Whether a call is made on a parameter of the function around it.
    fn is_given(&self, code: &Code<'f>, part: &Part, c: &Call<'_>) -> bool {
        matches!(code.value_of(c.root, part.within, c.at), Some(Value::Given))
    }

    /// Whether what stands at `at` of a part is in a function that nobody is
    /// seen to run: it is given to one of the project that does not, or that
    /// drops what goes wrong in it; or it is given back by one that is only
    /// run.
    fn is_lost(&self, helpers: &Helpers<'f>, part: &Part, at: usize) -> bool {
        let code = &self.code(part.file).code;
        let holds = |s: &Span| s.0 <= at && at < s.1;
        let from = code.given_back.partition_point(|(s, _)| s.0 < part.span.0);
        let back = code.given_back[from..].iter();
        let mut back = back.take_while(|(s, _)| s.0 <= at);
        let dropped = |object: bool| match part.gives {
            Gives::Nothing => true,
            Gives::Function => object,
            Gives::Object | Gives::Receiver => false,
        };
        if back.any(|(s, object)| dropped(*object) && *s != part.span && holds(s)) {
            return true;
        }
        // The calls that begin with the nearest one are asked for this place,
        // those around them once for all that is in them.
        let mut near = code.calls.partition_point(|c| c.at < at).checked_sub(1);
        // One that is over before it: `f(g(), () => assert(…))`.
        while let Some(i) = near.filter(|i| code.calls[*i].end <= at) {
            count(1);
            near = code.around[i];
        }
        let mut near = near.filter(|i| code.calls[*i].at >= part.span.0);
        let Some(first) = near.map(|i| code.calls[i].at) else {
            return false;
        };
        while let Some(i) = near.filter(|i| code.calls[*i].at == first) {
            count(1);
            let c = &code.calls[i];
            if at < c.end && self.loses(helpers, part.file, c, at) {
                return true;
            }
            near = code.around[i];
        }
        let lost = near.and_then(|i| self.lost_from(helpers, part.file, i, first));
        lost.is_some_and(|from| from >= part.span.0)
    }

    /// Where the nearest call begins, from the one at `i` of a file outwards,
    /// that loses what begins at `at` in it.
    fn lost_from(&self, helpers: &Helpers<'f>, file: usize, i: usize, at: usize) -> Option<usize> {
        let code = &self.code(file).code;
        let (mut open, mut at, mut next) = (Vec::new(), at, Some(i));
        let mut found = None;
        while let Some(i) = next {
            if let Some(known) = self.lost.borrow().get(&(file, i, at)) {
                found = *known;
                break;
            }
            count(1);
            open.push((file, i, at));
            let c = &code.calls[i];
            if self.loses(helpers, file, c, at) {
                found = Some(c.at);
                break;
            }
            next = code.around[i];
            // Calls that begin together are not in one another's arguments.
            if next.is_some_and(|n| code.calls[n].at < c.at) {
                at = c.at;
            }
        }
        let mut lost = self.lost.borrow_mut();
        lost.extend(open.into_iter().map(|key| (key, found)));
        found
    }

    /// Whether what stands at `at` is in a function that a call is given and
    /// does not run, or of which it drops what goes wrong.
    fn loses(&self, helpers: &Helpers<'f>, file: usize, c: &Call<'_>, at: usize) -> bool {
        // `await Promise.allSettled([…])` keeps what went wrong.
        if (c.root, c.name) == ("Promise", "allSettled") {
            return true;
        }
        let of = |e: &Expr<'_>| matches!(e, Expr::Function(s) if s.0 <= at && at < s.1);
        let Some(i) = c.args.iter().position(of) else {
            return false;
        };
        let to = self.called(helpers, file, (c.at, c.end));
        to.is_some_and(|to| !self.uses(&to, i, c.args.len()))
    }

    /// Whether a function does anything with the argument `i` of `of` where
    /// that can fail the test.
    fn uses(&self, part: &Part, i: usize, of: usize) -> bool {
        let code = &self.code(part.file).code;
        let source = &self.files[part.file].source;
        let given = code.given_in(part.span);
        // Go: `func ignore(func()) {}` names nothing that it could use.
        if given.is_empty() && self.files[part.file].language == Language::Go {
            return false;
        }
        // `func(t, f...)` and what is left out are not told apart.
        let Some((name, at)) = given.get(i).filter(|_| given.len() >= of) else {
            return true;
        };
        let read = self.reading(part.file);
        let from = at + name.len();
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        let text = source.get(from..part.span.1).unwrap_or("");
        text.match_indices(name).any(|(i, _)| {
            let alone =
                !text[..i].ends_with(is_word) && !text[i + name.len()..].starts_with(is_word);
            let at = from + i;
            let tries = code.tries.iter().any(|s| s.0 <= at && at < s.1);
            alone && !tries && read.is_none_or(|r| r.dead_at(at).is_none())
        })
    }

    /// Whether a helper that whole tests are credited for asserts by the
    /// reading of its own body, or fails by a handle that it was given.
    fn asserts(&self, helpers: &Helpers<'f>, part: &Part) -> bool {
        let key = (part.file, part.span, part.gives, self.by_row.get());
        if let Some(known) = self.asserts.borrow().get(&key) {
            return *known;
        }
        // One that calls itself asserts nothing by that.
        self.asserts.borrow_mut().insert(key, false);
        let depth = self.depth.get();
        self.depth.set(depth + 1);
        let is = depth < MOST_FUNCTIONS
            && (matches!(self.check_in(helpers, part, None, &|_| false), Some(Ok(_)))
                || self.fails_by_handle(helpers, part));
        self.depth.set(depth);
        self.asserts.borrow_mut().insert(key, is);
        is
    }

    /// Go: whether something in a function fails the handle of a test, by a
    /// type of the project's own or a field that the reading does not know, or
    /// gives it on to a function that does.
    fn fails_by_handle(&self, helpers: &Helpers<'f>, part: &Part) -> bool {
        if self.files[part.file].language != Language::Go {
            return false;
        }
        let read = self.reading(part.file);
        let code = &self.code(part.file).code;
        let from = code.calls.partition_point(|c| c.at < part.span.0);
        let calls = code.calls[from..].iter();
        let mut calls = calls.take_while(|c| c.at < part.span.1);
        calls.any(|c| {
            let dead = read.is_none_or(|r| r.dead_at(c.at).is_some());
            let fails = names::fails_go_test(c) && c.root != c.name && !self.fails_another(part, c);
            let to = || self.called(helpers, part.file, (c.at, c.end));
            let given = |name: &&str| {
                let is = code.value_of(name, part.within, c.at);
                code.is_handle(name) || matches!(is, Some(Value::Given))
            };
            let gives_on = c.given.iter().any(given);
            !dead
                && (fails || gives_on && to().is_some_and(|to| self.asserts(helpers, &to)))
                && !self.is_lost(helpers, part, c.at)
        })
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

    pub fn lookup(&self) -> &Lookup<'c> {
        self.found.get_or_init(self.lookup)
    }

    /// The function that a definition is.
    fn function(
        &self,
        helpers: &Helpers<'f>,
        (path, (from, to), name): (&str, (u32, u32), &str),
    ) -> Option<Part> {
        let file = *self.by_path.get(path)?;
        let part = self.part(helpers, file, (from as usize, to as usize));
        // Whatever the tests call it: `const { assertValid: v } = …`.
        Some(Part {
            said: says_it_checks(name),
            ..part
        })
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
            weak: false,
            gives: Gives::Nothing,
        }
    }

    /// What the call at `at` of `file` is known to do: whether it checks
    /// something.
    fn verdict(&self, file: usize, at: Span) -> Option<bool> {
        let all = self.index.verdicts.get(&self.files[file].rel_path)?;
        Some(all.get(&(at.0 as u32, at.1 as u32))?.asserts)
    }

    /// Finds what `runs` names, seen from the call at `call` in `from`.
    fn resolve(
        &self,
        helpers: &Helpers<'f>,
        from: &Part,
        call: Span,
        runs: &mut Runs<'c>,
    ) -> Vec<Part> {
        let file = from.file;
        let path = &self.files[file].rel_path;
        let place = |s: Span| (s.0 as u32, s.1 as u32);
        let (mut out, mut made) = (Vec::new(), Vec::new());
        let said = from.is == Is::Tested && from.said;
        for span in &runs.here {
            let inside = from.within.0 <= span.0 && span.1 <= from.within.1;
            out.push(Part {
                file,
                span: *span,
                within: if inside { from.within } else { *span },
                is: match from.is {
                    Is::Own if !inside => Is::Function,
                    is => is,
                },
                // A closure can call what the function around it was given.
                given: from.given && inside,
                said,
                plain: false,
                weak: from.weak,
                gives: Gives::Nothing,
            });
        }
        for name in &runs.outer {
            runs.open |= self.is_changed(file, name);
        }
        for (name, _) in &runs.named {
            let found = self.lookup().definitions.named(path, place(call), name);
            match found.and_then(|d| self.function(helpers, d)) {
                Some(part) => out.push(Part {
                    said: said || says_it_checks(name) || from.is != Is::Tested && part.said,
                    ..part
                }),
                None => match self.variable_of_package(file, name) {
                    Some(part) => out.push(part),
                    None => match self.tested(helpers, file, name) {
                        Some(all) => {
                            let said = said || says_it_checks(name);
                            out.extend(all.into_iter().map(|p| Part { said, ..p }));
                        }
                        None => runs.open = true,
                    },
                },
            }
        }
        for at in &runs.called {
            let found = self.lookup().definitions.called(path, place(*at));
            match found.and_then(|d| self.function(helpers, d)) {
                Some(part) => made.push(Part { said, ..part }),
                None => runs.open = true,
            }
        }
        // What those are given was followed with them.
        let given = !runs.open;
        out.extend(made.into_iter().map(|part| Part {
            given,
            gives: Gives::Function,
            ..part
        }));
        out
    }

    /// Go: the functions that `price := Price`, `price := shop.Price` can be,
    /// if all of that name are tested, as for a call of it: the definitions
    /// have those that only the tests can see.
    fn tested(&self, helpers: &Helpers<'f>, file: usize, name: &str) -> Option<Vec<Part>> {
        if helpers.language != Language::Go {
            return None;
        }
        let (of, last) = name.rsplit_once('.').unwrap_or(("", name));
        let all = helpers.product(last)?;
        // `conformance.Refund`, of a package from outside.
        if helpers.packages(file).contains_key(of) {
            let path = &self.files[file].rel_path;
            let imports = self.lookup().definitions.imports(path, of);
            let here = |f: &usize| {
                let path = self.files[*f].rel_path.as_str();
                imports.iter().any(|i| i.files.contains(&path))
            };
            if !all.iter().all(|(f, _)| here(f)) {
                return None;
            }
        }
        let all = all.into_iter();
        Some(all.map(|(f, span)| self.part(helpers, f, span)).collect())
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
            weak: false,
            gives: Gives::Nothing,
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
        let mut left = self.share.get();
        let too_many = |what: String| Checks::Unknown(Unread::TooMuch(what));
        let functions = || too_many(format!("{MOST_FUNCTIONS} functions"));
        // The first thing that is not known.
        let mut unknown: Option<Unread> = None;
        let (mut runs_tested, mut too_much) = (false, false);
        while let Some(part) = open.pop() {
            if !done.insert(part) {
                continue;
            }
            if done.len() > MOST_FUNCTIONS {
                return functions();
            }
            let without = match Some(part.file) == first {
                true => without,
                false => &[],
            };
            let out = |at: usize| {
                let i = without.partition_point(|s| s.1 <= at);
                without.get(i).is_some_and(|s| s.0 <= at)
            };
            // What is tested is no check, and where it cannot fail is not asked.
            let read = match part.is {
                Is::Tested => None,
                _ => {
                    let read = self.reading(part.file);
                    if read.is_none() {
                        unknown.get_or_insert(Unread::Body);
                    }
                    read
                }
            };
            // What is dead around the whole of it says nothing of it here.
            let dead = |at: usize| {
                let of = read.and_then(|r| r.dead_at(at));
                of.is_some_and(|s| part.span.0 < s.0 || s.1 < part.span.1)
            };
            let out = |at: usize| out(at) || dead(at);
            let within = |all: &[usize]| {
                let from = all.partition_point(|t| *t < part.span.0);
                let mut of = all[from..].iter().take_while(|t| **t < part.span.1);
                of.find(|t| !out(**t)).copied()
            };
            let code = &self.code(part.file).code;
            let source = &self.files[part.file].source;
            let mut note = |at: usize| {
                unknown.get_or_insert_with(|| {
                    let what = called(source, at);
                    let last = what.rsplit('.').next().unwrap_or(&what);
                    let asserts = what.starts_with("assert") || names::is_known_assertion(last);
                    match part.is == Is::Tested && asserts {
                        true => Unread::Beside(what, self.files[part.file].rel_path.clone()),
                        false => Unread::Within(what),
                    }
                });
            };
            if part.is != Is::Tested {
                let row = row.filter(|_| of_row == Some(part.file));
                match self.check_in(helpers, &part, row, &out) {
                    Some(Ok(_)) if !part.weak => return Checks::Found,
                    Some(Ok(at) | Err(at)) => note(at),
                    None => {}
                }
            }
            // An `assert` in what is tested can be one of the tests'
            // (`helpers.py`); the reading of theirs knows each that counts.
            // The reading does not count Java's, which only runs with `-ea`.
            let java = self.files[part.file].language == Language::Java;
            // Nor what is in a function that nobody waits for; but one that is
            // put into something there runs when that is used:
            // `later.then((g) => { g.charge = check; })`.
            let around = read.and_then(|r| r.dead_at(part.span.0));
            let is_dead = part.weak && around.is_some_and(|s| part.span.1 <= s.1);
            let raw = part.is == Is::Tested || java || is_dead;
            let asserts = within(&code.asserts).filter(|_| raw);
            let throws = within(&code.throws).filter(|_| part.is != Is::Tested || part.said);
            if let Some(at) = asserts.or(throws) {
                note(at);
            }
            if let Some(at) = within(&code.loose) {
                note(at);
            }
            if part.is != Is::Tested {
                let row = row.filter(|_| of_row == Some(part.file));
                let handed = self.handed(helpers, &part, row);
                if let Some(at) = within(&handed.unknown) {
                    note(at);
                }
                // A check in one of them is none for certain, and with this
                // many the end is not reached.
                match handed.parts.len() > MOST_FUNCTIONS {
                    true => too_much = true,
                    false => open.extend(handed.parts.iter().filter(|p| !done.contains(p))),
                }
            }
            for (at, ty) in code.made.embeds(part.span) {
                if !out(*at) && !helpers.declares(ty) {
                    note(*at);
                }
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
                if left == 0 {
                    let share = self.share.get();
                    return too_many(match share < MOST_CALLS {
                        true => format!(
                            "{share} calls, its share of the {MOST_OF_FILE} that are followed for all tagged subtests of a file"
                        ),
                        false => format!("{share} calls"),
                    });
                }
                left -= 1;
                count(1);
                let row = row.filter(|_| of_row == Some(part.file));
                let language = self.files[part.file].language;
                if is_dead
                    && (names::is_assertion(c.name)
                        || names::of_a_library(language, c) == Some(true))
                {
                    note(c.at);
                }
                runs_tested |= part.is == Is::Tested || !names::is_harmless(language, c);
                match self.does(helpers, &part, code, c, row, &mut open) {
                    Does::Unknown => note(c.at),
                    Does::Nothing => {}
                }
            }
        }
        if too_much {
            return functions();
        }
        // `price.notify = (n) => assert.equal(n, 4)`
        let reached = first.filter(|_| unknown.is_none() && runs_tested);
        if let Some(at) = reached.and_then(|f| self.reached(helpers, f, &done)) {
            unknown = Some(at);
        }
        unknown.map_or(Checks::Nothing, Checks::Unknown)
    }

    /// What the tests give to what is tested, outside of what was read of
    /// `done`, so that whatever runs that can come to it: they change something
    /// that is none of theirs, or hand over something that checks. The file
    /// does so itself, or one that it imports.
    fn reached(&self, helpers: &Helpers<'f>, file: usize, done: &HashSet<Part>) -> Option<Unread> {
        let by = |f: usize| Some((f, self.gives(helpers, f, f == file, done)?));
        let found = by(file).or_else(|| self.givers(helpers, file).iter().find_map(|f| by(*f)));
        found.map(|(f, at)| Unread::Within(called(&self.files[f].source, at)))
    }

    /// The files that a file imports, directly or not, that give something to
    /// what is tested: asked once, not for each subtest.
    fn givers(&self, helpers: &Helpers<'f>, file: usize) -> Rc<Vec<usize>> {
        if let Some(known) = self.links.givers.borrow().get(&file) {
            return known.clone();
        }
        let (mut open, mut seen) = (vec![file], HashSet::from([file]));
        let mut out = Vec::new();
        while let Some(f) = open.pop() {
            if f != file && self.gives(helpers, f, false, &HashSet::new()).is_some() {
                out.push(f);
            }
            let of = self.index.imports_of(&self.files[f].rel_path);
            let of = of.into_iter().flatten();
            let of = of.filter_map(|p| self.by_path.get(p.as_str()));
            open.extend(of.filter(|f| self.is_for_tests(helpers, **f) && seen.insert(**f)));
        }
        let out = Rc::new(out);
        self.links.givers.borrow_mut().insert(file, out.clone());
        out
    }

    /// Whether a file is test code, or may be by its name: `support/arm.js`.
    fn is_for_tests(&self, helpers: &Helpers<'f>, file: usize) -> bool {
        helpers.is_test_code(file) || names::may_be_for_tests(&self.files[file].rel_path)
    }

    fn gives(
        &self,
        helpers: &Helpers<'f>,
        file: usize,
        own: bool,
        done: &HashSet<Part>,
    ) -> Option<usize> {
        let mut all = self.code(file).code.changes.reached().iter();
        let direct = all.find(|(name, at)| {
            let read = |p: &Part| p.file == file && p.span.0 <= *at && *at < p.span.1;
            // `const mail = require("../src/mail")` is none of theirs.
            let mut theirs = helpers.declared_in_tests(name).iter();
            theirs.all(|(f, _)| *f == file) && !done.iter().any(read)
        });
        if let Some((_, at)) = direct {
            return Some(*at);
        }
        self.fills_tested(helpers, file, own).or_else(|| {
            // Nor is it told by a call that the subtest is in itself.
            let near = |s: &Span, p: &Part| {
                p.file == file
                    && (p.span.0 <= s.0 && s.1 <= p.span.1 || s.0 <= p.span.0 && p.span.1 <= s.1)
            };
            let all = self.handed_over(helpers, file);
            let calls = &self.code(file).code.calls;
            let is_called = |name: &str| calls.iter().any(|c| c.name == name);
            let runs = |at: usize| !own || !self.held(file).is_idle(at, is_called);
            let mut other = all.iter().filter(|(s, subtest)| {
                let at = |p: &Part| subtest.0 <= p.span.0 && p.span.0 < subtest.1;
                let inside = |p: &Part| p.file == file && at(p);
                !done.iter().any(|p| near(s, p)) && (!own || done.iter().any(inside))
            });
            other.find(|(s, _)| runs(s.0)).map(|(s, _)| s.0)
        })
    }

    /// The calls of a file that hand a function or an object of the tests that
    /// checks to what is tested: `setLogger({ log: (v) => assert.equal(v, 4)
    /// })`. It may keep that, and run it in whatever subtest comes next. Each
    /// with the subtest that it is in: what one hands over is not for others.
    fn handed_over(&self, helpers: &Helpers<'f>, file: usize) -> super::subtest_certain::Calls {
        if let Some(known) = self.links.handed_over.borrow().get(&file) {
            return known.clone();
        }
        let language = self.files[file].language;
        let calls = self.code(file).code.calls.iter();
        let calls = calls.filter(|c| !c.args.iter().all(|a| matches!(a, Expr::Data)));
        let tested = calls.filter(|c| match self.called(helpers, file, (c.at, c.end)) {
            Some(of) => of.is == Is::Tested && of.file != file,
            None => !names::is_harmless(language, c) && helpers.product(c.name).is_some(),
        });
        let checks = tested.map(|c| (c.at, c.end));
        let checks = checks.filter(|call| self.has_check(helpers, file, *call, FILE));
        let subtests = Nested::new(self.code(file).spans.iter().map(|(s, _)| *s).collect());
        let within = |s: Span| (s, subtests.innermost(s.0, s.1).unwrap_or(FILE));
        let out: super::subtest_certain::Calls = Rc::new(checks.map(within).collect());
        self.links
            .handed_over
            .borrow_mut()
            .insert(file, out.clone());
        out
    }

    /// Whether something that a part of the tests has or runs may check.
    pub(super) fn has_check(
        &self,
        helpers: &Helpers<'f>,
        file: usize,
        span: Span,
        within: Span,
    ) -> bool {
        let part = Part {
            within,
            ..self.part(helpers, file, span)
        };
        let (mut open, mut done) = (vec![part], HashSet::new());
        // What a parameter holds is not told apart from the function that has
        // it: `price(n)` does not hand over what it is in.
        let around = |p: &Part| p.file == file && p.span.0 <= span.0 && span.1 <= p.span.1;
        let mut skipped = false;
        while let Some(part) = open.pop() {
            if !done.is_empty() && around(&part) {
                skipped = true;
                continue;
            }
            let known = part.is == Is::Tested && !self.is_for_tests(helpers, part.file)
                || self.links.harmless.borrow().contains(&part);
            if known || !done.insert(part) {
                continue;
            }
            let code = &self.code(part.file).code;
            let within = |at: usize| part.span.0 <= at && at < part.span.1;
            let from = code.throws.partition_point(|at| *at < part.span.0);
            if done.len() > MOST_FUNCTIONS
                || code.throws.get(from).is_some_and(|at| within(*at))
                || self.check_in(helpers, &part, None, &|_| false).is_some()
            {
                return true;
            }
            open.extend(self.handed(helpers, &part, None).parts.iter());
            let from = code.calls.partition_point(|c| c.at < part.span.0);
            for c in code.calls[from..].iter().take_while(|c| within(c.at)) {
                count(1);
                self.does(helpers, &part, code, c, None, &mut open);
            }
        }
        if !skipped {
            self.links.harmless.borrow_mut().extend(done);
        }
        false
    }

    /// Gives `add` where the tests declare the class that `m` names in a part,
    /// with its methods.
    fn declared(
        &self,
        helpers: &Helpers<'f>,
        part: &Part,
        m: &fakes::Mention<'_>,
        add: &mut dyn FnMut(usize, Span, Span),
    ) {
        let file = part.file;
        let dir = |f: usize| {
            let path = self.files[f].rel_path.as_str();
            path.rsplit_once('/').map_or("", |(d, _)| d)
        };
        let here = &self.code(file).code.made;
        if m.of.is_none_or(|o| matches!(o, "this" | "self")) {
            here.types(m.name).iter().for_each(|s| add(file, *s, *s));
        }
        let source = &self.files[file].source;
        let near = |f: usize| dir(f) == dir(file);
        let all = fakes::elsewhere(helpers, file, m, near, source).into_iter();
        for (other, _) in all.filter(|(_, is_type)| *is_type) {
            // Go: the methods of a type can be in each file of its package.
            let all = std::iter::once(other).chain(self.beside(other));
            for f in all.filter(|f| *f == other || has_word(&self.files[*f].source, m.name)) {
                let made = &self.code(f).code.made;
                made.types(m.name).iter().for_each(|s| add(f, *s, *s));
            }
        }
    }

    /// What the tests have that a part of them may hand to someone, where it is
    /// not only called: the classes of it, and what its variables hold. A
    /// check in them is none for certain.
    fn handed(&self, helpers: &Helpers<'f>, part: &Part, row: Option<Span>) -> Rc<Handed> {
        let key = (part.file, part.span, part.within, part.gives, row);
        if let Some(known) = self.handed.borrow().get(&key) {
            return known.clone();
        }
        let file = part.file;
        let source = &self.files[file].source;
        let text = source.get(part.span.0..part.span.1).unwrap_or("");
        let mut out = Vec::new();
        let mut add = |file: usize, span: Span, within: Span| {
            let inside = file == part.file && part.span.0 <= span.0 && span.1 <= part.span.1;
            if !inside {
                out.push(Part {
                    within,
                    weak: true,
                    ..self.part(helpers, file, span)
                });
            }
        };
        let whole = text;
        let mut text = std::borrow::Cow::Borrowed(whole);
        if part.gives == Gives::Receiver {
            // `return &Kit{t: t}`: that one is followed where it is used.
            const RETURN: &str = "return ";
            for (at, _) in text.clone().match_indices(RETURN) {
                let value = &text[at + RETURN.len()..];
                let is_name = |c: char| c.is_alphanumeric() || "&._".contains(c);
                let head = value.find(|c| !is_name(c)).unwrap_or(value.len());
                if value[head..].starts_with('{') {
                    let from = at + RETURN.len();
                    text.to_mut()
                        .replace_range(from..from + head, &" ".repeat(head));
                }
            }
        }
        let own = fakes::own(helpers.language, whole);
        let text = text.as_ref();
        let mut inner = HashSet::new();
        for m in fakes::mentions(helpers.language, text, &own) {
            let inner = m.used == fakes::Used::Inner && inner.insert((m.name, m.of));
            if m.used != fakes::Used::Whole && !inner {
                continue;
            }
            // `Settle(k, 4)` in a method of `k`.
            if m.of.is_none() && own.names().any(|n| n == m.name) {
                let made = &self.code(file).code.made;
                match own.ty {
                    Some(name) => {
                        let m = fakes::Mention::class(name);
                        self.declared(helpers, part, &m, &mut add);
                    }
                    None => made
                        .around(part.span)
                        .iter()
                        .for_each(|s| add(file, *s, *s)),
                }
                continue;
            }
            self.declared(helpers, part, &m, &mut add);
        }
        // Kotlin: `total % "6"`, where that is a function of the tests.
        for (sign, file, span) in helpers.operators() {
            if text.contains(sign) {
                add(*file, *span, *span);
            }
        }
        let unknown = self.held_by(helpers, part, row, &mut add);
        let out = Rc::new(Handed {
            parts: out,
            unknown,
        });
        self.handed.borrow_mut().insert(key, out.clone());
        out
    }

    /// Gives `add` what the names in a part may hold, and says where that is not
    /// known.
    fn held_by(
        &self,
        helpers: &Helpers<'f>,
        part: &Part,
        row: Option<Span>,
        add: &mut dyn FnMut(usize, Span, Span),
    ) -> Vec<usize> {
        let file = part.file;
        let held = self.held(file);
        let suites = &self.code(file).code.suites;
        let (mut unknown, mut known) = (Vec::new(), HashSet::new());
        let mut given = HashSet::new();
        for u in held.uses(part.span) {
            let start = held.start(u, part.span);
            // `s.T()`: what a suite has from its library says nothing of it.
            let of_library = |name: &str| !helpers.declares_function(name);
            let of_suite = suites.contains(u.name) && u.member.is_some_and(of_library);
            if u.is_called() && of_suite || self.runs_only(helpers, part, row, u) {
                continue;
            }
            // Also in `group.kit.left(6)`.
            let class = self.class_of_method(helpers, file, u.at);
            if matches!(start, Start::Nothing) || !known.insert((start, class)) {
                continue;
            }
            let all = self.contents(helpers, file, start);
            if !all.known {
                unknown.push(u.at);
            }
            // `kit.left(6)` runs no other method of the kit.
            let others = all
                .values
                .iter()
                .filter(|(f, v)| Some((*f, v.owner)) != class);
            for (f, v) in others {
                // With more it is not known what the subtest does, and each of
                // the many functions of a file may hold them all.
                if given.len() > MOST_FUNCTIONS + 1 {
                    break;
                }
                if given.insert((*f, v.span, v.within)) {
                    count(1);
                    add(*f, v.span, v.within);
                }
            }
        }
        unknown
    }

    /// Whether what is called by a name is a function of the row of a table that
    /// the subtest is, to which nothing else is given, or a method in Go, and
    /// does nothing with the object that it is called on: `tt.run(t)`. Or it
    /// is something of the row that is no function.
    fn runs_only(
        &self,
        helpers: &Helpers<'f>,
        part: &Part,
        row: Option<Span>,
        u: &Use<'_>,
    ) -> bool {
        // Go: nobody can give a type another method.
        let go = self.files[part.file].language == Language::Go;
        let is_row = row.is_some() && !self.held(part.file).is_filled(u);
        if !go && !is_row {
            return false;
        }
        let code = &self.code(part.file).code;
        if !u.is_called() {
            // `refund(5, c.amount)`: what the row has there is no function.
            let params = part.given.then_some(part.span.0);
            let of = (is_row && self.by_row.get())
                .then(|| Follow::name(code, row, params, u.name, u.member, u.at));
            return of.flatten().is_some_and(|r| r.of_row && r.is_data());
        }
        let from = code.calls.partition_point(|c| c.at < u.at);
        let mut here = code.calls[from..].iter().take_while(|c| c.at == u.at);
        // `c.run()`, or `run()` after `const { run } = c`.
        let is_it = |c: &&Call<'_>| match u.member {
            Some(member) => c.direct && !c.made && c.name == member,
            None => is_row && c.root == u.name && c.name == u.name,
        };
        let Some(c) = here.find(is_it) else {
            return false;
        };
        let call = (c.at, c.end);
        let found = match is_row {
            true => {
                let params = part.given.then_some(part.span.0);
                let runs = Follow::name(code, row, params, c.root, u.member, c.at);
                let Some(mut runs) = runs else { return false };
                let found = self.resolve(helpers, part, call, &mut runs);
                if runs.open {
                    return false;
                }
                found
            }
            false => self.called(helpers, part.file, call).into_iter().collect(),
        };
        let has_itself = |p: &Part| {
            let source = &self.files[p.file].source;
            let text = source.get(p.span.0..p.span.1).unwrap_or("");
            // Go names it as it likes, and Java and Kotlin need no name for it.
            let method = match self.files[p.file].language {
                Language::Go => text.strip_prefix("func (").is_some_and(|t| {
                    let (own, rest) = t.split_once(' ').unwrap_or((t, ""));
                    has_word(rest, own)
                }),
                Language::Java | Language::Kotlin => {
                    let of = self.held(p.file).function_at(p.span.0);
                    of.is_none_or(|f| f.name.is_some())
                }
                _ => false,
            };
            method || has_word(text, "this") || has_word(text, "self")
        };
        let is_sure = |p: &Part| {
            let source = &self.files[p.file].source;
            is_row || source[p.span.0..].starts_with("func (")
        };
        !found.is_empty() && found.iter().all(|p| is_sure(p) && !has_itself(p))
    }

    /// Whether a function is itself what a call is given, by its name: `check`,
    /// or `row.check` of `{ check: () => … }`; and not only in what that is.
    fn is_named_in(&self, file: usize, call: Span, but: usize, p: &Part) -> bool {
        let of = self.held(p.file);
        let name = of.function_at(p.span.0).and_then(|f| f.name);
        let source = &self.files[p.file].source;
        let uses = self.held(file).uses(call).iter();
        let mut uses = uses.filter(|u| u.at != but);
        uses.any(|u| u.is_of(source, p.span.0) || name == Some(u.member.unwrap_or(u.name)))
    }

    /// The class of the tests whose method is called at `at`, when that is
    /// followed.
    fn class_of_method(
        &self,
        helpers: &Helpers<'f>,
        file: usize,
        at: usize,
    ) -> Option<(usize, u32)> {
        let calls = &self.code(file).code.calls;
        let from = calls.partition_point(|c| c.at < at);
        let here = calls[from..].iter().take_while(|c| c.at == at);
        let mut to = here.filter_map(|c| self.called(helpers, file, (c.at, c.end)));
        let to = to.find(|p| p.is != Is::Tested)?;
        let of = self.held(to.file).function_at(to.span.0)?;
        Some((to.file, of.value.owner))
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
        let tested = part.is == Is::Tested;
        let language = self.files[part.file].language;
        let go = language == Language::Go;
        let call = (c.at, c.end);
        let bare = c.root == c.name && c.unnamed.is_none();
        let params = part.given.then_some(part.span.0);
        let follow = |mut runs: Runs<'c>| {
            let found = self.resolve(helpers, part, call, &mut runs);
            (found, !runs.open)
        };
        // What it is given can be run: `rows.forEach(check)`.
        let (found, all_known) = follow(Follow::of(code, row, params, &c.args, true));
        open.extend(found.into_iter().map(|p| {
            let here = p.file == part.file && c.at < p.span.0 && p.span.1 <= c.end;
            let lost = match here {
                true => self.is_lost(helpers, part, p.span.0),
                // `settle(gateway, 4)`: a method of what a variable holds.
                false => !self.is_named_in(part.file, call, c.at, &p),
            };
            let weak = p.weak || part.weak || lost;
            Part { weak, ..p }
        }));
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
                weak: p.weak || part.weak,
                ..p
            })
        };
        if !tested && c.names_assertion {
            return Does::Unknown;
        }
        if !tested && let Some(runs) = self.of_row(part, c, row) {
            let doubt = runs.doubt;
            let (found, known) = follow(runs);
            open.extend(given(found).map(|p| Part {
                weak: p.weak || doubt,
                ..p
            }));
            return if_known(known);
        }
        let text = self.files[part.file].source.get(c.at..c.end).unwrap_or("");
        if let Some(of) = &c.unnamed {
            let runs = Follow::of(code, row, params, std::slice::from_ref(of), false);
            let (found, known) = follow(runs);
            open.extend(given(found));
            return if_known(known);
        }
        // The last argument is what `t.Run` and `t.Cleanup` run.
        let runs_known = || {
            let last = c.args.last().map(std::slice::from_ref);
            last.is_some_and(|last| follow(Follow::of(code, row, params, last, true)).1)
        };
        if go && !bare && names::fails_go_test(c) && (part.plain || tested && !part.said) {
            return Does::Nothing;
        }
        if code.is_handle(c.root) && !bare {
            return match () {
                _ if go && names::runs_what_it_gets(c.name) => if_known(runs_known()),
                _ if go && names::is_harmless_of_handle(c, false) => Does::Nothing,
                _ if !go && names::NO_HANDLE_CHECKS.contains(&c.name) => Does::Nothing,
                _ => Does::Unknown,
            };
        }
        // The reading knows each of these that counts.
        // `require("./kit").settle(4)` is no `require` of testify's.
        let known = matches!(c.root, "assert" | "expect" | "should") || c.root == "require" && go;
        if !tested && known || c.vain {
            return Does::Nothing;
        }
        if c.alias {
            return Does::Unknown;
        }
        let value = (!c.made && !c.root.is_empty())
            .then(|| code.value_of(c.root, part.within, c.at))
            .flatten();
        let weak = part.weak || self.verdict(part.file, call) == Some(false);
        if bare && let Some(Value::Function(span)) = value {
            open.push(Part {
                span,
                given: all_known,
                weak,
                ..*part
            });
            return Does::Nothing;
        }
        let one = self.called(helpers, part.file, call);
        // `run(t)`, `tt.run(t)`: what a variable or a field holds.
        let held = !c.made && code.holders.contains(c.name) && value.is_some();
        if bare || held && c.direct {
            let member = (!bare).then_some(c.name);
            if let Some(runs) = Follow::name(code, row, params, c.root, member, c.at) {
                let (found, known) = follow(runs);
                // What the file does not say of it, the definitions can know.
                if known || one.is_none() {
                    open.extend(given(found));
                    return if_known(known);
                }
            }
        }
        if one.is_none() && (held || bare && value.is_some()) {
            return Does::Unknown;
        }
        if let Some(mut found) = one {
            found.said &= !tested;
            if go && self.is_receiver_only(helpers, part, call) {
                found.gives = Gives::Receiver;
            }
            // It has to be seen there what becomes of the handle.
            let kept = !given_handle || self.code(found.file).code.takes_handle(found.span);
            // What it gives on may be a handle that it was given.
            let gives_on = c.given.iter().any(|g| code.parameters.contains(g));
            let plain = go
                && !given_handle
                && (part.plain || part.is == Is::Own || !gives_on)
                && self.verdict(part.file, call) == Some(false);
            open.extend(given(vec![Part {
                plain,
                weak,
                ..found
            }]));
            return if_known(kept && (go || !given_handle || found.is != Is::Tested));
        }
        if self.verdict(part.file, call) == Some(true) {
            return Does::Unknown;
        }
        // `e.execute()`
        if c.direct && names::is_of_a_function(c.name) {
            if let Some(runs) = Follow::name(code, row, params, c.root, None, c.at) {
                let (found, known) = follow(runs);
                open.extend(given(found));
                return if_known(known);
            }
            // `price.call(null, 2)`, of one that is imported.
            let at = (call.0 as u32, call.1 as u32);
            let path = &self.files[part.file].rel_path;
            let found = self.lookup().definitions.named(path, at, c.root);
            if let Some(found) = found.and_then(|d| self.function(helpers, d)) {
                let said = found.said && !tested;
                open.extend(given(vec![Part { said, ..found }]));
                return if_known(!given_handle || found.is != Is::Tested);
            }
        }
        if names::ends_the_run(language, c, text) {
            return match tested && !part.said {
                true => Does::Nothing,
                false => Does::Unknown,
            };
        }
        let of_suite = go && code.suites.contains(c.root);
        let package = go && value.is_none() && !bare;
        let packages = package.then(|| helpers.packages(part.file));
        let package = packages.as_ref().and_then(|p| p.get(c.root));
        let holds_handle = matches!(value, Some(Value::Other(true)));
        if go && package.is_none() && !bare {
            if names::fails_go_test(c) || of_suite && names::is_go_assertion(c.name) {
                return Does::Unknown;
            }
            if holds_handle && names::is_go_assertion(c.name) {
                return Does::Unknown;
            }
            if of_suite && c.name == "Run" {
                return if_known(runs_known());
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
            return if_known(!given_handle && !asserts && harmless);
        }
        if names::can_throw(language, c, text) {
            return Does::Unknown;
        }
        // Kotlin and Python have no word for it: `Fake(4)`.
        let is_class = || match language {
            Language::Kotlin => helpers.is_class_of_tests(c.name),
            Language::Python => {
                let (path, at) = (&self.files[part.file].rel_path, (c.at as u32, c.end as u32));
                self.lookup().definitions.class(path, at, c.name).is_some()
            }
            _ => false,
        };
        let made = c.made || bare && value.is_none() && is_class();
        if made {
            let of_tests = helpers.is_class_of_tests(c.name) && !helpers.makes_plainly(c.name);
            // What its constructor and its fields do is read with all of it.
            let mut found = false;
            if of_tests {
                let m = fakes::Mention::class(c.name);
                self.declared(helpers, part, &m, &mut |file, span, _| {
                    found = true;
                    open.push(Part {
                        weak: true,
                        ..self.part(helpers, file, span)
                    });
                });
            }
            return if_known(!given_handle && (!of_tests || found));
        }
        let declared = helpers.can_fail(c.name);
        match names::of_a_library(language, c) {
            Some(true) | None if declared.is_none() => return Does::Unknown,
            _ => {}
        }
        if given_handle || holds_handle {
            return Does::Unknown;
        }
        if let Some(std) = package.copied()
            && (std || declared.is_none())
        {
            let may_panic = c.name.starts_with("Must") || c.name.starts_with("Panic");
            return if_known(std && !may_panic);
        }
        // One of several functions of the project, all of them tested.
        if let Some(all) = helpers.product(c.name) {
            let part = |(file, span)| self.part(helpers, file, span);
            open.extend(given(all.into_iter().map(part).collect()));
            return Does::Nothing;
        }
        if declared.is_some() {
            return if_known(declared == Some(Says::Nothing));
        }
        let harmless = names::is_harmless(language, c) || go && bare && helpers.is_type(c.name);
        if_known(harmless && (all_known || !names::runs_what_it_gets(c.name)))
    }

    /// Go: whether nothing is done with what a call gives but that its methods
    /// are called, each by a statement of its own, here or in the variable that
    /// it is put in, and that each of them is followed.
    fn is_receiver_only(&self, helpers: &Helpers<'f>, part: &Part, call: Span) -> bool {
        let source = &self.files[part.file].source;
        let Some(text) = source.get(part.span.0..part.span.1) else {
            return false;
        };
        let calls = &self.code(part.file).code.calls;
        // `k.Pay(3).Left(6)`, from its beginning to its end.
        let links = |at: usize| {
            let from = calls.partition_point(|c| c.at < at);
            calls[from..].iter().take_while(move |c| c.at == at)
        };
        let chain = |at: usize| links(at).map(|c| c.end).max();
        let followed =
            |at: usize| links(at).all(|c| self.called(helpers, part.file, (c.at, c.end)).is_some());
        let begins = |at: usize| {
            let before = &text[..at - part.span.0];
            let last = before.trim_end();
            let line = before[last.len()..].contains('\n');
            last.ends_with(" {")
                || last.ends_with(';')
                || line && last.ends_with(|c: char| c.is_alphanumeric() || ")]}\"`_".contains(c))
        };
        let ends = |at: usize| {
            let after = source[at..].trim_start_matches([' ', '\t']);
            after.starts_with(['\n', '\r', ';', '}'])
        };
        let is_statement = |at: usize| begins(at) && chain(at).is_some_and(ends) && followed(at);
        if chain(call.0) != Some(call.1) {
            return is_statement(call.0);
        }
        // `k := check.New(t)`
        let before = source[part.span.0..call.0].trim_end();
        let Some(before) = before.strip_suffix(":=").map(str::trim_end) else {
            return false;
        };
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let name = &before[before.trim_end_matches(word).len()..];
        let given = part.span.0 + before.len() - name.len();
        let mut uses = text.match_indices(name).filter(|(i, _)| {
            let whole = |c: Option<char>| !c.is_some_and(word);
            whole(text[..*i].chars().next_back()) && whole(text[i + name.len()..].chars().next())
        });
        const MOST_USES: usize = 50;
        !name.is_empty()
            && name != "_"
            && begins(given)
            && ends(call.1)
            && uses.by_ref().take(MOST_USES).all(|(i, _)| {
                let at = part.span.0 + i;
                at == given || is_statement(at)
            })
            && uses.next().is_none()
    }

    fn called(&self, helpers: &Helpers<'f>, file: usize, at: Span) -> Option<Part> {
        let path = &self.files[file].rel_path;
        let at = (at.0 as u32, at.1 as u32);
        let found = self.function(helpers, self.lookup().definitions.called(path, at)?)?;
        // The call around it begins where it does.
        let calls = &self.code(file).code.calls;
        let from = calls.partition_point(|c| c.at < at.0 as usize);
        let mut here = calls[from..].iter().take_while(|c| c.at == at.0 as usize);
        let gives = match here.any(|c| c.end > at.1 as usize && c.unnamed.is_none()) {
            true => Gives::Object,
            false => found.gives,
        };
        Some(Part { gives, ..found })
    }
}

/// What a call does whose functions are looked into, if they are all `known`.
fn if_known(known: bool) -> Does {
    match known {
        true => Does::Nothing,
        false => Does::Unknown,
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
