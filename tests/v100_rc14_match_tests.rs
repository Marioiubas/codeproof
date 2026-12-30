//! 1.0.0-rc.14: lists of titles that a file changes, a `TestMain` that hides a
//! failure, assertions that a run leaves out, and tagged tests that a change
//! takes away (CP-80, findings OX1, E4, O2 and TQ1 of the 1.0.0-rc.13 audit).
//!
//! What the runners print is as node 22, pytest 9.1 and cargo 1.9x printed it;
//! no test needs one of them.

use codeproof::language::Language;
use codeproof::observed::{Observation, parse_observed_tests_in};
use std::path::Path;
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
