//! Rust: where a path leads, and what a macro checks.
//!
//! The rule for macros is the one for functions: a name is resolved as the
//! language does it, and what it leads to decides. A definition of the project
//! is judged by its body, with all that calls, in whatever crate or module it
//! stands. What leads to a crate outside the project keeps the credit of its
//! name. Of what leads into the project and is not found there, and of a body
//! that is not followed to its end, the report says that this is not known
//! ([`Verdict::guess`]).

use super::*;
use crate::dataflow::helpers::rust_assertion_macro;
use crate::index::rust_mod::INERT_MACROS;

/// The other macros that every file has, besides the inert ones.
const OF_STD: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "panic",
    "unreachable",
    "todo",
    "unimplemented",
    "dbg",
    "include",
    "compile_error",
    "thread_local",
];

/// Where a path of Rust's leads.
pub(super) enum Lead {
    In(Vec<Place>),
    /// To a crate that is not the project's.
    Out,
    Unknown,
}

/// The definitions of the project that a name may stand for.
#[derive(Clone)]
pub(super) enum Means {
    In(Vec<DefRef>),
    Out,
    Unknown,
}

/// All that several imports or modules say together.
fn together(all: impl Iterator<Item = Means>) -> Option<Means> {
    all.reduce(|a, b| match (a, b) {
        (Means::In(mut a), Means::In(b)) => {
            a.extend(b);
            a.sort_unstable();
            a.dedup();
            Means::In(a)
        }
        (Means::Out, Means::Out) => Means::Out,
        _ => Means::Unknown,
    })
}

/// More than a few of one name are not told apart: each of a thousand calls
/// would have a list of a thousand.
fn few(all: &[DefRef]) -> Means {
    match all.len() <= NAMESAKES {
        true => Means::In(all.to_vec()),
        false => Means::Unknown,
    }
}

fn few_of(file: u32, ids: &[u32]) -> Means {
    let all = ids.iter().take(NAMESAKES + 1).map(|d| (file, *d));
    few(&all.collect::<Vec<_>>())
}

fn is_std(name: &str) -> bool {
    OF_STD.contains(&name) || INERT_MACROS.contains(&name)
}

impl<'a> Engine<'a> {
    /// The module that a path names where it is written, as the language finds
    /// it: from the crate's root (`crate::`), from the module it is in
    /// (`self::`, `super::`), from one that is declared or imported around it,
    /// and only then from another crate: a module called `itertools` comes
    /// before the dependency of that name. More than one where several test
    /// binaries have a `mod` for one file. `of` is the import whose own path
    /// this is, which it does not bind: `pub use itertools;`.
    pub(super) fn lead(&self, at: Place, path: &str, hops: usize, of: Option<&'a Import>) -> Lead {
        let Some((hops, left)) = hops.checked_sub(1).zip(self.left.get().checked_sub(1)) else {
            return Lead::Unknown;
        };
        self.left.set(left);
        let mut segments = path.split("::").filter(|s| !s.is_empty()).peekable();
        let Some(first) = segments.peek().copied() else {
            return Lead::Unknown;
        };
        let is_module = |s: &Place| matches!(self.scope(*s).kind, Kind::Module | Kind::File);
        let mut here: Vec<Place> = match first {
            "crate" => {
                segments.next();
                self.roots(at.0)
            }
            "self" | "super" => self.outward(at).find(is_module).into_iter().collect(),
            _ => {
                segments.next();
                // The nearest that has the name.
                let known = (!path.starts_with("::")).then(|| {
                    let declared = self.outward(at).find_map(|s| self.child_module(s, first));
                    match declared {
                        Some(found) => Some(found.map_or(Lead::Unknown, Lead::In)),
                        None => self.imported_module(at.0, first, hops, of),
                    }
                });
                match known
                    .flatten()
                    .unwrap_or_else(|| self.crate_of(at.0, first))
                {
                    Lead::In(found) => found,
                    other => return other,
                }
            }
        };
        for s in segments {
            let mut next: Vec<Place> = Vec::new();
            for m in here {
                match s {
                    "self" => next.push(m),
                    "super" if m.1 != 0 => {
                        let above = self.outward((m.0, self.scope(m).parent));
                        next.extend({ above }.find(is_module));
                    }
                    "super" => match self.around.get(&m.0) {
                        Some(around) if around.len() <= NAMESAKES => {
                            next.extend(around.iter().map(|f| (*f, 0)));
                        }
                        _ => return Lead::Unknown,
                    },
                    _ => match self.child_module(m, s) {
                        Some(Some(found)) => next.extend(found),
                        Some(None) => return Lead::Unknown,
                        // `pub use refunds as back;`
                        None => match self.imported_module(m.0, s, hops, None) {
                            Some(Lead::In(found)) => next.extend(found),
                            Some(other) => return other,
                            None => return Lead::Unknown,
                        },
                    },
                }
            }
            next.sort_unstable();
            next.dedup();
            here = next;
        }
        match here.is_empty() {
            true => Lead::Unknown,
            false => Lead::In(here),
        }
    }

