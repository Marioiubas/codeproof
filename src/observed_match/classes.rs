//! Which class a result names, and which one declares the test that ran in it.
//!
//! The rule: the class is followed from the one that the result names, and
//! each step goes to the one class that the source means there: by its import,
//! its package or a name that the project has once. All classes of the project
//! count, with a test in the list or not. When a step can go to several
//! classes, or a class that no test in the list stands in can have made the
//! result, it credits nobody.

mod compiled;
mod python;
mod ruby;

use super::squeeze;
use crate::language::Language;
use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

pub(super) use python::{Modules, dotted};

/// A class that a source file declares, or a part of one: Ruby opens a class
/// again, and C# has partial ones.
#[derive(Default, Debug)]
pub(super) struct Class {
    /// Its file, by its place in the list of files.
    pub file: usize,
    /// Its package or namespace, the classes around it and its own name.
    pub path: Vec<String>,
    /// The methods it declares, and what else has a name in it.
    pub own: HashSet<String>,
    /// The name that it is displayed by.
    pub shown: Option<String>,
    /// It runs once for each of its arguments: `@ParameterizedClass`.
    pub again: bool,
    /// One of several declarations of the same class.
    pub part: bool,
    /// What stands for the functions of a Kotlin file outside any class.
    pub facade: bool,
}

impl Class {
    pub fn name(&self) -> &str {
        self.path.last().map_or("", String::as_str)
    }

    /// What a test in it has as its scope.
    pub fn scope(&self) -> &[String] {
        &self.path[..self.path.len() - usize::from(self.facade)]
    }
}

/// The declarations of one class.
pub(super) type Parts = Vec<usize>;

/// What a class extends: for each step the classes that it can go to. None
/// is one of a library.
type Steps = Vec<Vec<Parts>>;

/// What a class has its members from, the nearest first.
struct Order {
    classes: Vec<usize>,
    /// Each step goes to one class: the first that has a member is meant.
    sure: bool,
}

/// The classes of the languages that can extend each other's.
#[derive(Default)]
pub(super) struct Family {
    pub all: Vec<Class>,
    steps: Vec<Steps>,
    by_name: HashMap<String, Vec<usize>>,
    by_place: HashMap<(usize, Vec<String>), Vec<usize>>,
    orders: RefCell<HashMap<usize, Rc<Order>>>,
    /// Those that declare a member of a name.
    owners: OnceCell<HashMap<String, Vec<usize>>>,
    shown: OnceCell<HashMap<String, Vec<usize>>>,
}

/// So many classes are looked through for a member at most.
const FAR: usize = 1000;

impl Family {
    fn new(all: Vec<Class>) -> Self {
        let mut out = Self::default();
        for (i, c) in all.iter().enumerate() {
            out.by_name.entry(c.name().to_string()).or_default().push(i);
            let place = (c.file, c.scope().to_vec());
            out.by_place.entry(place).or_default().push(i);
        }
        out.all = all;
        out
    }

    /// The classes of a name.
    pub fn called(&self, name: &str) -> &[usize] {
        self.by_name.get(name).map_or(&[], Vec::as_slice)
    }

    /// The declarations that a test of `file` in `scope` can stand in.
    pub fn at(&self, file: usize, scope: &[String]) -> &[usize] {
        let place = (file, scope.to_vec());
        self.by_place.get(&place).map_or(&[], Vec::as_slice)
    }

    /// Puts the declarations of each class together.
    fn as_classes(&self, all: Vec<usize>) -> Vec<Parts> {
        let mut out: Vec<Parts> = Vec::new();
        for i in all {
            let c = &self.all[i];
            let same = out.iter_mut().find(|p| {
                let o = &self.all[p[0]];
                c.part && o.part && o.path == c.path
            });
            match same {
                Some(p) => p.push(i),
                None => out.push(vec![i]),
            }
        }
        out
    }

    fn order(&self, class: usize) -> Rc<Order> {
        if let Some(known) = self.orders.borrow().get(&class) {
            return known.clone();
        }
        // The bases from the last to the first, each after its own: backwards
        // that is the order in which Python looks, and one in which a class
        // comes before an interface and a module before the superclass.
        let mut out = Vec::new();
        let mut sure = true;
        let mut done: HashSet<usize> = HashSet::new();
        let mut open = vec![(class, false)];
        while let Some((of, seen)) = open.pop() {
            if seen {
                out.push(of);
                continue;
            }
            if done.len() >= FAR {
                sure = false;
                break;
            }
            if !done.insert(of) {
                continue;
            }
            open.push((of, true));
            for step in &self.steps[of] {
                sure &= step.len() <= 1;
                open.extend(step.iter().flatten().map(|&b| (b, false)));
            }
        }
        if done.len() >= FAR {
            // What is left was not looked at in order.
            out = done.into_iter().collect();
            out.sort_unstable();
        } else {
            out.reverse();
        }
        let out = Rc::new(Order { classes: out, sure });
        self.orders.borrow_mut().insert(class, out.clone());
        out
    }

    /// The class and those that it extends.
    pub fn with_bases(&self, class: usize) -> Vec<usize> {
        self.order(class).classes.clone()
    }

