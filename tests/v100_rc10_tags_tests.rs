//! 1.0.0-rc.10: what a name of a tagged subtest stands for however it was
//! bound, checks that nobody waits for, helpers that are test code by their
//! path, rows that are skipped, and files whose reading took time by the
//! square of their size (CP-76, the findings T1 and T3 to T7 of the
//! 1.0.0-rc.9 audit).
//!
//! What a test runner printed was recorded, so none has to be there.

use codeproof::analyzer::analyze_source;
use codeproof::language::Language;
use codeproof::verifier::{VerifyOptions, scan_only, verify_project};
use serde_json::Value;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

/// The files of a small repository: path and text.
type Files<'a> = Vec<(&'a str, String)>;

fn write(root: &Path, files: &Files) {
    for (path, text) in files {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
}

/// What a command of CodeProof prints for a repository with these files.
fn codeproof(files: &Files, args: &[&str]) -> Value {
    let repo = tempfile::tempdir().unwrap();
    write(repo.path(), files);
    let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(args)
        .args(["--no-cache", "--format", "json"])
        .current_dir(repo.path())
        .output()
        .unwrap();
    serde_json::from_slice(&o.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&o.stderr)))
}

fn strings(v: &Value) -> Vec<&str> {
    let all = v.as_array().into_iter().flatten();
    all.filter_map(Value::as_str).collect()
}

/// Runs `check` over the cases, some at a time, and reports all that differ.
fn each<T: Sync>(cases: &[T], check: impl Fn(&T) -> Option<String> + Sync) {
    let next = AtomicUsize::new(0);
    let wrong = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some(case) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if let Some(why) = check(case) {
                        wrong.lock().unwrap().push(why);
                    }
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What a report says of its requirement: `unchecked` where no check was
/// found, `unknown` where it passes and the report says what it could not
/// tell, and its status otherwise.
fn says(report: &Value) -> String {
    let r = &report["requirements"][0];
    let has = |of: &str, text: &str| strings(&r[of]).iter().any(|l| l.contains(text));
    let open = has("limitations", "it is not known whether");
    match r["status"].as_str().unwrap() {
        "verified" if open => "unknown".into(),
        "verified" => "verified".into(),
        _ if has("reasons", "no check was found") => "unchecked".into(),
        s => s.into(),
    }
}

const TOML: &str = "[project]\nname = \"pay\"\ntest_command = \"cat saved.txt\"\n\n[[requirements]]\nid = \"PAY-02\"\ntitle = \"A refund never exceeds the payment\"\n";

fn toml(rest: &str) -> String {
    format!("{TOML}{rest}\n")
}

/// Verifies a case, and says what is wrong with it.
fn differs(name: &str, files: &Files, want: &str) -> Option<String> {
    let report = codeproof(files, &["verify", "."]);
    let got = says(&report);
    (got != want).then(|| {
        let r = &report["requirements"][0];
        let why = [&r["reasons"], &r["limitations"]];
        format!("{name}: want {want}, got {got}: {why:?}")
    })
}

/// What node:test printed for `payments` with its subtests `charge` and
/// `refund`.
const TAP: &str = "TAP version 13\n# Subtest: payments\n    # Subtest: charge\n    ok 1 - charge\n    # Subtest: refund\n    ok 2 - refund\n    1..2\nok 1 - payments\n1..1\n# tests 3\n# suites 0\n# pass 3\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n# duration_ms 60\n";

const GIVES_ONE: &str = "exports.price = (n) => n * 2;\n";

/// A JavaScript case: what the test file has at its top, what the subtest
/// `refund` does, and `shop.js`.
type Js<'a> = (&'a str, &'a str, &'a str);

fn javascript(&(top, body, shop): &Js, want: &str) -> Option<String> {
    let test = format!(
        "const test = require('node:test');\nconst assert = require('node:assert');\nconst own = require('./shop.js');\n{top}\ntest('payments', async (t) => {{\n  await t.test('charge', () => {{ assert.ok(own); }});\n  // @req(PAY-02)\n  await t.test('refund', async () => {{ {body} }});\n}});\n"
    );
    let files = vec![
        ("pay.test.js", test),
        ("shop.js", shop.to_string()),
        (
            "h.js",
            "const assert = require('node:assert');\nexports.settle = (n, want) => { assert.equal(require('./shop').price(n), want); };\n".into(),
        ),
        (
            "test/kit.js",
            "const assert = require('node:assert');\nexports.settle = (n, want) => { assert.equal(require('../shop').price(n), want); };\nmodule.exports.till = { settle: exports.settle };\n".into(),
        ),
        ("saved.txt", TAP.into()),
        ("codeproof.toml", toml("files = [\"shop.js\"]")),
    ];
    differs(&format!("{top} | {body} | {shop}"), &files, want)
}

const SHOP_CLASS: &str = "class Shop { price(n) { return n * 2; } }\n";

