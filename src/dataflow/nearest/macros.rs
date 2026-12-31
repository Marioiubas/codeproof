//! Rust: where a path leads, and which macro a name stands for.
//!
//! A macro is looked up as the language does it: in the scopes around it and
//! what `#[macro_use]` brings in there, by a path, and by the imports of the
//! module it is in. One of the project's is then a helper like any other: what
//! it expands to is judged as the body of a function is
//! ([`crate::dataflow::helpers`]), with all that calls. What leads to a crate
//! outside the project, or is the language's own, keeps the credit of its
//! name. So does what leads into the project and is not found, and what may
//! check something in a way that is not seen; the report then says that this
//! is not known ([`Verdict::guess`]). Which arm a call takes is not looked at:
//! where one can fail and another cannot, that is not known either. Nor is that
//! a macro uses those of the file it is called in.

use super::*;
use crate::dataflow::helpers::{GIVEN, rust_assertion_macro};
use crate::index::rust_mod::{INERT_MACROS, MACRO_USE};

/// The other macros that every file has, besides the inert ones.
const OF_STD: &str = "assert assert_eq assert_ne debug_assert debug_assert_eq debug_assert_ne \
     panic unreachable todo unimplemented dbg include compile_error thread_local";

/// Where a path leads, by modules, or a name, by definitions.
#[derive(Clone)]
pub(super) enum Lead<T> {
    In(Vec<T>),
    /// To a crate that is not the project's, or to the language's own.
    Out,
    Unknown,
}

type Means = Lead<DefRef>;

/// More than a few of one name are not told apart: each of a thousand calls
/// would have a list of a thousand.
fn few(all: impl Iterator<Item = DefRef>) -> Means {
    let all: Vec<DefRef> = all.take(NAMESAKES + 1).collect();
    match all.len() <= NAMESAKES {
        true => Lead::In(all),
        false => Lead::Unknown,
    }
}

/// What several places say together: what is found in one is known.
fn together<T: Ord>(all: impl Iterator<Item = Lead<T>>) -> Option<Lead<T>> {
    all.reduce(|a, b| match (a, b) {
        (Lead::In(mut a), Lead::In(b)) => {
            a.extend(b);
            a.sort_unstable();
            a.dedup();
            Lead::In(a)
        }
        (Lead::In(a), _) | (_, Lead::In(a)) => Lead::In(a),
        (Lead::Out, Lead::Out) => Lead::Out,
        _ => Lead::Unknown,
    })
}

