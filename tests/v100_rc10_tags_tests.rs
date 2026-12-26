//! 1.0.0-rc.10: what a name of a tagged subtest stands for however it was
//! bound, checks that nobody waits for, helpers that are test code by their
//! path, rows that are skipped, and files whose reading took time by the
//! square of their size (CP-76, the findings T1 and T3 to T7 of the
//! 1.0.0-rc.9 audit).
//!
//! What a test runner printed was recorded, so none has to be there.

use codeproof::analyzer::analyze_source;
use codeproof::language::Language;
#[cfg(debug_assertions)]
use codeproof::verifier::{VerifyOptions, scan_only, verify_project};
use serde_json::Value;
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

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

// The README promises a note where the tests hand something that checks to what
// they test. It was missing where that happens outside the subtest: a setter
// may keep it, and the tested code calls it in the subtest.
// @req(CP-76)
#[test]
fn a_check_that_the_tested_code_was_given_is_told() {
    let shop = "let hook = () => {};\nexports.gw = { charge(n) { return n; } };\nexports.onCharge = (f) => { hook = f; };\nexports.configure = (o) => { hook = o.charge || hook; };\nexports.price = (n) => { hook(n * 2); exports.gw.charge(n * 2); return n * 2; };\n";
    let four = "(v) => { assert.equal(v, 4); }";
    let own = "const own = require('../shop.js');\nconst assert = require('node:assert');\n";
    // What the test file has at its top, and `test/setup.js`.
    let cases = [
        (format!("own.onCharge({four});"), "", "unknown"),
        (
            format!("own.configure({{ charge: {four} }});"),
            "",
            "unknown",
        ),
        (
            format!("const fake = {{ charge: {four} }};\nown.configure(fake);"),
            "",
            "unknown",
        ),
        (
            format!("const {{ configure }} = require('./shop');\nconfigure({{ charge: {four} }});"),
            "",
            "unknown",
        ),
        (
            format!("test.before(() => own.configure({{ charge: {four} }}));"),
            "",
            "unknown",
        ),
        (
            format!("function arm() {{ own.onCharge({four}); }}\narm();"),
            "",
            "unknown",
        ),
        (
            "own.onCharge((v) => { if (v !== 4) throw new Error('charged ' + v); });".into(),
            "",
            "unknown",
        ),
        (
            "require('./test/setup').arm();".into(),
            "exports.arm = () => own.onCharge((v) => assert.equal(v, 4));",
            "unknown",
        ),
        (
            "require('./test/setup');".into(),
            "own.gw.charge = (v) => assert.equal(v, 4);",
            "unknown",
        ),
        // Not a directory of tests, but called like one.
        ("require('./support/arm');".into(), "", "unknown"),
        // What it is given checks nothing.
        ("own.onCharge((v) => v);".into(), "", "unchecked"),
        (
            "own.configure({ currency: 'EUR' });".into(),
            "",
            "unchecked",
        ),
        ("own.configure(require('nolib')());".into(), "", "unchecked"),
        (
            "require('./test/setup');".into(),
            "own.gw.charge = (v) => v;",
            "unchecked",
        ),
        // The parameter of a function that checks is a number.
        (
            "const same = (n) => assert.equal(own.price(n), n * 2);\n[1, 2].forEach(same);".into(),
            "",
            "unchecked",
        ),
        // Nobody calls what would give it.
        (
            format!("function arm() {{ own.onCharge({four}); }}"),
            "",
            "unchecked",
        ),
        // One that checks, and is given to nobody.
        (
            format!("const fake = {{ charge: {four} }};\nassert.ok(fake);"),
            "",
            "unchecked",
        ),
    ];
    each(&cases, |(top, setup, want)| {
        let test = format!(
            "const test = require('node:test');\nconst assert = require('node:assert');\nconst own = require('./shop.js');\n{top}\ntest('payments', async (t) => {{\n  await t.test('charge', () => {{ assert.ok(own); own.onCharge((v) => assert.ok(v)); }});\n  // @req(PAY-02)\n  await t.test('refund', () => {{ own.price(2); }});\n}});\n"
        );
        let files = vec![
            ("pay.test.js", test),
            ("shop.js", shop.to_string()),
            ("test/setup.js", format!("{own}{setup}\n")),
            (
                "support/arm.js",
                format!("{own}own.onCharge((v) => assert.equal(v, 4));\n"),
            ),
            ("saved.txt", TAP.into()),
            ("codeproof.toml", toml("files = [\"shop.js\"]")),
        ];
        differs(&format!("{top} | {setup}"), &files, want)
    });
}

