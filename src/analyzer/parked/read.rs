//! What the functions of one file do before they can end, and which name
//! stands for which of them.

use super::{
    ANYTHING, Class, FIXTURE, GENERATES, Given, Group, MAX_BASES, MAX_CALLS, Own, Parked, Place,
    Read, Taken, To, WORDS, Way,
};
use crate::analyzer::{decl, node_text, ruby as rb};
use crate::language::Language;
use crate::walk::{Visit, preorder, preorder_with};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

/// What a file binds its names to, other than the functions and classes it
/// declares. A name that is any of these somewhere is not looked up.
#[derive(Default)]
struct Bound {
    /// Variables, parameters, and what is defined by a call (`let(:x)`).
    any: BTreeSet<String>,
    /// Python: those of the module itself.
    top: BTreeSet<String>,
    /// Attributes that are assigned: `self.need = …`.
    fields: BTreeSet<String>,
    /// Python: what a name is imported from, once and whatever happens. The
    /// module, and the name there unless it is the module itself.
    imports: BTreeMap<String, (String, Option<String>)>,
    /// JavaScript: what is imported, and what of it from the project.
    imported: BTreeSet<String>,
    from_project: BTreeSet<String>,
    playwright: bool,
    /// `from fixtures import *`.
    star: bool,
    /// Python: all that is imported by name, by module.
    takes: BTreeMap<String, Taken>,
    /// Python: another name for a class, once and whatever happens.
    also: BTreeSet<String>,
}

/// The class that `n`, an assignment of a Python file, may give another name:
/// `Base = compliance.PayTests`.
fn renamed<'s>(n: Node<'_>, source: &'s str) -> Option<(&'s str, &'s str)> {
    let left = n.child_by_field_name("left")?;
    let right = n.child_by_field_name("right")?;
    let class = node_text(right, source).trim();
    (left.kind() == "identifier"
        && matches!(right.kind(), "identifier" | "attribute")
        && super::bare(class).starts_with(|c: char| c.is_uppercase())
        && class
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.')))
    .then(|| (node_text(left, source).trim(), class))
}

/// The names in a pattern, a list of parameters or the like.
fn names_in(n: Node<'_>, source: &str, out: &mut BTreeSet<String>) {
    preorder(n, |c, _| match c.kind() {
        "identifier" | "shorthand_property_identifier_pattern" => {
            out.insert(node_text(c, source).trim().to_string());
            Visit::Skip
        }
        "attribute"
        | "subscript"
        | "member_expression"
        | "subscript_expression"
        | "type"
        | "type_annotation"
        | "call"
        | "call_expression"
        | "arrow_function"
        | "function_expression"
        | "func_literal"
        | "lambda"
        | "lambda_literal"
        | "lambda_expression"
        | "block"
        | "do_block"
        | "statement_block" => Visit::Skip,
        _ => Visit::Descend,
    });
}

impl Bound {
    fn of(language: Language, root: Node<'_>, source: &str) -> Self {
        let mut b = Self::default();
        // Whether what stands here is read whatever happens, and is the
        // file's own.
        preorder_with(root, (true, true, false), |n, &(sure, top, within)| {
            let kind = n.kind();
            let field = |f: &str| n.child_by_field_name(f);
            let text = |n: Node<'_>| node_text(n, source).trim();
            let take = |p: Option<Node<'_>>, b: &mut Self| {
                let Some(p) = p else { return };
                names_in(p, source, &mut b.any);
                if top {
                    names_in(p, source, &mut b.top);
                }
                // `self.need = …`
                if matches!(p.kind(), "attribute" | "member_expression")
                    && let Some(a) = p
                        .child_by_field_name("attribute")
                        .or_else(|| p.child_by_field_name("property"))
                {
                    b.fields.insert(text(a).to_string());
                }
            };
            match (language, kind) {
                (Language::Python, "assignment")
                    if sure
                        && top
                        && renamed(n, source).is_some_and(|(name, _)| {
                            b.top.insert(name.to_string());
                            b.also.insert(name.to_string())
                        }) => {}
                (
                    Language::Python,
                    "assignment" | "augmented_assignment" | "for_statement" | "for_in_clause",
                )
                | (Language::Ruby, "assignment" | "operator_assignment")
                | (Language::Go, "short_var_declaration" | "range_clause")
                | (
                    Language::JavaScript | Language::TypeScript | Language::Tsx,
                    "assignment_expression" | "for_in_statement",
                ) => take(field("left"), &mut b),
                (Language::Go, "var_spec" | "const_spec" | "parameter_declaration") => {
                    let mut w = n.walk();
                    let names: Vec<_> = n.children_by_field_name("name", &mut w).collect();
                    for name in names {
                        take(Some(name), &mut b);
                    }
                }
                (Language::Python, "named_expression" | "keyword_argument") => {
                    // `replace(need=…)` may be of `patch.multiple`.
                    if kind == "named_expression" {
                        take(field("name"), &mut b);
                    }
                }
                (Language::Python, "as_pattern") => take(field("alias"), &mut b),
                (
                    _,
                    "parameters"
                    | "lambda_parameters"
                    | "method_parameters"
                    | "block_parameters"
                    | "formal_parameters"
                    | "function_value_parameters"
                    | "parameter_list"
                    | "exception_variable"
                    | "implicit_parameter"
                    | "multi_variable_declaration",
                ) if language != Language::Go => {
                    names_in(n, source, &mut b.any);
                }
                (Language::Ruby, "for") => take(field("pattern"), &mut b),
                (Language::Kotlin, "variable_declaration") => take(Some(n), &mut b),
                (Language::CSharp | Language::Java, "variable_declarator")
                | (Language::CSharp, "local_function_statement")
                | (_, "variable_declarator") => take(field("name"), &mut b),
                (Language::JavaScript | Language::TypeScript | Language::Tsx, k) => match k {
                    "arrow_function" | "catch_clause" => take(field("parameter"), &mut b),
                    "class_declaration" => {
                        b.any.extend(field("name").map(|n| text(n).to_string()));
                    }
                    "import_statement" => {
                        let from = field("source").map_or("", text);
                        let from = from.trim_matches(['"', '\'']);
                        b.playwright |= from.starts_with("@playwright/");
                        let mut names = BTreeSet::new();
                        names_in(n, source, &mut names);
                        if from.starts_with(['.', '/', '~', '#']) || from.starts_with("@/") {
                            b.from_project.extend(names.iter().cloned());
                        }
                        b.imported.extend(names);
                        return None;
                    }
                    _ => {}
                },
                (Language::Python, "import_statement" | "import_from_statement") => {
                    b.python_import(n, source, sure, top);
                    return None;
                }
                (Language::Python, "call") => b.patched(n, source),
                (Language::Ruby, "call") => b.defined_by_call(n, source),
                (Language::Ruby, "alias" | "undef") => {
                    let mut w = n.walk();
                    for c in n.named_children(&mut w) {
                        b.any.insert(text(c).trim_start_matches(':').to_string());
                    }
                }
                _ => {}
            }
            let inner = matches!(kind, "function_definition" | "class_definition" | "lambda");
            // A function of a function hides the file's.
            let function = matches!(
                kind,
                "function_definition"
                    | "function_declaration"
                    | "method_declaration"
                    | "method_definition"
                    | "method"
            );
            if within && (function || kind == "class_definition") {
                b.any.extend(field("name").map(|n| text(n).to_string()));
            }
            Some((
                sure && !is_compound(kind) && !inner,
                top && !inner,
                (within || function) && kind != "class_definition",
            ))
        });
        b
    }

    fn python_import(&mut self, n: Node<'_>, source: &str, sure: bool, top: bool) {
        let text = |n: Node<'_>| node_text(n, source).trim();
        let module = n.child_by_field_name("module_name").map(text);
        let mut w = n.walk();
        for c in n.named_children(&mut w) {
            if c.kind() == "wildcard_import" {
                self.star |= top;
                if let Some(m) = module.filter(|_| top) {
                    self.takes.entry(m.to_string()).or_default().star = true;
                }
                continue;
            }
            if n.child_by_field_name("module_name") == Some(c) {
                continue;
            }
            let (name, local) = match c.kind() {
                "aliased_import" => (
                    c.child_by_field_name("name").map_or("", text),
                    c.child_by_field_name("alias").map(text),
                ),
                _ => (text(c), None),
            };
            let what = match (module, local) {
                (Some(m), _) => (m.to_string(), Some(name.to_string())),
                // `import a.b` binds `a`, and is written out where it is used.
                (None, None) if name.contains('.') => continue,
                (None, _) => (name.to_string(), None),
            };
            let local = local.unwrap_or(name).to_string();
            if top {
                if let Some(m) = module {
                    let names = &mut self.takes.entry(m.to_string()).or_default().names;
                    names.push((name.to_string(), local.clone()));
                }
                self.top.insert(local.clone());
            }
            if !sure || self.imports.contains_key(&local) {
                self.any.insert(local.clone());
            }
            self.imports.insert(local, what);
        }
    }

    /// `monkeypatch.setattr(helpers, "need", …)`, `@patch("helpers.need")`.
    fn patched(&mut self, n: Node<'_>, source: &str) {
        let Some(f) = n.child_by_field_name("function") else {
            return;
        };
        let callee = node_text(f, source);
        let last = callee.rsplit('.').next().unwrap_or(callee);
        if !(matches!(last, "setattr" | "delattr" | "setitem") || callee.contains("patch")) {
            return;
        }
        let Some(args) = n.child_by_field_name("arguments") else {
            return;
        };
        let mut w = args.walk();
        for a in args.named_children(&mut w).take(2) {
            if a.kind() == "string" {
                let text = node_text(a, source).trim_matches(['"', '\'']);
                let name = text.rsplit('.').next().unwrap_or(text).to_string();
                self.top.insert(name.clone());
                self.fields.insert(name.clone());
                self.any.insert(name);
            }
        }
    }

    /// `let(:pending) { … }`, `attr_reader :skip`, `receive(:need)`.
    fn defined_by_call(&mut self, n: Node<'_>, source: &str) {
        self.any.extend(ruby_defines(n, source));
    }
}

/// Whether a call in the body of a Ruby class is known to leave the methods
/// of the class alone, or to name each that it defines: Ruby's own, those of
/// Minitest, RSpec, Shoulda and Rails.
fn is_ruby_macro(name: &str) -> bool {
    matches!(
        name,
        "include"
            | "prepend"
            | "extend"
            | "using"
            | "require"
            | "require_relative"
            | "load"
            | "autoload"
            | "raise"
            | "puts"
            | "p"
            | "print"
            | "warn"
            | "freeze"
            | "private"
            | "protected"
            | "public"
            | "module_function"
            | "private_class_method"
            | "public_class_method"
            | "private_constant"
            | "memoize"
            | "sig"
            | "attr"
            | "attr_reader"
            | "attr_accessor"
            | "attr_writer"
            | "define_method"
            | "define_singleton_method"
            | "alias_method"
            | "undef_method"
            | "remove_method"
            | "delegate"
            | "def_delegator"
            | "def_delegators"
            | "setup"
            | "teardown"
            | "test"
            | "should"
            | "should_not"
            | "should_eventually"
            | "parallelize"
            | "parallelize_me!"
            | "parallelize_setup"
            | "parallelize_teardown"
            | "i_suck_and_my_tests_are_order_dependent!"
            | "make_my_diffs_pretty!"
            | "fixtures"
            | "tests"
            | "driven_by"
            | "describe"
            | "context"
            | "feature"
            | "it"
            | "specify"
            | "example"
            | "scenario"
            | "before"
            | "after"
            | "around"
            | "prepend_before"
            | "append_before"
            | "prepend_after"
            | "append_after"
            | "let"
            | "let!"
            | "let_it_be"
            | "let_it_be!"
            | "given"
            | "given!"
            | "subject"
            | "subject!"
            | "background"
            | "shared_context"
            | "shared_examples"
            | "shared_examples_for"
            | "include_context"
            | "include_examples"
            | "it_behaves_like"
            | "it_should_behave_like"
    )
}

/// The names of methods that a Ruby call defines.
fn ruby_defines(n: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(m) = n.child_by_field_name("method") else {
        return out;
    };
    let defines = matches!(
        node_text(m, source),
        "let"
            | "let!"
            | "subject"
            | "subject!"
            | "let_it_be"
            | "let_it_be!"
            | "given"
            | "given!"
            | "attr_reader"
            | "attr_accessor"
            | "attr_writer"
            | "attr"
            | "define_method"
            | "define_singleton_method"
            | "alias_method"
            | "undef_method"
            | "remove_method"
            | "delegate"
            | "def_delegator"
            | "def_delegators"
            | "receive"
            | "receive_messages"
            | "stub"
            | "stubs"
            | "expects"
            | "stub_any_instance"
    );
    let Some(args) = n.child_by_field_name("arguments").filter(|_| defines) else {
        return out;
    };
    let mut w = args.walk();
    for a in args.named_children(&mut w) {
        let name = match a.kind() {
            "simple_symbol" | "string" => a,
            "pair" => match a.child_by_field_name("key") {
                Some(k) => k,
                None => continue,
            },
            _ => continue,
        };
        let name = node_text(name, source).trim_matches([':', '"', '\'']);
        out.push(name.to_string());
    }
    out
}