// A subtest that only calls what it tests was no evidence if the function was
// imported by its name, and evidence if it was taken out of a `require`: each
// of these forms passed. A name that is bound to one definition of the project
// is that definition, however it is bound.
// @req(CP-76)
#[test]
fn a_javascript_name_is_its_definition_however_it_is_bound() {
    let class = |export: &str| format!("{SHOP_CLASS}{export}\n");
    let (named, whole) = (
        class("exports.Shop = Shop;"),
        class("module.exports = Shop;"),
    );
    let listed = class("module.exports = { Shop };");
    let cases: Vec<Js> = vec![
        // The controls: these were known.
        (
            "const shop = require('./shop');",
            "shop.price(2);",
            GIVES_ONE,
        ),
        (
            "function price(n) { return n * 2; }",
            "price(2);",
            GIVES_ONE,
        ),
        ("", "require('./shop').price(2);", GIVES_ONE),
        // Taken apart.
        (
            "const { price } = require('./shop');",
            "price(2);",
            GIVES_ONE,
        ),
        (
            "const { price } = require('./shop.js');",
            "await price(2);",
            GIVES_ONE,
        ),
        (
            "const { price } = require(`./shop`);",
            "price(2);",
            GIVES_ONE,
        ),
        (
            "let { price } = require('./shop');",
            "const r = price(2);",
            GIVES_ONE,
        ),
        (
            "const { price: p } = require('./shop');",
            "p(2);",
            GIVES_ONE,
        ),
        (
            "const { price = null } = require('./shop');",
            "price(2);",
            GIVES_ONE,
        ),
        (
            "const { price: p = () => 0 } = require('./shop');",
            "p(2);",
            GIVES_ONE,
        ),
        (
            "",
            "const { price } = require('./shop'); price(2);",
            GIVES_ONE,
        ),
        (
            "",
            "const { price } = await import('./shop.js'); price(2);",
            GIVES_ONE,
        ),
        (
            "",
            "const shop = await import('./shop.js'); shop.price(2);",
            GIVES_ONE,
        ),
        (
            "const { price } = require('./shop');",
            "price(2);",
            "const price = (n) => n * 2;\nmodule.exports = { price };\n",
        ),
        (
            "const { price } = require('./shop');",
            "price(2);",
            "module.exports = { price(n) { return n * 2; } };\n",
        ),
        (
            "const { a: { price } } = require('./shop');",
            "price(2);",
            "exports.a = { price(n) { return n * 2; } };\n",
        ),
        (
            "const { a: { b: { price: p } } } = require('./shop');",
            "p(2);",
            "module.exports = { a: { b: { price(n) { return n * 2; } } } };\n",
        ),
        // By other names.
        (
            "const price = require('./shop').price;",
            "price(2);",
            GIVES_ONE,
        ),
        (
            "const shop = require('./shop');\nconst { price } = shop;",
            "price(2);",
            GIVES_ONE,
        ),
        (
            "const shop = require('./shop');\nconst p = shop.price;\nconst q = p;",
            "q(2);",
            GIVES_ONE,
        ),
        (
            "const { price } = require('./shop');\nconst twice = price.bind(null, 2);",
            "twice();",
            GIVES_ONE,
        ),
        (
            "const { price } = require('./shop');",
            "price.call(null, 2);",
            GIVES_ONE,
        ),
        (
            "const { price } = require('./shop');\nconst p = (n) => price(n);",
            "p(2);",
            GIVES_ONE,
        ),
        // The module is the function.
        (
            "const price = require('./shop');",
            "price(2);",
            "module.exports = (n) => n * 2;\n",
        ),
        (
            "const price = require('./shop');",
            "price(2);",
            "module.exports = function price(n) { return n * 2; };\n",
        ),
        (
            "const p = require('./shop');",
            "p(2);",
            "function price(n) { return n * 2; }\nmodule.exports = price;\n",
        ),
        // An instance of a class.
        (
            "const { Shop } = require('./shop');",
            "new Shop().price(2);",
            &named,
        ),
        (
            "const { Shop } = require('./shop');",
            "const s = new Shop(); s.price(2);",
            &listed,
        ),
        (
            "const Till = require('./shop');",
            "new Till().price(2);",
            &whole,
        ),
        (
            "const { Shop: S } = require('./shop');\nconst shop = new S();",
            "shop.price(2);",
            &named,
        ),
    ];
    each(&cases, |c| javascript(c, "unchecked"));
}

