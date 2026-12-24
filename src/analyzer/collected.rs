//! Tests that are written but that their runner never runs.
//!
//! JUnit 5 runs a `@Test` method only when it is not private, not static and
//! returns nothing, and only in a top-level, static or `@Nested` class; it
//! says nothing (or, from 5.13, prints a warning) about the others. pytest
//! collects a class named `Test…` without a constructor. A test outside
//! these rules passes whatever the code does, so it counts as skipped
//! (CP002), with the reason.
//!
//! JUnit 4 and TestNG have other rules, and report what they cannot run: a
//! file that uses them is left alone, as is every class with an annotation or
//! base that may change what is run.

use super::inert::named;
use super::{clip_snippet, node_text};
use crate::language::Language;
use crate::model::{Confidence, FileAnalysis, Finding, FindingKind, Severity};
use crate::walk::{Visit, preorder, preorder_with};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

/// What the repository says about how pytest collects a file's classes.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Collection {
    /// Classes derived from nothing that has rules of its own, and from
    /// which nothing derives.
    pub bare: BTreeSet<String>,
    /// The project names its test classes or functions its own way
    /// (`python_classes`).
    pub renamed: bool,
    /// Java, Kotlin: the classes that a file of the package extends.
    #[serde(default)]
    pub extended: BTreeSet<String>,
    /// Python: the classes pytest does not collect, nor what extends them,
    /// each with why.
    #[serde(default)]
    pub refused: BTreeMap<String, String>,
}

/// The classes a Java or Kotlin file extends, by their last name: `Base` of
/// `class A extends Outer.Base<Order>`.
pub(crate) fn extended_classes(root: Node<'_>, source: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    preorder(root, |n, _| {
        if matches!(n.kind(), "superclass" | "delegation_specifier") {
            let text = node_text(n, source).trim();
            let text = text.strip_prefix("extends").unwrap_or(text);
            let name = text.split(['<', '(', '{']).next().unwrap_or(text).trim();
            let name = name.rsplit('.').next().unwrap_or(name).trim();
            // `extends @NonNull Base`
            out.insert(
                name.rsplit(char::is_whitespace)
                    .next()
                    .unwrap_or(name)
                    .to_string(),
            );
        }
        Visit::Descend
    });
    out
}

/// Marks the tests of a file that never run.
pub(super) fn mark(
    language: Language,
    root: Node<'_>,
    source: &str,
    file: &str,
    collection: &Collection,
    setup: super::setup::FileSetup,
    analysis: &mut FileAnalysis,
) {
    if analysis.tests.is_empty() {
        return;
    }
    // Why each test does not run, by its line.
    let why = match language {
        Language::Java | Language::Kotlin => {
            jupiter(language, root, source, file, collection, setup)
        }
        Language::Python => pytest(root, source, collection, setup),
        _ => return,
    };
    if why.is_empty() {
        return;
    }
    let lines: Vec<&str> = source.lines().collect();
    let mut unran: Vec<(usize, usize)> = Vec::new();
    let mut found = Vec::new();
    for t in &mut analysis.tests {
        let Some(why) = why.get(&t.line).filter(|_| !t.skipped) else {
            continue;
        };
        t.skipped = true;
        unran.push((t.line, t.end_line));
        found.push(Finding {
            kind: FindingKind::SkippedTest,
            severity: Severity::High,
            confidence: Confidence::High,
            file: file.to_string(),
            line: t.line,
            column: 1,
            symbol: t.name.clone(),
            message: format!("Test `{}` never runs: {why}", t.name),
            snippet: clip_snippet(lines.get(t.line - 1).unwrap_or(&"").trim()),
        });
    }
    // What a test that runs would be told about its checks.
    unran.sort_unstable();
    analysis.findings.retain(|f| {
        !matches!(
            f.kind,
            FindingKind::AssertionlessTest
                | FindingKind::DisconnectedAssertion
                | FindingKind::IgnoredProductionReturn
        ) || {
            let i = unran.partition_point(|u| u.0 <= f.line);
            i == 0 || unran[i - 1].1 < f.line
        }
    });
    analysis.findings.extend(found);
}

/// The imports of a Java or Kotlin file.
fn imports(source: &str) -> Vec<&str> {
    source
        .lines()
        .map(str::trim)
        .filter_map(|l| l.strip_prefix("import "))
        .map(|l| l.split(';').next().unwrap_or(l).trim())
        .collect()
}