    /// The declarations that `class` can have the member `name` from.
    pub fn definers(&self, class: &[usize], name: &str) -> Vec<usize> {
        let has = |&&c: &&usize| self.all[c].own.contains(name);
        let own: Vec<usize> = class.iter().filter(has).copied().collect();
        if !own.is_empty() {
            return own;
        }
        let mut out: Vec<usize> = Vec::new();
        for &part in class {
            let order = self.order(part);
            let mut from = order.classes.iter().filter(has).copied();
            if order.sure {
                // Those that share a name with the first are the same class.
                let first = from.next();
                let same = |c: &usize| {
                    first.is_some_and(|f| {
                        let (f, c) = (&self.all[f], &self.all[*c]);
                        f.part && c.part && f.path == c.path
                    })
                };
                let more: Vec<usize> = from.filter(same).collect();
                out.extend(first);
                out.extend(more);
            } else {
                out.extend(from);
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The classes called `name` in `class`, or in one that it extends.
    pub fn member(&self, class: &[usize], name: &str) -> Vec<Parts> {
        let of = self.definers(class, name).into_iter().flat_map(|c| {
            let c = &self.all[c];
            let path = [c.scope(), &[name.to_string()]].concat();
            self.at(c.file, &path).to_vec()
        });
        self.as_classes(of.collect())
    }

    /// The declarations below `class` in its file that have `name`: a report
    /// can give the class around the one of the test.
    pub fn inside(&self, class: &[usize], name: &str) -> Vec<usize> {
        let of = self.owners(name).iter().copied();
        of.filter(|&o| {
            class.iter().any(|&c| {
                let (o, c) = (&self.all[o], &self.all[c]);
                o.file == c.file && o.path.len() > c.path.len() && o.path.starts_with(&c.path)
            })
        })
        .collect()
    }

    /// Every declaration of a member `name`.
    pub fn owners(&self, name: &str) -> &[usize] {
        let all = self.owners.get_or_init(|| {
            let mut out: HashMap<String, Vec<usize>> = HashMap::new();
            for (i, c) in self.all.iter().enumerate() {
                for m in &c.own {
                    out.entry(m.clone()).or_default().push(i);
                }
            }
            out
        });
        all.get(name).map_or(&[], Vec::as_slice)
    }

    /// Whether this class, or one that it extends, runs again for each of its
    /// arguments.
    pub fn runs_again(&self, class: usize) -> bool {
        self.order(class).classes.iter().any(|&c| self.all[c].again)
    }

    /// The classes that `said`, the parts of a name in a result, can be:
    /// packages and classes from the outermost on. It may leave out what is
    /// around a class, and a class that declares no package is meant by the
    /// directories of its file. One of another package is another class.
    pub fn named(&self, said: &[&str], files: &[String]) -> Vec<Parts> {
        let Some(last) = said.last() else {
            return Vec::new();
        };
        let all = self.called(last).iter().copied().filter_map(|c| {
            let class = &self.all[c];
            let own = class.path.iter().rev().zip(said.iter().rev());
            let common = own.take_while(|(a, b)| a == *b).count();
            let left = &said[..said.len() - common];
            let below = || {
                let mut dirs = super::parts(&files[class.file]);
                dirs.pop();
                dirs.ends_with(left)
            };
            let is = left.is_empty() || (common == class.path.len() && (common > 1 || below()));
            is.then_some((common, class.path.len(), c))
        });
        let all: Vec<(usize, usize, usize)> = all.collect();
        let most = all.iter().map(|(common, ..)| *common).max().unwrap_or(0);
        // A name with its package is whole, where a class has just that.
        let whole = said.len() > 1 && all.iter().any(|(n, len, _)| (*n, *len) == (most, most));
        let of = all
            .into_iter()
            .filter(|(n, len, _)| *n == most && (!whole || *len == most));
        self.as_classes(of.map(|(.., c)| c).collect())
    }

    /// The classes that are displayed by a name.
    pub fn displayed(&self, name: &str) -> Vec<Parts> {
        let all = self.shown.get_or_init(|| {
            let mut out: HashMap<String, Vec<usize>> = HashMap::new();
            for (i, c) in self.all.iter().enumerate() {
                if let Some(shown) = &c.shown {
                    out.entry(shown.clone()).or_default().push(i);
                }
            }
            out
        });
        self.as_classes(all.get(name).cloned().unwrap_or_default())
    }
}

/// The families, each read when a result asks for it.
#[derive(Default)]
pub(super) struct Classes {
    python: OnceCell<(Family, Modules)>,
    compiled: OnceCell<Family>,
    ruby: OnceCell<Family>,
}

impl Classes {
    pub fn python(&self, root: &Path, files: &[String]) -> &(Family, Modules) {
        self.python.get_or_init(|| python::read(root, files))
    }

    /// The classes that tests of `lang` stand in.
    pub fn of(&self, lang: Language, root: &Path, files: &[String]) -> Option<&Family> {
        Some(match lang {
            Language::Python => &self.python(root, files).0,
            Language::Java | Language::Kotlin | Language::CSharp => {
                self.compiled.get_or_init(|| compiled::read(root, files))
            }
            Language::Ruby => self.ruby.get_or_init(|| ruby::read(root, files)),
            _ => return None,
        })
    }
}

/// The files of these languages, and what they hold.
fn texts<'f>(
    root: &'f Path,
    files: &'f [String],
    langs: &'f [Language],
) -> impl Iterator<Item = (usize, Language, String)> + 'f {
    files.iter().enumerate().filter_map(move |(i, f)| {
        let lang = Language::from_path(Path::new(f)).filter(|l| langs.contains(l))?;
        Some((i, lang, super::places::read(root, f)?))
    })
}

fn plain(name: &str) -> String {
    squeeze(name)
}
