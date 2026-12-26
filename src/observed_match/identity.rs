//! Tests that stand in classes or modules, and the results that are theirs.
//!
//! A result names the class it ran in. What that class has the test from is
//! read from the source of the whole project ([`super::classes`]): the result
//! is a test's when it is the only one that can have made it.

use super::classes::{Family, Modules, Parts};
use super::{
    Fit, SEVERAL_CLASSES, SEVERAL_FILES, Seen, Tree, class_parts, plain_classes, pytest_name,
    squeeze,
};
use crate::language::Language;
use crate::model::{TestCase, TestKind};
use std::collections::{BTreeSet, HashMap};

/// What declares a test: a class, or a file for a function outside any.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
enum Place {
    /// By the number of its [`Group`], as each has a list of its own.
    Class(u8, usize),
    Function(usize),
}

/// The languages that can have each other's classes.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
enum Group {
    Python,
    Compiled,
    Ruby,
}

fn group_of(lang: Option<Language>) -> Option<(Group, Language)> {
    let lang = lang?;
    Some(match lang {
        Language::Python => (Group::Python, lang),
        Language::Java | Language::Kotlin | Language::CSharp => (Group::Compiled, lang),
        Language::Ruby => (Group::Ruby, lang),
        _ => return None,
    })
}

/// The tests of the list by what declares them.
#[derive(Default)]
pub(super) struct Placed {
    at: HashMap<(Place, String), Vec<usize>>,
    /// The names of those that a result of a name can be of.
    names: HashMap<String, BTreeSet<(Group, String)>>,
    /// Those that stand in nothing that is known here, and those of other
    /// languages, by the same names.
    pub left: HashMap<String, Vec<usize>>,
}

impl Placed {
    /// `names` are those that results can have for a test.
    pub fn new<'n>(
        tests: &[TestCase],
        langs: &[Option<Language>],
        names: impl Iterator<Item = (&'n String, &'n Vec<usize>)>,
        tree: &Tree<'_>,
    ) -> Self {
        let mut out = Self::default();
        let mut known: HashMap<usize, bool> = HashMap::new();
        for (key, all) in names {
            for &t in all {
                let Some((group, lang)) = group_of(langs[t]) else {
                    out.left.entry(key.clone()).or_default().push(t);
                    continue;
                };
                let is = *known.entry(t).or_insert_with(|| {
                    let of = places_of(&tests[t], group, lang, tree);
                    for &p in &of {
                        let at = out.at.entry((p, tests[t].name.clone())).or_default();
                        at.push(t);
                    }
                    !of.is_empty()
                });
                if is {
                    let of = out.names.entry(key.clone()).or_default();
                    of.insert((group, tests[t].name.clone()));
                } else {
                    out.left.entry(key.clone()).or_default().push(t);
                }
            }
        }
        out
    }
}

fn places_of(t: &TestCase, group: Group, lang: Language, tree: &Tree<'_>) -> Vec<Place> {
    let Some((root, file)) = tree.root.zip(tree.file(&t.file)) else {
        return Vec::new();
    };
    let files = tree.files();
    if group == Group::Python && t.scope.is_empty() {
        let (_, modules) = tree.classes.python(root, files);
        return modules
            .has_function(file, &t.name)
            .then_some(Place::Function(file))
            .into_iter()
            .collect();
    }
    let Some(family) = tree.classes.of(lang, root, files) else {
        return Vec::new();
    };
    let name = squeeze(&t.name);
    let has = |c: &&usize| family.all[**c].own.contains(&name);
    let at = family.at(file, &t.scope).iter().filter(has);
    at.map(|&c| Place::Class(group as u8, c)).collect()
}

/// What a result names, for a test in a class or module.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Named {
    /// A class or a module of the project.
    Declared,
    /// A class that no file declares.
    Made,
    /// Neither: only the name of the test.
    Nothing,
}

/// The classes and files that a result names.
#[derive(Default)]
struct Said {
    classes: Vec<Parts>,
    /// The Python files that it names.
    files: Vec<usize>,
    /// The Python modules whose functions it can be of.
    modules: Vec<usize>,
    /// It names a class that no file declares, and the files it can be in.
    made: Option<(String, Vec<usize>)>,
    /// It names nothing.
    bare: bool,
    /// Its path can be of several files.
    several: bool,
}