/// Annotations that say nothing about whether a class is run.
fn is_neutral(annotation: &str) -> bool {
    let name = annotation
        .trim_start_matches('@')
        .split('(')
        .next()
        .unwrap_or("");
    matches!(
        name.rsplit('.').next().unwrap_or(name),
        "DisplayName"
            | "DisplayNameGeneration"
            | "Execution"
            | "ExtendWith"
            | "Order"
            | "Suppress"
            | "SuppressWarnings"
            | "Tag"
            | "TestInstance"
            | "TestMethodOrder"
            | "Timeout"
    )
}

/// The words before a declaration's keyword: `private`, `static`, `inner`.
fn modifiers<'s>(decl: Node<'_>, source: &'s str) -> Vec<&'s str> {
    let mut out = Vec::new();
    let mut w = decl.walk();
    for m in decl.children(&mut w).filter(|c| c.kind() == "modifiers") {
        let mut w = m.walk();
        for c in m
            .children(&mut w)
            .filter(|c| !matches!(c.kind(), "marker_annotation" | "annotation"))
        {
            out.push(node_text(c, source).trim());
        }
    }
    out
}

fn jupiter(
    language: Language,
    root: Node<'_>,
    source: &str,
    file: &str,
    collection: &Collection,
    setup: super::setup::FileSetup,
) -> BTreeMap<usize, String> {
    let mut why = BTreeMap::new();
    let imports = imports(source);
    // Whose `@Test` it is: one imported by name goes before all of a package,
    // and `org.testng.SkipException` brings none.
    let own = imports.contains(&"org.junit.jupiter.api.Test");
    let other = imports.iter().any(|i| {
        matches!(*i, "org.testng.annotations.Test" | "org.junit.Test")
            || (!own && matches!(*i, "org.testng.annotations.*" | "org.junit.*"))
    });
    let named_in_full = source.contains("@org.junit.jupiter.");
    // `kotlin.test.Test` is JUnit's on the JVM only.
    let kotlin_test = language == Language::Kotlin
        && imports
            .iter()
            .any(|i| matches!(*i, "kotlin.test.Test" | "kotlin.test.*"))
        && file
            .split('/')
            .any(|d| matches!(d, "test" | "jvmTest" | "integrationTest"));
    let jupiter =
        kotlin_test || named_in_full || imports.iter().any(|i| i.starts_with("org.junit.jupiter."));
    if other || !jupiter {
        return why;
    }
    let kotlin = language == Language::Kotlin;
    let extended = extended_classes(root, source);
    // Why the class around a node is not run, and whether the node is a
    // member of it.
    preorder_with(root, (None::<String>, false), |n, (class, member)| {
        match n.kind() {
            "class_declaration" => {
                let annotations = super::decl::jvm_annotations(n, source);
                let words = modifiers(n, source);
                let nested = annotations
                    .iter()
                    .any(|a| a.trim_start_matches('@').ends_with("Nested"));
                // A member class of Java is an inner one unless it says so.
                let inner = *member
                    && if kotlin {
                        words.contains(&"inner")
                    } else {
                        !words.contains(&"static")
                    };
                let name = n
                    .child_by_field_name("name")
                    .map_or("", |x| node_text(x, source).trim());
                // The tests of a base class run in the classes that extend
                // it.
                if !nested
                    && (words.contains(&"abstract")
                        || extended.contains(name)
                        || collection.extended.contains(name))
                {
                    return Some((None, false));
                }
                // A class in a class, in the bytecode a class of its own:
                // Surefire leaves it to JUnit, which wants an inner one.
                let apart = *member && !inner && setup.maven;
                let own = if nested && apart {
                    Some(if kotlin {
                        format!("JUnit 5 runs the `@Nested` class `{name}` only when it is `inner`")
                    } else {
                        format!("JUnit 5 does not run the static `@Nested` class `{name}`")
                    })
                } else if nested && words.contains(&"private") {
                    Some(format!("JUnit 5 does not run the private class `{name}`"))
                } else if inner && !nested && annotations.iter().all(|a| is_neutral(a)) {
                    Some(format!(
                        "JUnit 5 runs the inner class `{name}` only when it is annotated `@Nested`"
                    ))
                } else {
                    None
                };
                return Some((class.clone().or(own), false));
            }
            "interface_declaration" => return None,
            "method_declaration" | "function_declaration" => {
                let annotations = super::decl::jvm_annotations(n, source);
                let Some(kind) = annotations.iter().find_map(|a| jupiter_kind(a)) else {
                    return Some((class.clone(), false));
                };
                let words = modifiers(n, source);
                let own = if words.contains(&"private") {
                    Some(format!("JUnit 5 does not run a private `@{kind}` method"))
                } else if words.contains(&"static") {
                    Some(format!("JUnit 5 does not run a static `@{kind}` method"))
                } else if kind == "TestFactory" {
                    None
                } else {
                    returned(n, kotlin, source, &imports).map(|what| {
                        format!(
                            "JUnit 5 runs a `@{kind}` method only when it returns nothing, and this one returns {what}"
                        )
                    })
                };
                if let Some(reason) = own.or_else(|| class.clone()) {
                    why.insert(n.start_position().row + 1, reason);
                }
                return None;
            }
            _ => {}
        }
        let member = matches!(n.kind(), "class_body" | "enum_class_body");
        Some((class.clone(), member))
    });
    why
}