impl<'a> Engine<'a> {
    /// The module that a path names where it is written, as the language finds
    /// it: from the crate's root (`crate::`), from the module it is in
    /// (`self::`, `super::`), from one that is declared or imported around it,
    /// and only then from another crate: a module called `itertools` comes
    /// before the dependency of that name. More than one where several test
    /// binaries have a `mod` for one file. `of` is the import whose own path
    /// this is, which it does not bind: `pub use itertools;`.
    pub(super) fn lead(
        &self,
        at: Place,
        path: &str,
        hops: usize,
        of: Option<&'a Import>,
    ) -> Lead<Place> {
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
    ) -> Option<Lead<Place>> {
        let imports = |name: &str| {
            let all = self.imports[file as usize].get(name);
            let all = all.into_iter().flatten().take(NAMESAKES);
            all.filter(move |i| !of.is_some_and(|of| std::ptr::eq(of, **i)))
        };
        let named = together(imports(name).map(|i| self.lead((file, 0), &i.spec, hops, Some(i))));
        if named.is_some() {
            return named;
        }
        // `use shop::*;`
        for i in imports("*") {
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
    fn crate_of(&self, file: u32, name: &str) -> Lead<Place> {
        let file = &self.files[file as usize];
        let mut dir = directory(file.path);
        let std = matches!(name, "std" | "core" | "alloc");
        let beside = loop {
            match file.modules.beside.get(dir) {
                Some(all) => break all.get(name),
                None if dir.is_empty() && (std || file.modules.crates.contains_key(name)) => {
                    break None;
                }
                // No `Cargo.toml` that can be read says what is one.
                None if dir.is_empty() => return Lead::Unknown,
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
    pub(super) fn macros(&self, at: Place, callee: &'a str) -> Means {
        if let Some(known) = self.macros.borrow().get(&(at, callee)) {
            return known.clone();
        }
        self.left.set(MOST_MODULES);
        let name = callee.trim_end_matches('!');
        let found = match name.rsplit_once("::") {
            Some((path, name)) => match self.lead(at, path, MODULES, None) {
                Lead::In(of) => self.macro_in(&of, name, MODULES),
                Lead::Out => Some(Lead::Out),
                Lead::Unknown => None,
            },
            None => self.named_macro(at, name, MODULES).or_else(|| {
                let std = OF_STD.split(' ').any(|of| of == name) || INERT_MACROS.contains(&name);
                std.then_some(Lead::Out)
            }),
        };
        let found = found.unwrap_or(Lead::Unknown);
        (self.macros.borrow_mut()).insert((at, callee), found.clone());
        found
    }

    fn named_macro(&self, at: Place, name: &str, hops: usize) -> Option<Means> {
        let hops = hops.checked_sub(1)?;
        let callee = format!("{name}!");
        if let Some(found) = self.outward(at).find_map(|s| self.own_macro(s, &callee)) {
            return Some(found);
        }
        // The files that have a `mod` for this one see theirs before that.
        let (mut open, mut seen) = (vec![at.0], HashSet::from([at.0]));
        let mut written = Vec::new();
        while let Some(f) = open.pop().filter(|_| seen.len() <= NAMESAKES) {
            match self.written((f, 0), &callee, hops) {
                Some(found) => written.push(found),
                None => {
                    let around = self.around.get(&f).into_iter().flatten();
                    open.extend(around.filter(|a| seen.insert(**a)));
                }
            }
        }
        let imported = self.macro_by_import(at, name, hops);
        together(written.into_iter().chain(imported))
    }

    fn own_macro(&self, at: Place, callee: &str) -> Option<Means> {
        let ids = self.scope(at).names.get(callee)?;
        Some(few(ids.iter().map(|d| (at.0, *d))))
    }

    /// The macro that is written in a module, or in one there with
    /// `#[macro_use]`; of a crate with that, one it exports.
    fn written(&self, at: Place, callee: &str, hops: usize) -> Option<Means> {
        let hops = hops.checked_sub(1)?;
        let used = self.imports[at.0 as usize].get(MACRO_USE);
        let used = used.into_iter().flatten().take(NAMESAKES);
        self.own_macro(at, callee).or_else(|| {
            together(
                used.filter_map(|i| match self.lead((at.0, 0), &i.spec, hops, Some(i)) {
                    Lead::In(of) if i.spec.starts_with("self::") => {
                        let all = of.into_iter().filter(|m| *m != at);
                        together(all.filter_map(|m| self.written(m, callee, hops)))
                    }
                    Lead::In(of) => self.macro_in(&of, callee.trim_end_matches('!'), hops),
                    Lead::Out => Some(Lead::Out),
                    Lead::Unknown => None,
                }),
            )
        })
    }

    /// The macro `name` of a module: `#[macro_export]` puts one at the top of
    /// its crate, and `pub use` anywhere. `None` where none is seen.
    fn macro_in(&self, of: &[Place], name: &str, hops: usize) -> Option<Means> {
        let callee = format!("{name}!");
        let own = |m: &Place| {
            let exported = self.exported_macros.get(&(m.0, callee.as_str()));
            if let Some(all) = exported.filter(|_| m.1 == 0) {
                return Some(few(all.iter().copied()));
            }
            (self.own_macro(*m, &callee)).or_else(|| self.macro_by_import(*m, name, hops))
        };
        together(of.iter().filter_map(own))
    }

    /// The imports of a file by the scope of each, `None` where that is not
    /// known, and by the name they give, in their order.
    fn imports_by_scope(&self, file: u32) -> Rc<ByScope<'a>> {
        if let Some(known) = self.by_scope.borrow().get(&file) {
            return known.clone();
        }
        let f = &self.files[file as usize];
        let mut out = ByScope::new();
        for (i, imp) in f.imports.iter().enumerate() {
            let scope = f.defs.uses.get(&imp.line).copied();
            let of = out.entry((scope, &*imp.local)).or_default();
            of.push((i, imp));
        }
        let out = Rc::new(out);
        self.by_scope.borrow_mut().insert(file, out.clone());
        out
    }

    /// The macro that the `use` of a module brings in, or that of a function
    /// in it: what those of another module of the file say is not known there.
    fn macro_by_import(&self, at: Place, name: &str, hops: usize) -> Option<Means> {
        let (hops, left) = hops.checked_sub(1).zip(self.left.get().checked_sub(1))?;
        self.left.set(left);
        let mut seen = Vec::new();
        for s in self.outward(at) {
            seen.push(s.1);
            if self.scope(s).kind == Kind::Module {
                break;
            }
        }
        let all = self.imports_by_scope(at.0);
        let imports = |name: &str| {
            let scopes = seen.iter().map(|s| Some(*s)).chain([None]);
            let of = scopes.filter_map(|s| all.get(&(s, name)));
            let mut of: Vec<_> = of.flat_map(|of| of.iter().take(NAMESAKES)).collect();
            of.sort_unstable_by_key(|(i, _)| *i);
            let of = of.into_iter().map(|(_, i)| *i).take(NAMESAKES);
            of.collect::<Vec<&'a Import>>()
        };
        let of = |i: &'a Import, path: &str, name: &str| {
            Some(match self.lead((at.0, 0), path, hops, Some(i)) {
                Lead::In(mut of) => {
                    of.retain(|m| *m != at || path.len() < i.spec.len());
                    return self.macro_in(&of, name, hops);
                }
                Lead::Out => Lead::Out,
                Lead::Unknown => return None,
            })
        };
        let named = imports(name).into_iter().filter_map(|i| {
            let ImportKind::Name(n) = &i.kind else {
                return None;
            };
            let found = match i.spec.rsplit_once("::") {
                Some((path, _)) => of(i, path, n),
                // `pub(crate) use assert_paid;`, below its definition.
                None => self.named_macro(at, n, hops),
            };
            Some(found.unwrap_or(Lead::Unknown))
        });
        together(named).or_else(|| {
            together(
                imports("*")
                    .into_iter()
                    .filter_map(|i| of(i, &i.spec, name)),
            )
        })
    }

    /// Whether a macro is one of the code under test that is not named as an
    /// assertion: that it asserts as it goes is no check of the test's.
    pub(super) fn is_tested_macro(&self, d: DefRef) -> bool {
        self.is_product(d) && !is_named(self.called[d.0 as usize][d.1 as usize])
    }

    /// Whether nothing is known of what a macro, or what one calls, names:
    /// that is one of the project's that was not found, or what it was given.
    pub(super) fn is_lost(&self, from: From, callee: &'a str) -> bool {
        if callee.ends_with('!') {
            return matches!(self.macros(from.at, callee), Lead::Unknown);
        }
        let name = last_segment(callee);
        let own = self.functions.contains(name)
            || callee.starts_with("crate::") && name.starts_with(char::is_lowercase)
            || name.starts_with(GIVEN)
            || callee.starts_with(['(', '<']);
        own && self.resolve(from, callee, ANY, STEPS * 2).defs.is_empty()
    }
}

/// Whether a macro or a function is named as an assertion.
pub(super) fn is_named(callee: &str) -> bool {
    rust_assertion_macro(last_segment(callee.trim_end_matches('!')))
}