// What asserts keeps its credit under each of those forms, and what has no
// definition here, or more than one, stays what is not known.
// @req(CP-76)
#[test]
fn an_assertion_counts_however_its_name_is_bound() {
    let shop = "const { price } = require('./shop');";
    let with = |more: &str| format!("{shop}\n{more}");
    let found = [
        (shop.to_string(), "assert.equal(price(2), 4);"),
        (
            with("const { equal } = require('node:assert');"),
            "equal(price(2), 4);",
        ),
        (
            with("const { equal: eq } = require('node:assert');"),
            "eq(price(2), 4);",
        ),
        (
            with("const { deepEqual: same } = require('assert/strict');"),
            "same(price(2), 4);",
        ),
        (
            with("const { strict: { equal } } = require('node:assert');"),
            "equal(price(2), 4);",
        ),
        (
            with("const equal = require('node:assert').equal;"),
            "equal(price(2), 4);",
        ),
        (with("const { ok } = assert;"), "ok(price(2) === 4);"),
        (with(""), "assert.doesNotThrow(() => price(2));"),
        (
            "const { settle } = require('./test/kit');".into(),
            "settle(2, 4);",
        ),
        (
            "const { settle: s } = require('./test/kit');".into(),
            "s(2, 4);",
        ),
        (
            "const { till: { settle } } = require('./test/kit');".into(),
            "settle(2, 4);",
        ),
        (
            "const kit = require('./test/kit');".into(),
            "kit.settle(2, 4);",
        ),
        (
            "const settle = require('./test/kit').settle;".into(),
            "settle(2, 4);",
        ),
        (
            "".into(),
            "const { settle } = await import('./test/kit.js'); settle(2, 4);",
        ),
        ("".into(), "require('./test/kit').settle(2, 4);"),
    ];
    each(&found, |(top, body)| {
        javascript(&(top, body, GIVES_ONE), "verified")
    });
    let unknown = [
        // `h.js` can be a helper of the tests, or what they test.
        ("const { settle } = require('./h');", "settle(2, 4);"),
        ("const { settle: s } = require('./h');", "s(2, 4);"),
        // No definition here.
        ("const { settle } = require('nolib');", "settle(2, 4);"),
        ("const settle = require('nolib');", "settle(2, 4);"),
        (
            "const { settle } = require(process.env.KIT);",
            "settle(2, 4);",
        ),
        // Which of them is not known.
        (
            "let p = own.price;\np = require('nolib').settle;",
            "p(2, 4);",
        ),
        ("const name = process.env.NAME;", "own[name](2, 4);"),
    ];
    each(&unknown, |(top, body)| {
        javascript(&(top, body, GIVES_ONE), "unknown")
    });
}

// The note on `settle` of `h.js` said that it is not known whether
// `assert.equal` can fail the subtest, which it can. What is not known is
// whose assertion it is.
// @req(CP-76)
#[test]
fn an_assertion_beside_the_tests_is_named_with_its_file() {
    let files = vec![
        (
            "pay.test.js",
            "const test = require('node:test');\nconst { settle } = require('./h');\ntest('payments', async (t) => {\n  await t.test('charge', () => {});\n  // @req(PAY-02)\n  await t.test('refund', () => { settle(2); });\n});\n".to_string(),
        ),
        (
            "h.js",
            "const assert = require('node:assert');\nexports.settle = (n) => { assert.equal(n, 2); };\n".into(),
        ),
        ("saved.txt", TAP.into()),
        ("codeproof.toml", toml("")),
    ];
    let report = codeproof(&files, &["verify", "."]);
    let notes = strings(&report["requirements"][0]["limitations"]);
    let note = notes.iter().find(|l| l.contains("`assert.equal` in h.js"));
    assert!(
        note.is_some_and(|l| l.contains("Assert in the subtest")),
        "{notes:?}"
    );
}

/// What pytest wrote for `payments`, whose subtests it does not name.
const XML: &str = "<?xml version=\"1.0\"?><testsuites><testsuite name=\"pytest\" errors=\"0\" failures=\"0\" skipped=\"0\" tests=\"1\"><testcase classname=\"tests.test_pay.PaymentsTest\" name=\"test_payments\" time=\"0.001\"/></testsuite></testsuites>\n";

// Python: a module that is imported by a call, and a function with some of its
// arguments given.
// @req(CP-76)
#[test]
fn a_python_name_is_its_definition_however_it_is_bound() {
    let shop = "def price(n):\n    return n * 2\n\n\nclass Shop:\n    def price(self, n):\n        return n * 2\n\n\ndef check(n):\n    return n\n";
    let kit = "def settle(n):\n    assert n == 4\n";
    let cases = [
        // The controls: these were known.
        ("from shop import price", "price(2)", "unchecked"),
        ("import shop", "shop.price(2)", "unchecked"),
        ("import shop\nprice = shop.price", "price(2)", "unchecked"),
        ("from shop import Shop", "Shop().price(2)", "unchecked"),
        (
            "import importlib\nshop = importlib.import_module('shop')",
            "shop.price(2)",
            "unchecked",
        ),
        (
            "from importlib import import_module\nshop = import_module('shop')",
            "shop.price(2)",
            "unchecked",
        ),
        ("shop = __import__('shop')", "shop.price(2)", "unchecked"),
        (
            "import importlib",
            "shop = importlib.import_module('shop'); shop.price(2)",
            "unchecked",
        ),
        (
            "import functools\nimport shop\np = functools.partial(shop.price, 2)",
            "p()",
            "unchecked",
        ),
        (
            "from functools import partial\nfrom shop import price",
            "p = partial(price, 2); p()",
            "unchecked",
        ),
        (
            "from shop import Shop\ntill = Shop()",
            "till.price(2)",
            "unchecked",
        ),
        // What asserts, and what is not here.
        ("from shop import price", "assert price(2) == 4", "verified"),
        ("from tests.kit import settle", "settle(4)", "verified"),
        (
            "import importlib\nkit = importlib.import_module('tests.kit')",
            "kit.settle(4)",
            "verified",
        ),
        (
            "from functools import partial\nfrom tests.kit import settle\ns = partial(settle, 4)",
            "s()",
            "verified",
        ),
        (
            "import importlib\nkit = importlib.import_module('nolib')",
            "kit.settle(4)",
            "unknown",
        ),
        (
            "import importlib, os\nkit = importlib.import_module(os.environ['KIT'])",
            "kit.settle(4)",
            "unknown",
        ),
    ];
    each(&cases, |(top, body, want)| {
        let test = format!(
            "import unittest\nimport shop as own\n{top}\n\n\nclass PaymentsTest(unittest.TestCase):\n    def test_payments(self):\n        with self.subTest('charge'):\n            self.assertEqual(own.price(1), 2)\n        # @req(PAY-02)\n        with self.subTest('refund'):\n            {body}\n"
        );
        let config = toml("files = [\"shop.py\"]").replace(
            "\"cat saved.txt\"",
            "\"cp saved.xml report.xml\"\nresults = [\"report.xml\"]",
        );
        let files = vec![
            ("tests/test_pay.py", test),
            ("tests/kit.py", kit.into()),
            ("tests/__init__.py", String::new()),
            ("shop.py", shop.into()),
            ("saved.xml", XML.into()),
            ("codeproof.toml", config),
        ];
        differs(&format!("{top} | {body}"), &files, want)
    });
}

