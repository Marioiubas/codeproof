//! What an object of the tests holds for certain, over all of their files.
//!
//! [`super::subtest_held`] says it for each file. Here its groups are followed
//! from one to the other: into what an object was made with, to all who call a
//! function for what its parameters are, and through imports, in both
//! directions. The answer is only certain when every one of these steps is:
//! an import that is not found, a function that nobody is seen to call, what a
//! library makes of what it is given, and more steps than are looked at are
//! each *not known*. Nothing is kept of an answer that is not complete, so none
//! depends on what was asked before.

use super::inert::Span;
use super::subtest_checks::Helpers;
use super::subtest_held::{Far, Function, Held, Is, Start, Value, Way};
use super::subtest_judge::{Judge, Part};
use super::subtest_names as names;
use super::subtests::has_word;
use crate::index::ImportKind;
use crate::language::Language;
use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Groups looked at for one object at most, functions that it may hold, and
/// imports for one name.
const MOST_GROUPS: usize = 2_000;
const MOST_VALUES: usize = 200;
/// Groups looked at once for all that a file puts into objects.
const MOST_OF_A_FILE: usize = 100_000;
const MOST_HOPS: usize = 8;

/// What an object may have in it.
#[derive(Debug, Default)]
pub(super) struct Contents {
    /// That is all, for certain.
    pub known: bool,
    /// The functions and classes, each with its file.
    pub values: Vec<(usize, Value)>,
}

/// Calls of a file, each with the subtest that it is in.
pub(super) type Calls = Rc<Vec<(Span, Span)>>;

/// A group of a file.
type At = (usize, u32);

/// What a name of another file is there.
#[derive(Debug, Clone, Copy)]
enum Link {
    /// Something with a value.
    Same(At),
    /// A function that is called, or that is meant itself.
    Runs(At),
    Holds(At),
    /// A class of which an object is made.
    Of(At),
}

/// All that a name can be, or `None` when that is not known. What is none of
/// the tests' has nothing of theirs.
type Links = Option<Rc<Vec<Link>>>;