/// What a call is of: `self.needs_db`, and its arguments.
struct Call<'t, 's> {
    callee: &'s str,
    args: Vec<Node<'t>>,
}

/// Reads the functions of one file.
struct Reader<'s> {
    language: Language,
    source: &'s str,
    bound: Bound,
    /// The functions, methods and classes of the file by name.
    defined: BTreeSet<String>,
    /// Java, Kotlin and C#: where the file's classes are, what each import
    /// names, and the namespaces it uses.
    package: String,
    imports: BTreeMap<String, String>,
    usings: Vec<String>,
    /// C#: `global using Base = Shop.PayTests;`, which holds in all files.
    shared: Vec<(String, String)>,
}

/// Whether what is in it runs only sometimes, or what it raises is caught.
fn is_compound(kind: &str) -> bool {
    matches!(
        kind,
        "if_statement"
            | "for_statement"
            | "for_in_statement"
            | "enhanced_for_statement"
            | "foreach_statement"
            | "while_statement"
            | "do_statement"
            | "do_while_statement"
            | "try_statement"
            | "try_with_resources_statement"
            | "switch_statement"
            | "match_statement"
            | "expression_switch_statement"
            | "type_switch_statement"
            | "select_statement"
            | "labeled_statement"
            | "with_statement"
            | "if_expression"
            | "when_expression"
            | "try_expression"
            | "switch_expression"
            | "if"
            | "unless"
            | "case"
            | "case_match"
            | "while"
            | "until"
            | "for"
            | "begin"
            | "rescue"
            | "ensure"
            | "else"
            | "if_modifier"
            | "unless_modifier"
            | "while_modifier"
            | "until_modifier"
            | "rescue_modifier"
            // Run as the function ends, or beside it.
            | "defer_statement"
            | "go_statement"
            // C#: one build has it.
            | "preproc_if"
            | "preproc_elif"
            | "preproc_else"
    )
}

impl<'s> Reader<'s> {
    fn new(language: Language, root: Node<'_>, source: &'s str) -> Self {
        let mut r = Self {
            language,
            source,
            bound: Bound::of(language, root, source),
            defined: BTreeSet::new(),
            package: String::new(),
            imports: BTreeMap::new(),
            usings: Vec::new(),
            shared: Vec::new(),
        };
        preorder(root, |n, _| {
            let kind = n.kind();
            let head = |word: &str| {
                let t = node_text(n, source).trim().trim_end_matches(';');
                let t = t.strip_prefix(word).unwrap_or(t).trim();
                t.split("//").next().unwrap_or(t).trim()
            };
            match kind {
                "package_declaration" | "package_header" => {
                    // Java allows annotations before it.
                    let t = head("package");
                    r.package = t.rsplit(' ').next().unwrap_or(t).to_string();
                }
                "import_declaration" | "import"
                    if matches!(language, Language::Java | Language::Kotlin) =>
                {
                    let t = head("import");
                    let (full, local) = t.split_once(" as ").unwrap_or((t, ""));
                    let local = match local.trim() {
                        "" => super::bare(full),
                        l => l,
                    };
                    if !full.starts_with("static ") && local != "*" {
                        r.imports.insert(local.to_string(), full.trim().to_string());
                    }
                }
                "using_directive" => {
                    let t = head("global ");
                    let t = t.strip_prefix("using").unwrap_or(t).trim();
                    if let Some((local, full)) = t.split_once('=') {
                        let full = full.trim().trim_start_matches("global::");
                        if node_text(n, source).trim_start().starts_with("global ") {
                            let alias = (local.trim().to_string(), full.to_string());
                            r.shared.push(alias);
                        }
                        r.imports.insert(local.trim().to_string(), full.to_string());
                    } else if !t.starts_with("static ") {
                        r.usings.push(t.to_string());
                    }
                }
                "file_scoped_namespace_declaration" => {
                    if let Some(name) = n.child_by_field_name("name") {
                        r.package = node_text(name, source).trim().to_string();
                    }
                }
                _ => {}
            }
            if (matches!(kind, "method" | "singleton_method" | "class" | "module")
                || kind.ends_with("_declaration")
                || kind.ends_with("_definition"))
                && let Some(name) = n.child_by_field_name("name")
            {
                let name = node_text(name, source).trim().trim_matches('`');
                r.defined.insert(name.to_string());
            }
            Visit::Descend
        });
        r
    }

    fn text(&self, n: Node<'_>) -> &'s str {
        node_text(n, self.source).trim()
    }

    /// The call `n` is, unless its callee is as long as a chain that need
    /// not be read again for each of its links.
    fn call<'t>(&self, n: Node<'t>) -> Option<Call<'t, 's>> {
        const LONGEST: usize = 160;
        let args = |list: Option<Node<'t>>| -> Vec<Node<'t>> {
            let Some(list) = list else { return Vec::new() };
            let mut w = list.walk();
            list.named_children(&mut w)
                .filter(|a| !a.kind().contains("comment"))
                .take(4)
                .collect()
        };
        let short = |from: usize, to: usize| {
            (to - from <= LONGEST)
                .then(|| self.source.get(from..to))
                .flatten()
                .map(str::trim)
        };
        let (callee, args) = match (self.language, n.kind()) {
            // A bare word is a call in Ruby: `skip`. The name of a method
            // that something else has is not: `Order.pending`.
            (Language::Ruby, "identifier") => (self.text(n), Vec::new()),
            (Language::Ruby, "super") => ("super", Vec::new()),
            (Language::Ruby, "call") => {
                let m = n.child_by_field_name("method")?;
                let from = n
                    .child_by_field_name("receiver")
                    .map_or(m.start_byte(), |r| r.start_byte());
                (
                    short(from, m.end_byte())?,
                    args(n.child_by_field_name("arguments")),
                )
            }
            (Language::Java, "method_invocation") => {
                let m = n.child_by_field_name("name")?;
                (
                    short(n.start_byte(), m.end_byte())?,
                    args(n.child_by_field_name("arguments")),
                )
            }
            (Language::Kotlin, "call_expression") => {
                let f = n.child(0)?;
                let mut w = n.walk();
                let list = n
                    .named_children(&mut w)
                    .find(|c| c.kind() == "value_arguments");
                (short(f.start_byte(), f.end_byte())?, args(list))
            }
            (Language::CSharp, "invocation_expression")
            | (Language::Python, "call")
            | (
                Language::JavaScript | Language::TypeScript | Language::Tsx | Language::Go,
                "call_expression",
            ) => {
                let f = n.child_by_field_name("function")?;
                (
                    short(f.start_byte(), f.end_byte())?,
                    args(n.child_by_field_name("arguments")),
                )
            }
            _ => return None,
        };
        Some(Call { callee, args })
    }

    /// Whether the file has its own `name`, so that it is no framework's.
    fn is_own(&self, name: &str) -> bool {
        self.defined.contains(name)
            || self.bound.any.contains(name)
            || self.bound.imported.contains(name)
    }

    /// Whether `call` skips the test that is running, whatever is the case.
    /// `handles` are what the function was given that a test is skipped
    /// through (`t` in Go).
    fn skips(&self, call: &Call<'_, '_>, handles: &[String]) -> bool {
        let c = call.callee;
        let last = c.rsplit(['.', ':']).next().unwrap_or(c);
        let on = c[..c.len() - last.len()].trim_end_matches(['.', ':', '?']);
        // An argument, without the name it may be given by (`condition:`).
        let arg = |i: usize| {
            call.args.get(i).map(|a| {
                let t = self.text(*a);
                t.split_once(": ").map_or(t, |(_, v)| v.trim())
            })
        };
        let given = |value: &str| (0..2).any(|i| arg(i) == Some(value));
        match self.language {
            Language::Python => {
                let from_pytest = |local: &str, name: Option<&str>| {
                    !self.defined.contains(local)
                        && !self.bound.any.contains(local)
                        && self
                            .bound
                            .imports
                            .get(local)
                            .is_some_and(|(m, n)| m == "pytest" && n.as_deref() == name)
                };
                (last == "skip" && !on.is_empty() && from_pytest(on, None))
                    || (on.is_empty() && from_pytest(c, Some("skip")))
                    || (last == "skipTest" && matches!(on, "self" | "case" | "testcase"))
            }
            Language::Ruby => match c {
                "skip" | "omit" | "pend" | "pending" => !self.is_own(c),
                "raise" if !self.is_own("raise") => arg(0).is_some_and(|a| {
                    a.starts_with("Minitest::Skip") || a.starts_with("RSpec::Core::Pending")
                }),
                _ => false,
            },
            Language::Java | Language::Kotlin => match last {
                _ if !(on.is_empty() || on.ends_with("Assume") || on.ends_with("Assumptions"))
                    || self.defined.contains(last) =>
                {
                    false
                }
                // JUnit 4 has the message first, JUnit 5 last.
                "assumeTrue" => given("false"),
                "assumeFalse" => given("true"),
                "abort" => on.ends_with("Assumptions"),
                _ => false,
            },
            Language::CSharp => match (on.rsplit('.').next().unwrap_or(on), last) {
                (class, _) if self.defined.contains(class) => false,
                ("Assert", "Ignore" | "Inconclusive" | "Skip") => true,
                ("Assert", "SkipWhen") | ("Skip", "If") => arg(0) == Some("true"),
                ("Assert", "SkipUnless") | ("Skip", "IfNot") => arg(0) == Some("false"),
                // The second may be what is expected: `That(false, Is.False)`.
                ("Assume", "That") => {
                    arg(0) == Some("false") && arg(1).is_none_or(|a| a.starts_with(['"', '$', '@']))
                }
                _ => false,
            },
            Language::JavaScript | Language::TypeScript | Language::Tsx => match (on, last) {
                ("", "pending") => !self.is_own(last),
                ("test", _) if self.defined.contains("test") => false,
                // Playwright's, which has a title and a function where it
                // declares a test. Elsewhere a title alone is a test to be
                // written.
                ("test", "skip" | "fixme") => {
                    call.args.is_empty()
                        || arg(0) == Some("true")
                        || (self.bound.playwright
                            && call.args.len() == 1
                            && matches!(call.args[0].kind(), "string" | "template_string"))
                }
                // Vitest's takes a condition too: `ctx.skip(isWindows, "why")`.
                (on, "skip") => {
                    handles.iter().any(|h| h == on)
                        && call.args.first().is_none_or(|a| {
                            matches!(a.kind(), "string" | "template_string")
                                || self.text(*a) == "true"
                        })
                }
                _ => false,
            },
            Language::Go => {
                matches!(last, "Skip" | "Skipf" | "SkipNow") && handles.iter().any(|h| h == on)
            }
            Language::Rust => false,
        }
    }

    /// Whether what `n` raises is a skip.
    fn raises_skip(&self, n: Node<'_>) -> bool {
        let text = self.text(n);
        let text = text.get(..text.len().min(200)).unwrap_or("");
        let text = ["raise", "throw"]
            .iter()
            .find_map(|w| text.strip_prefix(w))
            .unwrap_or(text)
            .trim_start();
        let text = text.strip_prefix("new ").unwrap_or(text).trim_start();
        let name = text.split(['(', ' ', '\n', ';', '{']).next().unwrap_or("");
        let last = name.rsplit('.').next().unwrap_or(name);
        if self.defined.contains(last) {
            return false;
        }
        match self.language {
            Language::Python => last == "SkipTest" || name == "pytest.skip.Exception",
            Language::Java | Language::Kotlin => matches!(
                last,
                "TestAbortedException" | "AssumptionViolatedException" | "SkipException"
            ),
            Language::CSharp => matches!(
                last,
                "IgnoreException"
                    | "InconclusiveException"
                    | "AssertInconclusiveException"
                    | "SkipException"
            ),
            _ => false,
        }
    }

    /// What is written where a function's code would run later, or for
    /// something else.
    fn is_closure(&self, kind: &str) -> bool {
        match kind {
            "block" | "do_block" => self.language == Language::Ruby,
            _ => matches!(
                kind,
                "lambda"
                    | "lambda_expression"
                    | "anonymous_method_expression"
                    | "arrow_function"
                    | "function_expression"
                    | "function"
                    | "generator_function"
                    | "func_literal"
                    | "lambda_literal"
                    | "annotated_lambda"
                    | "anonymous_function"
                    | "object_literal"
                    | "class_body"
                    | "class"
                    | "module"
                    | "method"
                    | "singleton_method"
                    | "function_definition"
                    | "class_definition"
                    | "function_declaration"
                    | "generator_function_declaration"
                    | "class_declaration"
                    | "local_function_statement"
                    | "generator_expression"
                    | "list_comprehension"
                    | "set_comprehension"
                    | "dictionary_comprehension"
            ),
        }
    }