// A function of what is tested that throws, and whose name says that it checks,
// gets a note; under another name of the tests' it got none.
// @req(CP-76)
#[test]
fn a_validator_keeps_its_note_under_another_name() {
    let shop = "exports.assertValid = (o) => { if (!o.n) throw new Error('bad'); };\nexports.price = (o) => { if (!o.n) throw new Error('bad'); return o.n; };\n";
    let cases = [
        (
            "const { assertValid } = require('./shop');",
            "assertValid({ n: 2 });",
            "unknown",
        ),
        (
            "const { assertValid: v } = require('./shop');",
            "v({ n: 2 });",
            "unknown",
        ),
        (
            "const v = require('./shop').assertValid;",
            "v({ n: 2 });",
            "unknown",
        ),
        ("", "require('./shop').assertValid({ n: 2 });", "unknown"),
        (
            "const { price: v } = require('./shop');",
            "v({ n: 2 });",
            "unchecked",
        ),
    ];
    each(&cases, |(top, body, want)| {
        javascript(&(top, body, shop), want)
    });
    // An assertion that the tested code has for itself got the note where it is
    // written out, and none where it is a function of its own.
    let asserts = [
        "const assert = require('assert');\nexports.price = (n) => { assert(n > 0); return n; };\n",
        "function assertValid(n) { if (n < 0) throw new Error('bad'); }\nexports.price = (n) => { assertValid(n); return n; };\n",
        "exports.assertValid = (n) => { if (n < 0) throw new Error('bad'); };\nexports.price = (n) => { exports.assertValid(n); return n; };\n",
    ];
    each(&asserts, |shop| {
        javascript(&("", "own.price(2);", shop), "unchecked")
    });
}

// `assert` is a library's by its name, but not where the file binds it to
// something of the project: that is judged by its body.
// @req(CP-76)
#[test]
fn an_assert_of_the_project_is_judged_by_its_body() {
    let throws = "(a, b) { if (a !== b) throw new Error('differs'); }";
    let js = |bind: &str, fake: &str| {
        found(&vec![
            ("shop.js", GIVES_ONE.to_string()),
            ("test/fake.js", fake.into()),
            // Another one of that name.
            ("test/other.js", "exports.equal = () => {};\n".into()),
            (
                "test/pay.test.js",
                format!(
                    "const test = require('node:test');\n{bind}\nconst {{ price }} = require('../shop');\ntest('works', () => {{ assert.equal(price(2), 4); }});\n"
                ),
            ),
        ])
    };
    let fake = "const assert = require('./fake');";
    let cases = [
        (fake, "module.exports = { equal() {} };\n".to_string(), true),
        (fake, "exports.equal = () => {};\n".into(), true),
        (
            fake,
            "function equal() {}\nmodule.exports = { equal };\n".into(),
            true,
        ),
        (
            "import * as assert from './fake.js';",
            "export function equal() {}\n".into(),
            true,
        ),
        ("const assert = { equal() {} };", String::new(), true),
        (
            fake,
            format!("module.exports = {{ equal{throws} }};\n"),
            false,
        ),
        (
            fake,
            "module.exports = require('node:assert');\n".into(),
            false,
        ),
        (
            "const assert = require('node:assert');",
            String::new(),
            false,
        ),
        ("import assert from 'node:assert';", String::new(), false),
        ("const { assert } = require('chai');", String::new(), false),
    ];
    each(&cases, |(bind, fake, want)| {
        let all = js(bind, fake);
        let is = all.iter().any(|k| k == "assertionless_test");
        (is != *want).then(|| format!("{bind} {fake}: {all:?}"))
    });
    let testify = "\t\"github.com/stretchr/testify/assert\"\n";
    let go = [
        (
            "",
            "func (fake) Equal(t *testing.T, a, b int) {}",
            "assert := fake{}",
            true,
        ),
        (
            "",
            "func (fake) Equal(a ...any) {}",
            "assert := &fake{}",
            true,
        ),
        ("\t\"x/assert\"\n", "", "", true),
        (
            "",
            "func (fake) Equal(t *testing.T, a, b int) { if a != b { t.Fatal(a) } }",
            "assert := fake{}",
            false,
        ),
        (testify, "", "", false),
        (
            testify,
            "func (fake) Equal(t *testing.T, a, b int) {}",
            "",
            false,
        ),
    ];
    each(&go, |(import, top, bind, want)| {
        let all = found(&vec![
            ("go.mod", "module x\n\ngo 1.24\n".to_string()),
            (
                "p.go",
                "package x\n\nfunc Price(n int) int { return n * 2 }\n".into(),
            ),
            (
                "assert/a.go",
                "package assert\n\nimport \"testing\"\n\nfunc Equal(t *testing.T, a, b int) {}\n"
                    .into(),
            ),
            (
                "p_test.go",
                format!(
                    "package x\n\nimport (\n\t\"testing\"\n{import})\n\ntype fake struct{{}}\n\n{top}\n\nfunc TestPrice(t *testing.T) {{\n\t{bind}\n\tassert.Equal(t, 4, Price(2))\n}}\n"
                ),
            ),
        ]);
        let is = all.iter().any(|k| k == "assertionless_test");
        (is != *want).then(|| format!("{import} {top} {bind}: {all:?}"))
    });
}