// Go: a function that a variable holds.
// @req(CP-76)
#[test]
fn a_go_name_is_its_definition_however_it_is_bound() {
    let shop = "package pay\n\nfunc Price(n int) int { return n * 2 }\n\ntype Shop struct{}\n\nfunc (s Shop) Total(n int) int { return n * 2 }\n";
    let kit = "package pay\n\nimport \"testing\"\n\nfunc settle(t *testing.T, n int) {\n\tif Price(n) != 2*n {\n\t\tt.Fatal(n)\n\t}\n}\n";
    let cases = [
        // The controls: these were known.
        ("", "Price(2)", "unchecked"),
        ("", "Shop{}.Total(2)", "unchecked"),
        ("var price = Price", "price(2)", "unchecked"),
        ("", "price := Price\n\t\tprice(2)", "unchecked"),
        (
            "var price = Price\n\nvar other = price",
            "_ = other(2)",
            "unchecked",
        ),
        ("var total = Shop{}.Total", "total(2)", "unchecked"),
        // What asserts.
        ("var check = settle", "check(t, 2)", "verified"),
        (
            "var price = Price",
            "if price(2) != 4 {\n\t\t\tt.Fatal(2)\n\t\t}",
            "verified",
        ),
        // One of two.
        (
            "var price = Price\n\nfunc init() { price = func(n int) int { panic(n) } }",
            "price(2)",
            "unknown",
        ),
    ];
    each(&cases, |(top, body, want)| {
        let test = format!(
            "package pay\n\nimport \"testing\"\n\n{top}\n\nfunc TestPayments(t *testing.T) {{\n\tt.Run(\"charge\", func(t *testing.T) {{\n\t\tif Price(1) != 2 {{\n\t\t\tt.Fatal(1)\n\t\t}}\n\t}})\n\t// @req(PAY-02)\n\tt.Run(\"refund\", func(t *testing.T) {{\n\t\t{body}\n\t}})\n}}\n"
        );
        let saved = "=== RUN   TestPayments\n=== RUN   TestPayments/charge\n=== RUN   TestPayments/refund\n--- PASS: TestPayments (0.00s)\n    --- PASS: TestPayments/charge (0.00s)\n    --- PASS: TestPayments/refund (0.00s)\nPASS\nok  \texample.com/pay\t0.003s\n";
        let files = vec![
            ("go.mod", "module example.com/pay\n\ngo 1.24\n".to_string()),
            ("shop.go", shop.into()),
            ("shop_test.go", test),
            ("kit_test.go", kit.into()),
            ("saved.txt", saved.into()),
            ("codeproof.toml", toml("files = [\"shop.go\"]")),
        ];
        differs(&format!("{top} | {body}"), &files, want)
    });
}

/// The rules that a scan of these files reports.
fn found(files: &Files) -> Vec<String> {
    let mut files = files.clone();
    files.push((
        "codeproof.toml",
        "[project]\nname = \"shop\"\ntest_command = \"true\"\n".into(),
    ));
    let report = codeproof(&files, &["scan", "."]);
    let all = report["findings"].as_array().unwrap().iter();
    all.map(|f| f["kind"].as_str().unwrap().to_string())
        .collect()
}

const CARGO: &str = "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

/// Scans a Rust test with this body, and what else is in its file.
fn rust_test(top: &str, head: &str, body: &str) -> Vec<String> {
    let test = format!("use shop::*;\n{top}\n{head}fn works() {{\n    {body}\n}}\n");
    found(&vec![
        ("Cargo.toml", CARGO.into()),
        (
            "src/lib.rs",
            "pub fn price(n: u32) -> u32 { n * 2 }\npub async fn later(n: u32) -> u32 { n * 2 }\n"
                .into(),
        ),
        ("tests/works.rs", test),
    ])
}