fn jupiter_kind(annotation: &str) -> Option<&'static str> {
    let a = annotation.trim_start_matches('@');
    let a = a.split('(').next().unwrap_or(a).trim();
    let last = a.strip_prefix("org.junit.jupiter.api.").unwrap_or(a);
    [
        "Test",
        "ParameterizedTest",
        "RepeatedTest",
        "TestTemplate",
        "TestFactory",
    ]
    .into_iter()
    .find(|k| last == *k || a.ends_with(&format!(".params.{k}")))
}

/// What a test method returns, when that is something.
fn returned(method: Node<'_>, kotlin: bool, source: &str, imports: &[&str]) -> Option<String> {
    if !kotlin {
        let ty = method.child_by_field_name("type")?;
        return (ty.kind() != "void_type")
            .then(|| format!("`{}`", super::clip_chars(node_text(ty, source).trim(), 60)));
    }
    let body = named(method)
        .into_iter()
        .find(|c| c.kind() == "function_body")?;
    // The return type stands between the parameters and the body.
    let ty = named(method)
        .into_iter()
        .skip_while(|c| c.kind() != "function_value_parameters")
        .skip(1)
        .find(|c| c.kind().ends_with("type"));
    if let Some(ty) = ty {
        let ty = node_text(ty, source).trim();
        return (!matches!(ty, "Unit" | "kotlin.Unit" | "Nothing" | "TestResult"))
            .then(|| format!("`{}`", super::clip_chars(ty, 60)));
    }
    let value = body.named_child(0).filter(|b| b.kind() != "block")?;
    is_something(value, source, imports).then(|| "the value of its expression body".to_string())
}