/// What was found out before.
#[derive(Default)]
pub(super) struct Found<'f> {
    contents: RefCell<HashMap<At, Rc<Contents>>>,
    of_far: RefCell<HashMap<(usize, Far<'f>), Rc<Contents>>>,
    links: RefCell<HashMap<(usize, Far<'f>), Links>>,
    fills: RefCell<HashMap<(usize, bool), Option<usize>>>,
    /// The calls of a file that hand a check to what is tested, and the parts
    /// of the tests that have none.
    pub handed_over: RefCell<HashMap<usize, Calls>>,
    pub harmless: RefCell<HashSet<Part>>,
    /// The files that a file imports that give something to what is tested.
    pub givers: RefCell<HashMap<usize, Rc<Vec<usize>>>>,
    /// Whether all functions of a name are the tests', and check.
    pub checks: RefCell<HashMap<&'f str, bool>>,
    /// The groups of other files that have something of a group, and those
    /// that call a function.
    seen: RefCell<HashMap<At, Vec<At>>>,
    callers: RefCell<HashMap<At, Vec<At>>>,
    /// The files whose names were put there, and what was asked of each file.
    read: RefCell<HashSet<usize>>,
    asked: RefCell<HashSet<(usize, &'f str)>>,
    /// The files that import each, and those of each directory.
    importers: OnceCell<Vec<Vec<usize>>>,
    beside: OnceCell<HashMap<&'f str, Vec<usize>>>,
}

/// What was found of an object so far.
#[derive(Default)]
struct Seen {
    values: HashSet<(usize, Value)>,
    /// Something of it is called with the handle of a test: what is known of it
    /// is followed.
    handle: bool,
    /// It has something that is none of the tests'.
    foreign: bool,
}

/// Where the search is.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct State {
    at: At,
    /// What it has is had by the object; and not only given to something that
    /// has the object.
    has: bool,
    /// The function that was entered by a call: what it is given by others is
    /// nothing to this one.
    entered: Option<At>,
}

fn is_script(language: Language) -> bool {
    matches!(
        language,
        Language::JavaScript | Language::TypeScript | Language::Tsx
    )
}

/// Whether an import, `shop.pay.Kit.gateway`, is of a package, `shop.pay`.
fn is_in(path: &str, package: &str) -> bool {
    let rest = path.strip_prefix(package);
    rest.is_some_and(|rest| rest.starts_with('.'))
}

impl<'c, 'f: 'c> Judge<'c, 'f> {
    pub fn held(&self, file: usize) -> &'c Held<'f> {
        &self.code(file).code.held
    }

    /// What a name that stands in a part of `file` may hold.
    pub fn contents(&self, helpers: &Helpers<'f>, file: usize, of: Start<'f>) -> Rc<Contents> {
        match of {
            Start::Nothing => Rc::new(Contents {
                known: true,
                values: Vec::new(),
            }),
            Start::Here(group) => {
                let known = self.links.contents.borrow().get(&(file, group)).cloned();
                known.unwrap_or_else(|| {
                    let at = (file, group);
                    let new = self.search(helpers, vec![at], Vec::new(), true);
                    self.links.contents.borrow_mut().insert(at, new.clone());
                    new
                })
            }
            Start::There(far) => {
                let known = self.links.of_far.borrow().get(&(file, far)).cloned();
                known.unwrap_or_else(|| {
                    let (mut from, mut values) = (Vec::new(), Vec::new());
                    let links = self.links_of(helpers, file, &far);
                    for link in links.iter().flat_map(|l| l.iter()) {
                        match *link {
                            Link::Same(at) | Link::Of(at) => from.push(at),
                            Link::Holds((f, i)) => {
                                let of = &self.held(f).functions[i as usize];
                                values.push((f, of.value));
                                from.push((f, of.io));
                            }
                            // It is followed where it is called.
                            Link::Runs(_) => {}
                        }
                    }
                    let new = self.search(helpers, from, values, links.is_some());
                    let mut all = self.links.of_far.borrow_mut();
                    all.insert((file, far), new.clone());
                    new
                })
            }
        }
    }

    fn search(
        &self,
        helpers: &Helpers<'f>,
        from: Vec<At>,
        values: Vec<(usize, Value)>,
        known: bool,
    ) -> Rc<Contents> {
        let not_known = || Rc::new(Contents::default());
        if !known {
            return not_known();
        }
        let start = |at| State {
            at,
            has: true,
            entered: None,
        };
        let mut open: Vec<State> = from.into_iter().map(start).collect();
        let mut done: HashSet<State> = HashSet::new();
        let mut found = Seen {
            values: values.into_iter().collect(),
            ..Seen::default()
        };
        while let Some(s) = open.pop() {
            let whole = State {
                has: true,
                entered: None,
                ..s
            };
            if done.contains(&whole) || !done.insert(s) {
                continue;
            }
            if done.len() > MOST_GROUPS
                || found.values.len() > MOST_VALUES
                || !self.step(helpers, s, &mut open, &mut found)
            {
                return not_known();
            }
        }
        if found.handle && found.foreign {
            return not_known();
        }
        let mut values: Vec<_> = found.values.into_iter().collect();
        values.sort_unstable_by_key(|(f, v)| (*f, v.span));
        Rc::new(Contents {
            known: true,
            values,
        })
    }

    /// Adds what one group has, and where that comes from. `false` when it is
    /// not known.
    fn step(
        &self,
        helpers: &Helpers<'f>,
        s: State,
        open: &mut Vec<State>,
        found: &mut Seen,
    ) -> bool {
        let (file, group) = s.at;
        let held = self.held(file);
        let w = held.whole(group);
        if w.odd {
            return false;
        }
        for m in &w.made {
            found.handle |= m.handle && m.far.is_none();
            found.foreign |= !m.handle && !self.is_followed(helpers, file, m.far);
            if m.handle && m.far.is_some() && !self.is_followed(helpers, file, m.far)
                || s.has && !m.handle && !self.is_plainly_made(helpers, file, m.at, m.far)
            {
                return false;
            }
        }
        found.values.extend(w.values.iter().map(|v| (file, *v)));
        let to = |at: At| State { at, ..s };
        let into = |f: usize, i: u32| {
            let io = held_io(self.held(f), i);
            let entered = (!self.held(f).leaks(i, io)).then_some((f, i));
            State {
                at: (f, io),
                entered,
                ..s
            }
        };
        for (other, way) in &w.ways {
            open.push(match way {
                Way::Has | Way::Of => to((file, *other)),
                Way::In => State {
                    has: false,
                    ..to((file, *other))
                },
                Way::Runs(i) => into(file, *i),
            });
        }
        for far in &w.far {
            let Some(links) = self.links_of(helpers, file, far) else {
                return false;
            };
            found.foreign |= links.is_empty() && far.is == Is::Same;
            for link in links.iter() {
                match *link {
                    Link::Same(at) | Link::Of(at) => open.push(to(at)),
                    Link::Runs((f, i)) => open.push(into(f, i)),
                    Link::Holds((f, i)) => {
                        let of = &self.held(f).functions[i as usize];
                        found.values.insert((f, of.value));
                        open.push(to((f, of.io)));
                    }
                }
            }
        }
        for name in &w.outer {
            self.read_users(helpers, file, name);
        }
        for i in &w.runs {
            if let Some(name) = held.functions[*i as usize].name {
                self.read_users(helpers, file, name);
            }
        }
        if let Some(all) = self.links.seen.borrow().get(&s.at) {
            open.extend(all.iter().map(|at| to(*at)));
        }
        let callers = self.links.callers.borrow();
        for i in &w.runs {
            if s.entered == Some((file, *i)) {
                continue;
            }
            let f = &held.functions[*i as usize];
            let there = callers.get(&(file, *i)).map_or(&[][..], Vec::as_slice);
            if f.takes && there.is_empty() && held.is_called_by_nobody(*i) {
                return false;
            }
            let all = f.callers.iter().map(|g| (file, *g));
            open.extend(all.chain(there.iter().copied()).map(|at| State {
                at,
                // What it only gives back is changed there: `get().charge = …`.
                has: s.has && f.takes,
                entered: None,
            }));
        }
        true
    }

    /// Where a file puts something that may check into an object that is none of
    /// the tests, by whatever name it has there: `const p = price;
    /// p.notify = check`. Of a file that the test only imports, `own` is not
    /// set, and what is seen to check nothing does not count.
    pub fn fills_tested(&self, helpers: &Helpers<'f>, file: usize, own: bool) -> Option<usize> {
        if let Some(known) = self.links.fills.borrow().get(&(file, own)) {
            return *known;
        }
        let mut open = Vec::new();
        for (g, at) in self.held(file).filled() {
            let of = self.contents(helpers, file, Start::Here(g));
            let may_check =
                |(f, v): &(usize, Value)| own || self.has_check(helpers, *f, v.span, v.within);
            if !of.known || of.values.iter().any(may_check) {
                open.push(((file, g), at));
            }
        }
        // The first that comes to such a thing, or to one that another did.
        let mut done: HashSet<At> = HashSet::new();
        let mut found = None;
        while let Some(((f, g), at)) = open.pop() {
            if found.is_some() || done.len() > MOST_OF_A_FILE {
                found = found.or(Some(at));
                break;
            }
            if !done.insert((f, g)) {
                continue;
            }
            let held = self.held(f);
            let w = held.whole(g);
            for (other, way) in &w.ways {
                open.push(((f, *other), at));
                if let Way::Runs(i) = way {
                    open.push(((f, held_io(held, *i)), at));
                }
            }
            for far in w
                .far
                .iter()
                .filter(|far| matches!(far.is, Is::Same | Is::Called | Is::Method))
            {
                let links = self.links_of(helpers, f, far);
                for link in links.iter().flat_map(|l| l.iter()) {
                    open.push(match *link {
                        Link::Same(to) | Link::Of(to) => (to, at),
                        Link::Runs((f, i)) | Link::Holds((f, i)) => {
                            ((f, held_io(self.held(f), i)), at)
                        }
                    });
                }
                let is_tested = links.is_none_or(|l| l.is_empty()) && far.is == Is::Same;
                found = found.or(is_tested.then_some(at));
            }
            for i in &w.runs {
                let callers = held.functions[*i as usize].callers.iter();
                open.extend(callers.map(|c| ((f, *c), at)));
            }
        }
        self.links.fills.borrow_mut().insert((file, own), found);
        found
    }

    /// Whether what a call of another file does is followed there.
    fn is_followed(&self, helpers: &Helpers<'f>, file: usize, far: Option<Far<'f>>) -> bool {
        let links = far.and_then(|far| self.links_of(helpers, file, &far));
        links.is_some_and(|l| !l.is_empty())
    }

    /// Whether what a call gives has nothing in it but what the call is given:
    /// it is one of the tested code, of the tests, where it is followed, or of
    /// those that are known.
    fn is_plainly_made(
        &self,
        helpers: &Helpers<'f>,
        file: usize,
        at: Span,
        far: Option<Far<'f>>,
    ) -> bool {
        let Some(far) = far else { return true };
        if self.is_followed(helpers, file, Some(far)) {
            return true;
        }
        let name = far.member.unwrap_or(far.name);
        if helpers.can_fail(name).is_some() || helpers.declares(name) || helpers.is_type(name) {
            return true;
        }
        let calls = &self.code(file).code.calls;
        let from = calls.partition_point(|c| c.at < at.0);
        let mut here = calls[from..].iter().take_while(|c| c.at == at.0);
        let language = self.files[file].language;
        matches!(name, "each" | "entries" | "of" | "from" | "keys" | "values")
            || here.any(|c| c.end == at.1 && names::is_harmless(language, c))
            || language == Language::Go && helpers.packages(file).get(far.name) == Some(&true)
    }

    fn directory(&self, file: usize) -> &'f str {
        let path = self.files[file].rel_path.as_str();
        path.rsplit_once('/').map_or("", |(d, _)| d)
    }

    /// The other files of the directory, in the same language.
    fn neighbours(&self, file: usize) -> impl Iterator<Item = usize> + '_ {
        let of = self.links.beside.get_or_init(|| {
            let mut out: HashMap<&str, Vec<usize>> = HashMap::new();
            for i in 0..self.files.len() {
                out.entry(self.directory(i)).or_default().push(i);
            }
            out
        });
        let language = self.files[file].language;
        let all = of.get(self.directory(file)).into_iter().flatten().copied();
        all.filter(move |i| *i != file && self.files[*i].language == language)
    }

    /// Notes what the other files of the tests do with `name`.
    fn read_users(&self, helpers: &Helpers<'f>, file: usize, name: &'f str) {
        if !self.links.asked.borrow_mut().insert((file, name)) {
            return;
        }
        let importers = self.links.importers.get_or_init(|| {
            let mut out = vec![Vec::new(); self.files.len()];
            for (i, f) in self.files.iter().enumerate() {
                let all = self.index.imports_of(&f.rel_path).into_iter().flatten();
                for of in all.filter_map(|p| self.by_path.get(p.as_str())) {
                    out[*of].push(i);
                }
            }
            out
        });
        // A default import has any name, and one can come through others.
        let by_import = is_script(helpers.language) || helpers.language == Language::Python;
        let mut open = vec![file];
        let mut all = HashSet::from([file]);
        while let Some(f) = open.pop() {
            for i in &importers[f] {
                if helpers.is_test_code(*i) && all.insert(*i) && by_import {
                    open.push(*i);
                }
            }
        }
        if !by_import {
            all.extend(self.neighbours(file).filter(|i| helpers.is_test_code(*i)));
        }
        all.remove(&file);
        for i in all {
            if (by_import || has_word(&self.files[i].source, name))
                && self.links.read.borrow_mut().insert(i)
            {
                self.read_names(helpers, i);
            }
        }
    }

    /// Notes for each name of another file in `file` where it comes from.
    fn read_names(&self, helpers: &Helpers<'f>, file: usize) {
        for (group, far) in self.held(file).with_far() {
            let links = self.links_of(helpers, file, far);
            let at = (file, group);
            let mut seen = self.links.seen.borrow_mut();
            let mut callers = self.links.callers.borrow_mut();
            for link in links.iter().flat_map(|l| l.iter()) {
                match *link {
                    Link::Same(of) => seen.entry(of).or_default().push(at),
                    Link::Runs(of) => callers.entry(of).or_default().push(at),
                    Link::Holds((f, i)) => {
                        let io = held_io(self.held(f), i);
                        seen.entry((f, io)).or_default().push(at);
                        callers.entry((f, i)).or_default().push(at);
                    }
                    Link::Of((f, class)) => {
                        for i in self.held(f).makers(class) {
                            callers.entry((f, *i)).or_default().push(at);
                        }
                    }
                }
            }
        }
    }

    fn links_of(&self, helpers: &Helpers<'f>, file: usize, far: &Far<'f>) -> Links {
        let key = (file, *far);
        if let Some(known) = self.links.links.borrow().get(&key) {
            return known.clone();
        }
        let new = self.find_far(helpers, file, far).map(Rc::new);
        self.links.links.borrow_mut().insert(key, new.clone());
        new
    }

    fn find_far(&self, helpers: &Helpers<'f>, file: usize, far: &Far<'f>) -> Option<Vec<Link>> {
        // `class Fake extends fakes.Base`
        let (name, member) = match far.name.split_once('.') {
            Some((of, member)) => (of, Some(member)),
            None => (far.name, far.member),
        };
        if matches!(far.is, Is::Field | Is::Method) {
            return self.inherited(helpers, file, far);
        }
        if far.is == Is::Extends {
            let mut all: Vec<usize> = helpers.functions_of_tests(name).collect();
            all.sort_unstable();
            all.dedup();
            let of = |f: usize| self.held(f).extensions.get(name).into_iter().flatten();
            let all = all.into_iter().filter(|f| *f != file);
            return Some(
                all.flat_map(|f| of(f).map(move |i| Link::Runs((f, *i))))
                    .collect(),
            );
        }
        let language = helpers.language;
        if is_script(language) || language == Language::Python {
            return self.imported(helpers, file, name, member, far.is, MOST_HOPS);
        }
        let mut out = Vec::new();
        let own = self.directory(file);
        let packages = (language == Language::Go).then(|| helpers.packages(file));
        // `kit.New(t)`
        let package = packages.is_some_and(|p| p.contains_key(name));
        let (name, member) = match member.filter(|_| package) {
            Some(member) => (member, None),
            None => (name, member),
        };
        for (f, _) in helpers.declared_in_tests(name) {
            let near = self.directory(*f) == own;
            let sees = match language {
                Language::Go => near != package,
                _ => near || self.sees(file, *f),
            };
            if sees && *f != file {
                out.extend(self.in_file(*f, name, member, far.is, false)?);
            }
        }
        // A function is no value of the file that has it.
        for f in self.users_of_functions(helpers, file, name, package) {
            if let Some(found) = self.in_file(f, name, member, far.is, false) {
                out.extend(found);
            }
        }
        let jvm = matches!(language, Language::Java | Language::Kotlin);
        if jvm && !self.held(file).is_declared(name) {
            let is_empty = out.is_empty();
            out.extend(self.had_from_a_class(helpers, file, far, is_empty)?);
        }
        Some(out)
    }

    /// Java and Kotlin: whether a file can name what another has without the
    /// name of its package: it is of the same one, or imports from that.
    fn sees(&self, file: usize, other: usize) -> bool {
        let (own, theirs) = (self.held(file).package, self.held(other).package);
        let (Some(own), Some(theirs)) = (own, theirs) else {
            return true;
        };
        let mut paths = self.held(file).imports.iter();
        own == theirs || paths.any(|(_, path)| is_in(path, theirs))
    }

    /// Java and Kotlin: what a name is that neither the file nor another one
    /// has for all: a member that is imported, or that a class of the file has
    /// from one that it extends. `None` where nothing is found that says so.
    fn had_from_a_class(
        &self,
        helpers: &Helpers<'f>,
        file: usize,
        far: &Far<'f>,
        is_last: bool,
    ) -> Option<Vec<Link>> {
        let called = far.is == Is::Called && far.member.is_none();
        // `Pay`, `OK`: a type or a constant is no variable of the tests.
        let is_big = far.name.starts_with(|c: char| c.is_uppercase());
        let mut out = Vec::new();
        // `java.util.Optional.of(4)`
        let is_own = matches!(far.name, "java" | "javax" | "kotlin" | "kotlinx");
        let mut is_known = !is_last || is_big || is_own || helpers.declares(far.name);
        for (here, path) in &self.held(file).imports {
            let (of, last) = path.rsplit_once('.').unwrap_or(("", path));
            let all = last == "*";
            if !all && *here != far.name {
                continue;
            }
            let there = if all { far.name } else { last };
            let class = of.rsplit('.').next().unwrap_or(of);
            let classes = helpers.declared_in_tests(class).iter();
            // Another package can have one of the same name.
            let leads_to = |f: &usize| self.held(*f).package.is_none_or(|p| is_in(path, p));
            let classes = classes.filter(|c| c.1 && c.0 != file).map(|c| c.0);
            let classes: Vec<usize> = classes.filter(leads_to).collect();
            let before = out.len();
            for f in &classes {
                if let Some(of) = self.held(*f).member(there) {
                    self.link(*f, &of, called, &mut out);
                }
            }
            if there != far.name {
                let values = helpers.declared_in_tests(there).iter().map(|v| v.0);
                let functions = self.users_of_functions(helpers, file, there, false);
                let all = values.chain(functions).filter(|f| *f != file);
                for f in all.filter(leads_to) {
                    let found = self.in_file(f, there, far.member, far.is, false);
                    out.extend(found.into_iter().flatten());
                }
            }
            let own = ["java.", "javax.", "kotlin."]
                .iter()
                .any(|p| path.starts_with(p));
            let found = before < out.len();
            if !all && !found && !(own || classes.is_empty() && helpers.declares(class)) && !is_big
            {
                return None;
            }
            is_known |= !all || found;
        }
        if !is_known && !self.held(file).bases.is_empty() {
            return self.inherited(helpers, file, far);
        }
        // What is called and declared nowhere is judged as a call.
        (is_known || called || !out.is_empty()).then_some(out)
    }

    /// Go, Java and Kotlin: the files of the tests that have a function of this
    /// name for `file`.
    fn users_of_functions(
        &self,
        helpers: &Helpers<'f>,
        file: usize,
        name: &str,
        package: bool,
    ) -> Vec<usize> {
        let own = self.directory(file);
        let go = helpers.language == Language::Go;
        let values = helpers.declared_in_tests(name);
        let mut all: Vec<usize> = helpers.functions_of_tests(name).collect();
        all.sort_unstable();
        all.dedup();
        all.retain(|f| {
            let near = self.directory(*f) == own;
            *f != file && (!go || near != package) && !values.iter().any(|(v, _)| v == f)
        });
        all
    }

    /// `this.gateway`, where a class of the file has it from one it extends.
    fn inherited(&self, helpers: &Helpers<'f>, file: usize, far: &Far<'f>) -> Option<Vec<Link>> {
        let mut open = vec![file];
        let mut done = HashSet::new();
        let mut out = Vec::new();
        let mut is_known = false;
        while let Some(f) = open.pop() {
            if !done.insert(f) {
                continue;
            }
            if done.len() > MOST_HOPS {
                return None;
            }
            for base in &self.held(f).bases {
                let base = Far {
                    name: base,
                    member: None,
                    is: Is::Type,
                };
                let of = self.links_of(helpers, f, &base)?;
                // It extends something that is no test.
                is_known |= of.is_empty()
                    && (matches!(far.is, Is::Field | Is::Method) || helpers.declares(base.name));
                open.extend(of.iter().map(|l| match l {
                    Link::Same(at) | Link::Runs(at) | Link::Holds(at) | Link::Of(at) => at.0,
                }));
            }
            if f != file
                && let Some(of) = self.held(f).member(far.name)
            {
                let called = far.is == Is::Called && far.member.is_none() || far.is == Is::Method;
                self.link(f, &of, called, &mut out);
            }
        }
        (is_known || !out.is_empty()).then_some(out)
    }

    /// What `name` is in the file that has it.
    fn in_file(
        &self,
        file: usize,
        name: &str,
        member: Option<&str>,
        is: Is,
        outside: bool,
    ) -> Option<Vec<Link>> {
        let held = self.held(file);
        let mut of = held.known(name, outside)?;
        let mut out = Vec::new();
        if let Some(member) = member.filter(|m| of.makers.is_some() && *m != "prototype")
            && let Some(field) = held.member(member)
        {
            of = field;
        }
        self.link(file, &of, matches!(is, Is::Called | Is::Type), &mut out);
        Some(out)
    }

    fn link(
        &self,
        file: usize,
        of: &super::subtest_held::Known<'_>,
        called: bool,
        out: &mut Vec<Link>,
    ) {
        if of.makers.is_some() && called {
            out.push(Link::Of((file, of.group)));
            return;
        }
        out.extend(of.functions.iter().map(|i| match called {
            true => Link::Runs((file, *i)),
            false => Link::Holds((file, *i)),
        }));
        if of.functions.is_empty() || of.other {
            out.push(Link::Same((file, of.group)));
        }
    }

    /// JavaScript and Python: what an import says that `name` is.
    fn imported(
        &self,
        helpers: &Helpers<'f>,
        file: usize,
        name: &str,
        member: Option<&'f str>,
        is: Is,
        hops: usize,
    ) -> Option<Vec<Link>> {
        let hops = hops.checked_sub(1)?;
        let path = &self.files[file].rel_path;
        let all = &self.lookup().definitions;
        let mut out = Vec::new();
        let python = helpers.language == Language::Python;
        let here = self.held(file).brought.iter().filter(|b| b.0 == name);
        for (_, there, spec) in here {
            let f = self.file_at(file, spec);
            let Some(f) = f else {
                if is_near(spec) {
                    return None;
                }
                continue;
            };
            if helpers.is_test_code(f) {
                out.extend(match there {
                    Some(there) => self.given_out(helpers, f, there, member, is, hops)?,
                    None => self.of_module(helpers, f, member, is, hops)?,
                });
            }
        }
        for i in all.imports(path, name) {
            let tests = i.files.iter().filter_map(|p| self.by_path.get(p).copied());
            let tests: Vec<usize> = tests.filter(|f| helpers.is_test_code(*f)).collect();
            if i.files.is_empty() && is_near(i.spec) || matches!(i.kind, ImportKind::Dynamic) {
                return None;
            }
            for f in tests {
                out.extend(match i.kind {
                    ImportKind::Name(there) => {
                        let found = self.given_out(helpers, f, there, member, is, hops);
                        // `from tests import fakes`
                        let module = python && helpers.stem(f) == there;
                        match found {
                            None if module || there == "default" => {
                                self.of_module(helpers, f, member, is, hops)?
                            }
                            other => other?,
                        }
                    }
                    _ => self.of_module(helpers, f, member, is, hops)?,
                });
            }
        }
        if out.is_empty() && python {
            for i in all.imports(path, "*") {
                if i.files.is_empty() && is_near(i.spec) {
                    return None;
                }
                let tests = i.files.iter().filter_map(|p| self.by_path.get(p).copied());
                for f in tests.filter(|f| helpers.is_test_code(*f)) {
                    let found = self.given_out(helpers, f, name, member, is, hops);
                    out.extend(found.into_iter().flatten());
                }
            }
        }
        Some(out)
    }

    /// What a file has for others as `name`, by itself or from another one.
    fn given_out(
        &self,
        helpers: &Helpers<'f>,
        file: usize,
        name: &str,
        member: Option<&'f str>,
        is: Is,
        hops: usize,
    ) -> Option<Vec<Link>> {
        let script = is_script(helpers.language);
        if let Some(found) = self.in_file(file, name, member, is, script) {
            return Some(found);
        }
        // `module.exports = fakes`
        if script && let Some(found) = self.in_file(file, "*", None, is, true) {
            return Some(found);
        }
        let path = &self.files[file].rel_path;
        let all = &self.lookup().definitions;
        if !all.imports(path, name).is_empty() {
            return self.imported(helpers, file, name, member, is, hops);
        }
        let hops = hops.checked_sub(1)?;
        for i in all.imports(path, "*") {
            if matches!(i.kind, ImportKind::Dynamic) || i.files.is_empty() && is_near(i.spec) {
                return None;
            }
            for f in i.files.iter().filter_map(|p| self.by_path.get(p).copied()) {
                // What is tested has nothing of the tests.
                if !helpers.is_test_code(f) {
                    continue;
                }
                if let Some(found) = self.given_out(helpers, f, name, member, is, hops) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// What a whole file is: `import * as fakes`, `require("./fakes.js")`.
    fn of_module(
        &self,
        helpers: &Helpers<'f>,
        file: usize,
        member: Option<&'f str>,
        is: Is,
        hops: usize,
    ) -> Option<Vec<Link>> {
        if let Some(member) = member {
            return self.given_out(helpers, file, member, None, is, hops);
        }
        let held = self.held(file);
        let script = is_script(helpers.language);
        // Python: all that it has can be come to.
        if !script {
            return None;
        }
        let mut out = Vec::new();
        for name in held.exports() {
            out.extend(self.in_file(file, name, None, Is::Same, true)?);
        }
        // What it has from others is not looked for.
        let path = &self.files[file].rel_path;
        let more = self.lookup().definitions.imports(path, "*");
        more.is_empty().then_some(out)
    }

    /// The file that a path in `file` means: `./fakes.js`.
    fn file_at(&self, file: usize, spec: &str) -> Option<usize> {
        if !spec.starts_with('.') {
            return None;
        }
        let mut path: Vec<&str> = self.directory(file).split('/').collect();
        path.retain(|p| !p.is_empty());
        for part in spec.split('/') {
            match part {
                "." | "" => {}
                ".." => {
                    path.pop()?;
                }
                _ => path.push(part),
            }
        }
        let path = path.join("/");
        let stem = ["js", "mjs", "cjs", "jsx"]
            .iter()
            .find_map(|e| path.strip_suffix(&format!(".{e}")));
        let stem = stem.unwrap_or(&path);
        let ends = ["js", "ts", "mjs", "cjs", "tsx", "jsx", "mts", "cts"];
        let found = self.by_path.get(path.as_str()).or_else(|| {
            let of = |e: &&str| self.by_path.get(format!("{stem}.{e}").as_str());
            let index = |e: &&str| self.by_path.get(format!("{path}/index.{e}").as_str());
            let mut all = ends.iter().filter_map(of);
            all.next().or_else(|| ends.iter().filter_map(index).next())
        });
        found.copied()
    }
}

fn held_io(held: &Held<'_>, i: u32) -> u32 {
    let of: &Function<'_> = &held.functions[i as usize];
    of.io
}

/// Whether an import is of a file of the project, and no library.
fn is_near(spec: &str) -> bool {
    ["@/", "~", "#", "test/", "tests/", "src/"]
        .iter()
        .any(|p| spec.starts_with(p))
        || spec.starts_with('.')
}