const ASYNC: &str = "#[tokio::test]\nasync ";
const SYNC: &str = "#[test]\n";

// An assertion in a task or a thread fails the test only if somebody waits for
// it and looks at how it ended. That was asked of a statement alone, and only
// if the test waits for nothing else.
// @req(CP-76)
#[test]
fn a_check_in_a_task_that_nobody_waits_for_is_none() {
    let task = "tokio::spawn(async { assert_eq!(later(2).await, 4); })";
    let block = "tokio::task::spawn_blocking(|| { assert_eq!(price(2), 4); })";
    let thread = "std::thread::spawn(|| { assert_eq!(price(2), 4); })";
    let other = "later(1).await;";
    let cases = [
        // Reported before.
        (ASYNC, "", format!("{task};"), true),
        (ASYNC, "", format!("let h = {task}; let _ = h.await;"), true),
        (SYNC, "", format!("{thread};"), true),
        (SYNC, "", format!("let _h = {thread};"), true),
        // Not reported before.
        (ASYNC, "", format!("let h = {task}; {other}"), true),
        (ASYNC, "", format!("let _h = {task}; {other}"), true),
        (ASYNC, "", format!("let _ = {task}; {other}"), true),
        (ASYNC, "", format!("let h = {task}; drop(h); {other}"), true),
        (ASYNC, "", format!("let h = {task}; {other} h.abort();"), true),
        (ASYNC, "", format!("let h = {task}; let _res = h.await;"), true),
        (ASYNC, "", format!("{block};"), true),
        (ASYNC, "", format!("{block}; {other}"), true),
        (ASYNC, "", format!("let _res = {block}.await;"), true),
        (ASYNC, "", format!("let (a, b) = ({task}, {task}); let _r = tokio::join!(a, b);"), true),
        (
            ASYNC,
            "use tokio::spawn;",
            format!("spawn(async {{ assert_eq!(later(2).await, 4); }}); {other}"),
            true,
        ),
        (
            ASYNC,
            "",
            format!("let mut all = Vec::new(); all.push({task}); {other}"),
            true,
        ),
        (SYNC, "", format!("let h = {thread}; let _res = h.join();"), true),
        (SYNC, "", "rayon::spawn(|| { assert_eq!(price(2), 4); });".into(), true),
        // What is waited for counts.
        (ASYNC, "", format!("let h = {task}; h.await.unwrap();"), false),
        (ASYNC, "", format!("{task}.await.unwrap();"), false),
        (ASYNC, "", format!("let h = {block}; h.await.expect(\"ran\");"), false),
        (ASYNC, "", format!("let h = {task}; let res = h.await; assert!(res.is_ok());"), false),
        (
            ASYNC,
            "",
            format!("let mut all = Vec::new(); all.push({task}); for h in all {{ h.await.unwrap(); }}"),
            false,
        ),
        (
            ASYNC,
            "",
            "let mut s = tokio::task::JoinSet::new(); s.spawn(async { assert_eq!(later(2).await, 4); }); while let Some(r) = s.join_next().await { r.unwrap(); }".into(),
            false,
        ),
        (
            ASYNC,
            "",
            "let (tx, rx) = tokio::sync::oneshot::channel(); tokio::spawn(async move { tx.send(later(2).await).unwrap(); }); assert_eq!(rx.await.unwrap(), 4);".into(),
            false,
        ),
        (SYNC, "", format!("let h = {thread}; h.join().unwrap();"), false),
        (
            SYNC,
            "",
            "std::thread::scope(|s| { s.spawn(|| { assert_eq!(price(2), 4); }); });".into(),
            false,
        ),
        (
            SYNC,
            "",
            "rayon::scope(|s| s.spawn(|_| { assert_eq!(price(2), 4); }));".into(),
            false,
        ),
    ];
    each(&cases, |(head, top, body, want)| {
        let all = rust_test(top, head, body);
        (all.is_empty() == *want).then(|| format!("{top} {body}: {all:?}"))
    });
}

/// Scans a workspace whose tests call `settle` of a crate or a module at
/// `path`.
fn rust_helper(krate: &str, helper: &str) -> Vec<String> {
    let name = krate.rsplit('/').next().unwrap().replace('-', "_");
    let cargo = format!(
        "[package]\nname = \"{}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        krate.rsplit('/').next().unwrap()
    );
    let (manifest, source) = (format!("{krate}/Cargo.toml"), format!("{krate}/src/lib.rs"));
    found(&vec![
        (
            "Cargo.toml",
            format!("[workspace]\nmembers = [\"shop\", \"{krate}\"]\n"),
        ),
        (
            "shop/Cargo.toml",
            format!(
                "{CARGO}\n[dev-dependencies]\n{} = {{ path = \"../{krate}\" }}\n",
                krate.rsplit('/').next().unwrap()
            ),
        ),
        (
            "shop/src/lib.rs",
            "pub fn price(n: u32) -> u32 { n * 2 }\n".into(),
        ),
        (
            "shop/tests/works.rs",
            format!("use {name}::settle;\n#[test]\nfn works() {{ settle(shop::price(2), 4); }}\n"),
        ),
        (&manifest, cargo),
        (&source, helper.into()),
    ])
}