    /// The module that the imports of a file bind to `name`: one of that name,
    /// or all of another module. `None` where none does.
    fn imported_module(
        &self,
        file: u32,
        name: &str,
        hops: usize,
        of: Option<&'a Import>,
    ) -> Option<Lead> {
        let imports = |name: &str| {
            let all = self.imports[file as usize].get(name);
            let all = all.into_iter().flatten().take(NAMESAKES);
            all.filter(move |i| !of.is_some_and(|of| std::ptr::eq(of, **i)))
        };
        let named = imports(name).map(|i| self.lead((file, 0), &i.spec, hops, Some(i)));
        let named = named.reduce(|a, b| match (a, b) {
            (Lead::In(a), Lead::In(b)) if a == b => Lead::In(a),
            (Lead::Out, Lead::Out) => Lead::Out,
            _ => Lead::Unknown,
        });
        if named.is_some() {
            return named;
        }
        // `use shop::*;`
        for i in imports("*").filter(|i| !is_of_type(&i.spec)) {
            let Lead::In(modules) = self.lead((file, 0), &i.spec, hops, Some(i)) else {
                continue;
            };
            for m in modules.into_iter().filter(|m| m.0 != file) {
                let declared = self.child_module(m, name);
                let found = match declared {
                    Some(found) => Some(found.map_or(Lead::Unknown, Lead::In)),
                    None => self.imported_module(m.0, name, hops, None),
                };
                if found.is_some() {
                    return found;
                }
            }
        }
        None
    }

    /// The crate that a file calls `name`: a dependency by the `path` that its
    /// `Cargo.toml` gives, which can have another name there, or a library of
    /// the repository.
    fn crate_of(&self, file: u32, name: &str) -> Lead {
        let file = &self.files[file as usize];
        let mut dir = directory(file.path);
        let beside = loop {
            match file.modules.beside.get(dir) {
                Some(all) => break all.get(name),
                None if dir.is_empty() => break None,
                None => dir = directory(dir),
            }
        };
        let Some(root) = beside.or_else(|| file.modules.crates.get(name)) else {
            return Lead::Out;
        };
        let root = root.as_deref().and_then(|r| self.by_path.get(r));
        root.map_or(Lead::Unknown, |r| Lead::In(vec![(*r, 0)]))
    }

    /// What `callee`, written with its `!`, may stand for at a place.
    pub(super) fn macros(&self, at: Place, callee: &str) -> Means {
        self.left.set(MOST_MODULES);
        let name = callee.trim_end_matches('!');
        if let Some((path, name)) = name.rsplit_once("::") {
            return match self.lead(at, path, MODULES, None) {
                Lead::In(of) => self.macro_in(&of, name, MODULES).unwrap_or(Means::Unknown),
                Lead::Out => Means::Out,
                Lead::Unknown => Means::Unknown,
            };
        }
        // What is written around it comes before what is imported.
        let own = self.outward(at);
        let own = { own }.find_map(|s| Some((s.0, self.scope(s).names.get(callee)?)));
        if let Some((file, ids)) = own {
            return few_of(file, ids);
        }
        let key = (at.0, callee.to_string());
        if let Some(known) = self.imported_macros.borrow().get(&key) {
            return known.clone();
        }
        let found = self.look_for_macro(at.0, name, callee);
        self.imported_macros.borrow_mut().insert(key, found.clone());
        found
    }

    fn look_for_macro(&self, file: u32, name: &str, callee: &str) -> Means {
        let named = self.macro_by_import(file, name, MODULES);
        if let Some(found) = named {
            return found;
        }
        // `#[macro_use] mod checks;`
        let group = self.files[file as usize].group.as_str();
        if let Some(all) = self.grouped_macros.get(&(group, callee)) {
            // Most files do not see what one of them calls `assert_eq`.
            return match is_std(name) {
                true => Means::Unknown,
                false => few(all),
            };
        }
        // `#[macro_use] extern crate checks;`, at the top of the crate.
        let mut out = is_std(name);
        for root in self.roots(file) {
            for i in &self.externs[root.0 as usize] {
                match self.lead(root, &i.spec, MODULES, Some(i)) {
                    Lead::In(of) => {
                        if let Some(found) = self.macro_in(&of, name, MODULES) {
                            return found;
                        }
                    }
                    Lead::Out => out = true,
                    Lead::Unknown => {}
                }
            }
        }
        let star = self.imports[file as usize].get("*").into_iter().flatten();
        out |=
            { star }.any(|i| matches!(self.lead((file, 0), &i.spec, MODULES, Some(i)), Lead::Out));
        match out {
            true => Means::Out,
            false => Means::Unknown,
        }
    }