// The groups of a Ruby file are gone through up to a number of steps. What was
// not judged after it was reported nowhere.
// @req(CP-76)
#[test]
fn a_ruby_file_that_is_too_much_is_told() {
    let of = |n: usize| {
        let lets = all(n, |i| format!("  let(:v{i}) {{ {i} }}\n"));
        let groups = all(n, |i| {
            format!(
                "  context 'g{i}' do\n    it 'w' do\n      a = 2\n      expect(a).to eq(2)\n    end\n  end\n"
            )
        });
        let files = vec![
            (
                "spec/shop_spec.rb",
                format!("RSpec.describe 'shop' do\n{lets}{groups}end\n"),
            ),
            (
                "codeproof.toml",
                "[project]\nname = \"x\"\ntest_command = \"true\"\n".to_string(),
            ),
        ];
        let report = codeproof(&files, &["scan", "."]);
        let said = report["unanalyzed"].as_array().unwrap().len();
        (report["findings"].as_array().unwrap().len(), said)
    };
    assert_eq!(of(100), (100, 0));
    let (found, said) = of(900);
    assert!(found < 900 && said == 1, "{found} {said}");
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

// `shop = import_module("shop")` was taken for an import also where the file has
// a function of its own with that name, which gives what it likes.
// @req(CP-76)
#[test]
fn a_module_is_loaded_by_the_library_alone() {
    let resolved = |top: &str| {
        let repo = tempfile::tempdir().unwrap();
        let test = format!(
            "{top}\nshop = import_module('shop')\n\n\ndef test_price():\n    assert shop.price(2) == 4\n"
        );
        let shop = "def price(n):\n    return n * 2\n".to_string();
        write(
            repo.path(),
            &vec![("tests/test_pay.py", test), ("shop.py", shop)],
        );
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["index", ".", "--format", "json"])
            .current_dir(repo.path())
            .output()
            .unwrap();
        let index: Value = serde_json::from_slice(&o.stdout).unwrap();
        index["languages"]["python"]["resolved"].as_u64().unwrap()
    };
    assert_eq!(resolved("from importlib import import_module\n"), 1);
    assert_eq!(resolved("def import_module(name):\n    return None\n"), 0);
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
    found_of("", files)
}

/// The same, for a requirement whose `files` are these.
fn found_of(product: &str, files: &Files) -> Vec<String> {
    let mut files = files.clone();
    let of =
        format!("\n[[requirements]]\nid = \"PAY-02\"\ntitle = \"r\"\nfiles = [\"{product}\"]\n");
    let of = if product.is_empty() { "" } else { &of };
    files.push((
        "codeproof.toml",
        format!("[project]\nname = \"shop\"\ntest_command = \"true\"\n{of}"),
    ));
    let report = codeproof(&files, &["scan", "."]);
    let all = report["findings"].as_array().unwrap().iter();
    all.map(|f| f["kind"].as_str().unwrap().to_string())
        .collect()
}

const CARGO: &str = "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