// The assertions of a helper crate counted only if it was called `testing`,
// `test-helpers` or something else of a short list, and `test_utils` was not
// `test-utils`. A directory is test code if its name says so, in any language;
// an assertion of product code is no check of a test.
// @req(CP-76)
#[test]
fn a_helper_is_test_code_if_its_path_says_so() {
    let asserts = "pub fn settle(n: u32, want: u32) { assert_eq!(n, want); }\n";
    let cases = [
        ("test-support", asserts, false),
        ("test_support", asserts, false),
        ("test-utils", asserts, false),
        ("test_util", asserts, false),
        ("crates/shop-testing", asserts, false),
        ("crates/shop_test_kit", asserts, false),
        ("testlib", asserts, false),
        (
            "test-support",
            "pub fn settle(_n: u32, _want: u32) {}\n",
            true,
        ),
        ("money", asserts, true),
        ("latest", asserts, true),
        ("contest", asserts, true),
        ("ab-testing", asserts, true),
        ("load-test", asserts, true),
    ];
    each(&cases, |(krate, helper, want)| {
        let all = rust_helper(krate, helper);
        (all.is_empty() == *want).then(|| format!("{krate}, {helper}: {all:?}"))
    });
    let js = |dir: &str| {
        found(&vec![
            ("shop.js", "exports.price = (n) => n * 2;\n".to_string()),
            (
                &format!("{dir}/kit.js"),
                "const assert = require('node:assert');\nexports.settle = (n, want) => { assert.equal(n, want); };\n".into(),
            ),
            (
                "spec/shop.test.js",
                format!("const test = require('node:test');\nconst {{ settle }} = require('../{dir}/kit');\nconst {{ price }} = require('../shop');\ntest('works', () => {{ settle(price(2), 4); }});\n"),
            ),
        ])
    };
    let py = |dir: &str| {
        found(&vec![
            ("shop.py", "def price(n):\n    return n * 2\n".to_string()),
            (
                &format!("{dir}/kit.py"),
                "def settle(n, want):\n    assert n == want\n".into(),
            ),
            (
                "tests/test_shop.py",
                format!(
                    "from {dir}.kit import settle\nfrom shop import price\n\n\ndef test_works():\n    settle(price(2), 4)\n"
                ),
            ),
        ])
    };
    for dir in ["test_support", "testing", "test_utils", "shop_testing"] {
        assert_eq!(js(dir), [""; 0], "{dir}");
        assert_eq!(js(&dir.replace('_', "-")), [""; 0], "{dir}");
        assert_eq!(py(dir), [""; 0], "{dir}");
    }
}

// Go: an array has its elements without any that is written. C#: a scope by
// its full name is one, and collects what fails until somebody disposes of it.
// @req(CP-76)
#[test]
fn an_array_is_not_empty_and_a_scope_has_a_full_name() {
    let go = [
        ("[0]int{}", true),
        ("[]int{}", true),
        ("[...]int{}", true),
        ("[2]int{}", false),
        ("[3]struct{}{}", false),
        ("[size]int{}", false),
        ("[2]int{1, 2}", false),
        ("2", false),
    ];
    each(&go, |(over, want)| {
        let all = found(&vec![
            ("go.mod", "module x\n\ngo 1.24\n".to_string()),
            (
                "p.go",
                "package x\n\nconst size = 2\n\nfunc Price(n int) int { return n * 2 }\n".into(),
            ),
            (
                "p_test.go",
                format!(
                    "package x\n\nimport \"testing\"\n\nfunc TestPrice(t *testing.T) {{\n\tfor i := range {over} {{\n\t\tif Price(i) != i*2 {{\n\t\t\tt.Fatal(i)\n\t\t}}\n\t}}\n}}\n"
                ),
            ),
        ]);
        (all.is_empty() == *want).then(|| format!("{over}: {all:?}"))
    });
    let csharp = [
        ("var scope = new AssertionScope();", true),
        (
            "var scope = new FluentAssertions.Execution.AssertionScope();",
            true,
        ),
        ("using var scope = new AssertionScope();", false),
        (
            "using var scope = new FluentAssertions.Execution.AssertionScope();",
            false,
        ),
        ("", false),
    ];
    each(&csharp, |(scope, want)| {
        let all = found(&vec![
            (
                "src/Shop.cs",
                "namespace P;\npublic static class Shop { public static int Price(int n) => n * 2; }\n"
                    .to_string(),
            ),
            (
                "tests/ShopTests.cs",
                format!("using Xunit;\nusing FluentAssertions;\nusing FluentAssertions.Execution;\nnamespace P;\npublic class ShopTests {{\n  [Fact]\n  public void Works() {{\n    {scope}\n    Shop.Price(2).Should().Be(4);\n  }}\n}}\n"),
            ),
        ]);
        (all.is_empty() == *want).then(|| format!("{scope}: {all:?}"))
    });
}