impl Said {
    fn named(&self) -> Named {
        if self.bare {
            Named::Nothing
        } else if self.made.is_some() {
            Named::Made
        } else {
            Named::Declared
        }
    }

    /// Whether what it names has a test from another `place` than itself.
    fn is_from_another(&self, place: Place, family: &Family) -> bool {
        let class = match place {
            Place::Function(f) => return !self.bare && !self.modules.contains(&f),
            Place::Class(_, c) => &family.all[c],
        };
        // A module can run a class that it imports.
        let imported = !self.files.is_empty() && !self.files.contains(&class.file);
        let is = |c: &usize| {
            let said = &family.all[*c];
            said.file == class.file && class.path.starts_with(&said.path)
        };
        !self.bare && (imported || !self.classes.iter().flatten().any(is))
    }
}

/// The name of a result in the ways that a method can be written.
fn is_called(r: &Seen<'_>, name: &str, group: Group, parameterised: bool) -> bool {
    match group {
        Group::Python => python_name(r).1 == name,
        Group::Compiled => {
            let whole = squeeze(r.name);
            let own = squeeze(name);
            whole == own
                || whole.strip_suffix("()") == Some(&own)
                || super::bare_name(&whole, parameterised) == own
        }
        Group::Ruby => super::is_called_ruby(r.name, name),
    }
}

/// The classes that the name of a Python result gives, and the function.
fn python_name<'a>(r: &Seen<'a>) -> (Vec<&'a str>, &'a str) {
    // Parameters may hold anything, `::` included.
    let id = r.name.trim();
    let bare = pytest_name(r).unwrap_or(match id.find('[') {
        Some(i) if id.ends_with(']') => &id[..i],
        _ => id,
    });
    let mut names: Vec<&str> = bare.split("::").collect();
    let last = names.pop().unwrap_or_default();
    // `TestX.test_y` (absl), and a display of the whole name.
    let mut around: Vec<&str> = last.split('.').map(str::trim).collect();
    let last = around.pop().unwrap_or_default();
    if names.is_empty() && !around.iter().any(|a| a.contains(' ')) {
        names = around;
    }
    (names, last)
}

/// What `r` says about where a Python test is.
fn python(r: &Seen<'_>, tree: &Tree<'_>, family: &Family, modules: &Modules) -> Said {
    let (names, _) = python_name(r);
    let mut out = Said::default();
    let file = tree.meant(r.file, !r.within.is_empty());
    let mut look = |files: &[usize], names: &[&str]| -> bool {
        out.several = files.len() > 1;
        if names.is_empty() {
            out.modules = files.to_vec();
            out.files = files.to_vec();
            return true;
        }
        for c in files
            .iter()
            .flat_map(|&f| modules.classes(f, names, family))
        {
            if !out.classes.contains(&c) {
                out.classes.push(c);
            }
        }
        if !out.classes.is_empty() {
            out.files = files.to_vec();
        }
        !out.classes.is_empty()
    };
    if !names.is_empty() || r.within.is_empty() {
        if r.file.is_empty() && names.is_empty() {
            out.bare = true;
        } else if r.file.is_empty() {
            out.classes = family.named(&names, tree.files());
            if out.classes.is_empty() {
                out.made = Some((names.join("."), Vec::new()));
            }
        } else if !file.is_empty() && !look(&file, &names) {
            out.made = Some((names.join("."), file.to_vec()));
        }
        return out;
    }
    // JUnit XML: `tests.test_m.TestA`, the module and the class in one.
    let mut said = class_parts(r.within);
    // A script that runs itself does not say which it is.
    let itself = said.first() == Some(&"__main__");
    if itself {
        said.remove(0);
    }
    let mut first: Option<(Vec<usize>, usize)> = None;
    for n in (1..=said.len()).rev().filter(|_| !itself) {
        let mut of: Vec<usize> = tree.modules_meant(&said[..n]).to_vec();
        // The file is that of the function: of the class that has it.
        if of.iter().any(|f| file.contains(f)) {
            of.retain(|f| file.contains(f));
        }
        if of.is_empty() {
            continue;
        }
        if look(&of, &said[n..]) {
            return out;
        }
        first.get_or_insert((of, n));
    }
    if let Some((of, n)) = first {
        out.several = of.len() > 1;
        out.made = Some((said[n..].join("."), of));
        return out;
    }
    let Some(last) = said.last() else {
        out.bare = !itself || r.file.is_empty();
        return out;
    };
    if !file.is_empty() && look(&file, &[last]) {
        return out;
    }
    if itself {
        out.classes = family.named(&said, tree.files());
    }
    // One of a module that the project does not have is not another of its
    // name; one that nothing declares can be made anywhere.
    if out.classes.is_empty() && family.called(last).is_empty() {
        out.made = Some((said.join("."), file.to_vec()));
    }
    out
}