/// What CodeProof says of a Rust test: `flagged` as one that checks nothing,
/// `noted` where it says that nothing visibly waits for the task with its
/// checks, and `counts` otherwise.
fn rust_test(test: &str) -> &'static str {
    let ran = "     Running tests/works.rs (target/debug/deps/works-0123456789abcdef)\n\nrunning 1 test\ntest it_works ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
    let report = codeproof(
        &vec![
            ("Cargo.toml", CARGO.into()),
            ("src/lib.rs", "pub fn price(n: u32) -> u32 { n * 2 }\npub async fn aprice(n: u32) -> u32 { n * 2 }\n".into()),
            ("tests/works.rs", format!("use shop::*;\n{}", test.replacen("#[", "// @req(PAY-02)\n#[", 1))),
            ("saved.txt", ran.into()),
            ("codeproof.toml", toml("")),
        ],
        &["verify", "."],
    );
    let r = &report["requirements"][0];
    let has = |l: &&str| l.contains("only inside a task that nothing visibly waits for");
    let mut found = report["findings"].as_array().unwrap().iter();
    match strings(&r["limitations"]).iter().any(has) {
        _ if found.any(|f| f["kind"] == "assertionless_test") => "flagged",
        true => "noted",
        false => "counts",
    }
}

/// The cases of a review, by what was reviewed.
fn reviewed(what: &str) -> Vec<Value> {
    let all: Value = serde_json::from_str(include_str!("data/rc10_review/cases.json")).unwrap();
    all[what].as_array().unwrap().clone()
}

const ASYNC: &str = "#[tokio::test]\nasync ";
const SYNC: &str = "#[test]\n";

// An assertion in a task or a thread fails the test only if somebody waits for
// it. Where nothing does so visibly, that was not said; and it cannot be told
// from a test that waits by a helper, so it is a note and no finding.
// @req(CP-76)
#[test]
fn a_check_in_a_task_that_nothing_visibly_waits_for_is_told() {
    let task = "tokio::spawn(async { assert_eq!(aprice(2).await, 4); })";
    let block = "tokio::task::spawn_blocking(|| { assert_eq!(price(2), 4); })";
    let thread = "std::thread::spawn(|| { assert_eq!(price(2), 4); })";
    let sends =
        "tokio::spawn(async move { assert_eq!(aprice(2).await, 4); tx.send(()).unwrap(); })";
    let pair = "let (tx, rx) = tokio::sync::oneshot::channel();";
    let other = "aprice(1).await;";
    let cases = [
        // A finding before, and now.
        (ASYNC, format!("{task};"), "flagged"),
        (ASYNC, format!("let h = {task}; let _ = h.await;"), "flagged"),
        (SYNC, format!("{thread};"), "flagged"),
        (SYNC, format!("let _h = {thread};"), "flagged"),
        // Nothing was said of these.
        (ASYNC, format!("let h = {task}; {other}"), "noted"),
        (ASYNC, format!("let h = {task}; drop(h); {other}"), "noted"),
        (ASYNC, format!("let h = {task}; {other} h.abort();"), "noted"),
        (ASYNC, format!("{block};"), "noted"),
        (ASYNC, format!("let mut all = vec![]; all.push({task}); {other}"), "noted"),
        (ASYNC, format!("let (tx, _rx) = channel(); {sends}; {other}"), "noted"),
        (ASYNC, format!("let (a, b) = channel(); {task}; b.recv().await; a.close();"), "noted"),
        (ASYNC, format!("let wait = 1; {task}; aprice(wait).await;"), "flagged"),
        (SYNC, "rayon::spawn(|| { assert_eq!(price(2), 4); });".into(), "noted"),
        (SYNC, "let rt = Runtime::new().unwrap(); rt.spawn(async { assert_eq!(aprice(2).await, 4); }); rt.block_on(aprice(1));".into(), "noted"),
        (ASYNC, "let done = Arc::new(AtomicBool::new(false)); let d = done.clone(); let _h = tokio::spawn(async move { assert_eq!(aprice(2).await, 4); d.store(true, SeqCst); }); wait_until(&done).await;".into(), "noted"),
        // One of two is waited for.
        (ASYNC, format!("let a = {task}; let b = {task}; a.await.unwrap(); b.abort();"), "counts"),
        (ASYNC, format!("let a = {task}; {other} assert_eq!(price(2), 4); a.abort();"), "counts"),
        // The handle is waited for.
        (ASYNC, format!("let h = {task}; h.await.unwrap();"), "counts"),
        (ASYNC, format!("{task}.await.unwrap();"), "counts"),
        (ASYNC, format!("let h = {block}; h.await.expect(\"ran\");"), "counts"),
        (ASYNC, format!("let h = {task}; tokio::time::timeout(D, h).await.unwrap().unwrap();"), "counts"),
        (ASYNC, format!("let a = {task}; let (r, _) = tokio::join!(a, aprice(1)); r.unwrap();"), "counts"),
        (ASYNC, format!("let mut all = vec![]; for _ in 0..3 {{ all.push({task}); }} for h in all {{ h.await.unwrap(); }}"), "counts"),
        (ASYNC, format!("let all: Vec<_> = (0..3).map(|_| {{ let n = 1; {task} }}).collect(); for r in join_all(all).await {{ r.unwrap(); }}"), "counts"),
        (ASYNC, format!("let env = Env {{ task: {task} }}; env.stop().await;"), "noted"),
        (ASYNC, "let mut s = JoinSet::new(); s.spawn(async { assert_eq!(aprice(2).await, 4); }); while let Some(r) = s.join_next().await { r.unwrap(); }".into(), "counts"),
        (SYNC, format!("let h = {thread}; h.join().unwrap();"), "counts"),
        (SYNC, "std::thread::scope(|s| { s.spawn(|| { assert_eq!(price(2), 4); }); });".into(), "counts"),
        (SYNC, "rayon::scope(|s| s.spawn(|_| { assert_eq!(price(2), 4); }));".into(), "counts"),
        // The test receives from, or waits on, what the task has.
        (ASYNC, format!("{pair} {sends}; rx.await.unwrap();"), "counts"),
        (ASYNC, format!("{pair} {sends}; tokio::time::timeout(D, rx).await.unwrap().unwrap();"), "counts"),
        (ASYNC, format!("let (tx, mut rx) = channel(1); {sends}; rx.recv().await.unwrap();"), "counts"),
        (ASYNC, "let done = Arc::new(Notify::new()); let d = done.clone(); tokio::spawn(async move { assert_eq!(aprice(2).await, 4); d.notify_one(); }); done.notified().await;".into(), "counts"),
        (SYNC, "let all = Arc::new(Barrier::new(2)); let b = Arc::clone(&all); std::thread::spawn(move || { assert_eq!(price(2), 4); b.wait(); }); all.wait();".into(), "counts"),
    ];
    each(&cases, |(head, body, want)| {
        let got = rust_test(&format!("{head}fn it_works() {{\n    {body}\n}}\n"));
        (got != *want).then(|| format!("{body}: want {want}, got {got}"))
    });
}

