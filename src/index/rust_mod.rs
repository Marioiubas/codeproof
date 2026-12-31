//! Rust `mod` / `use` resolution for the symbol index (v0.37).
//!
//! A Rust file belongs to a module only through the `mod` declarations
//! that lead to it from a crate root (`src/lib.rs`, `src/main.rs`,
//! `src/bin/*.rs`, `tests/`, `examples/` and `benches/` targets beside a
//! `Cargo.toml`, and any target a `Cargo.toml` places by `path`). The index
//! rebuilds that tree: `mod foo;` names
//! `foo.rs` or `foo/mod.rs` beside a crate root or `mod.rs`, under
//! `<stem>/` beside any other file, or the file of its `#[path]`.
//!
//! `use` paths are then resolved from the file's module: `crate::`,
//! `self::`, `super::`, a child module, or another library of the
//! repository named in its `Cargo.toml` (only when exactly one package has
//! that name). Grouped imports (`use a::{b, c as d}`), `self` in a group,
//! globs and re-exports (`pub use`) are followed. Inline modules
//! (`mod tests { use super::*; }`) are folded into their file's module.
//!
//! The index abstains on what it cannot see: a `mod` whose file is missing
//! (a `cfg`-gated platform module, generated code), two candidate files, a
//! `mod` inside an inline module, a workspace crate name two packages
//! share, and any path from a file that no crate root reaches. Macros are
//! never expanded, so whatever a macro defines or calls stays unknown.

use super::cache::Probes;
use super::{Abstention, FileSymbols, Import, ImportKind, IndexInput, LanguageStats, line_of};
use crate::analyzer::node_text;
use crate::language::Has;
use crate::walk::Links;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tree_sitter::Node;

/// A `mod name;` declaration (with no body).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RustModDecl {
    pub name: String,
    pub line: usize,
    /// The `#[path = "..."]` attribute, if any.
    #[serde(default)]
    pub path: Option<String>,
    /// Declared inside an inline module (`mod a { mod b; }`): not
    /// followed.
    #[serde(default)]
    pub nested: bool,
    /// Under a `#[cfg]` that does not hold in any build of the tests.
    #[serde(default)]
    pub left_out: bool,
}

/// Macros of the standard library that neither assert nor call helpers.
pub(crate) const INERT_MACROS: &[&str] = &[
    "println",
    "print",
    "eprintln",
    "eprint",
    "format",
    "format_args",
    "write",
    "writeln",
    "vec",
    "concat",
    "stringify",
    "matches",
    "include_str",
    "include_bytes",
    "env",
    "option_env",
    "line",
    "file",
    "column",
    "module_path",
    "cfg",
];

/// Crates outside the repository whatever it contains.
const STD_CRATES: &[&str] = &["std", "core", "alloc", "proc_macro", "test"];

fn bind(binds: &mut BTreeMap<String, usize>, name: &str) {
    super::bind(binds, name)
}

/// How many named inline modules enclose `n`.
fn inline_depth<'t>(n: Node<'t>, fam: &Links<'t>) -> usize {
    fam.inherited(crate::walk::fact::RUST_MOD_DEPTH, n, 0, |p, v| {
        v + u32::from(p.kind() == "mod_item" && p.child_by_field_name("name").is_some())
    }) as usize
}

/// The attributes written directly before `n`.
fn preceding_attrs<'t>(n: Node<'t>, fam: &Links<'t>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut p = fam.prev_named_sibling(n);
    while let Some(x) = p {
        match x.kind() {
            "attribute_item" | "inner_attribute_item" => {
                out.push(node_text(x, source).to_string());
            }
            "line_comment" | "block_comment" => {}
            _ => break,
        }
        p = fam.prev_named_sibling(x);
    }
    out
}

/// True for a free function: not a method of an `impl` or `trait`.
fn is_free_fn<'t>(n: Node<'t>, fam: &Links<'t>) -> bool {
    // The nearest of these ancestors decides.
    fam.inherited(crate::walk::fact::RUST_FREE_FN, n, 1, |p, v| {
        match p.kind() {
            "impl_item" | "trait_item" | "function_item" | "closure_expression" => 0,
            "source_file" => 1,
            _ => v,
        }
    }) == 1
}