/// Whether a Kotlin expression clearly has a type other than `Unit`.
fn is_something(value: Node<'_>, source: &str, imports: &[&str]) -> bool {
    let from = |package: &str| imports.iter().any(|i| i.starts_with(package));
    let mut n = value;
    // `run { let { … } }` goes on with what is last in each.
    for _ in 0..32 {
        let explicit;
        let kids = named(n);
        let (name, receiver, lambda) = match n.kind() {
            "string_literal" | "number_literal" | "float_literal" | "character_literal"
            | "lambda_literal" | "collection_literal" => return true,
            "parenthesized_expression" => {
                let Some(inner) = kids.first() else {
                    return false;
                };
                n = *inner;
                continue;
            }
            // `runBlocking<Unit> { … }`, as the grammar reads it.
            "binary_expression"
                if kids.len() == 2
                    && kids[1].kind() == "lambda_literal"
                    && kids[0].kind() == "binary_expression" =>
            {
                let generic = named(kids[0]);
                let [f, ty] = generic[..] else { return false };
                explicit = Some(node_text(ty, source).trim());
                (last_name(f, source), f.named_child(0), Some(kids[1]))
            }
            "binary_expression" => {
                return n.child_by_field_name("operator").is_some_and(|o| {
                    matches!(
                        node_text(o, source),
                        "==" | "!=" | "===" | "!==" | "<" | ">" | "<=" | ">=" | "&&" | "||"
                    )
                });
            }
            "call_expression" => {
                let mut f = kids[0];
                let mut lambda = kids
                    .iter()
                    .find(|k| k.kind() == "annotated_lambda")
                    .and_then(|k| k.named_child(0));
                let mut parts = kids.clone();
                if f.kind() == "call_expression" && lambda.is_some() {
                    parts = named(f);
                    f = parts[0];
                }
                if lambda.is_none() {
                    lambda = parts
                        .iter()
                        .find(|k| k.kind() == "value_arguments")
                        .and_then(|a| named(*a).last().copied())
                        .and_then(|a| named(a).last().copied())
                        .filter(|l| l.kind() == "lambda_literal");
                }
                explicit = parts
                    .iter()
                    .find(|k| k.kind() == "type_arguments")
                    .map(|t| node_text(*t, source).trim_matches(['<', '>', ' ']));
                (
                    last_name(f, source),
                    (f.kind() == "navigation_expression")
                        .then(|| f.named_child(0))
                        .flatten(),
                    lambda,
                )
            }
            _ => return false,
        };
        if explicit == Some("Unit") {
            return false;
        }
        match name {
            "assertThrows"
            | "assertThrowsExactly"
            | "assertFailsWith"
            | "assertFails"
            | "andExpect" => return true,
            _ if name.starts_with("shouldThrow") && name != "shouldThrowUnit" => return true,
            // kotlin.test's give the value back; JUnit's do not.
            "assertNotNull" | "assertIs" => {
                return from("kotlin.test.")
                    && !imports.iter().any(|i| {
                        i.starts_with("org.junit.jupiter.api.Assertions.")
                            && i.ends_with(['*', 'l'])
                    })
                    && lambda.is_none();
            }
            "also" | "apply" => return receiver.is_some(),
            "runBlocking" | "run" | "let" | "with" | "use" | "withContext" | "coroutineScope"
            | "synchronized" | "assertDoesNotThrow" => {
                let last = lambda.and_then(|l| {
                    named(l)
                        .into_iter()
                        .rfind(|c| c.kind() != "lambda_parameters")
                });
                match last {
                    Some(l) => n = l,
                    None => return false,
                }
            }
            _ => {
                // A fluent chain gives itself back.
                let mut head = receiver;
                while let Some(r) =
                    head.filter(|r| matches!(r.kind(), "call_expression" | "navigation_expression"))
                {
                    let start = last_name(r, source);
                    if r.kind() == "call_expression" {
                        if start == "assertThat" && from("org.assertj.") {
                            return !matches!(name, "isNull" | "isEmpty" | "isNullOrEmpty");
                        }
                        if start == "expectThat" && from("strikt.") {
                            return true;
                        }
                        if start == "create" && node_text(r, source).starts_with("StepVerifier.") {
                            return name.starts_with("verify");
                        }
                    }
                    head = r.named_child(0);
                }
                return false;
            }
        }
    }
    false
}

/// The name a callee ends with, or that of a call's callee.
fn last_name<'s>(f: Node<'_>, source: &'s str) -> &'s str {
    let mut f = f;
    if f.kind() == "call_expression" {
        match f.named_child(0) {
            Some(c) => f = c,
            None => return "",
        }
    }
    match f.kind() {
        "navigation_expression" => named(f).last().map_or("", |l| node_text(*l, source).trim()),
        "identifier" => node_text(f, source).trim(),
        _ => "",
    }
}

/// The classes among the repository's that have no base with rules of its
/// own (every one is known, down to `object`), and that nothing extends.
pub(crate) fn bare_classes(classes: &[crate::dataflow::helpers::PyClass]) -> BTreeSet<String> {
    let mut by_name: BTreeMap<&str, Vec<&crate::dataflow::helpers::PyClass>> = BTreeMap::new();
    for c in classes {
        by_name.entry(&c.name).or_default().push(c);
    }
    let mut extends: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for c in classes {
        for b in &c.bases {
            extends.entry(b).or_default().push(&c.name);
        }
    }
    let mut known: BTreeSet<&str> = ["object", "ABC"].into();
    let mut asked: Vec<&str> = by_name.keys().copied().collect();
    while let Some(name) = asked.pop() {
        if !known.contains(name)
            && by_name[name]
                .iter()
                .all(|c| !c.opaque && c.bases.iter().all(|b| known.contains(b.as_str())))
        {
            known.insert(name);
            asked.extend(extends.get(name).into_iter().flatten());
        }
    }
    let extended: BTreeSet<&str> = classes
        .iter()
        .flat_map(|c| c.bases.iter().chain(&c.mentions))
        .map(String::as_str)
        .collect();
    by_name
        .keys()
        .filter(|n| known.contains(*n) && !extended.contains(*n))
        .map(|n| (*n).to_string())
        .collect()
}