    /// An expression whose parts are not all evaluated.
    fn is_choice(&self, n: Node<'_>) -> bool {
        match n.kind() {
            "conditional_expression"
            | "ternary_expression"
            | "boolean_operator"
            | "conditional"
            | "if_modifier"
            | "unless_modifier"
            | "rescue_modifier"
            | "if_expression"
            | "when_expression"
            | "try_expression"
            | "switch_expression"
            | "if"
            | "unless"
            | "case"
            | "begin"
            | "conditional_access_expression"
            | "optional_chain" => n.is_named(),
            "binary_expression" | "binary" | "logical_expression" => n
                .child_by_field_name("operator")
                .or_else(|| n.child(1))
                .is_some_and(|o| matches!(self.text(o), "&&" | "||" | "??" | "?:" | "and" | "or")),
            _ => false,
        }
    }

    /// The statements that `n` runs one after the other, if it is a list.
    fn in_order<'t>(&self, n: Node<'t>) -> Option<Vec<Node<'t>>> {
        let list = match n.kind() {
            "block" => self.language != Language::Ruby,
            "statement_list"
            | "body_statement"
            | "block_body"
            | "statement_block"
            | "constructor_body"
            | "function_body"
            | "arrow_expression_clause"
            | "lambda_literal"
            | "parenthesized_statements" => {
                // `def setup; skip; rescue Exception; end`.
                let mut w = n.walk();
                if self.language == Language::Ruby
                    && n.named_children(&mut w).any(|c| c.kind() == "rescue")
                {
                    return None;
                }
                true
            }
            // What a lock is around, or a context manager that is known to
            // let all through: `raises(…)`, `suppress(…)` and `subTest(…)` do
            // not.
            "with_statement" | "using_statement" | "lock_statement" | "synchronized_statement"
                if self.lets_through(n) =>
            {
                let mut w = n.walk();
                return Some(n.named_children(&mut w).collect());
            }
            // `if true`.
            "if_statement" | "if" | "if_expression" => {
                let holds = n.child_by_field_name("condition").is_some_and(|c| {
                    matches!(
                        self.text(c).trim_matches(['(', ')']).trim(),
                        "true" | "True"
                    )
                });
                return holds
                    .then(|| {
                        n.child_by_field_name("consequence").or_else(|| {
                            let mut w = n.walk();
                            n.named_children(&mut w).nth(1)
                        })
                    })
                    .flatten()
                    .map(|c| vec![c]);
            }
            "then" => true,
            _ => false,
        };
        list.then(|| {
            let mut w = n.walk();
            n.named_children(&mut w).collect()
        })
    }

    fn lets_through(&self, n: Node<'_>) -> bool {
        if n.kind() != "with_statement" {
            return true;
        }
        let body = n
            .child_by_field_name("body")
            .map_or(n.end_byte(), |b| b.start_byte());
        let head = self.source.get(n.start_byte()..body).unwrap_or("");
        let head = head.trim_start_matches("async").trim_start();
        let head = head
            .trim_start_matches("with")
            .trim_start_matches([' ', '(']);
        // One alone: what each of several does is not looked at.
        let callee = head.split('(').next().unwrap_or("");
        !head.contains("),")
            && matches!(
                callee.rsplit('.').next().unwrap_or(callee),
                "open"
                    | "patch"
                    | "object"
                    | "dict"
                    | "TemporaryDirectory"
                    | "NamedTemporaryFile"
                    | "freeze_time"
                    | "override_settings"
            )
    }

    /// Whether the function may end in `n`, with what follows left out.
    fn may_leave(&self, n: Node<'_>) -> bool {
        let mut leaves = false;
        preorder_with(n, false, |c, &nested| {
            if leaves {
                return None;
            }
            let kind = c.kind();
            leaves = c.is_named()
                && match kind {
                    "return_statement" | "return_expression" | "return" | "yield"
                    | "yield_statement" | "goto_statement" => true,
                    "next" | "break" => self.language == Language::Ruby && !nested,
                    _ => false,
                };
            // A `return` in a Ruby block, or in a lambda that Kotlin
            // inlines, leaves the function around it.
            let inlined = match self.language {
                Language::Ruby => matches!(kind, "block" | "do_block"),
                Language::Kotlin => matches!(kind, "lambda_literal" | "annotated_lambda"),
                _ => false,
            };
            if self.is_closure(kind) && !inlined && c.id() != n.id() {
                return None;
            }
            Some(nested || inlined)
        });
        leaves
    }

    /// Whether `call` is all that the statement `n` is of. As a part of
    /// another expression `skip` is some value.
    fn stands_alone(&self, call: Node<'_>, n: Node<'_>) -> bool {
        let mut n = n;
        while matches!(
            n.kind(),
            "expression_statement" | "return_statement" | "return" | "argument_list"
        ) && n.named_child_count() == 1
        {
            let Some(only) = n.named_child(0) else { break };
            n = only;
        }
        n.id() == call.id()
    }

    /// What a function with this body does before it can end.
    fn way(&self, body: Node<'_>, handles: &[String], name: &str) -> Way {
        // `t := other()`: what is skipped through it is not this test.
        let mut again = BTreeSet::new();
        if !handles.is_empty() {
            preorder(body, |n, _| {
                match n.kind() {
                    "short_var_declaration" | "assignment_expression" => {
                        if let Some(l) = n.child_by_field_name("left") {
                            names_in(l, self.source, &mut again);
                        }
                    }
                    "variable_declarator" | "var_spec" => {
                        if let Some(l) = n.child_by_field_name("name") {
                            names_in(l, self.source, &mut again);
                        }
                    }
                    kind if self.is_closure(kind) && n.id() != body.id() => return Visit::Skip,
                    _ => {}
                }
                Visit::Descend
            });
        }
        let handles: Vec<String> = handles
            .iter()
            .filter(|h| !again.contains(h.split('.').next().unwrap_or(h)))
            .cloned()
            .collect();
        let handles = &handles[..];
        // Ruby: the names of methods that are called on something. And what
        // an `assert` says when it fails.
        let mut methods: BTreeSet<usize> = BTreeSet::new();
        let mut way = Way::default();
        let mut next = vec![body];
        while let Some(n) = next.pop() {
            if let Some(mut list) = self.in_order(n) {
                list.reverse();
                next.extend(list);
                continue;
            }
            let kind = n.kind();
            if is_compound(kind) {
                if self.may_leave(n) {
                    break;
                }
                continue;
            }
            if self.is_closure(kind) || kind.contains("comment") {
                continue;
            }
            preorder(n, |c, _| {
                if way.skips.is_some() || self.is_closure(c.kind()) || self.is_choice(c) {
                    return Visit::Skip;
                }
                let raised = matches!(
                    c.kind(),
                    "raise_statement" | "throw_statement" | "throw_expression"
                ) && self.raises_skip(c);
                if raised {
                    way.skips = Some(c.start_position().row + 1);
                    return Visit::Skip;
                }
                if self.language == Language::Ruby
                    && c.kind() == "call"
                    && let Some(m) = c.child_by_field_name("method")
                {
                    methods.insert(m.id());
                }
                if c.kind() == "assert_statement" {
                    let mut w = c.walk();
                    let parts = c.named_children(&mut w);
                    let said = parts.filter(|p| !p.kind().contains("comment")).nth(1);
                    methods.extend(said.map(|m| m.id()));
                }
                if methods.contains(&c.id()) {
                    return Visit::Skip;
                }
                if let Some(call) = self.call(c) {
                    let word = WORDS
                        .iter()
                        .find(|w| call.callee.rsplit('.').next() == Some(**w));
                    let whole = word.is_none()
                        || !matches!(call.callee, "skip" | "omit" | "pend" | "pending")
                        || self.language == Language::Python
                        || self.stands_alone(c, n);
                    if whole && self.skips(&call, handles) {
                        way.skips = Some(c.start_position().row + 1);
                        way.word = word
                            .filter(|_| handles.is_empty() && !call.callee.starts_with("pytest."))
                            .map(|w| w.to_string());
                        return Visit::Skip;
                    }
                    if way.calls.len() < MAX_CALLS
                        && let Some(of) = self.own_call(&call, handles, name)
                        && !way.calls.contains(&of)
                    {
                        way.calls.push(of);
                    }
                }
                Visit::Descend
            });
            if way.skips.is_some()
                || self.may_leave(n)
                || matches!(
                    kind,
                    "raise_statement" | "throw_statement" | "throw_expression"
                )
            {
                break;
            }
        }
        way
    }

    /// How a call is looked up, when it may be of the project's own code.
    fn own_call(&self, call: &Call<'_, '_>, handles: &[String], name: &str) -> Option<To> {
        let c = call.callee;
        let word = |w: &str| {
            !w.is_empty()
                && w.len() <= 100
                && w.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '?' | '!'))
        };
        let free = |w: &str| word(w) && !self.bound.any.contains(w);
        let method = |w: &str| word(w) && !self.bound.fields.contains(w);
        if self.language == Language::Go {
            // A helper that is given no handle skips nothing.
            let passes = call
                .args
                .iter()
                .any(|a| handles.iter().any(|h| h == self.text(*a)));
            let own = c
                .split_once('.')
                .filter(|(r, _)| handles.iter().any(|h| h.strip_suffix(".T()") == Some(*r)));
            return match own {
                // `s.BaseSuite.park()`: of the type it embeds.
                Some((_, m)) => match m.split_once('.') {
                    Some((base, m)) => {
                        (word(base) && word(m)).then(|| To::Of(base.to_string(), m.to_string()))
                    }
                    None => word(m).then(|| To::Own(m.to_string())),
                },
                None => (passes && free(c)).then(|| To::Function(format!(":{c}"))),
            };
        }
        if c == "super" {
            return Some(To::Super(name.to_string()));
        }
        let Some((on, m)) = c.rsplit_once('.') else {
            if !free(c) || self.bound.imported.contains(c) {
                return None;
            }
            return match self.language {
                Language::Python => self.python_path(c).map(To::Function),
                Language::JavaScript | Language::TypeScript | Language::Tsx => {
                    Some(To::Function(format!(":{c}")))
                }
                _ => method(c).then(|| To::Either(c.to_string())),
            };
        };
        if !method(m) {
            return None;
        }
        match on {
            "self" | "this" | "cls" => Some(To::Own(m.to_string())),
            "super()" | "super" | "base" => Some(To::Super(m.to_string())),
            _ if self.language == Language::Python => {
                let on = on.split('.').next().filter(|_| !on.contains("()"))?;
                if self.bound.any.contains(on) {
                    return None;
                }
                // `helpers.need()`, or `Env.need()` of a class.
                match self.bound.imports.get(on) {
                    Some(_) => self.python_path(c).map(To::Function),
                    None => (self.defined.contains(on) && !c[on.len() + 1..].contains('.'))
                        .then(|| To::Of(format!(":{on}"), m.to_string())),
                }
            }
            // `Env.need` and a method `need` are two things in Ruby.
            _ if self.language == Language::Ruby => None,
            _ => (word(on) && on.starts_with(|c: char| c.is_uppercase()) && free(on))
                .then(|| To::Of(self.paths(on, &self.outside()), m.to_string())),
        }
    }

    /// The path of a name of a Python file: `need`, `helpers.need`.
    fn python_path(&self, name: &str) -> Option<String> {
        let (first, rest) = match name.split_once('.') {
            Some((f, r)) => (f, Some(r)),
            None => (name, None),
        };
        if self.bound.any.contains(first) {
            return None;
        }
        match (self.bound.imports.get(first), rest) {
            // Both imported and defined here: which one is meant depends.
            (Some(_), _) if self.defined.contains(first) => None,
            (Some((module, Some(name))), None) => Some(format!("{module}:{name}")),
            (Some((module, Some(name))), Some(rest)) if !rest.contains('.') => {
                let dot = if module.ends_with('.') { "" } else { "." };
                Some(format!("{module}{dot}{name}:{rest}"))
            }
            (Some((module, None)), Some(rest)) if !rest.contains('.') => {
                Some(format!("{module}:{rest}"))
            }
            (None, None) => Some(format!(":{name}")),
            _ => None,
        }
    }

    /// The full names that `name` may have where the modules, packages or
    /// classes in `inside` are around it, the nearest first.
    fn paths(&self, name: &str, inside: &[String]) -> String {
        const MOST: usize = 40;
        const LONGEST: usize = 200;
        // Any of what was left out may be nearer.
        if inside.first().is_some_and(|i| i.starts_with(TOO_DEEP)) {
            return String::new();
        }
        let mut name = name.trim_start_matches("::").replace("::", ".");
        // `using Base = Shop.PayTests;`
        if self.language == Language::CSharp {
            let first = name.split('.').next().unwrap_or(&name);
            if let Some(full) = self.imports.get(first) {
                name = format!("{full}{}", &name[first.len()..]);
            }
        }
        let mut out: Vec<String> = Vec::new();
        let first = name.split('.').next().unwrap_or(&name);
        let packaged = matches!(self.language, Language::Java | Language::Kotlin);
        for i in (0..=inside.len().min(MOST)).rev() {
            // An import comes before the package's own, which is all of the
            // package there is to see.
            if packaged
                && i == usize::from(!self.package.is_empty())
                && let Some(full) = self.imports.get(first)
            {
                out.push(format!("{full}{}", &name[first.len()..]));
                break;
            }
            if packaged && i == 0 && !self.package.is_empty() {
                break;
            }
            out.push(full_name(&inside[..i], &name));
        }
        out.extend(self.usings.iter().map(|u| format!("{u}.{name}")));
        if name.contains('.') {
            out.push(name.clone());
        }
        let mut seen = BTreeSet::new();
        out.retain(|n| n.len() <= LONGEST && !n.contains(' ') && seen.insert(n.clone()));
        out.truncate(MOST);
        out.join(" ")
    }

    /// What is around the classes of the file.
    fn outside(&self) -> Vec<String> {
        match self.language {
            _ if self.package.is_empty() => Vec::new(),
            Language::CSharp => {
                let mut out = Vec::new();
                go_inside(&mut out, self.package.split('.'), 0);
                out
            }
            _ => {
                let mut out = Vec::new();
                go_inside(&mut out, [self.package.as_str()].into_iter(), 0);
                out
            }
        }
    }
}

