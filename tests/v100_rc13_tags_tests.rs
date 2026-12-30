//! 1.0.0-rc.13: what a name leads to (CP-80, the part of the 1.0.0-rc.12 audit
//! on tags and helpers): Rust macros and modules of the project by the names
//! that others outside it have, NUnit's assertions that wait by themselves,
//! import aliases in Go, and tags that bind to nothing or are said not to.
//!
//! Each test holds a table: a small repository, and what is found. For each
//! helper that checks nothing the same one that does is the control. No tool
//! of these languages is needed.

use codeproof::verifier::scan_only;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;

/// The files of a small repository: path and text.
type Files = Vec<(String, String)>;

const EMPTY: &str = "assertionless_test";

fn write(root: &Path, files: &Files) {
    for (path, text) in files {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
}

/// The kinds of what is found in a repository.
fn found(files: &Files) -> String {
    let repo = tempfile::tempdir().unwrap();
    write(repo.path(), files);
    let report = scan_only(repo.path(), None).unwrap();
    assert!(!report.tests.is_empty(), "no test in {files:?}");
    let kinds: BTreeSet<String> = (report.findings.iter())
        .map(|f| serde_json::to_value(f.kind).unwrap())
        .map(|k| k.as_str().unwrap().to_string())
        .filter(|k| k != "ignored_production_return")
        .collect();
    kinds.into_iter().collect::<Vec<_>>().join(" ")
}

/// Scans the cases, each with its name and the kinds that are to be found,
/// and reports all that differ.
fn each(cases: impl IntoIterator<Item = (String, Files, &'static str)>) {
    let mut wrong = Vec::new();
    for (name, files, want) in cases {
        let got = found(&files);
        if got != want {
            wrong.push(format!("{name}: want {want:?}, got {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn files(of: &[(&str, &str)]) -> Files {
    let own = |(p, t): &(&str, &str)| (p.to_string(), t.to_string());
    of.iter().map(own).collect()
}

/// What stands in the braces of a helper that checks, and of one that does
/// not, with what is found of a test that has no other check.
const BODIES: [(&str, &str); 2] = [
    ("assert_eq!($g, $w, \"left\");", ""),
    ("let _ = (&$g, &$w);", EMPTY),
];

fn package(name: &str, more: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{more}")
}

fn exported(name: &str, body: &str) -> String {
    format!(
        "#[macro_export]\nmacro_rules! {name} {{\n    ($g:expr, $w:expr) => {{{{ {body} }}}};\n}}\n"
    )
}

/// A workspace: `shop` with one test, `test-support` and `facade`.
fn workspace(support: &str, facade: &str, top: &str, call: &str) -> Files {
    let test = format!(
        "{top}\n\n#[test]\nfn leaves_the_rest() {{\n    let got = shop::refund(500, 200);\n    {call}\n}}\n"
    );
    let shop = "[dev-dependencies]\ntest-support = { path = \"../test-support\" }\nts = { path = \"../test-support\", package = \"test-support\" }\nfacade = { path = \"../facade\" }\npretty_assertions = \"1\"\ninsta = \"1\"\ntokio-test = \"0.4\"\n";
    let beside = "[dependencies]\ntest-support = { path = \"../test-support\" }\npretty_assertions = \"1\"\ninsta = \"1\"\n";
    files(&[
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"shop\", \"test-support\", \"facade\"]\n",
        ),
        ("shop/Cargo.toml", &package("shop", shop)),
        ("test-support/Cargo.toml", &package("test-support", "")),
        ("facade/Cargo.toml", &package("facade", beside)),
        ("facade/src/lib.rs", facade),
        ("test-support/src/lib.rs", support),
        (
            "shop/src/lib.rs",
            "pub fn refund(paid: i64, asked: i64) -> i64 { paid - asked }\n",
        ),
        ("shop/tests/refunds.rs", &test),
    ])
}

/// How the test reaches the macro: a name, what `facade` has, what stands
/// above the test, and the call.
const WAYS: &[(&str, &str, &str, &str)] = &[
    (
        "use",
        "",
        "use test_support::assert_left;",
        "assert_left!(got, 300);",
    ),
    ("path", "", "", "test_support::assert_left!(got, 300);"),
    (
        "renamed",
        "",
        "use ts::assert_left;",
        "assert_left!(got, 300);",
    ),
    (
        "macro_use",
        "",
        "#[macro_use]\nextern crate test_support;",
        "assert_left!(got, 300);",
    ),
    (
        "extern crate as",
        "",
        "extern crate test_support as kit;",
        "kit::assert_left!(got, 300);",
    ),
    (
        "glob",
        "",
        "use test_support::*;",
        "assert_left!(got, 300);",
    ),
    (
        "alias",
        "",
        "use test_support::assert_left as assert_y;",
        "assert_y!(got, 300);",
    ),
    (
        "alias of a module",
        "",
        "use test_support as pretty_assertions;",
        "pretty_assertions::assert_left!(got, 300);",
    ),
    (
        "facade",
        "pub use test_support::assert_left;\n",
        "use facade::assert_left;",
        "assert_left!(got, 300);",
    ),
    (
        "facade by path",
        "pub use test_support::*;\n",
        "",
        "facade::assert_left!(got, 300);",
    ),
    (
        "facade's module",
        "pub mod checks { pub use test_support::assert_left; }\n",
        "use facade::checks::assert_left;",
        "assert_left!(got, 300);",
    ),
];

// @req(CP-80)
// A macro that another crate of the repository exports was credited by its
// name alone, also when its body checks nothing.
#[test]
fn a_macro_of_another_crate_is_judged_by_its_body() {
    let mut cases = Vec::new();
    for (body, want) in BODIES {
        let plain = exported("assert_left", body);
        for (name, facade, top, call) in WAYS {
            let of = workspace(&plain, facade, top, call);
            cases.push((format!("{name} {want}"), of, want));
        }
        // What it hands on to: a macro, a function, one in a module.
        let as_fn = body.replace('$', "");
        let hands_on = [
            (
                "macro",
                "$crate::left_inner!($g, $w)",
                exported("left_inner", body),
            ),
            (
                "function",
                "$crate::left($g, $w)",
                format!("pub fn left(g: i64, w: i64) {{ {as_fn} }}\n"),
            ),
            (
                "private",
                "$crate::__private::left($g, $w)",
                format!("pub mod __private {{ pub fn left(g: i64, w: i64) {{ {as_fn} }} }}\n"),
            ),
        ];
        for (name, call, more) in hands_on {
            let support = exported("assert_left", call) + &more;
            for (way, facade, top, call) in &WAYS[..2] {
                let of = workspace(&support, facade, top, call);
                cases.push((format!("{name} by {way} {want}"), of, want));
            }
        }
    }
    each(cases);
}

// @req(CP-80)
// The same for a macro with a name of the standard library's, one that the
// library itself exports to its `tests/`, and one in a module of the crate.
#[test]
fn a_macro_is_found_wherever_the_project_defines_it() {
    let mut cases = Vec::new();
    for (body, want) in BODIES {
        let own = body.replace(
            "assert_eq!($g, $w, \"left\")",
            "if $g != $w { panic!(\"left\") }",
        );
        let shadow = workspace(
            &exported("assert_eq", &own),
            "",
            "use test_support::assert_eq;",
            "assert_eq!(got, 300);",
        );
        cases.push((format!("assert_eq {want}"), shadow, want));
        let mut library = workspace("", "", "use shop::assert_left;", "assert_left!(got, 300);");
        let at = library.iter_mut().find(|f| f.0 == "shop/src/lib.rs");
        at.unwrap().1 += &exported("assert_left", body);
        cases.push((format!("own library {want}"), library, want));
        let mut module = workspace(
            "mod checks;\n",
            "",
            "use test_support::assert_left;",
            "assert_left!(got, 300);",
        );
        let checks = exported("assert_left", body);
        module.push(("test-support/src/checks.rs".into(), checks));
        cases.push((format!("module {want}"), module, want));
    }
    // One of two under `#[cfg]` checks: which is compiled is not known.
    let doubled = format!(
        "#[cfg(feature = \"x\")]\n{}#[cfg(not(feature = \"x\"))]\n{}",
        exported("assert_left", BODIES[0].0),
        exported("assert_left", BODIES[1].0)
    );
    let of = workspace(&doubled, "", WAYS[0].2, WAYS[0].3);
    cases.push(("doubled".into(), of, ""));
    each(cases);
}

// @req(CP-80)
// What a macro expands to is judged as the body of a function is: an assertion
// that says nothing, or that does not run, credited it.
#[test]
fn what_a_macro_expands_to_is_judged_as_a_function_is() {
    let cases = [
        ("assert!(true);", EMPTY),
        ("assert_eq!(1, 1);", EMPTY),
        ("if false { assert_eq!($g, $w); }", EMPTY),
        ("if $g != $w { panic!(\"left\"); }", ""),
        ("fn same(g: i64, w: i64) { assert_eq!(g, w); }", EMPTY),
        (
            "fn same(g: i64, w: i64) { assert_eq!(g, w); } same($g, $w);",
            "",
        ),
        ("let _same = || assert_eq!($g, $w);", EMPTY),
        ("let same = || assert_eq!($g, $w); same();", ""),
        ("return; assert_eq!($g, $w);", EMPTY),
        ("if $g == $w { return; } panic!(\"left\");", ""),
        ("let _ = stringify!(assert_eq!($g, $w));", EMPTY),
        ("::std::assert_eq!($g, $w);", ""),
        (
            "if $g != $w { std::panic::resume_unwind(Box::new(1)); }",
            "",
        ),
    ];
    each(cases.map(|(body, want)| {
        let (_, facade, top, call) = WAYS[0];
        let of = workspace(&exported("assert_left", body), facade, top, call);
        (body.to_string(), of, want)
    }));
    // One of the code under test that leaves out the assertion it is given.
    each([("", EMPTY), ("$($t)*", "")].map(|(body, want)| {
        let mut of = workspace("", "", "", "shop::case!({ assert_eq!(got, 300); });");
        let library = of.iter_mut().find(|f| f.0 == "shop/src/lib.rs");
        library.unwrap().1 += &format!(
            "#[macro_export]\nmacro_rules! case {{\n    ($($t:tt)*) => {{ {body} }};\n}}\n"
        );
        (format!("case {body}"), of, want)
    }));
}

// @req(CP-80)
// The macro that a name stands for is the one in scope there, whatever others
// of the name do: in another test binary, or for another module of the file.
#[test]
fn a_macro_is_the_one_in_scope() {
    let mut cases = Vec::new();
    for ((body, want), (other, _)) in BODIES.into_iter().zip(BODIES.into_iter().rev()) {
        let (own, others) = (
            exported("assert_left", body),
            exported("assert_left", other),
        );
        let local = |text: &str| text.replace("#[macro_export]\n", "");
        let call = "assert_left!(got, 300);";
        let beside = format!(
            "{}#[test]\nfn t() {{ assert_eq!(shop::refund(2, 1), 1); }}\n",
            local(&others)
        );
        let mut common = workspace("", "", "#[macro_use]\nmod common;", call);
        common.push(("shop/tests/common/mod.rs".into(), local(&own)));
        common.push(("shop/tests/other.rs".into(), beside.clone()));
        cases.push((format!("mod common {want}"), common, want));
        let mut kit = workspace(&own, "", "#[macro_use]\nextern crate test_support;", call);
        kit.push(("shop/tests/other.rs".into(), beside));
        cases.push((format!("extern crate {want}"), kit, want));
        let inner = "use test_support::assert_left;\nmod inner {\n    use facade::assert_left;\n    fn z() { assert_left!(1, 1); }\n}";
        cases.push((
            format!("nested {want}"),
            workspace(&own, &others, inner, call),
            want,
        ));
        // One that is called as the language's own is, where it is defined.
        let named = format!("{own}pub mod checks {{ pub use crate::assert_left as assert_eq; }}\n");
        let top = "use test_support::checks::assert_eq;";
        cases.push((
            format!("renamed {want}"),
            workspace(&named, "", top, "assert_eq!(got, 300);"),
            want,
        ));
    }
    each(cases);
}

// @req(CP-80)
// Controls: what leads out of the repository keeps its credit, directly and
// where a crate of the project hands it on.
#[test]
fn a_macro_from_outside_keeps_its_credit() {
    let cases = [
        (
            "use pretty_assertions::assert_eq;",
            "",
            "assert_eq!(got, 300);",
        ),
        (
            "use tokio_test::assert_ok;",
            "",
            "assert_ok!(Ok::<i64, ()>(got));",
        ),
        ("", "", "insta::assert_snapshot!(got);"),
        (
            "use facade::assert_eq;",
            "pub use pretty_assertions::assert_eq;\n",
            "assert_eq!(got, 300);",
        ),
        (
            "",
            "pub use insta::assert_snapshot;\n",
            "facade::assert_snapshot!(got);",
        ),
        (
            "",
            "pub use insta;\n",
            "facade::insta::assert_snapshot!(got);",
        ),
        (
            "use facade::*;",
            "pub use pretty_assertions::*;\n",
            "assert_eq!(got, 300);",
        ),
    ];
    each(cases.map(|(top, facade, call)| {
        let name = format!("{top} {facade} {call}");
        (name, workspace("", facade, top, call), "")
    }));
}

// @req(CP-80)
// A control: a macro of the code under test that can panic is no check of the
// test's, whether the test uses it itself or through a macro of its own.
#[test]
fn a_macro_of_the_code_under_test_is_no_assertion() {
    let library = "pub fn run(n: i64) { if n < 0 { panic!(\"negative\") } }\n#[macro_export]\nmacro_rules! pay {\n    ($n:expr) => { $crate::run($n) };\n}\n";
    let own = "macro_rules! both {\n    ($n:expr) => {{ shop::pay!($n); shop::pay!($n) }};\n}";
    let named = own.replace("both", "assert_both");
    let library = &format!("{library}pub fn assert_positive(n: i64) {{ assert!(n > 0); }}\n");
    let function = "fn twice(n: i64) { shop::pay!(n); }".to_string();
    let both = function.replace("; }", "; assert_eq!(shop::refund(n, 1), 4); }");
    let checks = own.replace("shop::pay!($n) }}", "assert_eq!(shop::refund($n, 1), 4) }}");
    each(
        [
            ("itself", "", "shop::pay!(got);", EMPTY),
            ("through its own", own, "both!(got);", EMPTY),
            ("named as one", &named, "assert_both!(got);", EMPTY),
            ("one that checks", &checks, "both!(5);", ""),
            ("in a function", &function, "twice(got);", EMPTY),
            ("in one that checks", &both, "twice(5);", ""),
            ("a function", "", "shop::assert_positive(5);", EMPTY),
        ]
        .map(|(name, top, call, want)| {
            let mut of = workspace("", "", top, call);
            let at = of.iter_mut().find(|f| f.0 == "shop/src/lib.rs");
            at.unwrap().1 += library;
            (name.to_string(), of, want)
        }),
    );
}

// @req(CP-80)
// The same in a test beside the code: that a macro of the code under test
// comes to a condition of that code was a check when both are in one file.
#[test]
fn a_macro_beside_its_test_is_no_assertion_either() {
    let code = "pub fn charge(n: i64) -> i64 { if n < 0 { panic!(\"negative\") } n * 2 }\nmacro_rules! price {\n    ($n:expr) => { charge($n) };\n}\nmacro_rules! same {\n    ($g:expr, $w:expr) => { assert_eq!($g, $w) };\n}\n";
    let own = "macro_rules! twice {\n    ($g:expr) => { assert_eq!(charge($g), 2 * $g) };\n}";
    each(
        [
            ("", "let _ = price!(5);", EMPTY),
            ("", "assert_eq!(price!(5), 10);", ""),
            ("", "same!(charge(5), 10);", ""),
            (own, "twice!(5);", ""),
        ]
        .map(|(top, call, want)| {
            let test = format!(
                "{code}#[cfg(test)]\nmod tests {{\nuse super::*;\n{top}\n#[test]\nfn doubles() {{\n    {call}\n}}\n}}\n"
            );
            let of = files(&[("Cargo.toml", &package("shop", "")), ("src/lib.rs", &test)]);
            (call.to_string(), of, want)
        }),
    );
}

/// A crate that has the dependencies, with one test.
fn with_itertools(library: &str, module: &str, top: &str, call: &str) -> Files {
    let test = format!(
        "{top}\n\n#[test]\nfn leaves_the_rest() {{\n    let got = shop::refund(500, 200);\n    {call}\n}}\n"
    );
    let library =
        format!("{library}\npub fn refund(paid: i64, asked: i64) -> i64 {{ paid - asked }}\n");
    files(&[
        (
            "Cargo.toml",
            &package(
                "shop",
                "[dependencies]\nitertools = \"0.13\"\ninsta = \"1\"\n",
            ),
        ),
        ("src/lib.rs", &library),
        ("src/itertools.rs", module),
        ("tests/refunds.rs", &test),
    ])
}

// @req(CP-80)
// A module of the project that has the name of a dependency was trusted as
// that dependency. One that does check keeps its credit; under another path it
// is a function of the code under test, as before.
#[test]
fn a_module_is_no_dependency_of_its_name() {
    let mut cases = Vec::new();
    let of_the_library = [
        ("use shop::itertools;", "itertools::", true),
        ("use shop::*;", "itertools::", true),
        ("use shop::itertools as insta;", "insta::", true),
        ("use shop::itertools::assert_equal;", "", false),
        ("", "shop::itertools::", false),
    ];
    for (body, want) in BODIES {
        let body = body.replace('$', "");
        let module = format!("pub fn assert_equal(g: i64, w: i64) {{ {body} }}\n");
        for (top, path, known) in of_the_library {
            let call = format!("{path}assert_equal(got, 300);");
            let of = with_itertools("pub mod itertools;", &module, top, &call);
            let want = if known { want } else { EMPTY };
            cases.push((format!("{top} {call} {want}"), of, want));
        }
    }
    let call = "assert_equal(vec![got], vec![300]);";
    for (library, top, path) in [
        ("", "", "itertools::"),
        ("", "", "::itertools::"),
        ("", "use itertools::assert_equal;", ""),
        ("pub use itertools;", "use shop::itertools;", "itertools::"),
        (
            "pub mod itertools { pub use ::itertools::*; }",
            "use shop::itertools;",
            "itertools::",
        ),
    ] {
        let of = with_itertools(library, "", top, &format!("{path}{call}"));
        cases.push((format!("control {library} {top} {path}"), of, ""));
    }
    each(cases);
}

fn csharp(using: &str, attribute: &str, method: &str) -> Files {
    let test = format!(
        "using System;\nusing System.Collections.Generic;\nusing System.Threading.Tasks;\nusing {using};\nnamespace Shop.Tests;\npublic class PayTests\n{{\n    [{attribute}]\n    {method}\n}}\n"
    );
    files(&[
        (
            "src/Pay.cs",
            "using System.Threading.Tasks;\nnamespace Shop;\npublic static class Pay { public static Task<int> Out(int x) => Task.FromResult(x); }\n",
        ),
        ("tests/PayTests.cs", &test),
    ])
}

// @req(CP-80)
// NUnit's assertions on tasks wait by themselves, and a test whose whole body
// is one was refused. Those of xUnit and MSTest give the task.
#[test]
fn nunit_waits_for_its_own_assertions() {
    let mut cases = Vec::new();
    for (call, of) in [
        ("ThrowsAsync<ArgumentException>", "Pay.Out(-1)"),
        ("CatchAsync", "Pay.Out(-1)"),
        ("DoesNotThrowAsync", "Pay.Out(1)"),
    ] {
        let method = format!("public void T() => Assert.{call}(() => {of});");
        cases.push((
            call.to_string(),
            csharp("NUnit.Framework", "Test", &method),
            "",
        ));
        // Also where the file only speaks of NUnit, or has it for something else.
        for using in [
            "Xunit",
            "Xunit;\n// as in NUnit.Framework",
            "Xunit;\nusing NU = NUnit.Framework",
        ] {
            let of = csharp(using, "Fact", &method);
            cases.push((format!("{using} {call}"), of, EMPTY));
        }
    }
    let method =
        "public void T() => Assert.ThrowsExceptionAsync<ArgumentException>(() => Pay.Out(-1));";
    let mstest = csharp(
        "Microsoft.VisualStudio.TestTools.UnitTesting",
        "TestMethod",
        method,
    );
    cases.push(("MSTest".into(), mstest, EMPTY));
    // Which library it is, the attributes and the directives say, and no
    // comment or alias.
    let method = "public void T() => Assert.ThrowsAsync<ArgumentException>(() => Pay.Out(-1));";
    let global = "System.Text";
    for (using, attribute, want) in [
        (global, "Test", ""),
        (global, "Test, Category(\"x\")", ""),
        (global, "TestCaseSource(nameof(All))", ""),
        (global, "Fact", EMPTY),
        (
            "System.Text;\n/*\nusing NUnit.Framework;\n*/",
            "Fact",
            EMPTY,
        ),
        (
            "System.Text;\n/*\nusing NUnit.Framework;\n*/",
            "Theory",
            EMPTY,
        ),
        ("NUnit.Framework;\nusing X = Xunit", "Test", ""),
        ("NUnit.Framework;\nusing Xunit", "Fact", EMPTY),
        ("NUnit.Framework", "Theory", ""),
        (global, "Theory", EMPTY),
        (global, "TestCase(1)", ""),
        (global, "Fact, Trait(\"a\", \"b\")", EMPTY),
        (global, "TestCaseOrderer(\"a\", \"b\"), Fact", EMPTY),
    ] {
        let of = csharp(using, attribute, method);
        cases.push((format!("{using} [{attribute}]"), of, want));
    }
    // A helper of the project's that gives a task is still not waited for.
    let method = "public void T() => ChecksAsync();\n    private async Task ChecksAsync() { Assert.That(await Pay.Out(1), Is.EqualTo(1)); }";
    let own = csharp("NUnit.Framework", "Test", method);
    cases.push(("own helper".into(), own, EMPTY));
    each(cases);
}

// @req(CP-80)
// `List.ForEach` drops the task that an `async` lambda gives.
#[test]
fn nobody_waits_for_an_async_lambda_in_for_each() {
    let test = |body: &str| {
        let method = format!("public async Task T() {{ var all = new List<int> {{ 1 }}; {body} }}");
        csharp("Xunit", "Fact", &method)
    };
    let check = "Assert.Equal(9, await Pay.Out(x))";
    each([
        (
            "expression".to_string(),
            test(&format!("all.ForEach(async x => {check});")),
            EMPTY,
        ),
        (
            "block".into(),
            test(&format!("all.ForEach(async x => {{ {check}; }});")),
            EMPTY,
        ),
        (
            "not async".into(),
            test("all.ForEach(x => Assert.Equal(1, x + all.Count - 1));"),
            "",
        ),
        (
            "a loop".into(),
            test(&format!("foreach (var x in all) {{ {check}; }}")),
            "",
        ),
        (
            "collected".into(),
            test(&format!(
                "await Task.WhenAll(all.Select(async x => {check}));"
            )),
            "",
        ),
        (
            "one that is awaited".into(),
            test(&format!("await all.ForEach(async x => {check});")),
            "",
        ),
        (
            "one that is waited for".into(),
            test(&format!("all.ForEach(async x => {check}).Wait();")),
            "",
        ),
        (
            "one that is returned".into(),
            csharp(
                "Xunit",
                "Fact",
                &format!("public Task T() {{ return Rows.All.ForEach(async x => {check}); }}"),
            ),
            "",
        ),
    ]);
}

// @req(CP-80)
// The assertions of testify and gotest.tools were known by the name of their
// package only, and not under another that the import gives it.
#[test]
fn an_import_alias_of_an_assertion_package_is_known() {
    let test = |import: &str, call: &str| {
        let test = format!(
            "package shop\n\nimport (\n\t\"testing\"\n\n\t{import}\n)\n\nfunc TestRefund(t *testing.T) {{\n\t{call}\n}}\n"
        );
        files(&[
            ("go.mod", "module ex.com/shop\n\ngo 1.22\n"),
            (
                "shop.go",
                "package shop\n\nfunc Refund(p, a int) int { return p - a }\n",
            ),
            ("shop_test.go", &test),
        ])
    };
    let mut cases = Vec::new();
    for path in [
        "github.com/stretchr/testify/assert",
        "github.com/stretchr/testify/require",
        "gotest.tools/v3/assert",
        "gotest.tools/assert",
    ] {
        let import = format!("is \"{path}\"");
        let of = test(&import, "is.Equal(t, 3, Refund(5, 2))");
        cases.push((path.to_string(), of, ""));
        // The same value twice says nothing under any name.
        let of = test(&import, "n := Refund(5, 2)\n\tis.Equal(t, n, n)");
        let want = "assertionless_test tautological_assertion";
        cases.push((format!("{path} twice"), of, want));
    }
    let import = "is \"github.com/stretchr/testify/assert\"";
    let of = test(import, "a := is.New(t)\n\ta.Equal(3, Refund(5, 2))");
    cases.push(("an object of it".into(), of, ""));
    // A package of the project's with that name is none of them.
    let of = test("is \"ex.com/shop/assert\"", "is.Equal(t, 3, Refund(5, 2))");
    cases.push(("another package".into(), of, EMPTY));
    each(cases);
}

#[cfg(unix)]
mod told {
    use super::*;
    use codeproof::model::RequirementResult;
    use codeproof::verifier::{VerifyOptions, verify_project};

    /// What is reported of `R1` where the run passes and names no tests.
    fn verified(files: &Files) -> RequirementResult {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), files);
        let config = "[project]\nname = \"p\"\ntest_command = \"true\"\n[[requirements]]\nid = \"R1\"\ntitle = \"refunds\"\ntests = [\"R1\"]\n";
        write(dir.path(), &super::files(&[("codeproof.toml", config)]));
        let mut o = VerifyOptions::for_path(dir.path().to_path_buf());
        o.use_cache = false;
        o.write_artifact = false;
        verify_project(&o).unwrap().requirements.remove(0)
    }

    const LOOSE: &str = "bind to no test";

    // @req(CP-80)
    // A C# test whose attributes have lines of their own was said to be bound
    // to no test, though its tag was. A tag over a field still is.
    #[test]
    fn a_tag_above_the_attributes_of_a_test_is_bound() {
        let test = "public void Leaves() { Assert.Equal(1, Pay.Out(1).Result); }";
        let of = |above: &str| {
            let mut of = csharp("Xunit", "Fact", test);
            let at = of.last_mut().unwrap();
            at.1 = at.1.replace("    [Fact]\n", above);
            of
        };
        for (above, loose) in [
            ("    // @req(R1)\n    [Fact]\n", None),
            ("    // @req(R1)\n    [Theory]\n    [InlineData(1)]\n", None),
            (
                "    /// <summary>x</summary>\n    /// @req(R1)\n    [Fact]\n",
                None,
            ),
            ("    // @req(R1)\n    // keeps the rest\n    [Fact]\n", None),
            ("    /* @req(R1) */\n    [Fact]\n", None),
            ("    [Fact]\n    // @req(R1)\n", None),
            (
                "    // @req(R1)\n    private int x = 1;\n\n    // @req(R1)\n    [Fact]\n",
                Some("tests/PayTests.cs:8."),
            ),
            (
                "    // @req(R1)\n    [Obsolete]\n    private const int X = 1;\n\n    // @req(R1)\n    [Fact]\n",
                Some("tests/PayTests.cs:8."),
            ),
        ] {
            let r = verified(&of(above));
            assert_eq!(r.total_assertions, 1, "{above}");
            let told = r.limitations.iter().find(|l| l.contains(LOOSE));
            let at = loose.map(|at| format!("{LOOSE}: {at}"));
            match (told, at) {
                (None, None) => {}
                (Some(told), Some(at)) => assert!(told.contains(&at), "{above}: {told}"),
                (told, at) => panic!("{above}: want {at:?}, got {told:?}"),
            }
        }
    }

    // @req(CP-80)
    // A tag on a row of `parametrize` binds to nothing, which was not said
    // when another test has the requirement.
    #[test]
    fn a_tag_on_a_row_of_parametrize_is_said_to_bind_to_nothing() {
        let rest = "def test_leaves(p, want):\n    assert r(p) == want\n\n\n# @req(R1)\ndef test_other():\n    assert r(5) == 4\n";
        for (rows, line) in [
            ("    # @req(R1)\n    (5, 4),\n    (6, 5),\n", Some(6)),
            ("    (5, 4),  # @req(R1)\n    (6, 5),\n", Some(6)),
            (
                "    (5, 4),\n    # @req(R1)\n    pytest.param(6, 5, id=\"six\"),\n",
                Some(7),
            ),
            ("    (5, 4),\n", None),
        ] {
            let above = if line.is_none() { "# @req(R1)\n" } else { "" };
            let test = format!(
                "import pytest\nfrom s import r\n\n\n{above}@pytest.mark.parametrize(\"p,want\", [\n{rows}])\n{rest}"
            );
            let of = super::files(&[
                ("s.py", "def r(p):\n    return p - 1\n"),
                ("tests/test_s.py", &test),
            ]);
            let r = verified(&of);
            let told = r.limitations.iter().find(|l| l.contains(LOOSE));
            let told = told.map(|t| t.contains(&format!("tests/test_s.py:{}.", line.unwrap_or(0))));
            assert_eq!(told, line.map(|_| true), "{rows}: {:?}", r.limitations);
        }
    }

    // @req(CP-80)
    // What is, or may be, the project's and is not followed to its end counts
    // by its name, and the report says so.
    #[test]
    fn a_macro_that_is_not_followed_is_told() {
        const TOLD: &str = "was not found or not followed";
        let hands = "#[macro_export]\nmacro_rules! assert_left {\n    ($f:ident, $g:expr, $w:expr) => {{ $f!($g, $w) }};\n}\n";
        let checks = exported("assert_left", BODIES[0].0);
        let left = |body: &str| exported("assert_left", body);
        // Real ones, which fail in a way that is not followed.
        let gives = left("if $g == $w { Ok(()) } else { Err(\"left\") }");
        let same = "pub trait Same { fn same(&self, w: i64); }\nimpl Same for i64 { fn same(&self, w: i64) { assert_eq!(*self, w); } }\npub static CHECK: fn(i64, i64) = |g, w| assert_eq!(g, w);\n";
        let method = left("use $crate::Same as _; $g.same($w)") + same;
        let by_type = left("<i64 as $crate::Same>::same(&$g, $w)") + same;
        let held = left("($crate::CHECK)($g, $w)") + same;
        let arms = checks.replace(
            "    ($g:expr, $w:expr)",
            "    ($g:expr) => {};\n    ($g:expr, $w:expr)",
        );
        let call = "assert_left!(got, 300);";
        let import = "use test_support::assert_left;";
        let outside = "use facade::*;";
        let is_told = |of: &Files| {
            let r = verified(of);
            assert_ne!(r.total_assertions, 0, "{of:?}");
            r.limitations.iter().any(|l| l.contains(TOLD))
        };
        for (support, top, call, told) in [
            (hands, import, "assert_left!(check, got, 300);", true),
            ("", import, call, true),
            (&checks, import, call, false),
            (&gives, import, "assert_left!(got, 300).unwrap();", true),
            (&method, import, call, true),
            (&by_type, import, call, true),
            (&held, import, call, true),
            (&arms, import, call, true),
            // The language's own, though a file beside it has another.
            ("", "", "assert_eq!(got, 300);", false),
            // One from outside, by a `pub use …::*` of the project.
            ("", outside, "assert_str_eq!(got, 300);", false),
            (
                hands,
                import,
                "assert_left!(check, got, 300);\n    assert_eq!(got, 300);",
                false,
            ),
        ] {
            let top = format!("{top}\n\n// @req(R1)");
            let mut of = workspace(support, "pub use pretty_assertions::*;\n", &top, call);
            let test = of.last_mut().unwrap();
            test.1 = test.1.replace("@req(R1)\n\n", "@req(R1)\n");
            let other = exported("assert_eq", BODIES[1].0).replace("#[macro_export]\n", "");
            let other = other + "#[test]\nfn t() { assert_eq!(1, 2); }\n";
            of.push(("shop/tests/other.rs".into(), other));
            assert_eq!(is_told(&of), told, "{support} {call}");
            // Without a `Cargo.toml` nothing says that this is a crate.
            if support == checks {
                let test = of.iter_mut().find(|f| f.0 == "shop/tests/refunds.rs");
                let test = &mut test.unwrap().1;
                *test = test.replace("test_support::", "insta::");
                assert!(!is_told(&of), "a dependency");
                of.retain(|f| !f.0.ends_with("Cargo.toml"));
                assert!(is_told(&of), "no Cargo.toml");
            }
        }
    }

    /// Whether a test with this call counts, and whether the report says that
    /// it does so by a name.
    fn outcome(of: &Files) -> &'static str {
        let r = verified(of);
        let told = |l: &String| l.contains("was not found or not followed");
        match (r.total_assertions, r.limitations.iter().any(told)) {
            (0, _) => "refused",
            (_, true) => "told",
            _ => "credited",
        }
    }

    /// `left!` by the library itself or by `test-support`, called by a test.
    fn outcomes(library: bool, cases: &[(&str, &str, &str)]) {
        let mut wrong = Vec::new();
        for (arms, more, want) in cases {
            let text = format!("#[macro_export]\nmacro_rules! assert_left {{ {arms} }}\n{more}\n");
            let (name, support) = match library {
                true => ("shop", ""),
                false => ("test_support", text.as_str()),
            };
            let call = format!("{name}::assert_left!(got, 300);");
            let mut of = workspace(support, "", "// @req(R1)", &call);
            let test = &mut of.last_mut().unwrap().1;
            *test = test.replace("@req(R1)\n\n", "@req(R1)\n");
            if library {
                let at = of.iter_mut().find(|f| f.0 == "shop/src/lib.rs");
                at.unwrap().1 += &text;
            }
            let got = outcome(&of);
            if got != *want {
                wrong.push(format!("{arms} {more}: want {want}, got {got}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    // @req(CP-80)
    // The arms of a macro were judged together, so that one which checks
    // credited a call of another that only calls something: which arm a call
    // takes is not looked at, and the report says so.
    #[test]
    fn each_arm_of_a_macro_is_judged_by_itself() {
        let hollow = "#[macro_export]\nmacro_rules! noop { ($($t:tt)*) => {}; }\npub fn less(g: i64, w: i64) -> i64 { g - w }";
        let real = "($g:expr, $w:expr, $($m:tt)+) => { assert_eq!($g, $w, $($m)+) };";
        let mut arms = Vec::new();
        for body in [
            "drop(($g, $w));",
            "std::hint::black_box(($g, $w));",
            "let _ = $g.max($w);",
            "$crate::noop!($g, $w);",
            "let _ = $crate::less($g, $w);",
            "$crate::assert_left!(@x $g, $w)",
        ] {
            let one = format!(
                "($g:expr, $w:expr) => {{ {body} }}; (@x $g:expr, $w:expr) => {{ drop(($g, $w)) }};"
            );
            arms.push((one.clone(), "refused"));
            arms.push((format!("{one} {real}"), "told"));
        }
        for (first, want) in [
            // One that hands on to another arm, and one that ends that.
            (
                "($g:expr, $w:expr) => { $crate::assert_left!($g, $w, \"left\") };",
                "credited",
            ),
            (
                "($($t:tt)*) => { $crate::assert_left!(@go $($t)*) }; (@go $g:expr, $w:expr) => { assert_eq!($g, $w) };",
                "credited",
            ),
            (
                "(@go $g:ident, $($r:tt)*) => { let $g = $g; $crate::assert_left!($g, $($r)*) }; (@with $g:ident, $($r:tt)*) => { let $g = $g; $crate::assert_left!($($r)*) };",
                "credited",
            ),
            // By whatever name, that arm is given nothing.
            (
                "(@log) => { println!(\"x\") }; ($g:ident, $w:literal) => { let $g = $g; let _ = ($g == $w); $crate::assert_left!(@log) };",
                "told",
            ),
            (
                "(@log) => { println!(\"x\") }; ($g:ident) => { let $g = $g; $crate::assert_left!(@log) };",
                "told",
            ),
            // What it takes and does not hand on is lost there.
            (
                "($g:expr, $w:expr) => { let g = $g; $crate::assert_left!(g, $w, \"left\") };",
                "told",
            ),
            (
                "(@log) => { println!(\"x\") }; ($g:expr, $w:expr) => { let _ = ($g, $w); $crate::assert_left!(@log) };",
                "told",
            ),
            (
                "(@end) => {}; ($g:expr, $w:expr) => { if $g != $w { eprintln!(\"x\") } $crate::assert_left!(@end) };",
                "told",
            ),
            (
                "() => {}; (skip $g:expr; $($r:tt)*) => { let _ = $g; $crate::assert_left!($($r)*) };",
                "told",
            ),
            (
                "() => {}; ($g:expr; $($r:tt)*) => { assert_eq!($g, 1); $crate::assert_left!($($r)*) };",
                "credited",
            ),
            (
                "() => {}; ($g:expr, $w:expr) => { assert_eq!($g, $w); $crate::assert_left!() };",
                "credited",
            ),
            (
                "($g:expr, $w:expr) => { panic!(\"{} {}\", $g, $w) };",
                "credited",
            ),
            (
                "($g:expr) => { compile_error!(\"two values\") };",
                "credited",
            ),
            (
                "($g:expr) => { ::core::compile_error!(\"two values\") };",
                "credited",
            ),
            (
                "($g:expr, $w:expr) => { #[cfg(windows)] compile_error!(\"x\"); let _ = ($g, $w); };",
                "told",
            ),
            // One that is no code by itself, and what it hands on to.
            (
                "($($i:tt)* => $($o:tt)*) => { fn both() { $($i)* $($o)* } $crate::assert_left!($($i)* $($o)*) };",
                "credited",
            ),
            (
                "($g:expr, $o:tt, $w:expr) => { /* as assert_left!($g, $o, $w) */ let _ = $g $o $w; };",
                "told",
            ),
            ("($($i:tt)* => $($o:tt)*) => { $($i)* $($o)* };", "told"),
            // A call could take this one.
            ("() => {};", "told"),
        ] {
            arms.push((format!("{first} {real}"), want));
        }
        let cases = arms.iter().map(|(a, want)| (a.as_str(), hollow, *want));
        let cases: Vec<_> = cases.collect();
        outcomes(false, &cases);
        // Whatever its name is.
        let own = "macro_rules! left { ($g:expr) => { drop($g) }; ($g:expr, $w:expr) => { assert_eq!($g, $w) }; }";
        let exits =
            "macro_rules! assert_left { ($g:expr, $w:expr) => { if $g != $w { exit(1) } }; }";
        for (own, call, want) in [
            (own.to_string(), "left", "told"),
            (own.replace("drop($g)", "left!($g, 3)"), "left", "credited"),
            (
                format!("use std::process::exit;\n{exits}"),
                "assert_left",
                "credited",
            ),
            (format!("use shop::exit;\n{exits}"), "assert_left", "told"),
        ] {
            let call = format!("{call}!(got, 300);");
            let of = workspace("", "", &format!("{own}\n// @req(R1)"), &call);
            let of = of
                .into_iter()
                .map(|(p, t)| (p, t.replace("@req(R1)\n\n", "@req(R1)\n")));
            assert_eq!(outcome(&of.collect()), want, "{own}");
        }
    }

    // @req(CP-80)
    // A panic that was caught and only logged kept the credit of the assertion
    // that made it, unless `let _ =` dropped it.
    #[test]
    fn a_panic_that_is_only_logged_is_dropped() {
        let catch = "std::panic::catch_unwind(|| { assert_eq!(got, 300); })";
        let join = "std::thread::spawn(move || { assert_eq!(got, 300); }).join()";
        let mut wrong = Vec::new();
        for (body, want) in [
            ("if let Err(e) = RUN { eprintln!(\"{e:?}\"); }", "refused"),
            ("if let Err(_) = RUN {}", "refused"),
            (
                "if let Err(e) = RUN { if let Some(s) = e.downcast_ref::<String>() { eprintln!(\"{s}\"); } }",
                "refused",
            ),
            (
                "match RUN { Ok(_) => println!(\"ok\"), Err(e) => log::error!(\"{e:?}\") }",
                "refused",
            ),
            ("match RUN { Ok(_) => {} _ => () }", "refused"),
            ("if RUN.is_err() { println!(\"left\"); }", "refused"),
            ("let _ = RUN.map_err(|e| eprintln!(\"{e:?}\"));", "refused"),
            ("RUN.unwrap_or_else(|_| ());", "refused"),
            // What more is done with it may fail the test.
            (
                "if let Err(e) = RUN { eprintln!(\"x\"); std::panic::resume_unwind(e); }",
                "credited",
            ),
            ("if let Err(e) = RUN { report(e); }", "credited"),
            (
                "if RUN.is_err() { return Err(\"left\".into()); }",
                "credited",
            ),
            ("if RUN.is_err() { panic!(\"left\"); }", "credited"),
            (
                "match RUN { Ok(_) => {} Err(_) => unreachable!() }",
                "credited",
            ),
            (
                "let ok = match RUN { Ok(_) => true, Err(_) => false }; finish(ok);",
                "credited",
            ),
            (
                "RUN.map_err(|e| eprintln!(\"{e:?}\")).unwrap();",
                "credited",
            ),
            ("let r = RUN; finish(r.is_ok());", "credited"),
            (
                "let mut bad = false; if RUN.is_err() { bad = true; } finish(bad);",
                "credited",
            ),
            ("RUN.unwrap();", "credited"),
        ] {
            for run in [catch, join] {
                let body = body.replace("RUN", run);
                let of = workspace("", "", "// @req(R1)", &body).into_iter();
                let of = of.map(|(p, t)| (p, t.replace("@req(R1)\n\n", "@req(R1)\n")));
                let got = outcome(&of.collect());
                if got != want {
                    wrong.push(format!("{body}: want {want}, got {got}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    // @req(CP-80)
    // How a macro fails was read from words: `exit` and `abort` of anything,
    // `return` in a comment, and a path only up to the types it is given.
    // And the code under test can fail for a reason of its own.
    #[test]
    fn what_a_macro_fails_by_is_its_own() {
        let arm = |body: &str| format!("($g:expr, $w:expr) => {{ {body} }};");
        let same = |body: &str| {
            format!(
                "pub struct Same<T>(T);\nimpl Same<i64> {{ pub fn same(g: i64, w: i64) {{ {body} }} }}"
            )
        };
        let (real, none) = (same("assert_eq!(g, w);"), same("let _ = g == w;"));
        let exits = "pub mod rt { pub fn exit(n: i64) { println!(\"{n}\"); } pub struct Job; impl Job { pub fn abort(&self) { println!(\"x\"); } } }";
        let long = format!("/*{}*/ assert_eq!($g, $w);", " ".repeat(40_000));
        let cases = [
            (
                "$crate::Same::<i64>::same($g, $w);",
                real.as_str(),
                "credited",
            ),
            ("$crate::Same::<i64>::same($g, $w);", &none, "refused"),
            ("if $g != $w { std::process::exit(1) }", "", "credited"),
            (
                "use std::process::abort; if $g != $w { abort() }",
                "",
                "credited",
            ),
            ("$crate::rt::exit($g - $w);", exits, "told"),
            (
                "/* no early return */ if $g == $w { Ok(()) } else { Err(()) }",
                "",
                "told",
            ),
            (
                "let f = |g: i64| { return g; }; if f($g) == $w { Ok(()) } else { Err(()) }",
                "",
                "told",
            ),
            (
                "if $g != $w { return Err(\"left\".into()); }",
                "",
                "credited",
            ),
            (&long, "", "told"),
        ];
        let cases = cases.map(|(body, more, want)| (arm(body), more, want));
        outcomes(
            false,
            &cases
                .each_ref()
                .map(|(a, more, want)| (a.as_str(), *more, *want)),
        );
        let pay = "pub fn pay(n: i64) { assert!(n > 0, \"bad input\"); }";
        // One that never returns is no condition.
        let fail = "pub fn fail(g: i64) -> ! { panic!(\"left {g}\") }";
        let returns = fail.replace(" -> !", "");
        let named = "pub fn assert_same(g: i64, w: i64) { if g != w { panic!(\"left\") } }";
        let cases = [
            ("let _ = $w; $crate::pay($g);", pay, "told"),
            (
                "let _ = $w; $crate::pay($g);",
                "pub fn pay(_: i64) {}",
                "refused",
            ),
            ("$crate::assert_same($g, $w);", named, "credited"),
            ("if $g != $w { $crate::fail($g) }", fail, "credited"),
            ("if $g != $w { $crate::fail($g) }", &returns, "told"),
            ("$crate::pay($g); assert_eq!($g, $w);", pay, "credited"),
        ];
        let cases = cases.map(|(body, more, want)| (arm(body), more, want));
        outcomes(
            true,
            &cases
                .each_ref()
                .map(|(a, more, want)| (a.as_str(), *more, *want)),
        );
    }
}

/// How long the quickest of three scans takes.
fn quickest(files: &Files) -> f64 {
    let repo = tempfile::tempdir().unwrap();
    write(repo.path(), files);
    let once = |_| {
        let start = std::time::Instant::now();
        assert!(!scan_only(repo.path(), None).unwrap().tests.is_empty());
        start.elapsed().as_secs_f64()
    };
    (0..3).map(once).fold(f64::MAX, f64::min)
}

// @req(CP-80)
// Four times as many macros, calls and imports of them take about four times
// as long, and not sixteen.
#[test]
fn following_macros_grows_with_the_project() {
    let of = |n: usize| {
        let (mut support, mut test) = (String::new(), String::new());
        test.push_str("use facade::*;\n");
        for i in 0..n {
            // Each hands on to the next, eight in a row.
            let body = match i % 8 {
                7 => BODIES[0].0.to_string(),
                _ => format!("$crate::assert_m{}!($g, $w)", i + 1),
            };
            support.push_str(&exported(&format!("assert_m{i}"), &body));
            let _ = write!(
                test,
                "#[test]\nfn t{i}() {{\n    assert_m{i}!(shop::refund({i}, 1), 3);\n}}\n"
            );
        }
        let mut of = workspace(&support, "pub use test_support::*;\n", "", "");
        of.last_mut().unwrap().1 = test;
        of
    };
    let (small, large) = (of(200), of(800));
    let mut ratios = Vec::new();
    for _ in 0..4 {
        ratios.push(quickest(&large) / quickest(&small));
        if ratios.iter().any(|r| *r < 8.0) {
            return;
        }
    }
    panic!("four times as much takes {ratios:?} times as long");
}