/// The same for a class of the other languages.
fn by_name(r: &Seen<'_>, tree: &Tree<'_>, family: &Family, group: Group) -> Said {
    let mut out = Said::default();
    let within = plain_classes(r.within, if group == Group::Ruby { "" } else { ".cs" });
    let said = class_parts(&within);
    if said.is_empty() {
        out.bare = true;
        return out;
    }
    let files = tree.meant(r.file, true);
    out.classes = family.named(&said, tree.files());
    if out.classes.is_empty() {
        // Surefire can write the name that a class is displayed by.
        let shown = r.within.last().map(|w| squeeze(w));
        out.classes = family.displayed(&shown.unwrap_or_default());
    }
    if out.classes.is_empty() {
        // One in a class that the named one extends: `HeirTest$Refunds`.
        out.classes = member_of(&said, tree, family);
    }
    let is_there = |p: &Parts| p.iter().any(|&c| files.contains(&family.all[c].file));
    if out.classes.iter().any(is_there) {
        out.classes.retain(is_there);
    }
    if out.classes.is_empty() {
        out.made = Some((said.join("."), files.to_vec()));
    }
    out
}

/// A class that another has its tests from.
pub(super) struct Extended<'a> {
    pub file: &'a str,
    pub scope: &'a [String],
    /// It runs again for each of its arguments.
    pub again: bool,
}

/// The classes that `said` can be when the class around the last one has it
/// from another.
fn member_of(said: &[&str], tree: &Tree<'_>, family: &Family) -> Vec<Parts> {
    let Some((last, around)) = said.split_last() else {
        return Vec::new();
    };
    let outer = family.named(around, tree.files());
    outer.iter().flat_map(|o| family.member(o, last)).collect()
}

/// What can have made a result called `name`.
fn makers(
    said: &Said,
    name: &str,
    group: Group,
    family: &Family,
    modules: Option<&Modules>,
) -> Vec<Place> {
    let class = |c: usize| Place::Class(group as u8, c);
    let mut out: BTreeSet<Place> = BTreeSet::new();
    if said.bare {
        let functions = modules.map_or(&[][..], |m| m.functions_called(name));
        out.extend(functions.iter().map(|&f| Place::Function(f)));
        out.extend(family.owners(name).iter().map(|&c| class(c)));
        return out.into_iter().collect();
    }
    if let Some(modules) = modules {
        for &f in &said.modules {
            let of = modules.functions(f, name, family);
            out.extend(of.into_iter().map(Place::Function));
        }
    }
    for c in &said.classes {
        let mut of = family.definers(c, name);
        if of.is_empty() {
            of = family.inside(c, name);
        }
        out.extend(of.into_iter().map(class));
    }
    let Some((made, files)) = &said.made else {
        return out.into_iter().collect();
    };
    // A class that is made when the tests run: `parameterized_class` calls
    // those of `TestA` `TestA_0`.
    if group == Group::Compiled && made.contains('.') {
        return Vec::new();
    }
    if let Some(modules) = modules {
        let all: Vec<Parts> = files
            .iter()
            .flat_map(|&f| modules.collected(f, family))
            .collect();
        // The longest name that it can be made of.
        let long = |c: &Parts| {
            let own = family.all[c[0]].name();
            made.starts_with(own).then_some(own.len())
        };
        let most = all.iter().filter_map(long).max();
        let of = all.iter().filter(|c| most.is_none() || long(c) == most);
        for c in of {
            out.extend(family.definers(c, name).into_iter().map(class));
        }
    }
    if out.is_empty() {
        out.extend(family.owners(name).iter().map(|&c| class(c)));
    }
    out.into_iter().collect()
}

