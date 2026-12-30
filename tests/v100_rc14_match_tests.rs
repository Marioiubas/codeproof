//! 1.0.0-rc.14: lists of titles that a file changes, a `TestMain` that hides a
//! failure, assertions that a run leaves out, and tagged tests that a change
//! takes away (CP-80, findings OX1, E4, O2 and TQ1 of the 1.0.0-rc.13 audit).
//!
//! What the runners print is as node 22, pytest 9.1 and cargo 1.9x printed it;
//! no test needs one of them.

use codeproof::language::Language;
use codeproof::observed::{Observation, parse_observed_tests_in};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const TITLE: &str = "refund lowers the total";

fn write(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// What CodeProof says of a test called `refund lowers the total`, which does
/// not run, when a pass of that name is printed. The file makes other tests
/// with `code`, in which some words stand for what each case has.
fn judge(code: &str) -> (Observation, String) {
    let code = code
        .replace("ROWS", "const rows = [{ name: 'a' }, { name: 'b' }];")
        .replace("LOOP", "for (const r of rows) test(r.name, BODY);\n")
        .replace("BODY", "() => { assert.ok(refund(1, 1) > 0); }")
        .replace("TITLE", TITLE);
    let dir = tempfile::tempdir().unwrap();
    let source = format!(
        "const {{ test }} = require('node:test');\nconst assert = require('node:assert');\nconst {{ refund }} = require('../pay.js');\n{code}\n\nif (process.env.DB) {{\n  // @req(A-1)\n  test('{TITLE}', () => {{\n    assert.strictEqual(refund(10, 3), 7);\n  }});\n}}\n"
    );
    write(dir.path(), "test/pay.test.js", &source);
    let (_, analyses) = codeproof::analyzer::analyze_repo(dir.path(), &Default::default()).unwrap();
    let tests: Vec<_> = analyses.into_iter().flat_map(|a| a.tests).collect();
    let out = format!(
        "TAP version 13\n# Subtest: a\nok 1 - a\n  ---\n  duration_ms: 0.5\n  type: 'test'\n  ...\n# Subtest: {TITLE}\nok 2 - {TITLE}\n  ---\n  duration_ms: 0.5\n  type: 'test'\n  ...\n1..2\n# tests 2\n# suites 0\n# pass 2\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n# duration_ms 60\n"
    );
    let observed = parse_observed_tests_in(Some(dir.path()), &out, "", true).unwrap();
    let command = Some("node --test --test-reporter=tap");
    let matches =
        codeproof::observed_match::match_results_of(Some(dir.path()), command, &observed, &tests);
    let own = |t: &&codeproof::model::TestCase| t.requirement_ids[..] == ["A-1"];
    let test = tests.iter().find(own).expect("the tagged test");
    let why = matches.why(test).unwrap_or_default().to_string();
    (matches.of(test), why)
}

/// Each makes a test with the title of the other one from a list that says
/// nothing of it (node 22 ran them all).
const CHANGED: &[&str] = &[
    "ROWS\nfunction run(rows) {\n  LOOP}\nrun(rows);\nrun([{ name: 'TITLE' }]);",
    "ROWS\nconst run = (rows) => { for (const r of rows) test(r.name, BODY); };\nrun(rows); run([{ name: 'TITLE' }]);",
    "ROWS\nconst o = { run(rows) { for (const r of rows) test(r.name, BODY); } };\no.run(rows); o.run([{ name: 'TITLE' }]);",
    "ROWS\nfunction run({ rows }) { for (const r of rows) test(r.name, BODY); }\nrun({ rows: [{ name: 'TITLE' }] });",
    "ROWS\nfor (const rows of [[{ name: 'TITLE' }]]) for (const r of rows) test(r.name, BODY);",
    "ROWS\n{ const { rows } = { rows: [{ name: 'TITLE' }] }; for (const r of rows) test(r.name, BODY); }",
    "ROWS\nrows[1].name = 'TITLE';\nLOOP",
    "const rows = [{ name: 'a' }, { name: 'refund' }];\nrows[1].name += ' lowers the total';\nLOOP",
    "ROWS\nrows[1]['name'] = 'TITLE';\nLOOP",
    "ROWS\nfor (const r of rows) r.name = 'TITLE';\nconst [ x ] = rows;\nfor (const r of [x]) test('q', ()=>{});\nfor (const r of rows.slice(1)) test(r.name, BODY);",
    "const rows = [{ name: 'a' }];\nfor (const r of rows) r.name = 'TITLE';\nLOOP",
    "const rows = [{ name: 'a' }];\nrows.forEach((r) => { r.name = 'TITLE'; });\nLOOP",
    "ROWS\nfunction add(list, name) { list.push({ name }); }\nadd(rows, 'TITLE');\nLOOP",
    "ROWS\nconst all = rows;\nall.push({ name: 'TITLE' });\nLOOP",
    "ROWS\nconst o = { rows };\no.rows.push({ name: 'TITLE' });\nLOOP",
    "ROWS\nObject.assign(rows[1], { name: 'TITLE' });\nLOOP",
    "const rows = [{ name: 'a' }];\nfor (const r of rows) Object.assign(r, { name: 'TITLE' });\nLOOP",
    "ROWS\nArray.prototype.push.apply(rows, [{ name: 'TITLE' }]);\nLOOP",
    "ROWS\nrows['push']({ name: 'TITLE' });\nLOOP",
    "ROWS\nconst n = `${rows.push({ name: 'TITLE' })}`;\nLOOP",
    "ROWS\nrows.at(1).name = 'TITLE';\nLOOP",
    "ROWS\nrows.sort().push({ name: 'TITLE' });\nLOOP",
    "ROWS\n[rows[1].name] = ['TITLE'];\nLOOP",
    "ROWS\nconst second = rows[1];\nsecond.name = 'TITLE';\nLOOP",
    "ROWS\nconst [, second] = rows;\nsecond.name = 'TITLE';\nLOOP",
    "const rows = ['a', 'b'];\nconst set = (l) => { l[1] = 'TITLE'; };\nset(rows);\nfor (const r of rows) test(r, BODY);",
    "const rows = [['a'], ['b']];\nrows[1][0] = 'TITLE';\nfor (const [n] of rows) test(n, BODY);",
    "const rows = [['a'], ['b']];\nfor (const r of rows) r[0] = 'TITLE';\nfor (const [n] of rows) test(n, BODY);",
    "const rows = ['a', 'b'];\nfor (const r of rows) { const go = (r) => test(r, BODY); go(r + '1'); go('TITLE' + (r === 'a' ? '' : r)); }",
    "const rows = ['a', 'b'];\nfor (let r of rows) { if (r === 'b') r = 'TITLE'; test(r, BODY); }",
    "const rows = ['refund'];\nfor (let r of rows) { r += ' lowers the total'; test(r, BODY); }",
    "const rows = ['a', 'b'];\nfor (const r of rows) { { const r = 'TITLE'.concat(''); test(r, BODY); } }",
    "let t = 'refund';\nt += ' lowers the total';\ntest(t, BODY);",
    "const NAME = 'a';\nconst o = { run(NAME) { test(NAME, BODY); } };\no.run(NAME); o.run('TITLE');",
    "globalThis.rows = [{ name: 'TITLE' }];\n{ const rows = [{ name: 'a' }]; for (const r of rows) test(r.name, BODY); }\nLOOP",
    "ROWS\nconst { push } = Array.prototype;\npush.call(rows, { name: 'TITLE' });\nLOOP",
    "ROWS\nObject.defineProperty(rows[1], 'name', { value: 'TITLE' });\nLOOP",
    "const T = { a: 'a' };\nconst set = (o) => { o.a = 'TITLE'; };\nset(T);\ntest(T.a, BODY);",
    "let rows = [{ name: 'a' }];\nrows = [{ name: 'TITLE' }];\nLOOP",
    "let rows = [{ name: 'a' }];\n({ rows } = { rows: [{ name: 'TITLE' }] });\nLOOP",
    // These were found besides.
    "const rows = [{ name: 'a' }];\nfor (const k of Object.keys(rows[0])) rows[0][k] = 'TITLE';\nLOOP",
    "const rows = [{ get name() { return 'TITLE'; } }];\nLOOP",
    "const rows = [{ name: 'a', name: 'TITLE' }];\nLOOP",
    "const rows = [{ name: 'a', ['na' + 'me']: 'TITLE' }];\nLOOP",
    "const more = { name: 'TITLE' };\nconst rows = [{ name: 'a', ...more }];\nLOOP",
    "ROWS\nmodule.exports = { rows };\nmodule.exports.rows.push({ name: 'TITLE' });\nLOOP",
    "ROWS\nexports.rows = rows;\nexports.rows.push({ name: 'TITLE' });\nLOOP",
    "const rows = ['a'];\nrows.forEach(function (r, i, all) { all[i] = 'TITLE'; });\nfor (const r of rows) test(r, BODY);",
    "const NAME = 'a';\ntry { throw 'TITLE'; } catch (NAME) { test(NAME, BODY); }",
    "const rows = [{ x: 'a' }];\nrows.forEach(({ name = 'TITLE' }) => test(name, BODY));",
    "const rows = [{ name: 'a' }];\nrows.forEach(function (r) { r = { name: 'TITLE' }; test(r.name, BODY); });",
    "const rows = [{ name: 'a' }];\n[rows[0]] = [{ name: 'TITLE' }];\nLOOP",
    "const inner = ['a'];\nconst rows = [inner];\ninner[0] = 'TITLE';\nfor (const [n] of rows) test(n, BODY);",
    "const one = { name: 'a' };\nconst rows = [one];\none.name = 'TITLE';\nLOOP",
    "ROWS\nconst b = rows.find((r) => r.name === 'b');\nObject.assign(b, { name: 'TITLE' });\nLOOP",
    "const NAME = 'a';\nconst f = (NAME = 'TITLE') => test(NAME, BODY);\nf();",
    "const o = { a: 'a' };\n(function (x) { x.a = 'TITLE'; })(o);\nfor (const v of Object.values(o)) test(v, BODY);",
    "ROWS\n(rows || []).push({ name: 'TITLE' });\nLOOP",
    "ROWS\nconst get = () => rows;\nget().push({ name: 'TITLE' });\nLOOP",
    "const T = { n: 'a' };\nfunction f(T) { test(T.n, BODY); }\nf({ n: 'TITLE' });",
];

/// The same lists where nothing changes them, so that none has that title.
const KEPT: &[&str] = &[
    "ROWS\nLOOP",
    "ROWS\nrows.forEach((r) => test(r.name, BODY));",
    "ROWS\nrows.forEach(({ name }, i) => { test(name, BODY); });",
    "ROWS\nLOOPfor (const r of rows) test('again ' + r.name, BODY);",
    "ROWS\ntest('n', () => { assert.equal(rows.length, 2); });\nLOOP",
    "ROWS\ntest('n', () => { assert.deepEqual(rows.map((r) => r.name), ['a', 'b']); });\nLOOP",
    "ROWS\ntest('n', () => { assert.equal(rows[0].name, 'a'); const o = { rows: 1 }; o.rows = 2; });\nLOOP",
    "ROWS\nfunction other(rows) { return rows.length; }\nLOOP",
    "ROWS\nmodule.exports = { rows };\nLOOP",
    "ROWS\ntest('m', () => { const seen = []; seen.push('TITLE'); const o = {}; o.total = 'TITLE'; });\nLOOP",
    "for (const n of ['a', 'b']) test(n, BODY);",
    "const names = ['a', 'b'];\nfor (const n of names) test(n, BODY);",
    "const rows = [['a', 1], ['b', 2]];\nfor (const [n, m] of rows) test(n, BODY);",
    "ROWS\ntest.each(rows)('$name', BODY);",
    "const T = { a: 'a', b: 'b' };\ntest(T.a, BODY);",
];

// The rows of a list were looked up by its name across the file: without
// regard to a parameter of that name, to a function that got the list, and to
// `rows[1].name = …`. A test of the loop then spoke for one that did not run.
// @req(CP-80)
#[test]
fn a_list_that_the_file_changes_says_nothing_of_the_titles() {
    let credited = |code: &&&str| judge(code).0 == Observation::Passed;
    let wrong: Vec<_> = CHANGED.iter().filter(credited).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    let lost: Vec<_> = KEPT.iter().filter(|c| !credited(c)).collect();
    assert!(lost.is_empty(), "{lost:#?}");
}

/// The time that `f` takes, the best of three.
fn best(f: impl Fn()) -> Duration {
    let time = |_| {
        let start = Instant::now();
        f();
        start.elapsed()
    };
    (0..3).map(time).min().unwrap()
}

/// Eight times the input takes about eight times as long, not 64 times.
fn grows_with_its_input(what: &str, f: impl Fn(usize)) {
    let mut seen = Vec::new();
    for _ in 0..4 {
        let (small, large) = (best(|| f(1)), best(|| f(8)));
        if large < small * 24 || large < Duration::from_millis(60) {
            return;
        }
        seen.push((small, large));
    }
    panic!("{what}: {seen:?}");
}

// Whether something changes a list is asked for each loop.
// @req(CP-80)
#[test]
fn reading_lists_and_what_changes_them_grows_with_the_file() {
    let many = |n: usize, line: fn(usize) -> String| (0..n * 30).map(line).collect::<String>();
    grows_with_its_input("lists", |n| {
        let (said, _) = judge(&many(n, |i| {
            format!(
                "const l{i} = [{{ name: 'a{i}' }}];\nl{i}[0].size = 1;\nfor (const r of l{i}) test(r.name, BODY);\n"
            )
        }));
        assert_eq!(said, Observation::Passed);
    });
    grows_with_its_input("shadows", |n| {
        let code = many(n, |i| {
            format!(
                "function f{i}(rows) {{ for (const r of rows) test(r.name + 'x{i}', BODY); }}\n"
            )
        });
        assert_eq!(judge(&format!("ROWS\nLOOP{code}")).0, Observation::Passed);
    });
}

const DROPS: &str = "exits 0 whatever `m.Run` returns";
const NEVER: &str = "never calls `m.Run`";
const UNSURE: &str = "may let a failure pass";
const FINE: &str = "";

/// What is said of a `TestMain` with this body.
fn main_of(body: &str) -> &'static str {
    let source = format!(
        "package x\n\nimport (\n\t\"fmt\"\n\t\"log\"\n\t\"os\"\n\t\"testing\"\n)\n\nfunc clean() {{}}\n\nfunc goleak() int {{ return 0 }}\n\nfunc die(c int) {{ os.Exit(c) }}\n\nfunc report(c int) {{ println(\"code\", c) }}\n\nfunc soften(c int) int {{ return 0 }}\n\nfunc run(m *testing.M) int {{ return m.Run() }}\n\nfunc finish(c int) {{\n\tif c != 0 {{\n\t\tos.Exit(c)\n\t}}\n}}\n\nfunc TestMain(m *testing.M) {{\n\t{body}\n}}\n\n// @req(A-1)\nfunc TestAdd(t *testing.T) {{\n\tif add(1, 2) != 3 {{\n\t\tt.Fatal(\"add\")\n\t}}\n}}\n"
    );
    let a = codeproof::analyzer::analyze_source("x_test.go", Language::Go, &source).unwrap();
    let found = format!("{:?}", a.findings);
    match (found.contains(DROPS), found.contains(NEVER)) {
        (true, _) => DROPS,
        (_, true) => NEVER,
        _ if a.unsure_main.is_some() => UNSURE,
        _ => FINE,
    }
}