/// The classes that keep what extends them from being collected: one with a
/// constructor, one with `__test__ = False`, and what inherits either.
pub(crate) fn refused_classes(
    classes: &[crate::dataflow::helpers::PyClass],
) -> BTreeMap<String, String> {
    let mut by_name: BTreeMap<&str, Vec<&crate::dataflow::helpers::PyClass>> = BTreeMap::new();
    for c in classes {
        by_name.entry(&c.name).or_default().push(c);
    }
    // What extends a class is asked about again once the class is refused.
    let mut extends: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for c in classes {
        for b in &c.bases {
            extends.entry(b).or_default().push(&c.name);
        }
    }
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let mut asked: Vec<&str> = by_name.keys().copied().collect();
    while let Some(name) = asked.pop() {
        if out.contains_key(name) {
            continue;
        }
        // Which of several classes of the name is meant is not looked into:
        // they must agree.
        let whys: Vec<Option<String>> = by_name[name].iter().map(|c| refusal(c, &out)).collect();
        if whys.iter().all(Option::is_some)
            && let Some(Some(why)) = whys.into_iter().next()
        {
            out.insert(name.to_string(), why);
            asked.extend(extends.get(name).into_iter().flatten());
        }
    }
    out
}

/// Why pytest does not collect a class whatever its name, if so.
fn refusal(
    class: &crate::dataflow::helpers::PyClass,
    refused: &BTreeMap<String, String>,
) -> Option<String> {
    let name = &class.name;
    if class.collected == Some(false) {
        return Some(format!("`__test__ = False` in the class `{name}`"));
    }
    if let Some(m) = class
        .methods
        .iter()
        .find(|m| matches!(m.as_str(), "__init__" | "__new__"))
    {
        return Some(format!(
            "pytest does not collect the class `{name}`, which has `{m}`"
        ));
    }
    let inherited = class
        .bases
        .iter()
        .find_map(|b| Some((b, refused.get(b)?)))?;
    let (base, why) = inherited;
    // `__test__ = True` answers for the one, not for the other.
    if class.collected == Some(true) && why.contains("__test__") {
        return None;
    }
    // Where it is said is told once.
    Some(if why.contains("inherits") {
        why.replacen(&format!("`{base}`"), &format!("`{name}`"), 1)
    } else if why.contains("__test__") {
        format!("the class `{name}` inherits `__test__ = False` from `{base}`")
    } else {
        let m = if why.contains("`__new__`") {
            "__new__"
        } else {
            "__init__"
        };
        format!("pytest does not collect the class `{name}`, which inherits `{m}` from `{base}`")
    })
}

/// Whether a pytest configuration file names test classes or functions.
pub(crate) fn renames_tests(dir: &std::path::Path) -> bool {
    [
        "pytest.ini",
        ".pytest.ini",
        "pytest.toml",
        "pyproject.toml",
        "setup.cfg",
        "tox.ini",
    ]
    .iter()
    .any(|f| {
        let path = dir.join(f);
        std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() < 1 << 20)
            && std::fs::read_to_string(&path)
                .is_ok_and(|t| t.contains("python_classes") || t.contains("python_functions"))
    })
}

/// Whether an `async def` test asks for something to await it, or may:
/// `@pytest.mark.asyncio`, a decorator of the project's own, the fixture
/// `anyio_backend`.
fn asks_to_be_awaited(words: &str) -> bool {
    words.split('@').skip(1).any(|d| {
        let d = d.trim();
        let mark = d.strip_prefix("pytest.mark.");
        // Marks and patches leave a coroutine what it is.
        mark.is_none()
            && !["patch", "mock.patch", "unittest.mock.patch"]
                .iter()
                .any(|p| d.strip_prefix(p).is_some_and(|r| r.starts_with(['(', '.'])))
    }) || [
        "asyncio", "anyio", "trio", "curio", "twisted", "tornado", "gen_test", "aio",
    ]
    .iter()
    .any(|w| words.contains(w))
}