// A later use of anything that the task has too was taken for waiting, so that
// 17 of these dead tasks counted without a word; and 10 of the live ones, which
// wait by a helper, were a finding.
// @req(CP-76)
#[test]
fn a_dead_task_is_never_silent_and_a_live_one_no_new_finding() {
    let dead = reviewed("dead_tasks");
    let cases: Vec<_> = (dead.iter().map(|c| (c, true)))
        .chain(reviewed("live_tasks").iter().map(|c| (c, false)))
        .map(|(c, dead)| (c.clone(), dead))
        .collect();
    each(&cases, |(case, dead)| {
        let got = rust_test(case["test"].as_str().unwrap());
        // `flagged`: that it was a finding of 1.0.0-rc.9.
        let right = match case["flagged"] == true {
            true => got == "flagged",
            false => got == "noted" || !dead && got == "counts",
        };
        (!right).then(|| format!("{}: {got}", case["name"]))
    });
}

// Tagged subtests of a review that check something, and what 1.0.0-rc.9 said of
// each: none is worth less than it was.
// @req(CP-76)
#[test]
fn a_subtest_that_checks_is_credited_as_it_was() {
    let texts = reviewed("texts");
    let worth = |said: &str| {
        ["CRED", "note"]
            .iter()
            .position(|s| *s == said)
            .unwrap_or(2)
    };
    each(&reviewed("subtests"), |case| {
        let of = case["files"].as_object().unwrap().iter();
        let of = of.map(|(path, i)| {
            let text = texts[i.as_u64().unwrap() as usize].as_str().unwrap();
            (path.as_str(), text.to_string())
        });
        let r = &codeproof(&of.collect(), &["verify", "."])["requirements"][0];
        let notes = strings(&r["limitations"]);
        let got = match r["status"].as_str().unwrap() {
            "verified" if notes.iter().all(|l| l.starts_with("Traceability links")) => "CRED",
            "verified" => "note",
            other => other,
        };
        let was = case["rc9"].as_str().unwrap();
        (worth(got) > worth(was)).then(|| format!("{}: {was}, now {got}", case["name"]))
    });
}