fn compact(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The name of the imports that bring in the macros of a module or a crate.
pub(crate) const MACRO_USE: &str = "#[macro_use]";

fn macros_of(spec: &str, attrs: &[String], n: Node<'_>) -> Option<Import> {
    let used = attrs.iter().any(|a| a.contains("macro_use"));
    used.then(|| Import {
        local: MACRO_USE.into(),
        spec: spec.into(),
        kind: ImportKind::Module,
        line: line_of(n),
    })
}

/// Reads one node of a Rust file into `s`.
pub(super) fn rust_node<'t>(
    n: Node<'t>,
    fam: &Links<'t>,
    source: &str,
    s: &mut FileSymbols,
    binds: &mut BTreeMap<String, usize>,
) {
    match n.kind() {
        "function_item" => {
            if let Some(name) = n.child_by_field_name("name")
                && is_free_fn(n, fam)
            {
                let name = node_text(name, source).trim().to_string();
                bind(binds, &name);
                if let Some(body) = n.child_by_field_name("body") {
                    let sites = call_sites(body, source);
                    if !sites.is_empty() {
                        s.call_sites.entry(name.clone()).or_default().extend(sites);
                    }
                }
                s.defined.insert(name);
            }
        }
        "let_declaration" => {
            if let Some(p) = n.child_by_field_name("pattern") {
                bind_pattern(p, source, binds);
            }
        }
        "parameter" | "closure_parameters" => {
            let target = n.child_by_field_name("pattern").unwrap_or(n);
            bind_pattern(target, source, binds);
        }
        "mod_item" => {
            let Some(name) = n.child_by_field_name("name") else {
                return;
            };
            let name = node_text(name, source).trim().to_string();
            let attrs = preceding_attrs(n, fam, source);
            let macros = macros_of(&format!("self::{name}"), &attrs, n);
            s.imports.extend(macros);
            if n.child_by_field_name("body").is_some() {
                s.inline_mods.insert(name);
                return;
            }
            let path = attrs.iter().find_map(|a| {
                let inner = a.trim_start_matches("#[").trim_end_matches(']').trim();
                let rest = inner.strip_prefix("path")?.trim_start().strip_prefix('=')?;
                Some(super::unquote(rest))
            });
            s.rust_mods.push(RustModDecl {
                name,
                line: line_of(n),
                path,
                nested: inline_depth(n, fam) > 0,
                left_out: crate::language::rust_builds(&attrs) == [Has::No; 2],
            });
        }
        // `extern crate test_support as checks;`, `extern crate self as shop;`
        "extern_crate_declaration" => {
            let name = n.child_by_field_name("name");
            let name = name.map_or("", |name| node_text(name, source).trim());
            let local = n.child_by_field_name("alias");
            let local = local.map_or(name, |a| node_text(a, source).trim());
            let spec = if name == "self" { "crate" } else { name };
            let attrs = preceding_attrs(n, fam, source);
            s.imports.extend(macros_of(spec, &attrs, n));
            s.imports.push(Import {
                local: local.to_string(),
                spec: spec.to_string(),
                kind: ImportKind::Module,
                line: line_of(n),
            });
        }
        "use_declaration" => {
            if let Some(arg) = n.child_by_field_name("argument") {
                let depth = inline_depth(n, fam);
                let mut out = Vec::new();
                use_tree(arg, source, "", &mut out);
                for (path, local, kind) in out {
                    let spec = lift_supers(&path, depth);
                    s.imports.push(Import {
                        local,
                        spec,
                        kind,
                        line: line_of(n),
                    });
                }
            }
        }
        _ => {}
    }
}

/// Binds every identifier of a pattern (`x`, `(a, b)`, `S { a, b: c }`).
fn bind_pattern(pattern: Node<'_>, source: &str, binds: &mut BTreeMap<String, usize>) {
    // A heap stack, children pushed last-first: document order, no
    // recursion however deep the pattern nests.
    let mut stack = vec![pattern];
    let mut kids = Vec::new();
    while let Some(n) = stack.pop() {
        match n.kind() {
            "identifier" => bind(binds, node_text(n, source)),
            "scoped_identifier" | "type_identifier" | "field_identifier" => {}
            _ => {
                let mut w = n.walk();
                kids.clear();
                kids.extend(n.named_children(&mut w).filter(|c| {
                    !matches!(
                        c.kind(),
                        "type_identifier" | "primitive_type" | "reference_type"
                    )
                }));
                stack.extend(kids.iter().rev());
            }
        }
    }
}

/// `super::` segments that climb out of the inline modules a `use` sits
/// in stay in its file, whose module the inline modules are folded into.
fn lift_supers(path: &str, depth: usize) -> String {
    let mut segs: Vec<&str> = path.split("::").filter(|s| !s.is_empty()).collect();
    let mut lifted = false;
    let mut left = depth;
    while left > 0 && segs.first() == Some(&"super") {
        segs.remove(0);
        left -= 1;
        lifted = true;
    }
    if lifted && segs.first() != Some(&"self") {
        segs.insert(0, "self");
    }
    segs.join("::")
}

fn join(prefix: &str, path: &str) -> String {
    match (prefix.is_empty(), path.is_empty()) {
        (true, _) => path.to_string(),
        (_, true) => prefix.to_string(),
        _ => format!("{prefix}::{path}"),
    }
}