    /// The macro `name` of a module: `#[macro_export]` puts one at the top of
    /// its crate, and `pub use` anywhere. `None` where none is seen.
    fn macro_in(&self, of: &[Place], name: &str, hops: usize) -> Option<Means> {
        let callee = format!("{name}!");
        let own = |m: &Place| {
            let exported = self.exported_macros.get(&(m.0, callee.as_str()));
            if let Some(all) = exported.filter(|_| m.1 == 0) {
                return Some(few(all));
            }
            if let Some(ids) = self.scope(*m).names.get(&callee) {
                return Some(few_of(m.0, ids));
            }
            self.macro_by_import(m.0, name, hops)
        };
        together(of.iter().filter_map(own))
    }

    fn macro_by_import(&self, file: u32, name: &str, hops: usize) -> Option<Means> {
        let (hops, left) = hops.checked_sub(1).zip(self.left.get().checked_sub(1))?;
        self.left.set(left);
        let imports = |name: &str| self.imports[file as usize].get(name).into_iter().flatten();
        let named = imports(name).take(NAMESAKES).filter_map(|i| {
            let ImportKind::Name(n) = &i.kind else {
                return None;
            };
            let Some((path, _)) = i.spec.rsplit_once("::") else {
                // `pub(crate) use assert_paid;`, below its definition.
                let group = self.files[file as usize].group.as_str();
                let callee = format!("{n}!");
                let all = self.grouped_macros.get(&(group, callee.as_str()));
                return Some(all.map_or(Means::Unknown, |all| few(all)));
            };
            Some(match self.lead((file, 0), path, hops, Some(i)) {
                Lead::In(of) => self.macro_in(&of, n, hops).unwrap_or(Means::Unknown),
                Lead::Out => Means::Out,
                Lead::Unknown => Means::Unknown,
            })
        });
        if let Some(found) = together(named) {
            return Some(found);
        }
        let stars = imports("*").take(NAMESAKES).filter_map(|i| {
            match self.lead((file, 0), &i.spec, hops, Some(i)) {
                Lead::In(of) => {
                    let of: Vec<Place> = of.into_iter().filter(|m| m.0 != file).collect();
                    self.macro_in(&of, name, hops)
                }
                _ => None,
            }
        });
        together(stars)
    }

    /// What a macro comes to, with all that it calls. That the code under test
    /// can panic is no check of the test's: there only what is named as an
    /// assertion counts, and what a macro so named calls in its own crate.
    pub(super) fn expanded(&self, first: DefRef, named: bool) -> Verdict {
        if let Some(known) = self.expansions.borrow().get(&(first, named)) {
            return known.clone();
        }
        let tested = |d: DefRef| !self.files[d.0 as usize].support && !self.def(d).for_tests;
        let home = (named && tested(first)).then(|| self.roots(first.0));
        let counts = |d: &DefRef| {
            !tested(*d)
                || is_named(self.called[d.0 as usize][d.1 as usize])
                || home.as_ref().is_some_and(|h| *h == self.roots(d.0))
        };
        let mut v = Verdict::default();
        let mut seen = HashSet::from([first]);
        let mut open = vec![first];
        while let Some(d) = open.pop() {
            let def = self.def(d);
            let Some(j) = def.judged.as_ref().filter(|_| seen.len() <= NAMESAKES) else {
                v.guess = true;
                continue;
            };
            let ways = j.ways.as_ref();
            v.asserts |= j.asserts;
            v.fails |= ways.is_none_or(|w| w.contains(BY_ITSELF));
            v.guess |= j.leaves || j.first.is_some() || !def.hands.is_empty();
            let ways = ways.into_iter().flatten().filter(|w| *w != BY_ITSELF);
            let calls = j.calls.iter().map(|(c, _)| c);
            let all: BTreeSet<&String> = calls.chain(ways).chain(&j.named).collect();
            let at = (d.0, def.scope);
            let is_macro = self.called[d.0 as usize][d.1 as usize].ends_with('!');
            for callee in all {
                let found = match callee.ends_with('!') {
                    true => self.macros(at, callee),
                    false => self.function(at, callee, is_macro),
                };
                match found {
                    Means::In(defs) => {
                        let new = defs.into_iter().filter(counts);
                        open.extend(new.filter(|d| seen.insert(*d)));
                    }
                    Means::Out => {
                        v.asserts |= j.named.contains(callee);
                        v.fails |= j.ways.as_ref().is_some_and(|w| w.contains(callee));
                    }
                    Means::Unknown => v.guess = true,
                }
            }
        }
        v.fails |= v.asserts;
        v.guess &= !v.asserts;
        self.expansions
            .borrow_mut()
            .insert((first, named), v.clone());
        v
    }