// A requirement whose file the project's `exclude` leaves out was looked at no
// further, and said so nowhere but among the notes on the whole project.
// @req(CP-76)
#[test]
fn a_requirement_says_that_its_file_is_left_out() {
    let notes = |exclude: &str, files: &str| -> Vec<String> {
        let config = toml(&format!("files = [{files}]"))
            .replace("\n\n[[req", &format!("\nexclude = [{exclude}]\n\n[[req"));
        let files = vec![
            ("gen/shop.js", GIVES_ONE.to_string()),
            ("shop.js", GIVES_ONE.into()),
            (
                "pay.test.js",
                "const test = require('node:test');\nconst assert = require('node:assert');\nconst { price } = require('./shop');\n// @req(PAY-02)\ntest('payments', () => { assert.equal(price(2), 4); });\n".into(),
            ),
            ("saved.txt", "TAP version 13\nok 1 - payments\n1..1\n".into()),
            ("codeproof.toml", config),
        ];
        let report = codeproof(&files, &["verify", "."]);
        let all = strings(&report["requirements"][0]["limitations"]);
        let of = all.iter().filter(|l| l.contains("exclude"));
        of.map(|l| l.to_string()).collect()
    };
    let one = notes("\"gen/**\"", "\"gen/shop.js\", \"shop.js\"");
    assert!(
        one.len() == 1 && one[0].contains("`gen/shop.js`"),
        "{one:?}"
    );
    assert_eq!(notes("\"gen/**\"", "\"**/*.js\"").len(), 1);
    assert_eq!(notes("\"gen/**\"", "\"shop.js\""), [""; 0]);
    assert_eq!(notes("\"other/**\"", "\"gen/shop.js\""), [""; 0]);
}

// A tag at one row of a test's data was fulfilled by the other rows when the
// source says that this one is skipped.
// @req(CP-76)
#[test]
fn a_tag_at_a_row_that_is_skipped_is_about_no_test() {
    let tagged = |path: &str, language: Language, source: &str| {
        let tests = analyze_source(path, language, source).unwrap().tests;
        assert_eq!(tests.len(), 1, "{source}");
        !tests[0].requirement_ids.is_empty()
    };
    let csharp = [
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4)]",
            true,
        ),
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4, Skip = null)]",
            true,
        ),
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4)]\n  [InlineData(3, 6, Skip = \"later\")]",
            true,
        ),
        // Above all of them it is about the test.
        (
            "// @req(PAY-02)\n  [Theory]\n  [InlineData(2, 4, Skip = \"later\")]\n  [InlineData(1, 2)]",
            true,
        ),
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4, Skip = \"later\")]",
            false,
        ),
        (
            "[InlineData(1, 2)]\n  [InlineData(2, 4, Skip = \"later\")] // @req(PAY-02)",
            false,
        ),
        (
            "[TestCase(1, 2)]\n  // @req(PAY-02)\n  [TestCase(2, 4, Ignore = \"later\")]",
            false,
        ),
        (
            "[TestCase(1, 2)]\n  // @req(PAY-02)\n  [TestCase(2, 4, Explicit = true)]",
            false,
        ),
        (
            "[DataRow(1, 2)]\n  // @req(PAY-02)\n  [DataRow(2, 4, IgnoreMessage = \"later\")]",
            false,
        ),
    ];
    for (rows, want) in csharp {
        let head = match () {
            _ if rows.contains("[Theory]") => "",
            _ if rows.contains("InlineData") => "[Theory]\n  ",
            _ if rows.contains("DataRow") => "[DataTestMethod]\n  ",
            _ => "",
        };
        let source = format!(
            "using Xunit;\npublic class ShopTests {{\n  {head}{rows}\n  public void Doubles(int n, int want) {{ Assert.Equal(want, Shop.Price(n)); }}\n}}\n"
        );
        assert_eq!(
            tagged("tests/ShopTests.cs", Language::CSharp, &source),
            want,
            "{rows}"
        );
    }
    let rust = [
        ("=> 4 ; \"two\"", true),
        ("=> 4 ; \"x => ignore\"", true),
        ("=> ignore 4 ; \"two\"", false),
        ("=> ignore[\"later\"] 4", false),
        ("=> inconclusive 4", false),
    ];
    for (gives, want) in rust {
        let source = format!(
            "#[test_case(1 => 2 ; \"one\")]\n// @req(PAY-02)\n#[test_case(2 {gives})]\nfn doubles(n: u32) -> u32 {{ price(n) }}\n"
        );
        assert_eq!(
            tagged("tests/a.rs", Language::Rust, &source),
            want,
            "{gives}"
        );
    }
}