/// Flattens a use tree into `(path, local name, kind)`, in document order.
fn use_tree(
    tree: Node<'_>,
    source: &str,
    prefix: &str,
    out: &mut Vec<(String, String, ImportKind)>,
) {
    // A heap stack of (node, prefix), children pushed last-first: nested
    // groups (`a::{b::{c::{…}}}`) cost heap, not call stack.
    let mut stack: Vec<(Node<'_>, std::rc::Rc<str>)> = vec![(tree, prefix.into())];
    while let Some((n, prefix)) = stack.pop() {
        use_tree_at(n, source, &prefix, out, &mut stack);
    }
}

/// One node of a use tree: a leaf is written to `out`, a group's members
/// are pushed on `stack` to visit next.
fn use_tree_at<'t>(
    n: Node<'t>,
    source: &str,
    prefix: &std::rc::Rc<str>,
    out: &mut Vec<(String, String, ImportKind)>,
    stack: &mut Vec<(Node<'t>, std::rc::Rc<str>)>,
) {
    match n.kind() {
        "use_list" => {
            let mut w = n.walk();
            let members: Vec<Node<'t>> = n.named_children(&mut w).collect();
            stack.extend(members.into_iter().rev().map(|c| (c, prefix.clone())));
        }
        "scoped_use_list" => {
            let path = n
                .child_by_field_name("path")
                .map(|p| compact(node_text(p, source)))
                .unwrap_or_default();
            if let Some(list) = n.child_by_field_name("list") {
                stack.push((list, join(prefix, &path).into()));
            }
        }
        "use_wildcard" => {
            let text = compact(node_text(n, source));
            let path = text.trim_end_matches('*').trim_end_matches("::");
            out.push((join(prefix, path), "*".into(), ImportKind::Star));
        }
        "use_as_clause" => {
            let (Some(p), Some(a)) = (
                n.child_by_field_name("path"),
                n.child_by_field_name("alias"),
            ) else {
                return;
            };
            let path = compact(node_text(p, source));
            let alias = node_text(a, source).trim().to_string();
            leaf(join(prefix, &path), alias, out);
        }
        "self" => {
            // `use a::b::{self}`: the module `a::b` itself, as `b`.
            if let Some(last) = prefix.rsplit("::").next().filter(|l| !l.is_empty()) {
                out.push((prefix.to_string(), last.to_string(), ImportKind::Module));
            }
        }
        "identifier" | "scoped_identifier" | "crate" | "super" | "metavariable" => {
            let path = compact(node_text(n, source));
            let local = path.rsplit("::").next().unwrap_or(&path).to_string();
            leaf(join(prefix, &path), local, out);
        }
        _ => {}
    }
}

fn leaf(path: String, local: String, out: &mut Vec<(String, String, ImportKind)>) {
    // `{self as x}` in a group.
    if let Some(module) = path.strip_suffix("::self") {
        out.push((module.to_string(), local, ImportKind::Module));
        return;
    }
    let last = path.rsplit("::").next().unwrap_or(&path).to_string();
    out.push((path, local, ImportKind::Name(last)));
}

/// What a function calls: callees as written (`helper`, `checks::helper`,
/// `self.check`), and macros other than the standard library's inert ones
/// (`my_assert!`).
fn call_sites(body: Node<'_>, source: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut stack = vec![body];
    while let Some(n) = stack.pop() {
        match n.kind() {
            "call_expression" => {
                if let Some(f) = n.child_by_field_name("function") {
                    out.insert(compact(node_text(f, source)));
                }
            }
            "macro_invocation" => {
                if let Some(m) = n.child_by_field_name("macro") {
                    let name = compact(node_text(m, source));
                    if !INERT_MACROS.contains(&name.as_str()) {
                        out.insert(format!("{name}!"));
                    }
                }
            }
            // A closure or nested function is not this function's body.
            "function_item" => continue,
            _ => {}
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    out
}

/// The repository's Rust module tree.
#[derive(Default)]
pub(super) struct RustTree {
    /// File → module id (`<root file>` or `<root file>::a::b`).
    ids: BTreeMap<String, String>,
    /// (module id, child name) → the child's module id, or why not.
    children: BTreeMap<(String, String), Result<String, &'static str>>,
    /// (file, child name) → how often there is a `mod` of that name, and each
    /// file that it may mean: more than one where it is written twice, under
    /// conditions. `None` where one of them is not known.
    beneath: BTreeMap<(String, String), Beneath>,
    /// Library crate name → its root module id, `None` when two packages
    /// share the name.
    crates: BTreeMap<String, Option<String>>,
    /// Module id → the inline modules its files declare.
    inline: BTreeMap<String, BTreeSet<String>>,
    /// The directory of a `Cargo.toml` → the libraries it depends on, by the
    /// names the code calls them.
    dependencies: BTreeMap<String, BTreeSet<String>>,
    /// The same for the dependencies with a `path`: the directory of each, or
    /// `None` for one outside the repository.
    beside: BTreeMap<String, Beside>,
    /// The directory of a package → the file at the top of its library.
    tops: BTreeMap<String, String>,
    /// The file at the top of each crate, and whether that is a library.
    roots: BTreeMap<String, bool>,
}

type Beneath = (usize, Option<Vec<String>>);
type Beside = BTreeMap<String, Option<String>>;

/// Which files the `mod` declarations of each Rust file name.
#[derive(Debug, Default)]
pub(crate) struct RustFiles {
    /// By file and by the name of the module, how often it is written, and all
    /// that it may be; `None` where that is not known.
    pub children: BTreeMap<String, BTreeMap<String, Beneath>>,
    /// The libraries of the repository, by the name of the crate.
    pub crates: BTreeMap<String, Option<String>>,
    /// The directory of each `Cargo.toml` → the dependencies it has by a
    /// `path`, by the names the code calls them, which may be other names than
    /// those of the crates. `None` where the library was not read.
    pub beside: BTreeMap<String, BTreeMap<String, Option<String>>>,
    /// The file at the top of each crate, and whether that is a library: what
    /// others link has been built without `test`.
    pub roots: BTreeMap<String, bool>,
}

/// What a Rust `use` or `mod` binds.
pub(super) type Bound = (String, ImportKind, Vec<String>);

fn parent_dir(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(d, _)| d)
}

fn file_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

fn in_dir(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// The package directory of a crate root, if `rel` is one; `with_manifest`
/// tells whether that directory has a `Cargo.toml`.
fn crate_root_package(rel: &str, with_manifest: &dyn Fn(&str) -> bool) -> Option<String> {
    let dir = parent_dir(rel);
    let name = file_name(rel);
    let dir_name = file_name(dir);
    let up = parent_dir(dir);
    // `src/lib.rs`, `src/main.rs`.
    if dir_name == "src" && matches!(name, "lib.rs" | "main.rs") {
        return Some(up.to_string());
    }
    // `src/bin/x.rs`, `src/bin/x/main.rs`.
    if dir_name == "bin" && file_name(up) == "src" {
        return Some(parent_dir(up).to_string());
    }
    if name == "main.rs" && file_name(parent_dir(up)) == "bin" {
        let src = parent_dir(parent_dir(up));
        if file_name(src) == "src" {
            return Some(parent_dir(src).to_string());
        }
    }
    // `tests/x.rs`, `examples/x.rs`, `benches/x.rs` (and `x/main.rs`)
    // beside a `Cargo.toml`.
    for (target_dir, pkg) in [(dir, up), (up, parent_dir(up))] {
        if matches!(file_name(target_dir), "tests" | "examples" | "benches")
            && (target_dir == dir || name == "main.rs")
            && with_manifest(pkg)
        {
            return Some(pkg.to_string());
        }
    }
    if name == "build.rs" && with_manifest(dir) {
        return Some(dir.to_string());
    }
    None
}

/// The target files a `Cargo.toml` names explicitly, each with whether it
/// is the library.
fn target_paths(manifest: &str) -> Vec<(String, bool)> {
    let Ok(v) = toml::from_str::<toml::Value>(manifest) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(p) = v
        .get("lib")
        .and_then(|l| l.get("path"))
        .and_then(|p| p.as_str())
    {
        out.push((p.to_string(), true));
    }
    for kind in ["bin", "test", "example", "bench"] {
        for t in v.get(kind).and_then(|b| b.as_array()).into_iter().flatten() {
            if let Some(p) = t.get("path").and_then(|p| p.as_str()) {
                out.push((p.to_string(), false));
            }
        }
    }
    out
}

/// The libraries among the dependencies of a `Cargo.toml`, of any kind and for
/// any target: with a `path`, or a `[patch]` that has one, a dependency is code
/// of the project's, whatever it is called here. `shared` is what the
/// workspace declares for `workspace = true`; what it does not have is none.
fn dependencies(manifest: &toml::Value, shared: &Workspace) -> BTreeSet<String> {
    declared(manifest)
        .filter(|(name, of)| match of.get("workspace") {
            Some(_) => shared.libraries.contains(*name),
            None => is_library(name, of, &shared.patched),
        })
        .map(|(name, _)| name.replace('-', "_"))
        .collect()
}

fn declared(manifest: &toml::Value) -> impl Iterator<Item = (&String, &toml::Value)> {
    let targets = manifest.get("target").and_then(|t| t.as_table());
    std::iter::once(manifest)
        .chain(targets.into_iter().flat_map(|t| t.values()))
        .flat_map(|of| {
            ["dependencies", "dev-dependencies", "dev_dependencies"]
                .into_iter()
                .filter_map(|kind| of.get(kind)?.as_table())
        })
        .flatten()
}

/// The others: where the code of each is, for the `Cargo.toml` of `dir`.
fn beside(manifest: &toml::Value, dir: &str, shared: &Workspace) -> Beside {
    declared(manifest)
        .filter_map(|(name, of)| {
            let at = match of.get("workspace") {
                Some(_) => shared.beside.get(name).cloned()?,
                None => place(name, of, dir, &shared.patched)?,
            };
            Some((name.replace('-', "_"), at))
        })
        .collect()
}

/// Whether a dependency is taken from elsewhere than the project.
fn is_library(name: &str, of: &toml::Value, patched: &Beside) -> bool {
    place(name, of, "", patched).is_none()
}

/// The directory of a dependency that a `path` or a `[patch]` leads to.
fn place(name: &str, of: &toml::Value, dir: &str, patched: &Beside) -> Option<Option<String>> {
    let text = |key: &str| of.get(key).and_then(|p| p.as_str());
    match text("path") {
        Some(path) => Some(super::normalize(&in_dir(dir, path))),
        None => patched.get(text("package").unwrap_or(name)).cloned(),
    }
}

/// What the `Cargo.toml` of a workspace says of dependencies.
#[derive(Default)]
struct Workspace {
    libraries: BTreeSet<String>,
    beside: Beside,
    /// The packages that a `[patch]` takes from a directory.
    patched: Beside,
}

impl Workspace {
    /// `None` for a manifest that is not the root of one.
    fn read(manifest: &toml::Value, dir: &str) -> Option<Self> {
        let patches = manifest.get("patch").and_then(|p| p.as_table());
        let shared = manifest.get("workspace");
        if patches.is_none() && shared.is_none() {
            return None;
        }
        let patched: Beside = (patches.into_iter())
            .flat_map(|p| p.values().filter_map(|of| of.as_table()))
            .flatten()
            .filter_map(|(name, of)| {
                let package = of.get("package").and_then(|p| p.as_str());
                let at = place(name, of, dir, &Beside::new())?;
                Some((package.unwrap_or(name).to_string(), at))
            })
            .collect();
        let all = shared.and_then(|w| w.get("dependencies")?.as_table());
        let libraries = (all.into_iter().flatten())
            .filter(|(name, of)| is_library(name, of, &patched))
            .map(|(name, _)| name.clone())
            .collect();
        let beside = (all.into_iter().flatten())
            .filter_map(|(name, of)| Some((name.clone(), place(name, of, dir, &patched)?)))
            .collect();
        Some(Self {
            libraries,
            beside,
            patched,
        })
    }
}

/// The library crate name a `Cargo.toml` declares.
fn lib_name(manifest: &str) -> Option<String> {
    let v: toml::Value = toml::from_str(manifest).ok()?;
    let name = v
        .get("lib")
        .and_then(|l| l.get("name"))
        .or_else(|| v.get("package").and_then(|p| p.get("name")))?
        .as_str()?;
    Some(name.replace('-', "_"))
}

impl RustTree {
    pub(super) fn build(inputs: &[IndexInput<'_>], probes: &Probes) -> Self {
        let mut t = RustTree::default();
        let rust: BTreeMap<&str, &IndexInput<'_>> = inputs
            .iter()
            .filter(|i| i.language == crate::language::Language::Rust)
            .map(|i| (i.rel_path, i))
            .collect();
        if rust.is_empty() {
            return t;
        }
        let root_of = |input: &IndexInput<'_>| -> Option<std::path::PathBuf> {
            let depth = input.rel_path.split('/').count();
            input.abs_path.ancestors().nth(depth).map(Path::to_path_buf)
        };
        let Some(repo) = rust.values().next().and_then(|i| root_of(i)) else {
            return t;
        };
        let manifests: std::cell::RefCell<BTreeMap<String, Option<String>>> = Default::default();
        let manifest = |pkg: &str| -> Option<String> {
            if let Some(m) = manifests.borrow().get(pkg) {
                return m.clone();
            }
            let path = if pkg.is_empty() {
                repo.join("Cargo.toml")
            } else {
                repo.join(pkg).join("Cargo.toml")
            };
            let m = probes.read(&path);
            manifests.borrow_mut().insert(pkg.to_string(), m.clone());
            m
        };
        let with_manifest = |pkg: &str| manifest(pkg).is_some();
        // Crate roots: libraries first, so a file two roots declare (a
        // `mod` in both `lib.rs` and `main.rs`) belongs to the library.
        // (root file, package directory, is the library)
        let mut roots: Vec<(String, String, bool)> = rust
            .keys()
            .filter_map(|rel| {
                let pkg = crate_root_package(rel, &with_manifest)?;
                Some((rel.to_string(), pkg, file_name(rel) == "lib.rs"))
            })
            .collect();
        // Targets a `Cargo.toml` places elsewhere (`[[bin]] path =
        // "crates/core/main.rs"`), in any directory above a Rust file.
        let mut dirs: BTreeSet<&str> = BTreeSet::new();
        for rel in rust.keys() {
            let mut d = parent_dir(rel);
            while dirs.insert(d) && !d.is_empty() {
                d = parent_dir(d);
            }
        }
        // The workspace of each directory; those above it come first.
        let (mut shared, none) = (BTreeMap::<&str, Workspace>::new(), Workspace::default());
        for d in dirs {
            let Some(m) = manifest(d) else { continue };
            if let Ok(m) = toml::from_str::<toml::Value>(&m) {
                if let Some(own) = Workspace::read(&m, d) {
                    shared.insert(d, own);
                }
                let mut at = d;
                let around = loop {
                    match shared.get(at) {
                        Some(found) => break found,
                        None if at.is_empty() => break &none,
                        None => at = parent_dir(at),
                    }
                };
                t.dependencies
                    .insert(d.to_string(), dependencies(&m, around));
                t.beside.insert(d.to_string(), beside(&m, d, around));
            }
            for (path, is_lib) in target_paths(&m) {
                let Some(rel) = super::normalize(&in_dir(d, &path)) else {
                    continue;
                };
                if rust.contains_key(rel.as_str()) && !roots.iter().any(|(r, _, _)| *r == rel) {
                    roots.push((rel, d.to_string(), is_lib));
                }
            }
        }
        roots.sort_by_key(|(rel, _, is_lib)| (!*is_lib, rel.clone()));
        let mut queue: Vec<(String, String)> = Vec::new();
        for (rel, pkg, is_lib) in &roots {
            let rel = rel.as_str();
            t.roots.insert(rel.to_string(), *is_lib);
            if *is_lib {
                t.tops.insert(pkg.clone(), rel.to_string());
                let name = manifest(pkg)
                    .and_then(|m| lib_name(&m))
                    .or_else(|| (!pkg.is_empty()).then(|| file_name(pkg).replace('-', "_")));
                if let Some(name) = name {
                    let e = t.crates.entry(name).or_insert(Some(rel.to_string()));
                    if e.as_deref() != Some(rel) {
                        *e = None;
                    }
                }
            }
            t.ids.insert(rel.to_string(), rel.to_string());
            queue.push((rel.to_string(), rel.to_string()));
        }
        // Breadth-first over `mod` declarations, in a fixed order.
        let mut head = 0;
        while head < queue.len() {
            let (rel, id) = queue[head].clone();
            head += 1;
            let Some(input) = rust.get(rel.as_str()) else {
                continue;
            };
            t.inline
                .entry(id.clone())
                .or_default()
                .extend(input.symbols.inline_mods.iter().cloned());
            let name = file_name(&rel);
            let dir = parent_dir(&rel);
            let is_root = t.ids.get(&rel) == Some(&rel);
            let child_dir = if is_root || name == "mod.rs" {
                dir.to_string()
            } else {
                in_dir(dir, name.trim_end_matches(".rs"))
            };
            let mods = &input.symbols.rust_mods;
            let there = mods.iter().filter(|m| !m.left_out);
            let there: BTreeSet<&str> = there.map(|m| m.name.as_str()).collect();
            for m in mods {
                let key = (id.clone(), m.name.clone());
                let found: Result<String, &'static str> = if m.nested {
                    Err("module declared inside an inline module")
                } else if let Some(p) = &m.path {
                    super::normalize(&in_dir(dir, p))
                        .filter(|c| rust.contains_key(c.as_str()))
                        .ok_or("#[path] module file is not scanned")
                } else {
                    let a = in_dir(&child_dir, &format!("{}.rs", m.name));
                    let b = in_dir(&child_dir, &format!("{}/mod.rs", m.name));
                    match (rust.contains_key(a.as_str()), rust.contains_key(b.as_str())) {
                        (true, true) => Err("two files for one module"),
                        (true, false) => Ok(a),
                        (false, true) => Ok(b),
                        (false, false) => Err("module file missing (cfg-gated or generated)"),
                    }
                };
                let known = (t.beneath.entry((rel.clone(), m.name.clone())))
                    .or_insert_with(|| (0, Some(Vec::new())));
                known.0 += 1;
                match (&found, known.1.as_mut()) {
                    // One that the build leaves out is none where another has
                    // its name.
                    _ if m.left_out && there.contains(m.name.as_str()) => {}
                    (Ok(file), Some(all)) if !all.contains(file) => all.push(file.clone()),
                    (Err(_), _) => known.1 = None,
                    _ => {}
                }
                let child = found.map(|file| match t.ids.get(&file) {
                    // Already reached from another root: the same module.
                    Some(existing) => existing.clone(),
                    None => {
                        let cid = format!("{id}::{}", m.name);
                        t.ids.insert(file.clone(), cid.clone());
                        queue.push((file, cid.clone()));
                        cid
                    }
                });
                t.children.entry(key).or_insert(child);
            }
        }
        t
    }

    /// The tree by files.
    pub(super) fn files(&self) -> RustFiles {
        let of: BTreeMap<&str, &str> = self
            .ids
            .iter()
            .map(|(file, id)| (id.as_str(), file.as_str()))
            .collect();
        let mut out = RustFiles {
            roots: self.roots.clone(),
            ..RustFiles::default()
        };
        for (name, root) in &self.crates {
            let root = root.as_deref().and_then(|r| of.get(r));
            out.crates
                .insert(name.clone(), root.map(|r| (*r).to_string()));
        }
        for (dir, all) in &self.beside {
            let top = |at: &Option<String>| self.tops.get(at.as_deref()?).cloned();
            let all = all.iter().map(|(name, at)| (name.clone(), top(at)));
            out.beside.insert(dir.clone(), all.collect());
        }
        for ((file, name), child) in &self.beneath {
            let all = out.children.entry(file.clone()).or_default();
            all.insert(name.clone(), child.clone());
        }
        out
    }

    /// The module of a Rust file, if a crate root reaches it.
    pub(super) fn module_of(&self, rel_path: &str) -> Option<&String> {
        self.ids.get(rel_path)
    }

    /// What a file calls the crates that its package depends on and that are
    /// not the project's own, and the functions it imports from them that are
    /// named as assertions: `use serde_test::{self as st, assert_tokens};`.
    pub(super) fn libraries(&self, input: &IndexInput<'_>) -> (BTreeSet<String>, Vec<String>) {
        let mut dir = parent_dir(input.rel_path);
        let all = loop {
            match self.dependencies.get(dir) {
                Some(all) => break all,
                None if dir.is_empty() => return Default::default(),
                None => dir = parent_dir(dir),
            }
        };
        let own = |name: &str| {
            let symbols = input.symbols;
            self.crates.contains_key(name)
                || symbols.rust_mods.iter().any(|m| m.name == name)
                || symbols.inline_mods.contains(name)
                || symbols.rebound.contains(name)
        };
        let mut crates: BTreeSet<String> = all.iter().filter(|c| !own(c)).cloned().collect();
        let mut asserting = Vec::new();
        let mut more = Vec::new();
        for i in &input.symbols.imports {
            let mut path = i.spec.split("::").filter(|s| !s.is_empty());
            let from = path.next().is_some_and(|first| crates.contains(first));
            if !from || matches!(i.kind, ImportKind::Star) || own(&i.local) {
                continue;
            }
            match path.last() {
                Some(last) if last.starts_with("assert_") => asserting.push(i.local.clone()),
                _ => {}
            }
            more.push(i.local.clone());
        }
        crates.extend(more);
        (crates, asserting)
    }

    fn child(&self, id: &str, name: &str) -> Option<&Result<String, &'static str>> {
        self.children.get(&(id.to_string(), name.to_string()))
    }

    fn is_inline(&self, id: &str, name: &str) -> bool {
        self.inline.get(id).is_some_and(|s| s.contains(name))
    }

    fn parent(id: &str) -> Option<&str> {
        id.rsplit_once("::").map(|(p, _)| p)
    }

    /// Resolves the file's `mod` declarations and `use` imports into
    /// bindings, counting them in `st`.
    pub(super) fn resolve_file(
        &self,
        input: &IndexInput<'_>,
        st: &mut LanguageStats,
        abst: &mut Vec<Abstention>,
        out: &mut Vec<Bound>,
    ) {
        let me = self.module_of(input.rel_path);
        st.imports += input.symbols.rust_mods.len() + input.symbols.imports.len();
        let mut resolved = 0usize;
        let mut external = 0usize;
        let mut abstained = 0usize;
        let mut abstain = |line: usize, import: &str, reason: &str| {
            abstained += 1;
            abst.push(Abstention {
                file: input.rel_path.to_string(),
                line,
                import: crate::term::sanitize(import),
                reason: reason.to_string(),
            });
        };
        for m in &input.symbols.rust_mods {
            match me.and_then(|id| self.child(id, &m.name)) {
                Some(Ok(cid)) => {
                    resolved += 1;
                    out.push((m.name.clone(), ImportKind::Module, vec![cid.clone()]));
                }
                Some(Err(reason)) => abstain(m.line, &format!("mod {}", m.name), reason),
                None => abstain(
                    m.line,
                    &format!("mod {}", m.name),
                    "file is in no crate module tree",
                ),
            }
        }
        for imp in &input.symbols.imports {
            match self.resolve_use(me.map(String::as_str), input.symbols, imp) {
                Use::Bind(local, kind, id) => {
                    resolved += 1;
                    // A glob of the file's own module adds nothing.
                    if !(kind == ImportKind::Star && Some(&id) == me) {
                        out.push((local, kind, vec![id]));
                    }
                }
                Use::Dep(id) => {
                    resolved += 1;
                    out.push((String::new(), ImportKind::Dynamic, vec![id]));
                }
                Use::External => external += 1,
                Use::Abstain(reason) => abstain(imp.line, &imp.spec, reason),
            }
        }
        st.resolved += resolved;
        st.external += external;
        st.abstained += abstained;
    }

    fn resolve_use(&self, me: Option<&str>, symbols: &FileSymbols, imp: &Import) -> Use {
        let segs: Vec<&str> = imp.spec.split("::").filter(|s| !s.is_empty()).collect();
        let Some(first) = segs.first().copied() else {
            return Use::External;
        };
        let local_root = matches!(first, "crate" | "self" | "super");
        let declares = |name: &str| {
            symbols.rust_mods.iter().any(|m| m.name == name) || symbols.inline_mods.contains(name)
        };
        let (mut cur, rest): (String, &[&str]) = match me {
            None if local_root || declares(first) => {
                return Use::Abstain("file is in no crate module tree");
            }
            None => match self.crates.get(first) {
                Some(Some(root)) => (root.clone(), &segs[1..]),
                Some(None) => return Use::Abstain("ambiguous workspace crate"),
                None => return Use::External,
            },
            Some(me) => {
                if first == "crate" {
                    (me.split("::").next().unwrap_or(me).to_string(), &segs[1..])
                } else if local_root || declares(first) || self.child(me, first).is_some() {
                    // `self::`, `super::`, or a child module of this one.
                    (me.to_string(), &segs[..])
                } else if STD_CRATES.contains(&first) {
                    return Use::External;
                } else {
                    match self.crates.get(first) {
                        Some(Some(root)) => (root.clone(), &segs[1..]),
                        Some(None) => return Use::Abstain("ambiguous workspace crate"),
                        None => return Use::External,
                    }
                }
            }
        };
        let (walk, last) = match (&imp.kind, rest.split_last()) {
            // `use a::b::*` and `use a::b::{self}`: every segment is a module.
            (ImportKind::Star | ImportKind::Module, _) => (rest, None),
            (_, Some((last, init))) => (init, Some(*last)),
            // `use other_crate;`: the crate root itself.
            (_, None) => {
                return Use::Bind(imp.local.clone(), ImportKind::Module, cur);
            }
        };
        for seg in walk {
            match *seg {
                "self" => {}
                "super" => match Self::parent(&cur) {
                    Some(p) => cur = p.to_string(),
                    None => return Use::Abstain("super above the crate root"),
                },
                s => match self.child(&cur, s) {
                    Some(Ok(c)) => cur = c.clone(),
                    Some(Err(reason)) => return Use::Abstain(reason),
                    None if self.is_inline(&cur, s) => {}
                    // A type or enum in the path (`Enum::Variant`): the
                    // module is a dependency, but nothing is bound.
                    None => return Use::Dep(cur),
                },
            }
        }
        let Some(last) = last else {
            return Use::Bind(imp.local.clone(), imp.kind.clone(), cur);
        };
        match last {
            "self" => Use::Bind(imp.local.clone(), ImportKind::Module, cur),
            "super" => match Self::parent(&cur) {
                Some(p) => Use::Bind(imp.local.clone(), ImportKind::Module, p.to_string()),
                None => Use::Abstain("super above the crate root"),
            },
            s => match self.child(&cur, s) {
                Some(Ok(c)) => Use::Bind(imp.local.clone(), ImportKind::Module, c.clone()),
                Some(Err(reason)) => Use::Abstain(reason),
                // An inline module is folded into its file's module.
                None if self.is_inline(&cur, s) => {
                    Use::Bind(imp.local.clone(), ImportKind::Module, cur)
                }
                None => Use::Bind(imp.local.clone(), ImportKind::Name(s.to_string()), cur),
            },
        }
    }
}

enum Use {
    Bind(String, ImportKind, String),
    Dep(String),
    External,
    Abstain(&'static str),
}