/// Stands for what is around a class that is nested too deep to name.
const TOO_DEEP: char = '\u{2026}';

/// Adds `names` to what is around a class. The full names of classes in
/// classes would grow by the square of their depth: past a bound they get
/// one that nothing refers to.
fn go_inside<'n>(inside: &mut Vec<String>, names: impl Iterator<Item = &'n str>, at: usize) {
    const MOST: usize = 40;
    const LONGEST: usize = 2_000;
    inside.extend(names.take(MOST + 1).map(str::to_string));
    if inside.len() > MOST || inside.iter().map(String::len).sum::<usize>() > LONGEST {
        *inside = vec![format!("{TOO_DEEP}{at}")];
    }
}

fn full_name(inside: &[String], name: &str) -> String {
    match inside.is_empty() {
        true => name.to_string(),
        false => format!("{}.{name}", inside.join(".")),
    }
}

/// The names of a function's parameters.
fn parameters(func: Node<'_>, source: &str) -> Vec<String> {
    let Some(list) = func
        .child_by_field_name("parameters")
        .or_else(|| func.child_by_field_name("parameter"))
    else {
        return Vec::new();
    };
    if list.kind() == "identifier" {
        return vec![node_text(list, source).trim().to_string()];
    }
    let mut w = list.walk();
    list.named_children(&mut w)
        .filter_map(|p| {
            let p = p
                .child_by_field_name("name")
                .or_else(|| p.child_by_field_name("pattern"))
                .or_else(|| {
                    (p.kind() == "typed_parameter")
                        .then(|| p.named_child(0))
                        .flatten()
                })
                .unwrap_or(p);
            (p.kind() == "identifier").then(|| node_text(p, source).trim().to_string())
        })
        .collect()
}

pub(super) fn read_file(language: Language, root: Node<'_>, source: &str) -> Read {
    let r = Reader::new(language, root, source);
    let mut read = match language {
        Language::Python => r.python(root),
        Language::Ruby => r.ruby(root),
        Language::Java | Language::Kotlin | Language::CSharp => r.classes(root),
        Language::JavaScript | Language::TypeScript | Language::Tsx => r.javascript(root),
        Language::Go => r.go(root),
        Language::Rust => Read::default(),
    };
    // A function that is something else as well is undecided. In Go that is
    // looked at where it is called.
    let names: Vec<String> = match language {
        Language::Go => Vec::new(),
        _ => read.functions.ways.keys().cloned().collect(),
    };
    for name in names {
        let unsure = match name.strip_prefix(FIXTURE) {
            Some(fixture) => r.bound.top.contains(fixture),
            None => {
                let name = name.trim_start_matches(':');
                r.bound.any.contains(name)
                    || r.bound.also.contains(name)
                    || r.bound.imports.contains_key(name)
                    || r.bound.imported.contains(name)
            }
        };
        if unsure {
            read.functions.undecided(&name);
        }
    }
    if language == Language::Python {
        // An imported fixture stands before those of a `conftest.py`.
        for name in &r.bound.top {
            read.functions.undecided(&format!("{FIXTURE}{name}"));
        }
        if r.bound.star {
            read.functions.plain.insert(ANYTHING.to_string());
        }
        // Most of what is imported is no test, and is not kept.
        for (module, taken) in &r.bound.takes {
            let all = read.takes.entry(module.clone()).or_default();
            all.star |= taken.star;
            all.names.extend(taken.names.iter().cloned());
        }
        read.takes.retain(|_, t| {
            let mut names = t.names.iter();
            t.star || names.any(|(n, l)| [n, l].iter().any(|n| n.to_lowercase().contains("test")))
        });
        if r.defined.contains(GENERATES) {
            read.functions.plain.insert(GENERATES.to_string());
            read.given = None;
        }
    }
    for p in &mut read.places {
        for name in &r.bound.fields {
            if p.class.methods.has(name) {
                p.class.methods.undecided(name);
            }
        }
    }
    read
}

/// What `root` says about skipping, for the other files.
pub fn read(language: Language, root: Node<'_>, source: &str) -> Parked {
    let mut parked = read_file(language, root, source).shared();
    parked.prune(language);
    if language == Language::Go && !parked.is_empty() && decl::go_is_external(root, source) {
        parked = Parked {
            external: Some(Box::new(parked)),
            ..Parked::default()
        };
    }
    // Only the tests of a file ask for anything.
    if !["Test", "test", "Fact", "Theory", "it", "Spec"]
        .iter()
        .any(|w| source.contains(w))
    {
        parked.asks.clear();
    }
    parked
}

/// Whether the text of a file has a part of a word that `Reader::skips` or
/// `Reader::raises_skip` knows, or an `around` hook, which skips by what it
/// leaves out.
pub fn may_skip(source: &str) -> bool {
    [
        "kip",
        "omit",
        "pend",
        "ending",
        "ssum",
        "bort",
        "gnore",
        "nconclusive",
        "fixme",
        "around",
    ]
    .iter()
    .any(|w| source.contains(w))
}

/// The helpers that the body of a Go test hands its `handles`, whatever
/// happens, by name, and the methods of its suite as `.need`.
pub fn go_way(body: Node<'_>, source: &str, handles: &[String]) -> Vec<String> {
    // A local function hides the package's, which `way` cannot see.
    let mut hidden = BTreeSet::new();
    preorder(body, |n, _| {
        match n.kind() {
            "func_literal" => return Visit::Skip,
            "short_var_declaration" => {
                if let Some(l) = n.child_by_field_name("left") {
                    names_in(l, source, &mut hidden);
                }
            }
            "var_spec" => {
                if let Some(l) = n.child_by_field_name("name") {
                    names_in(l, source, &mut hidden);
                }
            }
            _ => {}
        }
        Visit::Descend
    });
    let r = Reader {
        language: Language::Go,
        source,
        bound: Bound {
            any: hidden,
            ..Bound::default()
        },
        defined: BTreeSet::new(),
        package: String::new(),
        imports: BTreeMap::new(),
        usings: Vec::new(),
        shared: Vec::new(),
    };
    r.way(body, handles, "")
        .calls
        .iter()
        .filter_map(|c| match c {
            To::Function(path) => Some(path.trim_start_matches(':').to_string()),
            To::Own(name) => Some(format!(".{name}")),
            _ => None,
        })
        .collect()
}

/// The quoted words in `text`.
fn quoted(text: &str) -> impl Iterator<Item = &str> {
    text.split(['"', '\'']).skip(1).step_by(2)
}

/// Python: what the names of a file are given, each time.
type Held<'t> = BTreeMap<&'t str, Vec<Node<'t>>>;

/// Whether `n` is a number, a text or a list, which cannot be called.
fn is_plain_value(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "integer"
            | "float"
            | "string"
            | "concatenated_string"
            | "true"
            | "false"
            | "list"
            | "tuple"
            | "set"
            | "dictionary"
    )
}

/// The named children of `n` but its comments.
fn parts(n: Option<Node<'_>>) -> Vec<Node<'_>> {
    let Some(n) = n else { return Vec::new() };
    let mut w = n.walk();
    let parts = n.named_children(&mut w);
    parts.filter(|p| !p.kind().contains("comment")).collect()
}

pub(super) fn fixture(name: &str) -> String {
    format!("{FIXTURE}{name}")
}

/// Whether a file is built for some platforms only (`//go:build !race`).
fn is_constrained(source: &str) -> bool {
    source
        .lines()
        .map(str::trim)
        .take_while(|l| !l.starts_with("package "))
        .any(|l| l.starts_with("//go:build") || l.starts_with("// +build"))
}

/// What the decorators of a Python definition say of its fixtures.
#[derive(Default)]
struct Asked {
    /// Of `usefixtures`.
    uses: Vec<To>,
    /// Those that `parametrize` takes the place of.
    given: Given,
    /// It is a fixture itself: the options of that which count here.
    fixture: Option<String>,
    /// `patch` hands over arguments of its own.
    patched: bool,
    /// One of the decorators is not known.
    strange: bool,
}

/// Where a definition stands: what is around it, and whether it is there
/// whatever happens.
#[derive(Clone, Copy)]
struct At<'t> {
    place: Option<usize>,
    group: usize,
    /// It runs when the file is read.
    certain: bool,
    decorated: Option<Node<'t>>,
    /// Ruby: it is no statement of the class, or runs with one of its tests.
    apart: bool,
}

const TOP: At<'static> = At {
    place: None,
    group: 0,
    certain: true,
    decorated: None,
    apart: false,
};

fn group(rows: (usize, usize), outer: Option<usize>, shared: Option<String>) -> Group {
    Group {
        rows,
        outer,
        hooks: Vec::new(),
        shared,
        includes: Vec::new(),
        modules: Vec::new(),
    }
}