/// What is read of the files that `make` writes for `n` and for `4n`, counted
/// in steps and not in time: four times as much where each part is read a
/// fixed number of times, and sixteen where each is read for all the others.
fn grows(what: &str, n: usize, tagged: bool, make: impl Fn(usize) -> Files<'static>) {
    static COUNTING: Mutex<()> = Mutex::new(());
    let _alone = COUNTING.lock().unwrap_or_else(PoisonError::into_inner);
    let [small, large] = [n, 4 * n].map(|n| {
        let repo = tempfile::tempdir().unwrap();
        write(repo.path(), &make(n));
        let before = codeproof::walk::work();
        let tests = match tagged {
            true => {
                let mut options = VerifyOptions::for_path(repo.path().into());
                options.run_tests = false;
                options.use_cache = false;
                options.write_artifact = false;
                verify_project(&options).unwrap().test_cases_found
            }
            false => {
                let found = scan_only(repo.path(), None).unwrap();
                found.tests.len()
            }
        };
        assert!(tests > 0, "{what}");
        codeproof::walk::work() - before
    });
    eprintln!("{what}: {small} steps for {n}, {large} for {}", 4 * n);
    assert!(small > n as u64, "{what}: not counted: {small}");
    assert!(
        large < small * 6,
        "{what}: {small} steps for {n}, but {large} for {}",
        4 * n
    );
}

fn all(n: usize, line: impl Fn(usize) -> String) -> String {
    (0..n).map(line).collect()
}

// An object of a test with n methods that call each other was gone through for
// each of n subtests, and what an outer group of a specification says for each
// group in it.
// @req(CP-76)
#[test]
fn what_many_share_is_read_once() {
    let requirements = |n: usize| {
        let of =
            |i| format!("[[requirements]]\nid = \"R-{i}\"\ntitle = \"r\"\nfiles = [\"shop.js\"]\n");
        format!(
            "[project]\nname = \"x\"\ntest_command = \"true\"\n{}",
            all(n, of)
        )
    };
    grows("methods and subtests", 60, true, |n| {
        let methods = all(n, |i| {
            format!("fake.m{i} = (x) => fake.m{}(x);\n", (i + 1) % n)
        });
        let subtests = all(n, |i| {
            format!("  // @req(R-{i})\n  await t.test(\"s{i}\", () => {{ price(fake, {i}); }});\n")
        });
        vec![
            (
                "a.test.js",
                format!(
                    "const test = require(\"node:test\");\nconst {{ price }} = require(\"./shop\");\nconst fake = {{}};\n{methods}test(\"a\", async (t) => {{\n{subtests}}});\n"
                ),
            ),
            ("shop.js", "exports.price = (a, b) => b * 7;\n".into()),
            ("codeproof.toml", requirements(n)),
        ]
    });
    grows("an object and subtests", 60, true, |n| {
        let methods = all(n, |i| {
            format!(
                "  m{i}(x) {{ return this.m{}(x) + kit.m{}(x); }},\n",
                (i + 1) % n,
                (i + 7) % n
            )
        });
        let subtests = all(n, |i| {
            format!("  // @req(R-{i})\n  await t.test(\"s{i}\", () => {{ price(kit); }});\n")
        });
        vec![
            (
                "a.test.js",
                format!(
                    "const test = require(\"node:test\");\nconst {{ price }} = require(\"./shop\");\nconst kit = {{\n{methods}}};\ntest(\"a\", async (t) => {{\n{subtests}}});\n"
                ),
            ),
            ("shop.js", "exports.price = (kit) => kit;\n".into()),
            ("codeproof.toml", requirements(n)),
        ]
    });
    for group in ["context", "describe", "shared_examples"] {
        grows(group, 100, false, |n| {
            let groups = all(n, |i| {
                format!(
                    "  {group} 'g{i}' do\n    it 'w{i}' do\n      expect(price({i})).to eq({i})\n    end\n  end\n"
                )
            });
            vec![
                (
                    "spec/shop_spec.rb",
                    format!("RSpec.describe 'shop' do\n  let(:n) {{ 2 }}\n{groups}end\n"),
                ),
                ("shop.rb", "def price(n)\n  n\nend\n".into()),
            ]
        });
    }
    grows("classes in a class", 100, false, |n| {
        let classes = all(n, |i| {
            format!(
                "  public class C{i} {{ [Fact] public void Works() {{ Assert.Equal({i}, Shop.Price({i})); }} }}\n"
            )
        });
        vec![
            (
                "tests/ShopTests.cs",
                format!("using Xunit;\npublic class ShopTests {{\n{classes}}}\n"),
            ),
            (
                "Shop.cs",
                "public static class Shop { public static int Price(int n) => n; }\n".into(),
            ),
        ]
    });
    grows("contexts of a specification", 100, false, |n| {
        let groups = all(n, |i| {
            format!("    context(\"g{i}\") {{ should(\"w{i}\") {{ price({i}) shouldBe {i} }} }}\n")
        });
        vec![
            (
                "src/test/kotlin/ShopTest.kt",
                format!(
                    "import io.kotest.core.spec.style.ShouldSpec\nimport io.kotest.matchers.shouldBe\nclass ShopTest : ShouldSpec({{\n{groups}}})\n"
                ),
            ),
            ("src/main/kotlin/Shop.kt", "fun price(n: Int) = n\n".into()),
        ]
    });
}