/// Scans a workspace whose tests call `settle` of a crate, which is named by
/// the `files` of a requirement or not.
fn rust_helper(krate: &str, helper: &str, product: &str) -> Vec<String> {
    let name = krate.rsplit('/').next().unwrap().replace('-', "_");
    let cargo = format!(
        "[package]\nname = \"{}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        krate.rsplit('/').next().unwrap()
    );
    let (manifest, source) = (format!("{krate}/Cargo.toml"), format!("{krate}/src/lib.rs"));
    found_of(
        product,
        &vec![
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
                format!(
                    "use {name}::settle;\n#[test]\nfn works() {{ settle(shop::price(2), 4); }}\n"
                ),
            ),
            (&manifest, cargo),
            (&source, helper.into()),
        ],
    )
}

// The assertions of a helper crate counted only if it was called `testing`,
// `test-helpers` or something else of a short list, and `test_utils` was not
// `test-utils`. A directory beside the source is test code if all of its name
// says so, in any language. An assertion of product code is no check of a test:
// not below a source directory, nor where a requirement names the file.
// @req(CP-76)
#[test]
fn a_helper_is_test_code_if_its_path_says_so() {
    let asserts = "pub fn settle(n: u32, want: u32) { assert_eq!(n, want); }\n";
    let empty = "pub fn settle(_n: u32, _want: u32) {}\n";
    let cases = [
        ("test-support", asserts, "", false),
        ("test_support", asserts, "", false),
        ("test-utils", asserts, "", false),
        ("testing-fixtures", asserts, "", false),
        ("crates/test_helpers", asserts, "", false),
        ("crates/test-support-utils", asserts, "", false),
        ("testlib", asserts, "", false),
        ("test-support", asserts, "shop/src/*.rs", false),
        ("test-support", empty, "", true),
        ("test-support", asserts, "test-support/src/lib.rs", true),
        ("test-support", asserts, "test-support/**", true),
        ("test-support", asserts, "**/*.rs", false),
        ("crates/test-support", asserts, "crates/**", false),
        ("money", asserts, "", true),
        ("latest", asserts, "", true),
        ("ab-testing", asserts, "", true),
        ("load-test", asserts, "", true),
        ("load-test-tools", asserts, "", true),
        ("spec-tools", asserts, "", true),
        ("ab-test-data", asserts, "", true),
        ("crates/shop-testing", asserts, "", true),
    ];
    each(&cases, |(krate, helper, product, want)| {
        let all = rust_helper(krate, helper, product);
        (all.is_empty() == *want).then(|| format!("{krate}, {helper}, {product}: {all:?}"))
    });
    let js = |file: &str, product: &str| {
        found_of(product, &vec![
            ("shop.js", "exports.price = (n) => n * 2;\n".to_string()),
            (
                file,
                "const assert = require('node:assert');\nexports.settle = (n, want) => { assert.equal(n, want); };\n".into(),
            ),
            (
                "spec/shop.test.js",
                format!("const test = require('node:test');\nconst {{ settle }} = require('../{file}');\nconst {{ price }} = require('../shop');\ntest('works', () => {{ settle(price(2), 4); }});\n"),
            ),
        ])
    };
    let py = |file: &str, product: &str| {
        let module = file.trim_end_matches(".py").replace('/', ".");
        found_of(
            product,
            &vec![
                ("shop.py", "def price(n):\n    return n * 2\n".to_string()),
                (file, "def settle(n, want):\n    assert n == want\n".into()),
                (
                    "tests/test_shop.py",
                    format!(
                        "from {module} import settle\nfrom shop import price\n\n\ndef test_works():\n    settle(price(2), 4)\n"
                    ),
                ),
            ],
        )
    };
    let cases = [
        ("test_support/kit", "", true),
        ("testing/kit", "", true),
        ("test_utils/kit", "", true),
        ("src/test_utils/kit", "", true),
        // A pattern names it, or the file, or neither.
        ("test_support/kit", "test_support/**", false),
        ("test_support/kit", "**/test_support/*.*", false),
        ("test_support/kit", "**/*.*", true),
        ("test_support/kit", "**", true),
        ("src/test_utils/kit", "src/**", true),
        // What the product does.
        ("src/test_support/kit", "", false),
        ("src/spec_utils", "", false),
        ("src/openapi_spec_utils", "", false),
        ("src/ab_test_utils", "", false),
        ("load_test_tools", "", false),
        ("blood_test_data", "", false),
        ("src/statistical_tests/ttest", "", false),
        ("medical_tests/dose", "", false),
        ("src/permutation_testing/p", "", false),
        ("shop_testing/kit", "", false),
    ];
    each(&cases, |(path, product, want)| {
        let dashes = path.replace('_', "-");
        let all = [
            js(&format!("{path}.js"), product),
            js(&format!("{dashes}.js"), &product.replace('_', "-")),
            py(&format!("{path}.py"), product),
        ];
        // Of that name with `-`, only `_` was known.
        let known = path.starts_with("src/test_utils");
        let of = all.iter().enumerate();
        let wrong = of.filter(|(i, found)| found.is_empty() != (*want && !(known && *i == 1)));
        let wrong: Vec<_> = wrong.collect();
        (!wrong.is_empty()).then(|| format!("{path}, {product}: {wrong:?}"))
    });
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
    assert_eq!(notes("\"gen/**\"", "\"shop.js\", \"gen/**\"").len(), 1);
    // What is left of a pattern was looked at.
    assert_eq!(notes("\"gen/**\"", "\"**/*.js\""), [""; 0]);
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
        // One of the rows there runs.
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4, Skip = \"later\"), InlineData(3, 6)]",
            true,
        ),
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4, Skip = \"later\")] [InlineData(3, 6)]",
            true,
        ),
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4, Skip = \"later\"), InlineData(3, 6, Skip = \"later\")]",
            false,
        ),
        (
            "[TestCase(1, 2)]\n  // @req(PAY-02)\n  [TestCase(2, 4, Ignore = \"later\", Until = \"2020-01-31\")]",
            true,
        ),
        (
            "[TestCase(1, 2)]\n  // @req(PAY-02)\n  [TestCase(2, 4, Ignore = \"later\", Until = \"2999-01-31 12:00:00Z\")]",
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
#[cfg(debug_assertions)]
fn grows(what: &str, n: usize, tagged: bool, make: impl Fn(usize) -> Files<'static>) {
    static COUNTING: Mutex<()> = Mutex::new(());
    let _alone = COUNTING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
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
#[cfg(debug_assertions)]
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
    grows("what is handed over and subtests", 60, true, |n| {
        let given = all(n, |i| format!("keep((v) => price(v, {i}));\n"));
        let subtests = all(n, |i| {
            format!("  // @req(R-{i})\n  await t.test(\"s{i}\", () => {{ price({i}); }});\n")
        });
        vec![
            (
                "a.test.js",
                format!(
                    "const test = require(\"node:test\");\nconst {{ keep, price }} = require(\"./shop\");\n{given}test(\"a\", async (t) => {{\n{subtests}}});\n"
                ),
            ),
            (
                "shop.js",
                "let hook;\nexports.keep = (f) => { hook = f; };\nexports.price = (n) => hook(n);\n".into(),
            ),
            ("codeproof.toml", requirements(n)),
        ]
    });
    grows("tasks of a test", 100, false, |n| {
        let tasks = all(n, |i| {
            format!(
                "    let d{i} = done.clone();\n    let _h{i} = tokio::spawn(async move {{ assert_eq!(price({i}), {i}); d{i}.notify_one(); }});\n"
            )
        });
        vec![
            (
                "tests/shop.rs",
                format!(
                    "#[tokio::test]\nasync fn works() {{\n    let done = std::sync::Arc::new(tokio::sync::Notify::new());\n{tasks}    done.notified().await;\n}}\n"
                ),
            ),
            (
                "Cargo.toml",
                "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n".into(),
            ),
            (
                "src/lib.rs",
                "pub fn price(n: u32) -> u32 {\n    n\n}\n".into(),
            ),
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