// A `TestMain` that only prints that a test failed, and then exits 0, was
// found for `if code != 0 { … }` in some forms and not in others.
// @req(CP-80)
#[test]
fn a_test_main_that_ends_with_0_after_a_failure_is_reported() {
    let cases: &[(&str, &[&str])] = &[
        (
            DROPS,
            &[
                "m.Run(); os.Exit(0)",
                "if code := m.Run(); code != 0 { println(\"failed\", code) }; os.Exit(0)",
                "code := m.Run(); if code != 0 { fmt.Println(\"failed\") }; os.Exit(0)",
                "code := m.Run(); if code != 0 { log.Printf(\"failed: %d\", code) }; os.Exit(0)",
                "code := m.Run(); if code > 0 { println(\"x\") }; os.Exit(0)",
                "code := m.Run(); if 0 < code { println(\"x\") }; os.Exit(0)",
                "if m.Run() == 0 { println(\"ok\") } else { println(\"bad\") }; os.Exit(0)",
                "if m.Run() == 0 { os.Exit(0) } else { println(\"bad\") }; os.Exit(0)",
                "switch m.Run() { case 0: println(\"ok\"); default: println(\"bad\") }; os.Exit(0)",
                "code := m.Run(); switch { case code == 0: println(\"ok\"); case code != 0: println(\"bad\") }; os.Exit(0)",
                "switch code := m.Run(); code { case 1: println(\"bad\"); default: os.Exit(2) }; os.Exit(0)",
                "if m.Run() == 0 { clean() }; os.Exit(0)",
                "code := m.Run(); if code != 0 { code = 0 }; os.Exit(code)",
                "code := m.Run(); code = 0; os.Exit(code)",
                "var code int; if m.Run() != 0 { println(\"bad\") }; os.Exit(code)",
                "if m.Run() != 0 { println(\"x\"); os.Exit(0) }; os.Exit(0)",
                "if m.Run() != 0 { os.Exit(0) }",
                "defer os.Exit(0); code := m.Run(); if code != 0 { println(code) }",
                "defer func() { os.Exit(0) }(); m.Run()",
                "code := m.Run(); os.Exit(code * 0)",
                "report(m.Run()); os.Exit(0)",
                "code := run(m); if code != 0 { report(code) }; os.Exit(0)",
                "code := m.Run(); if code != 0 { fmt.Fprintln(os.Stderr, \"x\") }; os.Exit(0)",
                "code := m.Run(); if code == 0 { os.Exit(1) }; os.Exit(0)",
                "code := m.Run(); if code == 0 { return }; os.Exit(0)",
                "code := m.Run(); (func() { os.Exit(0) })(); os.Exit(code)",
            ],
        ),
        (NEVER, &["os.Exit(0)", "if false { m.Run() }; os.Exit(0)"]),
        // What decides it is not known here, and the requirement says so.
        (
            UNSURE,
            &[
                "code := m.Run(); if code != 0 && os.Getenv(\"STRICT\") != \"\" { os.Exit(code) }; os.Exit(0)",
                "code := m.Run(); if os.Getenv(\"SOFT\") != \"\" { os.Exit(0) }; os.Exit(code)",
                "code := m.Run(); if code != 0 { other.Stop(code) }; os.Exit(0)",
                "other.Finish(m.Run()); os.Exit(0)",
                "code := m.Run(); if flaky() { code = 0 }; os.Exit(code)",
                "code := m.Run(); if code := goleak(); code != 0 { os.Exit(code) }; os.Exit(0)",
            ],
        ),
        (
            FINE,
            &[
                "os.Exit(m.Run())",
                "m.Run()",
                "code := m.Run(); clean(); os.Exit(code)",
                "code := m.Run(); if code == 0 { code = goleak() }; os.Exit(code)",
                "code := m.Run(); if code == 0 { code = 0 }; os.Exit(code)",
                "code := m.Run(); if code != 0 { println(\"bad\"); os.Exit(code) }; os.Exit(0)",
                "if m.Run() != 0 { os.Exit(1) }; os.Exit(0)",
                "if c := m.Run(); c != 0 { log.Fatal(\"bad\") }; os.Exit(0)",
                "if c := m.Run(); c != 0 { panic(\"bad\") }; os.Exit(0)",
                "if c := m.Run(); c != 0 { die(c) }; os.Exit(0)",
                "finish(m.Run()); os.Exit(0)",
                "if os.Getenv(\"NODB\") == \"zz\" { println(\"skip\"); os.Exit(0) }; os.Exit(m.Run())",
                "if m.Run() == 0 { os.Exit(0) }; os.Exit(1)",
                "if os.Getenv(\"CHILD\") == \"1\" { os.Exit(0) }; code := m.Run(); if code != 0 { println(\"bad\") }; os.Exit(code)",
                "switch m.Run() { case 0: os.Exit(0); default: os.Exit(1) }",
                "switch code := m.Run(); { case code > 0: os.Exit(code) }; os.Exit(0)",
                "os.Exit(run(m))",
                "var code int; if m.Run() != 0 { code = 1 }; os.Exit(code)",
                "var code int; defer func() { os.Exit(code) }(); code = m.Run()",
                "code := 0; code = m.Run(); os.Exit(code)",
                "code := 1; defer func() { os.Exit(code) }(); code = m.Run()",
                "code := m.Run(); if err := os.Remove(\"x\"); err != nil { log.Println(err) }; os.Exit(code)",
            ],
        ),
    ];
    let mut wrong = Vec::new();
    for (want, bodies) in cases {
        for body in *bodies {
            let said = main_of(body);
            if said != *want {
                wrong.push(format!("{body}: {said:?}, not {want:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// Each call of a `TestMain` was looked for in the whole file.
// @req(CP-80)
#[test]
fn reading_a_test_main_grows_with_its_calls() {
    grows_with_its_input("TestMain", |n| {
        let calls: String = (0..n * 250).map(|i| format!("f{i}(); ")).collect();
        let all: String = (0..n * 250)
            .map(|i| format!("func f{i}() {{}}\n"))
            .collect();
        let body = format!("{calls}m.Run(); os.Exit(0)\n}}\n{all}\nfunc last() {{");
        assert_eq!(main_of(&body), DROPS);
    });
    let deep: String = (0..3000)
        .map(|i| format!("func g{i}(c int) {{ g{}(c) }}\n", i + 1))
        .collect();
    let said = main_of(&format!(
        "g0(m.Run()); os.Exit(0)\n}}\n{deep}\nfunc last() {{"
    ));
    assert_eq!(said, UNSURE);
}

/// What a run says of the only requirement of this project, whose tests print
/// `out`: its evidence level and its limitations.
#[cfg(unix)]
fn verified(command: &str, files: &[(&str, &str)], out: &str) -> (String, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (path, text) in files {
        write(root, path, text);
    }
    write(root, "out.txt", out);
    write(root, "bin/cargo", "#!/bin/sh\ncat out.txt\n");
    write(root, "bin/pytest", "#!/bin/sh\ncat out.txt\n");
    let config = format!(
        "[project]\nname = \"x\"\ntest_command = '''{command}'''\n[[requirements]]\nid = \"A-1\"\ntitle = \"t\"\nfiles = [\"src/lib.rs\", \"pay.py\"]\ntests = [\"A-1\"]\n"
    );
    write(root, "codeproof.toml", &config);
    let run = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["verify", ".", "--exec-mode", "trusted-local"])
        .args(["--format", "json", "--no-artifact"])
        .current_dir(root)
        .env("CODEPROOF_CACHE_DIR", root.join("cache"))
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&run.stdout).expect("a report");
    let of = &report["requirements"][0];
    let level = of["evidence_level"].as_str().unwrap().to_string();
    (level, of["limitations"].to_string())
}

// `cargo test --release` builds without debug assertions, so a test that
// checks only by them passes whatever the code does. It was `tested`.
// @req(CP-80)
#[cfg(unix)]
#[test]
fn a_test_that_checks_only_by_debug_assertions_is_remarked() {
    let lib = |check: &str| {
        format!(
            "pub fn refund(a: i32, b: i32) -> i32 {{\n    a - b\n}}\n\n#[cfg(test)]\nmod tests {{\n    // @req(A-1)\n    #[test]\n    fn refund_lowers() {{\n        {check}\n    }}\n}}\n"
        )
    };
    let only = lib("debug_assert_eq!(super::refund(9, 5), 4);");
    let both = lib("debug_assert!(true); assert_eq!(super::refund(9, 5), 4);");
    let plain = lib("assert_eq!(super::refund(9, 5), 4);");
    let out = |profile: &str| {
        format!(
            "    Finished {profile} target(s) in 0.23s\n     Running unittests src/lib.rs (target/x/deps/shop-e1dbc33868679f84)\n\nrunning 1 test\ntest tests::refund_lowers ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
        )
    };
    let (dev, release) = (
        "`test` profile [unoptimized + debuginfo]",
        "`release` profile [optimized]",
    );
    let quiet = "\nrunning 1 test\ntest tests::refund_lowers ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
    let manifest = "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    let test_off = "[profile.test]\ndebug-assertions = false\n";
    let dev_off = "[profile.dev]\ndebug-assertions = false\n";
    let release_on = "[profile.release]\ndebug-assertions = true\n";
    // The command, more of `Cargo.toml` and of `.cargo/config.toml`, what is
    // printed, the source, whether it is `tested` and what is said of it.
    let (says, off) = (Some("does nothing in a build"), Some("built without"));
    for (command, more, config, out, lib, is_tested, want) in [
        ("cat out.txt", "", "", out(dev), &only, true, says),
        ("cat out.txt", "", "", out(release), &only, false, off),
        (
            "cat out.txt",
            "",
            "",
            out("release [optimized]"),
            &only,
            false,
            off,
        ),
        ("cat out.txt", test_off, "", out(dev), &only, false, off),
        ("cat out.txt", dev_off, "", out(dev), &only, false, off),
        ("cat out.txt", "", test_off, out(dev), &only, false, off),
        (
            "cat out.txt",
            release_on,
            "",
            out(release),
            &only,
            true,
            says,
        ),
        (
            "sh bin/cargo test --release",
            "",
            "",
            quiet.into(),
            &only,
            false,
            off,
        ),
        (
            "sh bin/cargo test --profile release",
            "",
            "",
            quiet.into(),
            &only,
            false,
            off,
        ),
        ("sh bin/cargo test", "", "", quiet.into(), &only, true, says),
        (
            "RUSTFLAGS='-C debug-assertions=off' sh bin/cargo test",
            "",
            "",
            quiet.into(),
            &only,
            false,
            off,
        ),
        (
            "CARGO_PROFILE_TEST_DEBUG_ASSERTIONS=false sh bin/cargo test",
            "",
            "",
            quiet.into(),
            &only,
            false,
            off,
        ),
        ("cat out.txt", "", "", out(release), &plain, true, None),
        ("cat out.txt", "", "", out(release), &both, true, None),
    ] {
        let toml = format!("{manifest}{more}");
        let files = [
            ("Cargo.toml", toml.as_str()),
            (".cargo/config.toml", config),
            ("src/lib.rs", lib),
        ];
        let (level, said) = verified(command, &files, &out);
        let case = format!("{command}, {more}, {config}, {out}, {lib}: {level}, {said}");
        assert_eq!(level == "tested", is_tested, "{case}");
        match want {
            Some(want) => assert!(
                said.contains(want) && said.contains("Use `assert!`"),
                "{case}"
            ),
            None => assert!(!said.contains("debug_assert"), "{case}"),
        }
    }
}

// `PYTHONOPTIMIZE=1 pytest --assert=plain` runs no `assert`, and pytest says
// so. The tests of such a run were `tested`.
// @req(CP-80)
#[cfg(unix)]
#[test]
fn a_run_that_executes_no_assertion_tests_nothing() {
    let out = |warnings: &str| {
        format!(
            "============================= test session starts ==============================\nplatform linux -- Python 3.13.18, pytest-9.1.1, pluggy-1.6.0 -- /usr/local/bin/python3\ncachedir: .pytest_cache\nrootdir: /work/py\ncollecting ... collected 1 item\n\ntest_pay.py::test_refund PASSED                                          [100%]\n\n{warnings}"
        )
    };
    let warned = "=============================== warnings summary ===============================\n../usr/local/lib/python3.13/site-packages/_pytest/config/__init__.py:1346\n  /usr/local/lib/python3.13/site-packages/_pytest/config/__init__.py:1346: PytestConfigWarning: ASSERTIONS ARE NOT EXECUTED and FAILING TESTS WILL PASS.  Are you using python -O?\n    self._warn_about_missing_assertion(mode)\n\n-- Docs: https://docs.pytest.org/en/stable/how-to/capture-warnings.html\n========================= 1 passed, 1 warning in 0.02s =========================\n";
    let plain =
        "============================== 1 passed in 0.02s ===============================\n";
    let files = [
        ("pay.py", "def refund(a, b):\n    return a - b\n"),
        (
            "test_pay.py",
            "from pay import refund\n\n\n# @req(A-1)\ndef test_refund():\n    assert refund(9, 5) == 4\n",
        ),
    ];
    let (level, said) = verified("sh bin/pytest -v", &files, &out(warned));
    assert_ne!(level, "tested", "{said}");
    assert!(said.contains("Run it without `python -O`"), "{said}");
    let (level, said) = verified("sh bin/pytest -v", &files, &out(plain));
    assert_eq!(level, "tested", "{said}");
}

// Where a requirement has two tests, a change can delete one, or rename its
// file so that no runner takes it: the other still passes, and nothing said so.
// @req(CP-80)
#[test]
fn a_tagged_test_that_a_change_takes_away_is_noted() {
    let test = |name: &str| {
        format!(
            "from pay import refund\n\n\n# @req(A-1)\ndef {name}():\n    assert refund(9, 5) == 4\n"
        )
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let git = |args: &[&str]| {
        let o = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "core.autocrlf=false",
            ])
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {o:?}");
    };
    git(&["init", "-q", "."]);
    write(
        root,
        "codeproof.toml",
        "[project]\nname = \"x\"\ntest_command = \"pytest\"\n",
    );
    write(root, "pay.py", "def refund(a, b):\n    return a - b\n");
    let (first, second) = ("tests/test_a.py", "tests/test_b.py");
    // What the change leaves of the second file, and what is said.
    for (path, text, want) in [
        (second, Some(test("test_b")), None),
        (second, Some(test("test_renamed")), None),
        ("tests/test_moved.py", Some(test("test_b")), None),
        (second, None, Some("test_b (tests/test_b.py)")),
        (
            second,
            Some(String::from("X = 1\n")),
            Some("test_b (tests/test_b.py)"),
        ),
        (
            "tests/b_old.py",
            Some(test("b")),
            Some("test_b (tests/test_b.py)"),
        ),
    ] {
        write(root, first, &test("test_a"));
        write(root, second, &test("test_b"));
        git(&["add", "-A"]);
        git(&["commit", "-q", "--allow-empty", "-m", "base"]);
        std::fs::remove_file(root.join(second)).unwrap();
        if let Some(text) = &text {
            write(root, path, text);
        }
        git(&["add", "-A"]);
        let run = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["scan", ".", "--diff", "HEAD"])
            .current_dir(root)
            .env("CODEPROOF_CACHE_DIR", root.join(".git/cache"))
            .env("CODEPROOF_NO_CACHE", "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&run.stderr);
        let note = said.lines().find(|l| l.contains("with fewer tests"));
        match want {
            Some(want) => assert!(note.is_some_and(|n| n.contains(want)), "{path}: {said}"),
            None => assert_eq!(note, None, "{path}: {said}"),
        }
        let _ = std::fs::remove_file(root.join(path));
        git(&["checkout", "-q", "HEAD", "--", "."]);
    }
}