impl Reader<'_> {
    /// The marks among the decorators of a definition.
    fn asked(&self, decorated: Option<Node<'_>>) -> Asked {
        const KNOWN: &[&str] = &[
            "staticmethod",
            "classmethod",
            "property",
            "asyncio",
            "override_settings",
            "freeze_time",
            "flaky",
            "pytest",
            "unittest",
            "skip",
            "skipIf",
            "skipUnless",
        ];
        let mut out = Asked {
            given: Some(BTreeSet::new()),
            ..Asked::default()
        };
        let Some(d) = decorated else { return out };
        let mut w = d.walk();
        for d in d.named_children(&mut w).filter(|c| c.kind() == "decorator") {
            let Some(e) = d.named_child(0) else { continue };
            self.mark_of(e, &mut out);
            let name = self.text(e).split('(').next().unwrap_or("").trim();
            let last = name.rsplit('.').next().unwrap_or(name);
            let first = name.split('.').next().unwrap_or(name);
            if matches!(
                name,
                "pytest.fixture" | "fixture" | "pytest_asyncio.fixture" | "pytest.yield_fixture"
            ) {
                // Its options alone: a comment among them is none.
                let options = parts(e.child_by_field_name("arguments"));
                let options = options
                    .iter()
                    .filter(|a| a.kind() == "keyword_argument")
                    .filter_map(|a| {
                        let name = self.text(a.child_by_field_name("name")?);
                        let value = self.text(a.child_by_field_name("value")?);
                        matches!(name, "name" | "autouse").then(|| format!("{name}={value}"))
                    });
                out.fixture = Some(options.collect::<Vec<_>>().join(","));
            } else if first == "patch" || name.contains(".patch") {
                out.patched = true;
            } else if !KNOWN.contains(&first) && !KNOWN.contains(&last) && first != "mark" {
                out.strange = true;
            }
        }
        if out.strange {
            // It may be a mark of the project's own, or hypothesis's `given`.
            out.given = None;
        }
        out
    }

    /// Adds what the mark `e` says: `pytest.mark.usefixtures("db")`, or a
    /// list of marks.
    fn mark_of(&self, e: Node<'_>, out: &mut Asked) {
        preorder(e, |n, _| {
            if n.kind() != "call" {
                return Visit::Descend;
            }
            let Some(call) = self.call(n) else {
                return Visit::Descend;
            };
            match call.callee.rsplit('.').next().unwrap_or("") {
                "usefixtures" => {
                    for a in &call.args {
                        if a.kind() == "string" {
                            let name = self.text(*a).trim_matches(['"', '\'']);
                            out.uses.push(To::Fixture(fixture(name)));
                        }
                    }
                }
                "parametrize" => {
                    let names = self.parametrized(&call.args);
                    match (&mut out.given, names) {
                        (Some(given), Some(names)) => given.extend(names),
                        (given, _) => *given = None,
                    }
                }
                _ => return Visit::Descend,
            }
            Visit::Skip
        });
    }

    /// The names that `parametrize("a, b", …)` gives, as fixtures.
    fn parametrized(&self, args: &[Node<'_>]) -> Given {
        let first = args.first()?;
        let first = match first.kind() {
            "keyword_argument" => {
                let names = first.child_by_field_name("name");
                names.filter(|n| self.text(*n) == "argnames")?;
                first.child_by_field_name("value")?
            }
            _ => *first,
        };
        let mut names: BTreeSet<String> = match first.kind() {
            "string" => self
                .text(first)
                .trim_matches(['"', '\''])
                .split(',')
                .map(|n| fixture(n.trim()))
                .collect(),
            "list" | "tuple" => {
                let mut w = first.walk();
                let parts: Vec<_> = first.named_children(&mut w).collect();
                if parts.iter().any(|p| p.kind() != "string") {
                    return None;
                }
                parts
                    .iter()
                    .map(|p| fixture(self.text(*p).trim_matches(['"', '\''])))
                    .collect()
            }
            _ => return None,
        };
        // `indirect`: the fixture runs, and is given the value.
        for a in args.iter().filter(|a| a.kind() == "keyword_argument") {
            let named = a.child_by_field_name("name").map(|n| self.text(n));
            let value = a.child_by_field_name("value");
            if let (Some("indirect"), Some(v)) = (named, value) {
                match self.text(v) {
                    "True" => names.clear(),
                    "False" => {}
                    list => {
                        for n in quoted(list) {
                            names.remove(&fixture(n));
                        }
                    }
                }
            }
        }
        Some(names)
    }

    /// The fixtures that a function has by its parameters.
    fn fixtures_of(&self, func: Node<'_>) -> Vec<To> {
        let Some(list) = func.child_by_field_name("parameters") else {
            return Vec::new();
        };
        let mut w = list.walk();
        list.named_children(&mut w)
            .filter_map(|p| match p.kind() {
                "identifier" => Some(p),
                // One with a default is no fixture.
                "typed_parameter" => p.named_child(0).filter(|n| n.kind() == "identifier"),
                _ => None,
            })
            .map(|p| self.text(p))
            .filter(|p| !matches!(*p, "self" | "cls" | "request"))
            .map(|p| To::Fixture(fixture(p)))
            .collect()
    }

    fn python(&self, root: Node<'_>) -> Read {
        let mut out = Read {
            given: Some(BTreeSet::new()),
            ..Read::default()
        };
        // What the names of the file may hold classes in.
        let mut held: Held<'_> = BTreeMap::new();
        preorder_with(root, TOP, |n, at| {
            let at = *at;
            match n.kind() {
                "decorated_definition" => {
                    return Some(At {
                        decorated: Some(n),
                        ..at
                    });
                }
                "class_definition" => {
                    let mut class = Class::default();
                    for b in parts(n.child_by_field_name("superclasses")) {
                        if b.kind() != "keyword_argument" {
                            class.bases.extend(self.python_bases(b, &held));
                        } else if !matches!(
                            self.text(b),
                            "metaclass=ABCMeta" | "metaclass=abc.ABCMeta"
                        ) {
                            // Its base or its metaclass makes something of it.
                            class.alters.insert(ANYTHING.to_string());
                        }
                    }
                    if !self.only_marks(at.decorated) {
                        class.alters.insert(ANYTHING.to_string());
                    }
                    let asked = self.asked(at.decorated);
                    self.class_asks(&mut class, &asked);
                    let name = self.name(n);
                    let name = match at.place {
                        Some(p) => format!("{}.{name}", out.places[p].name),
                        None => format!(":{name}"),
                    };
                    let mut place = self.place(n, name, class);
                    place.inside = at.place;
                    place.given = asked.given;
                    place.certain = at.certain;
                    if at.place.is_none() {
                        let name = place.name.trim_start_matches(':').to_string();
                        out.classes.insert(name, out.places.len());
                    }
                    out.places.push(place);
                    return Some(At {
                        place: Some(out.places.len() - 1),
                        ..TOP
                    });
                }
                "function_definition" => {
                    self.python_function(n, at, &mut out);
                    return None;
                }
                // In a class: `from helpers import make`.
                "import_statement" | "import_from_statement" => {
                    if let Some(p) = at.place {
                        let mut w = n.walk();
                        for c in n.children_by_field_name("name", &mut w) {
                            let name = self.text(c.child_by_field_name("alias").unwrap_or(c));
                            let name = name.split('.').next().unwrap_or(name);
                            out.places[p].class.methods.undecided(name);
                        }
                    }
                    return None;
                }
                // `pytestmark = pytest.mark.usefixtures("db")`.
                "assignment" => {
                    if let (None, Some(l), Some(r)) = (
                        at.place,
                        n.child_by_field_name("left"),
                        n.child_by_field_name("right"),
                    ) && l.kind() == "identifier"
                        && !self.bound.also.contains(self.text(l))
                    {
                        held.entry(self.text(l)).or_default().push(r);
                    }
                    let marks = n
                        .child_by_field_name("left")
                        .is_some_and(|l| self.text(l) == "pytestmark");
                    if let Some(right) = n.child_by_field_name("right").filter(|_| marks) {
                        let mut asked = Asked {
                            given: Some(BTreeSet::new()),
                            ..Asked::default()
                        };
                        self.mark_of(right, &mut asked);
                        if !at.certain {
                            asked.uses.clear();
                        }
                        let given = match at.place {
                            Some(p) => {
                                self.class_asks(&mut out.places[p].class, &asked);
                                &mut out.places[p].given
                            }
                            None => {
                                if !asked.uses.is_empty() {
                                    let way = Way {
                                        calls: asked.uses,
                                        hook: true,
                                        ..Way::default()
                                    };
                                    out.always.insert(":pytestmark".to_string());
                                    out.functions.add(":pytestmark".to_string(), way);
                                }
                                &mut out.given
                            }
                        };
                        match (&mut *given, asked.given) {
                            (Some(all), Some(names)) => all.extend(names),
                            (all, _) => *all = None,
                        }
                    }
                    self.python_assigned(n, at, &mut out);
                }
                "call" => {
                    let class = self
                        .python_made(n, &held)
                        .or_else(|| self.python_set(n).filter(|_| at.place.is_none()));
                    if let Some(class) = class {
                        // Nothing in the file can name it.
                        let name = format!(":type#{}", n.start_byte());
                        out.made.push((name, class));
                    }
                }
                "lambda" => return None,
                kind if is_compound(kind) => {
                    return Some(At {
                        certain: false,
                        ..at
                    });
                }
                _ => {}
            }
            Some(At {
                decorated: None,
                ..at
            })
        });
        out
    }

    /// What an assignment of a file or of a class body defines: `make =
    /// lambda self: None`, `TestMem.make = make`, `Base = PayTests`.
    fn python_assigned(&self, n: Node<'_>, at: At<'_>, out: &mut Read) {
        let (Some(left), Some(right)) = (
            n.child_by_field_name("left"),
            n.child_by_field_name("right"),
        ) else {
            return;
        };
        let place = match (at.place, left.kind()) {
            (Some(p), _) => Some(p),
            (None, "attribute") => {
                let of = left.child_by_field_name("object");
                let own = of.and_then(|o| out.classes.get(self.text(o)).copied());
                // One of another file is changed as an heir would.
                if let (None, Some(of), Some(name)) =
                    (own, of, left.child_by_field_name("attribute"))
                    && !is_plain_value(right)
                    && let Some(class) = self.python_changed(of, self.text(name))
                {
                    out.made.push((format!(":set#{}", n.start_byte()), class));
                }
                own
            }
            (None, _) => {
                // `test_a = compliance.test_a` is as good as an import.
                let to = matches!(right.kind(), "identifier" | "attribute")
                    .then(|| self.python_path(self.text(right)))
                    .flatten();
                if let Some((module, name)) = to.as_deref().and_then(|p| p.split_once(':'))
                    && !module.is_empty()
                    && left.kind() == "identifier"
                    && !name.starts_with(char::is_uppercase)
                {
                    let names = &mut out.takes.entry(module.to_string()).or_default().names;
                    names.push((name.to_string(), self.text(left).to_string()));
                }
                if let Some((name, class)) = renamed(n, self.source)
                    && self.bound.also.contains(name)
                    && let Some(base) = self.python_path(class)
                {
                    let class = Class {
                        bases: vec![base],
                        ..Class::default()
                    };
                    out.made.push((format!(":{name}"), class));
                }
                None
            }
        };
        let Some(p) = place.filter(|_| !is_plain_value(right)) else {
            return;
        };
        let mut names = BTreeSet::new();
        match left.child_by_field_name("attribute") {
            Some(a) if at.place.is_none() => {
                names.insert(self.text(a).to_string());
            }
            _ => names_in(left, self.source, &mut names),
        }
        let supplies = self.text(right).contains("fixture");
        let methods = &mut out.places[p].class.methods;
        for name in names {
            if supplies {
                methods.undecided(&fixture(&name));
            }
            methods.undecided(&name);
        }
    }

    /// The class at `of`, one of another file, with another method `name`.
    fn python_changed(&self, of: Node<'_>, name: &str) -> Option<Class> {
        let class = self.text(of);
        let named = matches!(of.kind(), "identifier" | "attribute")
            && super::bare(class).starts_with(char::is_uppercase);
        Some(Class {
            bases: vec![self.python_path(class).filter(|_| named)?],
            alters: [name.to_string()].into(),
            ..Class::default()
        })
    }

    /// `setattr(PayTests, "make", …)` of a file itself.
    fn python_set(&self, n: Node<'_>) -> Option<Class> {
        let call = self.call(n).filter(|c| c.callee == "setattr")?;
        let (of, name) = (call.args.first()?, call.args.get(1)?);
        self.python_changed(*of, self.named_by(*name))
    }

    /// The name that a text says, or any.
    fn named_by(&self, n: Node<'_>) -> &str {
        match n.kind() {
            "string" if !self.text(n).starts_with('f') => self.text(n).trim_matches(['"', '\'']),
            _ => ANYTHING,
        }
    }

    /// Whether the decorators of a class leave its methods as they are.
    fn only_marks(&self, decorated: Option<Node<'_>>) -> bool {
        const HARMLESS: &[&str] = &[
            "pytest.mark:",
            "unittest:",
            "django.test:",
            "django.test.utils:",
        ];
        parts(decorated)
            .iter()
            .filter(|d| d.kind() == "decorator")
            .all(|d| {
                let name = d.named_child(0).map_or("", |e| self.text(e));
                let name = name.split('(').next().unwrap_or(name).trim();
                name.starts_with("pytest.mark.")
                    || (self.python_path(name))
                        .is_some_and(|p| HARMLESS.iter().any(|h| p.starts_with(h)))
            })
    }

    /// Adds the names that the method `func` of a class gives something else
    /// (`cls.make = …`), or `*`.
    fn python_alters(&self, func: Node<'_>, class: &str, out: &mut BTreeSet<String>) {
        let own = |n: Option<Node<'_>>| {
            n.is_some_and(|n| {
                let of = self.text(n);
                matches!(of, "self" | "cls" | "type(self)" | "self.__class__") || of == class
            })
        };
        preorder(func, |n, _| {
            match n.kind() {
                "assignment" => {
                    let right = n.child_by_field_name("right");
                    let left = n.child_by_field_name("left");
                    let left = left.filter(|_| right.is_some_and(|r| !is_plain_value(r)));
                    let several = left.filter(|l| l.kind() != "attribute");
                    for l in parts(several).into_iter().chain(left) {
                        if l.kind() == "attribute"
                            && own(l.child_by_field_name("object"))
                            && let Some(name) = l.child_by_field_name("attribute")
                        {
                            out.insert(self.text(name).to_string());
                        }
                    }
                }
                "call" => {
                    if let Some(call) = self.call(n)
                        && (call.callee == "setattr" || call.callee.ends_with("patch.object"))
                        && own(call.args.first().copied())
                    {
                        let name = call.args.get(1).map_or(ANYTHING, |a| self.named_by(*a));
                        out.insert(name.to_string());
                    }
                }
                _ => {}
            }
            Visit::Descend
        });
    }

    /// The class that `type("Mem", (PayTests,), {"make": …})` makes.
    fn python_made(&self, n: Node<'_>, held: &Held<'_>) -> Option<Class> {
        let call = self.call(n)?;
        if !matches!(call.callee, "type" | "types.new_class" | "new_class") {
            return None;
        }
        let list = call.args.get(1)?;
        let bases = match list.kind() {
            "tuple" => parts(Some(*list))
                .into_iter()
                .flat_map(|b| self.python_bases(b, held))
                .collect(),
            _ => self.classes_in(*list, held),
        };
        if bases.is_empty() {
            return None;
        }
        let mut class = Class {
            bases,
            ..Class::default()
        };
        let body = call.args.get(2).filter(|b| b.kind() == "dictionary");
        let mut known = body.is_some();
        for part in parts(body.copied()) {
            let key = part.child_by_field_name("key");
            match key.filter(|k| k.kind() == "string") {
                Some(key) => {
                    let name = self.text(key).trim_matches(['"', '\'']);
                    class.methods.undecided(name);
                    class.methods.undecided(&fixture(name));
                }
                None => known = false,
            }
        }
        if !known {
            class.bases.push("?:".to_string());
        }
        Some(class)
    }

    /// What the marks of a class are for each of its tests, and for those of
    /// the classes that inherit from it.
    fn class_asks(&self, class: &mut Class, asked: &Asked) {
        for name in asked.given.iter().flatten() {
            class.methods.undecided(name);
        }
        if !asked.uses.is_empty() {
            let way = Way {
                calls: asked.uses.clone(),
                hook: true,
                ..Way::default()
            };
            class.methods.add("usefixtures#".to_string(), way);
        }
    }

    /// The bases that `b` stands for among those of a class: `PayTests`,
    /// `*BASES`, `with_store(PayTests)`.
    fn python_bases(&self, b: Node<'_>, held: &Held<'_>) -> Vec<String> {
        let mut out = match b.kind() {
            "attribute" | "subscript" => Vec::new(),
            "identifier" if !held.contains_key(self.text(b)) => Vec::new(),
            _ => self.classes_in(b, held),
        };
        if out.is_empty() || b.kind() == "identifier" {
            let base = self.python_base(b);
            // `try: from compliance import PayTests as Base`.
            if let Some((module, Some(name))) = self.bound.imports.get(self.text(b))
                && base.starts_with("?:")
            {
                out.insert(0, "?:".to_string());
                out.push(format!("{module}:{name}"));
            }
            out.push(base);
        }
        out
    }

    /// The classes that an expression names, itself or by a name of the
    /// file, behind one that is not known: what it makes of them does not
    /// show.
    fn classes_in(&self, n: Node<'_>, held: &Held<'_>) -> Vec<String> {
        const LONGEST: usize = 2_000;
        let mut names: BTreeSet<String> = BTreeSet::new();
        let mut next = vec![(n, true)];
        while let Some((n, first)) = next.pop() {
            if n.end_byte() - n.start_byte() > LONGEST || names.len() > MAX_BASES {
                continue;
            }
            preorder(n, |c, _| match c.kind() {
                "identifier" | "attribute" => {
                    let text = self.text(c);
                    if let Some(values) = held.get(text).filter(|_| first) {
                        next.extend(values.iter().take(MAX_BASES).map(|v| (*v, false)));
                    }
                    if super::bare(text).starts_with(char::is_uppercase) {
                        names.insert(self.python_base(c));
                    }
                    Visit::Skip
                }
                _ => Visit::Descend,
            });
        }
        match names.is_empty() {
            true => Vec::new(),
            false => std::iter::once("?:".to_string()).chain(names).collect(),
        }
    }

    fn python_base(&self, b: Node<'_>) -> String {
        let text = self.text(b).split('[').next().unwrap_or("").trim();
        let known = matches!(b.kind(), "identifier" | "attribute" | "subscript")
            .then(|| self.python_path(text))
            .flatten();
        known.unwrap_or_else(|| {
            let plain = text
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'));
            format!("?:{}", if plain { super::bare(text) } else { "" })
        })
    }

    /// What a Python test does whose every step is in subtests (`with
    /// self.subTest(…)`, `with subtests.test(…)`) that skip. All else only
    /// prepares that, in the test and before the skip in each.
    fn only_skipped_parts(&self, body: Node<'_>, name: &str) -> Option<Way> {
        let mut parts = Vec::new();
        let mut next = vec![body];
        while let Some(n) = next.pop() {
            match n.kind() {
                "block" => {
                    let mut w = n.walk();
                    next.extend(n.named_children(&mut w));
                }
                "for_statement" if n.child_by_field_name("alternative").is_none() => {
                    if self.may_check(n.child_by_field_name("right")?) {
                        return None;
                    }
                    next.extend(n.child_by_field_name("body"));
                }
                "with_statement" => {
                    let part = n.child_by_field_name("body")?;
                    let head = self.source.get(n.start_byte()..part.start_byte())?;
                    let callee = head.trim_start_matches("with").split('(').next()?.trim();
                    let one = matches!(callee, "self.subTest" | "subtests.test");
                    if !one || head.contains("),") || self.head_may_check(n, part) {
                        return None;
                    }
                    parts.push(part);
                }
                _ if self.prepares(n) => {}
                _ => return None,
            }
        }
        let skip = |part: &Node<'_>| {
            let mut out = Way::default();
            let mut w = part.walk();
            for n in part.named_children(&mut w) {
                let way = self.way(n, &[], name);
                out.calls.extend(way.calls);
                if way.skips.is_some() {
                    (out.skips, out.word) = (way.skips, way.word);
                }
                if out.skips.is_some() || !self.prepares(n) {
                    break;
                }
            }
            out
        };
        let mut ways: Vec<Way> = parts.iter().map(skip).collect();
        // Which helper skips is known later, and for one of them only.
        if ways.len() > 1 && ways.iter().any(|w| w.skips.is_none()) {
            return None;
        }
        ways.pop()
    }

    /// Whether the Python statement `n` checks and skips nothing.
    fn prepares(&self, n: Node<'_>) -> bool {
        match n.kind() {
            "expression_statement" => n.named_child(0).is_some_and(|c| {
                c.kind() == "string" || (c.kind() == "assignment" && !self.may_check(c))
            }),
            "comment" | "pass_statement" | "import_statement" | "import_from_statement" => true,
            _ => false,
        }
    }

    /// The same as [`Self::may_check`] of what a `with` is given: its first
    /// call opens the subtest.
    fn head_may_check(&self, with: Node<'_>, body: Node<'_>) -> bool {
        let mut calls = 0;
        preorder(with, |c, _| {
            if c.id() == body.id() {
                return Visit::Skip;
            }
            calls += usize::from(self.is_strange_call(c));
            Visit::Descend
        });
        calls > 1
    }

    /// Whether a Python value calls something that is not known to check
    /// nothing: `n = self.pay_ok(5)`.
    fn may_check(&self, value: Node<'_>) -> bool {
        let mut found = false;
        preorder(value, |c, _| {
            found |= self.is_strange_call(c);
            match found {
                true => Visit::Skip,
                false => Visit::Descend,
            }
        });
        found
    }

    fn is_strange_call(&self, n: Node<'_>) -> bool {
        const PLAIN: &[&str] = &[
            "bool",
            "bytes",
            "dict",
            "enumerate",
            "float",
            "frozenset",
            "int",
            "len",
            "list",
            "range",
            "reversed",
            "set",
            "str",
            "tuple",
            "zip",
        ];
        match n.kind() {
            "await" => true,
            "call" => {
                let f = n
                    .child_by_field_name("function")
                    .map_or("", |f| self.text(f));
                let own = self.defined.contains(f)
                    || self.bound.any.contains(f)
                    || self.bound.imports.contains_key(f);
                own || self.bound.star || !PLAIN.contains(&f)
            }
            _ => false,
        }
    }

    fn python_function(&self, n: Node<'_>, at: At<'_>, out: &mut Read) {
        let Some(body) = n.child_by_field_name("body") else {
            return;
        };
        let name = self.name(n);
        let asked = self.asked(at.decorated);
        let mut way = self.way(body, &[], name);
        let test = name.starts_with("test");
        let mut parts = None;
        if test
            && way.skips.is_none()
            && let Some(part) = self.only_skipped_parts(body, name)
        {
            parts = part.skips;
            way.calls.extend(part.calls);
        }
        if test || asked.fixture.is_some() {
            // They run before its own first line.
            let mut calls = match asked.patched || asked.strange {
                // Which arguments are fixtures does not show.
                true => Vec::new(),
                false => self.fixtures_of(n),
            };
            calls.extend(asked.uses.iter().cloned());
            calls.append(&mut way.calls);
            way.calls = calls;
        }
        if test {
            out.tests.entry(name.to_string()).or_default().push(Own {
                row: n.start_position().row,
                place: at.place,
                group: 0,
                way: way.clone(),
                given: asked.given,
                parts,
            });
        }
        if let Some(p) = at.place {
            let own = super::bare(&out.places[p].name).to_string();
            let alters = &mut out.places[p].class.alters;
            self.python_alters(body, &own, alters);
            if name == "__getattribute__" {
                alters.insert(ANYTHING.to_string());
            }
        }
        let coroutine = self.text(n).starts_with("async");
        let mut generates = false;
        preorder(body, |c, _| {
            generates |= c.kind() == "yield";
            match self.is_closure(c.kind()) || generates {
                true => Visit::Skip,
                false => Visit::Descend,
            }
        });
        let mut key = name.to_string();
        let mut always = false;
        if let Some(text) = &asked.fixture {
            let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
            let named = compact
                .split_once("name=")
                .map(|(_, n)| quoted(n).next().map(str::to_string));
            always = compact.contains("autouse=True");
            key = match named {
                Some(Some(n)) => fixture(&n),
                // `name=NAME`.
                Some(None) => return,
                None => fixture(name),
            };
            way.hook = match at.place {
                Some(_) => always,
                None => true,
            };
        } else {
            way.hook = match at.place {
                Some(_) => matches!(
                    name,
                    "setUp" | "asyncSetUp" | "setUpClass" | "setup_method" | "setup_class"
                ),
                None => matches!(
                    name,
                    "setUpModule" | "setup_module" | "pytest_runtest_setup"
                ),
            };
        }
        // What a call of a coroutine or a generator does, it does later.
        let later = (coroutine || generates) && asked.fixture.is_none() && !way.hook;
        let sure = at.certain && !asked.strange && !later;
        let named = match at.place {
            Some(p) => &mut out.places[p].class.methods,
            None => {
                if asked.fixture.is_none() {
                    key = format!(":{key}");
                    always = way.hook;
                }
                if always {
                    out.always.insert(key.clone());
                }
                &mut out.functions
            }
        };
        match sure {
            true => named.add(key, way),
            false => named.undecided(&key),
        }
    }

    fn name(&self, n: Node<'_>) -> &str {
        n.child_by_field_name("name")
            .map_or("", |n| self.text(n).trim_matches('`'))
    }

    /// `pkg.Base` of `pkg.Base<T>(x)`.
    fn type_name(&self, n: Node<'_>) -> &str {
        let text = self.text(n);
        text.split(['<', '(', ' ', '\n', '['])
            .next()
            .unwrap_or(text)
    }

    fn place(&self, n: Node<'_>, name: String, class: Class) -> Place {
        Place {
            name,
            rows: (n.start_position().row, n.end_position().row),
            outer: None,
            inside: None,
            certain: true,
            class,
            given: Some(BTreeSet::new()),
        }
    }

    /// The names of the annotations of a declaration.
    fn annotations(&self, n: Node<'_>) -> Vec<&str> {
        let mut out = Vec::new();
        let mut w = n.walk();
        for c in n.named_children(&mut w) {
            if !matches!(c.kind(), "modifiers" | "attribute_list") {
                continue;
            }
            let mut w = c.walk();
            for a in c.named_children(&mut w) {
                if !matches!(a.kind(), "annotation" | "marker_annotation" | "attribute") {
                    continue;
                }
                let text = self.type_name(a).trim_start_matches('@');
                let name = text.rsplit(['.', ':']).next().unwrap_or(text);
                out.push(name.strip_suffix("Attribute").unwrap_or(name));
            }
        }
        out
    }

    /// Java, Kotlin and C#: hooks are known by their annotations.
    fn classes(&self, root: Node<'_>) -> Read {
        const JVM: &[&str] = &[
            "BeforeEach",
            "BeforeAll",
            "Before",
            "BeforeClass",
            "BeforeMethod",
            "BeforeTest",
            "BeforeSuite",
        ];
        const NET: &[&str] = &["SetUp", "OneTimeSetUp", "TestInitialize", "ClassInitialize"];
        let hooks = match self.language {
            Language::CSharp => NET,
            _ => JVM,
        };
        let mut out = Read::default();
        // What is around each class: its packages and classes.
        let mut around: Vec<Vec<String>> = Vec::new();
        let outside = self.outside();
        let mut spaces: Vec<Vec<String>> = Vec::new();
        // The group stands for the namespace here, counted from 1.
        preorder_with(root, TOP, |n, at| {
            let at = *at;
            let kind = n.kind();
            let inside = |around: &[Vec<String>], spaces: &[Vec<String>]| match at.place {
                Some(p) => around[p].clone(),
                None => match at.group {
                    0 => outside.clone(),
                    g => spaces[g - 1].clone(),
                },
            };
            match kind {
                "namespace_declaration" => {
                    let mut inside = inside(&around, &spaces);
                    go_inside(&mut inside, self.name(n).split('.'), n.start_byte());
                    spaces.push(inside);
                    return Some(At {
                        group: spaces.len(),
                        ..at
                    });
                }
                "class_declaration"
                | "record_declaration"
                | "object_declaration"
                | "interface_declaration"
                | "enum_declaration"
                | "struct_declaration" => {
                    let nested = self.annotations(n).contains(&"Nested");
                    let mut inside = inside(&around, &spaces);
                    let mut bases = Vec::new();
                    let mut w = n.walk();
                    for c in n.named_children(&mut w) {
                        let list = match c.kind() {
                            "superclass" | "base_list" | "delegation_specifiers" => c,
                            "super_interfaces" | "extends_interfaces" => {
                                match c.named_child(0).filter(|l| l.kind() == "type_list") {
                                    Some(l) => l,
                                    None => c,
                                }
                            }
                            _ => continue,
                        };
                        let mut w = list.walk();
                        bases.extend(
                            list.named_children(&mut w)
                                .filter(|b| {
                                    b.kind() != "argument_list" && !b.kind().contains("comment")
                                })
                                .map(|b| self.paths(self.type_name(b), &inside)),
                        );
                    }
                    let mut w = n.walk();
                    let class = Class {
                        bases,
                        part: self.language == Language::CSharp
                            && n.children(&mut w)
                                .any(|c| c.kind() == "modifier" && self.text(c) == "partial"),
                        ..Class::default()
                    };
                    let name = self.name(n).to_string();
                    let mut place = self.place(n, full_name(&inside, &name), class);
                    place.outer = at.place.filter(|_| nested);
                    place.inside = at.place;
                    place.certain = at.certain;
                    out.places.push(place);
                    go_inside(&mut inside, [name.as_str()].into_iter(), n.start_byte());
                    around.push(inside);
                    return Some(At {
                        place: Some(out.places.len() - 1),
                        ..TOP
                    });
                }
                "type_alias" => {
                    let mut w = n.walk();
                    let to = n.named_children(&mut w).last();
                    if let (Some(name), Some(to)) = (n.child_by_field_name("type"), to) {
                        let inside = inside(&around, &spaces);
                        let class = Class {
                            bases: vec![self.paths(self.type_name(to), &inside)],
                            ..Class::default()
                        };
                        out.made.push((full_name(&inside, self.text(name)), class));
                    }
                    return None;
                }
                "method_declaration"
                | "function_declaration"
                | "constructor_declaration"
                | "compact_constructor_declaration"
                | "secondary_constructor"
                | "anonymous_initializer" => {
                    self.method(n, at, hooks, &mut out);
                    return None;
                }
                "lambda_literal"
                | "lambda_expression"
                | "object_creation_expression"
                | "object_literal" => return None,
                kind if is_compound(kind) => {
                    return Some(At {
                        certain: false,
                        ..at
                    });
                }
                _ => {}
            }
            Some(at)
        });
        for (name, full) in &self.shared {
            let class = Class {
                bases: vec![full.clone()],
                ..Class::default()
            };
            out.made.push((name.clone(), class));
        }
        out
    }

    fn method(&self, n: Node<'_>, at: At<'_>, hooks: &[&str], out: &mut Read) {
        let body = n.child_by_field_name("body").or_else(|| {
            let mut w = n.walk();
            n.named_children(&mut w).find(|c| {
                matches!(
                    c.kind(),
                    "function_body" | "block" | "arrow_expression_clause"
                )
            })
        });
        let named = matches!(n.kind(), "method_declaration" | "function_declaration");
        if !named {
            // The runner makes an object for each test. A base's constructor
            // runs whatever its heirs declare, if it is the only one.
            let (Some(p), Some(body)) = (at.place, body) else {
                return;
            };
            let mut way = self.way(body, &[], "");
            way.hook = true;
            let class = &mut out.places[p];
            let key = match n.kind() {
                "anonymous_initializer" => {
                    format!("init#{}{}", class.name, n.start_position().row)
                }
                _ => format!("constructor#{}", class.name),
            };
            match at.certain {
                true => class.class.methods.add(key, way),
                false => class.class.methods.undecided(&key),
            }
            return;
        }
        let name = self.name(n).to_string();
        let marks = self.annotations(n);
        let mut way = body.map(|b| self.way(b, &[], &name)).unwrap_or_default();
        way.hook = marks.iter().any(|m| hooks.contains(m));
        let mut w = n.walk();
        let coroutine = self.language == Language::CSharp
            && n.children(&mut w)
                .any(|c| c.kind() == "modifier" && self.text(c) == "async");
        // An abstract one, one whose failure its task keeps, and one that
        // some builds do not call.
        let sure = at.certain
            && body.is_some()
            && (way.hook || !coroutine)
            && !marks.contains(&"Conditional");
        match at.place {
            Some(p) => {
                out.tests.entry(name.clone()).or_default().push(Own {
                    row: n.start_position().row,
                    place: at.place,
                    group: 0,
                    way: way.clone(),
                    given: Some(BTreeSet::new()),
                    parts: None,
                });
                let methods = &mut out.places[p].class.methods;
                match sure {
                    true => methods.add(name, way),
                    false => methods.undecided(&name),
                }
            }
            None => {
                let key = format!(":{name}");
                match sure {
                    true => out.functions.add(key, way),
                    false => out.functions.undecided(&key),
                }
            }
        }
    }

    fn ruby(&self, root: Node<'_>) -> Read {
        const TEST: &[&str] = &["it", "specify", "example", "scenario", "test", "should"];
        const VISIBLE: &[&str] = &["private", "protected", "public", "memoize"];
        let mut out = Read::default();
        out.groups.push(group((0, usize::MAX), None, None));
        let mut around: Vec<Vec<String>> = Vec::new();
        // The blocks that each function of no class is defined in.
        let mut within: BTreeMap<String, usize> = BTreeMap::new();
        preorder_with(root, TOP, |n, at| {
            let at = *at;
            let row = n.start_position().row;
            match n.kind() {
                "class" | "module" => {
                    let mut inside = at.place.map(|p| around[p].clone()).unwrap_or_default();
                    let base = n
                        .child_by_field_name("superclass")
                        .and_then(|s| s.named_child(0));
                    let bases = base
                        .map(|b| vec![self.ruby_path(b, &inside)])
                        .unwrap_or_default();
                    let mut class = Class {
                        bases,
                        part: n.kind() == "class" && base.is_none(),
                        ..Class::default()
                    };
                    // A macro without an argument: `uses_store`.
                    let body = parts(n.child_by_field_name("body"));
                    if (body.iter())
                        .any(|b| b.kind() == "identifier" && !is_ruby_macro(self.text(*b)))
                    {
                        class.alters.insert(ANYTHING.to_string());
                    }
                    let name = self.name(n).trim_start_matches("::").replace("::", ".");
                    let mut place = self.place(n, full_name(&inside, &name), class);
                    place.inside = at.place;
                    place.certain = at.certain;
                    out.places.push(place);
                    go_inside(&mut inside, [name.as_str()].into_iter(), n.start_byte());
                    around.push(inside);
                    return Some(At {
                        place: Some(out.places.len() - 1),
                        group: at.group,
                        ..TOP
                    });
                }
                "method" => {
                    let name = self.name(n).to_string();
                    let mut way = n
                        .child_by_field_name("body")
                        .map(|b| self.way(b, &[], &name))
                        .unwrap_or_default();
                    match at.place {
                        Some(p) => {
                            way.hook = matches!(name.as_str(), "setup" | "before_setup");
                            if name.starts_with("test") {
                                out.tests.entry(name.clone()).or_default().push(Own {
                                    row,
                                    place: at.place,
                                    group: at.group,
                                    way: way.clone(),
                                    given: Some(BTreeSet::new()),
                                    parts: None,
                                });
                            }
                            let methods = &mut out.places[p].class.methods;
                            match at.certain {
                                true => methods.add(name, way),
                                false => methods.undecided(&name),
                            }
                        }
                        None => {
                            let key = format!(":{name}");
                            within.insert(key.clone(), at.group);
                            match at.certain {
                                true => out.functions.add(key, way),
                                false => out.functions.undecided(&key),
                            }
                        }
                    }
                    return None;
                }
                "singleton_method" => {
                    // What a module does to the class that includes it.
                    if let Some(p) = at.place
                        && matches!(self.name(n), "included" | "prepended" | "extended")
                    {
                        let alters = &mut out.places[p].class.alters;
                        alters.insert(ANYTHING.to_string());
                    }
                    return None;
                }
                "singleton_class"
                | "argument_list"
                | "operator_assignment"
                | "binary"
                | "array"
                | "hash" => return Some(At { apart: true, ..at }),
                "assignment" => {
                    let parts = [
                        n.child_by_field_name("left"),
                        n.child_by_field_name("right"),
                    ];
                    if let [Some(l), Some(r)] = parts
                        && l.kind() == "constant"
                        && matches!(r.kind(), "constant" | "scope_resolution" | "conditional")
                    {
                        let inside = at.place.map(|p| around[p].clone()).unwrap_or_default();
                        let mut bases = Vec::new();
                        if r.kind() == "conditional" {
                            // `Base = defined?(X) ? X : PayTest`.
                            bases.push("?:".to_string());
                            for of in ["consequence", "alternative"] {
                                bases.extend(
                                    r.child_by_field_name(of)
                                        .map(|c| self.ruby_path(c, &inside)),
                                );
                            }
                        } else {
                            bases.push(self.ruby_path(r, &inside));
                        }
                        let class = Class {
                            bases,
                            ..Class::default()
                        };
                        out.made.push((full_name(&inside, self.text(l)), class));
                    }
                    return Some(At { apart: true, ..at });
                }
                "alias" => {
                    let name = n.child_by_field_name("name").map(|n| self.text(n));
                    if let (Some(p), Some(name)) = (at.place, name) {
                        let methods = &mut out.places[p].class.methods;
                        methods.undecided(name.trim_start_matches(':'));
                    }
                    return None;
                }
                "call" => return self.ruby_call(n, at, TEST, VISIBLE, &around, &mut out),
                kind if is_compound(kind) => {
                    return Some(At {
                        certain: false,
                        ..at
                    });
                }
                _ => {}
            }
            Some(at)
        });
        // A method of one block is none of the next.
        let outer: Vec<Option<usize>> = out.groups.iter().map(|g| g.outer).collect();
        let sees = |g: usize, name: &str| {
            within.get(&format!(":{name}")).is_none_or(|&of| {
                std::iter::successors(Some(g), |&g| outer[g])
                    .take(super::MAX_BASES)
                    .any(|g| g == of)
            })
        };
        let hold = |way: &mut Way, g: usize| {
            way.calls.retain(|c| match c {
                To::Either(name) => sees(g, name),
                _ => true,
            });
        };
        for (g, group) in out.groups.iter_mut().enumerate() {
            for (_, _, way) in &mut group.hooks {
                hold(way, g);
            }
        }
        for own in out.tests.values_mut().flatten() {
            hold(&mut own.way, own.group);
        }
        for (name, way) in &mut out.functions.ways {
            hold(way, within.get(name).copied().unwrap_or(0));
        }
        out
    }

    /// The names a constant of a Ruby file may have.
    fn ruby_path(&self, n: Node<'_>, inside: &[String]) -> String {
        match n.kind() {
            "constant" | "scope_resolution" => self.paths(self.text(n), inside),
            _ => "?:".to_string(),
        }
    }

    fn ruby_call<'t>(
        &self,
        n: Node<'t>,
        at: At<'t>,
        test: &[&str],
        visible: &[&str],
        around: &[Vec<String>],
        out: &mut Read,
    ) -> Option<At<'t>> {
        let (m, on) = rb::call_parts(n, self.source)?;
        let on = on.map(|r| self.text(r));
        let block = n.child_by_field_name("block");
        let args = self.call(n).map(|c| c.args).unwrap_or_default();
        let row = n.start_position().row;
        let open = At {
            certain: false,
            ..at
        };
        if let (Some("Class"), "new", Some(base)) = (on, m, args.first()) {
            let inside = at.place.map(|p| around[p].clone()).unwrap_or_default();
            let mut class = Class {
                bases: vec![self.ruby_path(*base, &inside)],
                ..Class::default()
            };
            let body = block.and_then(|b| b.child_by_field_name("body"));
            for part in parts(body) {
                match part.kind() {
                    "method" => class.methods.undecided(self.name(part)),
                    _ if class.bases.len() == 1 => class.bases.push("?:".to_string()),
                    _ => {}
                }
            }
            // Nothing in the file can name it.
            out.made.push((format!("new#{}", n.start_byte()), class));
        }
        // `Q.class_eval do`, `Q.include(Mem)`: as an heir would.
        let receiver = n
            .child_by_field_name("receiver")
            .filter(|r| matches!(r.kind(), "constant" | "scope_resolution"));
        if let Some(of) = receiver
            && let Some(mut class) = self.ruby_changed(m, &args)
        {
            let inside = at.place.map(|p| around[p].clone()).unwrap_or_default();
            if matches!(m, "include" | "prepend") {
                let modules = args.iter().map(|a| self.ruby_path(*a, &inside));
                class.bases.extend(modules);
            }
            class.bases.push(self.ruby_path(of, &inside));
            out.made
                .push((format!("changed#{}", n.start_byte()), class));
        }
        if let Some(p) = at.place.filter(|_| !at.apart) {
            let alters = &mut out.places[p].class.alters;
            if m == "extend" {
                for a in &args {
                    let path = self.ruby_path(*a, &around[p]);
                    if !matches!(
                        self.text(*a),
                        "Forwardable" | "SingleForwardable" | "T::Sig"
                    ) {
                        alters.insert(format!("+{path}"));
                    }
                }
            }
            let given = |a: &Node<'_>| a.kind() == "self";
            let strange = match on {
                None | Some("self") => {
                    !is_ruby_macro(m)
                        || m == "define_method" && !args.first().is_some_and(|a| self.is_told(*a))
                }
                // `Store.install(self)`.
                Some(_) => args.iter().any(given),
            };
            if strange {
                alters.insert(ANYTHING.to_string());
            }
        }
        if !matches!(on, None | Some("RSpec" | "self")) {
            return Some(open);
        }
        // What stands in `teardown do` is no macro of the class.
        let open = At {
            apart: at.apart || block.is_some(),
            ..open
        };
        if let Some(p) = at.place {
            for name in ruby_defines(n, self.source) {
                out.places[p].class.methods.undecided(&name);
            }
        }
        let named = |a: &Node<'_>| self.text(*a).trim_matches(['"', '\'', ':']).to_string();
        let shares = matches!(
            m,
            "shared_context" | "shared_examples" | "shared_examples_for"
        );
        if shares || (block.is_some() && rb::group_description(n, self.source).is_some()) {
            let name = shares.then(|| args.first().map(named)).flatten();
            let rows = (row, n.end_position().row);
            out.groups.push(group(rows, Some(at.group), name));
            return Some(At {
                group: out.groups.len() - 1,
                ..at
            });
        }
        let mut hook = None;
        match m {
            "before" | "setup" | "prepend_before" | "append_before" | "let!" | "subject!"
            | "around"
                if at.certain =>
            {
                // `before(:each, :db)` is for tests so marked.
                let all = matches!(m, "let!" | "subject!")
                    || args.iter().all(|a| {
                        matches!(self.text(*a), ":each" | ":all" | ":example" | ":context")
                    });
                if let Some(b) = block.filter(|_| all) {
                    let body = b.child_by_field_name("body");
                    hook = Some(match m {
                        // RSpec leaves an example that its hook never runs
                        // pending.
                        "around" => Way {
                            skips: self.never_runs(b).then_some(row + 1),
                            ..Way::default()
                        },
                        _ => body.map(|b| self.way(b, &[], m)).unwrap_or_default(),
                    });
                } else if m == "setup"
                    && block.is_none()
                    && args.iter().all(|a| a.kind() == "simple_symbol")
                {
                    // `setup :needs_db`. With `if:` it is for some tests.
                    hook = Some(Way {
                        calls: args.iter().map(|a| To::Either(named(a))).collect(),
                        ..Way::default()
                    });
                }
            }
            "include" | "prepend" => {
                if let Some(p) = at.place {
                    let inside = around[p][..around[p].len() - 1].to_vec();
                    let place = &mut out.places[p];
                    // Nearer than the class it extends.
                    for a in args.iter().rev() {
                        let path = match at.certain {
                            true => {
                                let mut within = inside.clone();
                                within.push(around[p][inside.len()].clone());
                                self.ruby_path(*a, &within)
                            }
                            false => "?:".to_string(),
                        };
                        place.class.bases.insert(0, path);
                    }
                    // Its methods come before the class's own.
                    place.certain &= m == "include";
                } else {
                    let modules = args.iter().map(|a| self.ruby_path(*a, &[]));
                    out.groups[at.group].modules.extend(modules);
                }
            }
            "include_context" | "include_examples" => {
                let name = args.first().filter(|_| at.certain).map(named);
                // Under a condition it is as good as not known.
                out.groups[at.group].includes.push(name.unwrap_or_default());
            }
            m if test.contains(&m) => {
                if let (Some(b), Some(title)) = (
                    block.and_then(|b| b.child_by_field_name("body")),
                    args.first(),
                ) {
                    let title = self.text(*title).trim_matches(['"', '\'']);
                    out.tests.entry(title.to_string()).or_default().push(Own {
                        row,
                        place: at.place,
                        group: at.group,
                        way: self.way(b, &[], ""),
                        given: Some(BTreeSet::new()),
                        parts: None,
                    });
                }
                return None;
            }
            m if visible.contains(&m) => return Some(at),
            _ => {}
        }
        let Some(way) = hook else { return Some(open) };
        match at.place {
            // In a class it is inherited as a method is.
            Some(p) if at.group == 0 => {
                let key = format!("{m}#{}{}", out.places[p].name, row + 1);
                let way = Way { hook: true, ..way };
                out.places[p].class.methods.add(key, way);
            }
            _ => out.groups[at.group]
                .hooks
                .push((m.to_string(), row + 1, way)),
        }
        None
    }

    /// What the call of `m` on a class from outside adds to it, but for the
    /// modules that it includes.
    fn ruby_changed(&self, m: &str, args: &[Node<'_>]) -> Option<Class> {
        const DEFINES: &[&str] = &[
            "define_method",
            "alias_method",
            "undef_method",
            "remove_method",
            "attr_reader",
            "attr_accessor",
            "attr_writer",
            "class_eval",
            "class_exec",
            "module_eval",
            "module_exec",
        ];
        let sent = matches!(m, "send" | "public_send" | "__send__");
        let first = args.first().map(|a| self.text(*a).trim_start_matches(':'));
        let (what, name) = match sent {
            true => (first?, args.get(1)),
            false => (m, args.first()),
        };
        let includes = matches!(what, "include" | "prepend");
        if !includes && !DEFINES.contains(&what) {
            return None;
        }
        let mut class = Class::default();
        if sent && includes {
            class.alters.insert(ANYTHING.to_string());
        } else if !includes {
            let one = matches!(what, "define_method" | "alias_method");
            let name = name.filter(|a| one && self.is_told(**a));
            let name = name.map_or(ANYTHING, |a| self.text(*a).trim_matches([':', '"', '\'']));
            class.alters.insert(name.to_string());
        }
        Some(class)
    }

    /// Whether the name that `define_method` is given shows, or at least
    /// that it is one of a test.
    fn is_told(&self, n: Node<'_>) -> bool {
        let text = self.text(n).trim_start_matches([':', '"', '\'']);
        match n.kind() {
            "simple_symbol" => true,
            "string" | "delimited_symbol" => !text.contains("#{") || text.starts_with("test"),
            _ => false,
        }
    }

    /// Whether an `around` hook never runs its example: it has the example
    /// by one plain name, and does not name it.
    fn never_runs(&self, block: Node<'_>) -> bool {
        let example = parameters(block, self.source);
        let plain = block
            .child_by_field_name("parameters")
            .is_some_and(|p| p.named_child_count() == 1);
        let ([example], true) = (&example[..], plain) else {
            // `_1.run`, `it.run`, `|*args|`.
            return false;
        };
        let Some(body) = block.child_by_field_name("body") else {
            return true;
        };
        let mut found = false;
        preorder(body, |n, _| {
            // `yield`, `binding`, `instance_exec(&ex)`: any may run it.
            found |= matches!(n.kind(), "yield" | "block_argument" | "super")
                || (n.kind() == "identifier"
                    && (self.text(n) == example || self.text(n) == "binding"));
            if found { Visit::Stop } else { Visit::Descend }
        });
        !found
    }

    fn javascript(&self, root: Node<'_>) -> Read {
        const HOOKS: &[&str] = &[
            "before",
            "beforeEach",
            "beforeAll",
            "setup",
            "suiteSetup",
            "test.beforeEach",
            "test.beforeAll",
        ];
        let mut out = Read::default();
        out.groups.push(group((0, usize::MAX), None, None));
        // A word that the project has for itself is not the framework's.
        let is_ours = |callee: &str| {
            let first = callee.split('.').next().unwrap_or(callee);
            let known = self.defined.contains(first)
                || self.bound.from_project.contains(first)
                || self.bound.any.contains(first);
            // Playwright's `test` is extended in a file of the project.
            known && first != "test"
        };
        preorder_with(root, TOP, |n, at| {
            let at = *at;
            let open = At {
                certain: false,
                ..at
            };
            match n.kind() {
                "function_declaration" | "generator_function_declaration" => {
                    // `this` is the caller's only when it is passed on, so
                    // what a helper skips by itself is `pending()`.
                    let key = format!(":{}", self.name(n));
                    let body = n.child_by_field_name("body");
                    let later =
                        n.kind() != "function_declaration" || self.text(n).starts_with("async");
                    match body.filter(|_| at.certain && !later) {
                        Some(body) => out.functions.add(key, self.way(body, &[], self.name(n))),
                        None => out.functions.undecided(&key),
                    }
                    return None;
                }
                "call_expression" => {
                    let Some(call) = self.call(n) else {
                        return Some(open);
                    };
                    let func = |a: &&Node<'_>| {
                        matches!(a.kind(), "arrow_function" | "function_expression")
                    };
                    let given = call.args.iter().find(func).copied();
                    let line = n.start_position().row + 1;
                    if is_ours(call.callee) {
                        return Some(open);
                    }
                    if HOOKS.contains(&call.callee) {
                        if let Some(f) = given.filter(|_| at.certain)
                            && let Some(body) = f.child_by_field_name("body")
                        {
                            let mut handles = parameters(f, self.source);
                            // An arrow function has no `this` of its own.
                            if f.kind() == "function_expression" {
                                handles.push("this".to_string());
                            }
                            let way = self.way(body, &handles, "");
                            let hook = (call.callee.to_string(), line, way);
                            out.groups[at.group].hooks.push(hook);
                        }
                        return None;
                    }
                    // Playwright: at the head of a group it skips the group.
                    if at.certain
                        && matches!(call.callee, "test.skip" | "test.fixme")
                        && self.skips(&call, &[])
                    {
                        let way = Way {
                            skips: Some(line),
                            ..Way::default()
                        };
                        let hook = (call.callee.to_string(), line, way);
                        out.groups[at.group].hooks.push(hook);
                        return None;
                    }
                    let first = call.callee.split('.').next().unwrap_or("");
                    let suite = matches!(first, "describe" | "context" | "suite")
                        || call.callee.starts_with("test.describe");
                    if suite && given.is_some() && at.certain {
                        let rows = (n.start_position().row, n.end_position().row);
                        out.groups.push(group(rows, Some(at.group), None));
                        return Some(At {
                            group: out.groups.len() - 1,
                            ..at
                        });
                    }
                    return Some(open);
                }
                // The function a group is given is where its hooks stand.
                "arrow_function" | "function_expression" | "arguments" => {}
                "class_declaration" | "method_definition" => return None,
                kind if is_compound(kind) => return Some(open),
                _ => {}
            }
            Some(at)
        });
        out
    }

    /// Go: the helpers that are given a test, and the methods of types,
    /// which may be suites.
    fn go(&self, root: Node<'_>) -> Read {
        let mut out = Read::default();
        let sure = !is_constrained(self.source);
        let file = {
            use std::hash::{Hash, Hasher};
            let mut h = std::hash::DefaultHasher::new();
            self.source.hash(&mut h);
            h.finish()
        };
        let mut at: BTreeMap<String, usize> = BTreeMap::new();
        let mut class = |out: &mut Read, name: String| -> usize {
            *at.entry(name.clone()).or_insert_with(|| {
                out.places.push(Place {
                    name,
                    rows: (0, 0),
                    outer: None,
                    inside: None,
                    certain: true,
                    class: Class::default(),
                    given: Some(BTreeSet::new()),
                });
                out.places.len() - 1
            })
        };
        let mut w = root.walk();
        for n in root.named_children(&mut w) {
            match n.kind() {
                "type_declaration" => {
                    let mut w = n.walk();
                    for spec in n.named_children(&mut w) {
                        let (Some(name), Some(ty)) = (
                            spec.child_by_field_name("name"),
                            spec.child_by_field_name("type"),
                        ) else {
                            continue;
                        };
                        let mut w = ty.walk();
                        let fields = ty
                            .named_children(&mut w)
                            .find(|f| f.kind() == "field_declaration_list");
                        let Some(fields) = fields else { continue };
                        let mut w = fields.walk();
                        let bases: Vec<String> = fields
                            .named_children(&mut w)
                            .filter(|f| f.kind() == "field_declaration")
                            .filter(|f| f.child_by_field_name("name").is_none())
                            .filter_map(|f| f.child_by_field_name("type"))
                            .map(|t| self.type_name(t).trim_start_matches('*').to_string())
                            .collect();
                        let p = class(&mut out, self.text(name).to_string());
                        out.places[p].class.bases = bases;
                        out.places[p].class.declared.insert(file);
                    }
                }
                "function_declaration" | "method_declaration" => {
                    let Some(body) = n.child_by_field_name("body") else {
                        continue;
                    };
                    let name = self.name(n).to_string();
                    let mut handles = decl::go_testing_names(n, self.source);
                    let receiver = n
                        .child_by_field_name("receiver")
                        .and_then(|r| r.named_child(0));
                    let Some(receiver) = receiver else {
                        if !handles.is_empty() && !name.starts_with("Test") {
                            let way = self.way(body, &handles, &name);
                            let key = format!(":{name}");
                            match sure {
                                true => out.functions.add(key, way),
                                false => out.functions.undecided(&key),
                            }
                        }
                        continue;
                    };
                    let Some(ty) = receiver.child_by_field_name("type") else {
                        continue;
                    };
                    if let Some(r) = receiver.child_by_field_name("name") {
                        handles.push(format!("{}.T()", self.text(r)));
                    }
                    let mut way = self.way(body, &handles, &name);
                    way.hook = matches!(name.as_str(), "SetupSuite" | "SetupTest" | "BeforeTest");
                    let ty = self.type_name(ty).trim_start_matches('*').to_string();
                    let p = class(&mut out, ty);
                    let methods = &mut out.places[p].class.methods;
                    match sure {
                        true => methods.add(name, way),
                        false => methods.undecided(&name),
                    }
                }
                _ => {}
            }
        }
        out
    }
}