fn pytest(
    root: Node<'_>,
    source: &str,
    collection: &Collection,
    setup: super::setup::FileSetup,
) -> BTreeMap<usize, String> {
    let mut why = BTreeMap::new();
    // `__test__ = False`, at the top of a module or class.
    let opts_out = |block: Node<'_>| {
        named(block).into_iter().any(|s| {
            s.kind() == "expression_statement"
                && s.named_child(0).is_some_and(|a| {
                    a.kind() == "assignment"
                        && a.child_by_field_name("left")
                            .is_some_and(|l| node_text(l, source) == "__test__")
                        && a.child_by_field_name("right")
                            .is_some_and(|r| r.kind() == "false")
                })
        })
    };
    let module = opts_out(root)
        .then(|| "`__test__ = False` in its module".to_string())
        .or_else(|| {
            setup.uncollected.then(|| {
                "pytest does not collect this module: its name is neither `test_*.py` nor `*_test.py`, and no `python_files` names it".to_string()
            })
        });
    // `pytestmark = pytest.mark.anyio`, for a module or a class.
    let marked = |block: Node<'_>| {
        named(block).into_iter().any(|s| {
            let text = node_text(s, source).trim();
            text.strip_prefix("pytestmark").is_some_and(|m| {
                let marks = m.matches("pytest.mark.").count();
                marks == 0 || asks_to_be_awaited(m)
            })
        })
    };
    // `from tests.common import *` may bring a `pytestmark`, as an import of
    // that name does.
    let brought = || {
        source
            .lines()
            .any(|l| l.contains("import") && (l.contains('*') || l.contains("pytestmark")))
    };
    let unawaited = setup.unawaited && source.contains("async def") && !marked(root) && !brought();
    let classes = if collection.bare.is_empty() {
        Vec::new()
    } else {
        crate::dataflow::helpers::python_classes(root, source)
    };
    // Names used other than to define a class: it may be run by hand.
    let mut mentions: BTreeMap<&str, usize> = BTreeMap::new();
    if !collection.bare.is_empty() {
        preorder(root, |n, _| {
            if n.kind() == "identifier" {
                let name = node_text(n, source);
                if collection.bare.contains(name) {
                    *mentions.entry(name).or_default() += 1;
                }
            }
            Visit::Descend
        });
    }
    // Why nothing here is run, whether an `async` test is not, and where the
    // decorators of what comes next begin.
    type At = (Option<String>, bool, Option<usize>);
    preorder_with(root, (module, unawaited, None), |n, at: &At| {
        let (reason, plain, from) = at;
        let decorators = &source[from.unwrap_or(n.start_byte())..n.start_byte()];
        if n.kind() == "decorated_definition" {
            return Some((reason.clone(), *plain, Some(n.start_byte())));
        }
        if n.kind() == "class_definition" {
            let name = n
                .child_by_field_name("name")
                .map_or("", |x| node_text(x, source));
            if !collection.bare.contains(name) || mentions.get(name).is_some_and(|m| *m > 1) {
                // Whatever is around it, its base decides.
                let module = reason.clone().filter(|r| r.contains("module"));
                return Some((module, false, None));
            }
            let refusal = classes
                .iter()
                .find(|c| c.name == name)
                .and_then(|c| refusal(c, &collection.refused));
            let own = if refusal.as_ref().is_some_and(|r| r.contains("__test__")) {
                refusal
            } else if collection.renamed {
                None
            } else if !name.starts_with("Test") {
                Some(format!(
                    "pytest collects classes named `Test…`, not `{name}`"
                ))
            } else {
                refusal
            };
            // What it extends may be marked, in this file or another.
            let extends = n
                .child_by_field_name("superclasses")
                .is_some_and(|s| named(s).iter().any(|b| node_text(*b, source) != "object"));
            let asks = extends
                || asks_to_be_awaited(decorators)
                || n.child_by_field_name("body").is_some_and(&marked);
            return Some((reason.clone().or(own), *plain && !asks, None));
        }
        if n.kind() == "function_definition" {
            let is_async = n.child(0).is_some_and(|c| c.kind() == "async");
            let idle = || {
                let given = n
                    .child_by_field_name("parameters")
                    .map_or("", |p| node_text(p, source));
                (*plain
                    && is_async
                    && !asks_to_be_awaited(decorators)
                    && !given.contains("anyio"))
                .then(|| {
                    "pytest awaits an `async def` test only when a plugin is told to: mark it (`@pytest.mark.asyncio`) or set `asyncio_mode = auto`".to_string()
                })
            };
            // `def test_keys(self, inst)` outside a class is for other
            // classes to take in.
            let takes_self = n.start_position().column == 0
                && n.child_by_field_name("parameters").is_some_and(|p| {
                    let first = named(p).first().map_or("", |x| node_text(*x, source));
                    first == "self"
                });
            if let Some(r) = reason.clone().filter(|_| !takes_self).or_else(idle) {
                why.insert(n.start_position().row + 1, r);
            }
            return None;
        }
        Some((reason.clone(), *plain, None))
    });
    why
}
