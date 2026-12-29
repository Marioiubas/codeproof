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
        ]
        .map(|(name, top, call, want)| {
            let mut of = workspace("", "", top, call);
            let at = of.iter_mut().find(|f| f.0 == "shop/src/lib.rs");
            at.unwrap().1 += library;
            (name.to_string(), of, want)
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
// that dependency; one that does check was refused under its full path.
#[test]
fn a_module_is_no_dependency_of_its_name() {
    let mut cases = Vec::new();
    for (body, want) in BODIES {
        let module = format!(
            "pub fn assert_equal(g: i64, w: i64) {{ {} }}\n",
            body.replace('$', "")
        );
        for (library, top, call) in [
            (
                "pub mod itertools;",
                "use shop::itertools;",
                "itertools::assert_equal(got, 300);",
            ),
            (
                "pub mod itertools;",
                "use shop::itertools::assert_equal;",
                "assert_equal(got, 300);",
            ),
            (
                "pub mod itertools;",
                "",
                "shop::itertools::assert_equal(got, 300);",
            ),
            (
                "pub mod itertools;",
                "use shop::*;",
                "itertools::assert_equal(got, 300);",
            ),
            (
                "pub mod itertools;",
                "use shop::itertools as insta;",
                "insta::assert_equal(got, 300);",
            ),
        ] {
            let of = with_itertools(library, &module, top, call);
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
        let of = csharp("Xunit", "Fact", &method);
        cases.push((format!("xUnit {call}"), of, EMPTY));
    }
    let method =
        "public void T() => Assert.ThrowsExceptionAsync<ArgumentException>(() => Pay.Out(-1));";
    let mstest = csharp(
        "Microsoft.VisualStudio.TestTools.UnitTesting",
        "TestMethod",
        method,
    );
    cases.push(("MSTest".into(), mstest, EMPTY));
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
    use codeproof::model::{EvidenceStatus, RequirementResult};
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
    // Go: a row that its loop leaves out counted for its tag where the loop
    // starts no subtests, of which a result would tell.
    #[test]
    fn a_row_that_its_loop_leaves_out_did_not_run() {
        let of = |row: &str, first: &str| {
            let test = format!(
                "package shop\n\nimport \"testing\"\n\nfunc TestRefund(t *testing.T) {{\n\tcases := []struct {{\n\t\tname string\n\t\tp, want int\n\t\tskip bool\n\t}}{{\n\t\t// @req(R1)\n\t\t{{{row}}},\n\t\t{{name: \"zero\", p: 1, want: 0}},\n\t}}\n\tfor _, c := range cases {{\n{first}\t\tif got := Less(c.p); got != c.want {{\n\t\t\tt.Errorf(\"%s: got %d\", c.name, got)\n\t\t}}\n\t}}\n}}\n"
            );
            super::files(&[
                ("go.mod", "module ex.com/shop\n\ngo 1.22\n"),
                (
                    "shop.go",
                    "package shop\n\nfunc Less(p int) int { return p - 1 }\n",
                ),
                ("shop_test.go", &test),
            ])
        };
        let skips = "\t\tif c.skip {\n\t\t\tcontinue\n\t\t}\n";
        let asks = "\t\tif c.skip && testing.Short() {\n\t\t\tcontinue\n\t\t}\n";
        let left_out = "name: \"refund\", p: 5, want: 9, skip: true";
        for (row, first, runs) in [
            (left_out, skips, false),
            ("skip: true, name: \"refund\", p: 5, want: 9", skips, false),
            ("name: \"refund\", p: 5, want: 4", skips, true),
            ("name: \"refund\", p: 5, want: 4, skip: false", skips, true),
            // Whether this one leaves it out is asked when it runs.
            (left_out, asks, true),
            (left_out, "", true),
        ] {
            let r = verified(&of(row, first));
            let is = r.status == EvidenceStatus::Verified;
            assert_eq!(
                is, runs,
                "{row} {first}: {:?} {:?}",
                r.reasons, r.limitations
            );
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
        for (support, call, told) in [
            (hands, "assert_left!(check, got, 300);", true),
            ("", "assert_left!(got, 300);", true),
            (&checks, "assert_left!(got, 300);", false),
            (
                hands,
                "assert_left!(check, got, 300);\n    assert_eq!(got, 300);",
                false,
            ),
        ] {
            let top = "use test_support::assert_left;\n\n// @req(R1)";
            let mut of = workspace(support, "", top, call);
            let test = of.last_mut().unwrap();
            test.1 = test.1.replace("@req(R1)\n\n", "@req(R1)\n");
            let r = verified(&of);
            assert_ne!(r.total_assertions, 0, "{support} {call}");
            let is = r.limitations.iter().any(|l| l.contains(TOLD));
            assert_eq!(is, told, "{support} {call}: {:?}", r.limitations);
        }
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