impl Tree<'_> {
    /// The tests in classes or modules that `r` can be of, where the project
    /// is known, and what `r` names. None in a class or module that is
    /// declared: it is of a test that is not in the list.
    pub(super) fn of_classes(
        &self,
        r: &Seen<'_>,
        keys: &super::Keys,
        placed: &Placed,
        tests: &[TestCase],
    ) -> Option<(Fit, Named)> {
        let root = self.root?;
        let names: BTreeSet<&(Group, String)> = keys
            .iter()
            .filter_map(|k| placed.names.get(k))
            .flatten()
            .collect();
        let mut out: Option<(Fit, Named)> = None;
        let mut at = names.iter().peekable();
        while let Some((group, _)) = at.peek() {
            let group = *group;
            let lang = match group {
                Group::Python => Language::Python,
                Group::Compiled => Language::Java,
                Group::Ruby => Language::Ruby,
            };
            let family = self.classes.of(lang, root, self.files())?;
            let modules =
                (group == Group::Python).then(|| &self.classes.python(root, self.files()).1);
            let said = match modules {
                Some(modules) => python(r, self, family, modules),
                None => by_name(r, self, family, group),
            };
            let mut own: BTreeSet<usize> = BTreeSet::new();
            let mut heir = true;
            // What made it, and those among them that are not in the list.
            let mut all: BTreeSet<Place> = BTreeSet::new();
            let mut others = false;
            while let Some((_, name)) = at.next_if(|(g, _)| *g == group) {
                let by_name = is_called(r, name, group, false);
                for place in makers(&said, name, group, family, modules) {
                    let of = placed.at.get(&(place, name.clone()));
                    let of = of.into_iter().flatten().copied().filter(|&t| {
                        let many = tests[t].kind == TestKind::Parameterised;
                        let titles = tests[t].titles.iter().map(|s| squeeze(s));
                        is_called(r, name, group, many)
                            || super::is_titled(&squeeze(r.name), titles)
                    });
                    let before = own.len();
                    own.extend(of);
                    let found = own.len() > before;
                    if found || by_name {
                        all.insert(place);
                        others |= !found;
                    }
                    if found {
                        heir &= said.is_from_another(place, family);
                    }
                }
            }
            if own.is_empty() {
                // It is of a class that has no test in the list.
                if said.named() == Named::Declared {
                    let fit = Fit {
                        explained: !all.is_empty(),
                        ..Fit::default()
                    };
                    out.get_or_insert((fit, Named::Declared));
                }
                continue;
            }
            let weak = (others || (all.len() > 1)).then_some(if said.several {
                SEVERAL_FILES
            } else {
                SEVERAL_CLASSES
            });
            let fit = Fit {
                tests: own,
                weak,
                heir,
                guess: false,
                ..Fit::default()
            };
            match &mut out {
                Some((before, _)) if !before.tests.is_empty() => {
                    before.tests.extend(fit.tests);
                    before.weak = before.weak.or(Some(SEVERAL_CLASSES));
                }
                _ => out = Some((fit, said.named())),
            }
        }
        out
    }

    /// The classes that the one of a result has its tests from, itself among
    /// them.
    pub(super) fn extended_by(
        &self,
        file: &str,
        within: &[String],
        lang: Option<Language>,
    ) -> Vec<Extended<'_>> {
        let Some(((group, lang), root)) = group_of(lang).zip(self.root) else {
            return Vec::new();
        };
        let Some(family) = self.classes.of(lang, root, self.files()) else {
            return Vec::new();
        };
        let r = Seen {
            name: "",
            file,
            within,
            suites: &[],
            line: None,
            outcome: super::Outcome::Passed,
            times: 1,
            of: None,
            as_suite: false,
            both: false,
        };
        let named = by_name(&r, self, family, group).classes;
        let all = named.iter().flatten().flat_map(|&c| family.with_bases(c));
        all.map(|c| Extended {
            file: &self.files()[family.all[c].file],
            scope: family.all[c].scope(),
            again: family.all[c].again,
        })
        .collect()
    }
}