    /// Whether a macro is one of the code under test, in another file, and not
    /// named as an assertion: that it asserts as it goes is no check of the
    /// test's.
    pub(super) fn is_tested_macro(&self, at: Place, d: DefRef) -> bool {
        let name = self.called[d.0 as usize][d.1 as usize];
        d.0 != at.0 && self.is_product(d) && !is_named(name)
    }

    /// The function that a macro, or what one calls, names.
    fn function(&self, at: Place, callee: &'a str, by_macro: bool) -> Means {
        let from = From { at, me: None };
        let found = self.resolve(from, callee, ANY, STEPS * 2);
        if !found.defs.is_empty() {
            return Means::In(found.defs.to_vec());
        }
        // `Some(…)`, `Error::new(…)`, `rows.push(…)`
        let ours = |name: &str| name.starts_with(|c: char| c.is_lowercase() || c == '_');
        self.left.set(MOST_MODULES);
        let unknown = match callee.rsplit_once("::") {
            Some((path, _)) => match self.lead(at, path, MODULES, None) {
                Lead::In(of) => {
                    let name = last_segment(callee);
                    // `pub use other::fail;`
                    !of.iter().any(|m| {
                        let named = self.imports[m.0 as usize].get(name);
                        named.into_iter().flatten().any(|i| {
                            matches!(self.lead((m.0, 0), &i.spec, MODULES, Some(i)), Lead::Out)
                        })
                    })
                }
                Lead::Out => false,
                Lead::Unknown => path.starts_with("crate") || ours(path),
            },
            None => by_macro && !callee.contains('.') && ours(callee) && callee != "drop",
        };
        match unknown {
            true => Means::Unknown,
            false => Means::Out,
        }
    }

    /// Whether a path to a function named as an assertion leads into a module
    /// of the project that is not found: it may be called as a dependency is.
    pub(super) fn is_lost(&self, at: Place, callee: &str) -> bool {
        let Some((path, name)) = callee.rsplit_once("::") else {
            return false;
        };
        self.left.set(MOST_MODULES);
        self.family(at.0) == Family::Rust
            && name.starts_with("assert_")
            && path.starts_with(char::is_lowercase)
            && !is_of_type(path)
            && matches!(self.lead(at, path, MODULES, None), Lead::Unknown)
    }

    /// What a call of a macro comes to, if anything is known of it.
    pub(super) fn expansion(&self, at: Place, callee: &str) -> Option<Verdict> {
        let guess = Verdict {
            asserts: true,
            fails: true,
            guess: true,
            ..Verdict::default()
        };
        match self.macros(at, callee) {
            Means::In(all) => {
                let name = |d: &DefRef| self.called[d.0 as usize][d.1 as usize];
                let named = is_named(callee) || all.iter().any(|d| is_named(name(d)));
                if !named && all.iter().any(|d| self.is_tested_macro(at, *d)) {
                    return None;
                }
                let mut v = Verdict {
                    drops: (all.iter())
                        .all(|d| self.def(*d).judged.as_ref().is_some_and(|j| j.drops)),
                    ..Verdict::default()
                };
                for one in all.into_iter().map(|d| self.expanded(d, named)) {
                    v.asserts |= one.asserts;
                    v.fails |= one.fails;
                    v.guess |= one.guess;
                }
                match v.guess && !v.asserts {
                    true => named.then_some(guess),
                    false => Some(Verdict { guess: false, ..v }),
                }
            }
            // A file that is read on its own says nothing of the others.
            Means::Unknown if is_named(callee) && !self.files[at.0 as usize].path.is_empty() => {
                Some(guess)
            }
            _ => None,
        }
    }
}

/// Whether a macro or a function is named as an assertion.
pub(super) fn is_named(callee: &str) -> bool {
    rust_assertion_macro(last_segment(callee.trim_end_matches('!')))
}

/// `use Status::*;`: the variants of a type.
fn is_of_type(path: &str) -> bool {
    last_segment(path).starts_with(char::is_uppercase)
}
