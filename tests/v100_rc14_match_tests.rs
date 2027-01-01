//! 1.0.0-rc.14: lists of titles that a file changes, a `TestMain` that hides a
//! failure, assertions that a run leaves out, and tagged tests that a change
//! takes away (CP-81, findings OX1, E4, O2 and TQ1 of the 1.0.0-rc.13 audit).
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
    judge_in("js", code)
}

/// [`judge`] in a file with this extension.
fn judge_in(extension: &str, code: &str) -> (Observation, String) {
    let code = code
        .replace("ROWS", "const rows = [{ name: 'a' }, { name: 'b' }];")
        .replace("LOOP", "for (const r of rows) test(r.name, BODY);\n")
        .replace("BODY", "() => { assert.ok(refund(1, 1) > 0); }")
        .replace("TITLE", TITLE);
    let dir = tempfile::tempdir().unwrap();
    let source = format!(
        "const {{ test }} = require('node:test');\nconst assert = require('node:assert');\nconst {{ refund }} = require('../pay.js');\n{code}\n\nif (process.env.DB) {{\n  // @req(A-1)\n  test('{TITLE}', () => {{\n    assert.strictEqual(refund(10, 3), 7);\n  }});\n}}\n"
    );
    write(dir.path(), &format!("test/pay.test.{extension}"), &source);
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
    "ROWS\nObject.assign(rows[1], { name: 'TITLE' });\nLOOP",
    "const rows = [{ name: 'a' }];\nfor (const r of rows) Object.assign(r, { name: 'TITLE' });\nLOOP",
    "ROWS\nArray.prototype.push.apply(rows, [{ name: 'TITLE' }]);\nLOOP",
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
    "ROWS\nrows.map((r) => { r.name = 'TITLE'; return r; });\nLOOP",
    "ROWS\nconst fix = (r) => { r.name = 'TITLE'; };\nrows.forEach(fix);\nLOOP",
    "ROWS\nfunction more(r, i, all) { if (i === 0) all.push({ name: 'TITLE' }); }\nrows.forEach(more);\nLOOP",
    "ROWS\nconst set = (o, k, v) => { o[k] = v; };\nfor (const r of rows) set(r, 'name', 'TITLE');\nLOOP",
    "const rows = [['a'], ['b']];\nrows[1].pop();\nrows[1].push('TITLE');\nfor (const [n] of rows) test(n, BODY);",
    "const rows = [['a', 'c'], ['b', 'c']];\nfor (const r of rows) { r.pop(); r.push('TITLE'); }\nfor (const r of rows) test(r[1], BODY);",
    "ROWS\ntry { throw [{ name: 'TITLE' }]; } catch (rows) { LOOP}",
    "const T = { n: 'a' };\nfunction f(T) { test(T.n, BODY); }\nf({ n: 'TITLE' });",
    "var rows = [{ name: 'a' }];\nif (rows) { var rows = [{ name: 'TITLE' }]; }\nLOOP",
    "let rows = [{ name: 'a' }];\nconst o = { class: 'x', run() { rows = [{ name: 'TITLE' }]; } };\no.run();\nLOOP",
    "ROWS\nrows.push?.({ name: 'TITLE' });\nLOOP",
    "ROWS\nfor (const r of rows.values()) if (r.name === 'b') r.name = 'TITLE';\nLOOP",
    "ROWS\nfor (const [i, r] of rows.entries()) if (i) r.name = 'TITLE';\nLOOP",
    "ROWS\nrows.find((r) => r.name === 'b').name = 'TITLE';\nLOOP",
    "ROWS\nArray.prototype.splice.call(rows, 0, 1, { name: 'TITLE' });\nLOOP",
    "const rows = [{ of: { name: 'a' } }];\nrows[0].of = { name: 'TITLE' };\nfor (const r of rows) test(r.of.name, BODY);",
    "const rows = [{ x: 'a' }];\nfor (const { name = 'TITLE' } of rows) test(name, BODY);",
    "const m = { a: ['TITLE'] };\n(m)['a'].forEach((name) => test(name, BODY));",
    "const m = { a: ['TITLE'] };\nm?.['a'].forEach((name) => test(name, BODY));",
    "(async () => { const load = async () => ({ a: ['TITLE'] });\n(await load())['a'].forEach((name) => test(name, BODY)); })();",
    "[['a'], ['TITLE']][1].forEach((name) => test(name, BODY));",
    "const g = [['TITLE']];\n(g)[0].forEach((name) => test(name, BODY));",
];

/// What can stand before a change of a list, and looks like a tag, a type or a
/// class to who reads on in the next line.
const BEFORE: &[&str] = &[
    "",
    "const few = rows.length < 3;\n",
    "const few = rows.length < max;\n",
    "const few = rows.at(0) < max;\n",
    "const few = rows[0] < max;\n",
    "const few = 'b' < max;\n",
    "const few = `b` < max;\n",
    "const few = 1 << 3;\n",
    "const few = 1 << max;\n",
    "const few = n++ < max;\n",
    "type\n",
    "if (type) { }\ntype;\n",
    "const few = o.default < max;\n",
    "const few = /b/ < max;\n",
    "const few = rows.length <= max;\n",
    "const few = rows.length < max && max > 1;\n",
    "const kind = rows[0].type;\n",
    "const { type } = rows[0];\nconst kind = type;\n",
    "const kind = max || type;\n",
    "const kind = o.class;\n",
    "const kind = { class: 1, enum: 2 };\n",
    "class H { x = 1; }\n",
];

/// The changes themselves, of `rows` or of `title`.
const WRITES: &[&str] = &[
    "rows = [{ name: 'TITLE' }];\n",
    "title = 'TITLE';\n",
    "rows.push({ name: 'TITLE' });\n",
    "rows[1] = { name: 'TITLE' };\n",
    "rows[1].name = 'TITLE';\n",
    "title += 'TITLE';\n",
    "{ rows = [{ name: 'TITLE' }]; }\n",
    ";[rows[1]] = [{ name: 'TITLE' }];\n",
    "if (rows.length < 3) rows = [{ name: 'TITLE' }];\n",
    "const x = rows = [{ name: 'TITLE' }];\n",
    "const x = (y, title = 'TITLE');\n",
    "const set = () => title = 'TITLE';\nset();\n",
    "const x = o ? title = 'TITLE' : 1;\n",
    "class C { reset = () => rows = [{ name: 'TITLE' }]; }\nnew C().reset();\n",
    "class C { reset = () => (rows = [{ name: 'TITLE' }]); }\nnew C().reset();\n",
    "class C { reset = () => { rows = [{ name: 'TITLE' }]; }; }\nnew C().reset();\n",
    "class C { more = () => rows.push({ name: 'TITLE' }); }\nnew C().more();\n",
    "class C { x = title = 'TITLE'; }\nnew C();\n",
    "class C { static x = rows = [{ name: 'TITLE' }]; }\n",
    "class C { static { rows = [{ name: 'TITLE' }]; } }\n",
    "class C { reset() { title = 'TITLE'; } }\nnew C().reset();\n",
    "class C { [title = 'TITLE'] = 1; }\n",
];

/// The same lists where nothing changes them, so that none has that title.
const KEPT: &[&str] = &[
    "ROWS\nLOOP",
    "ROWS\nrows.forEach((r) => test(r.name, BODY));",
    "ROWS\nrows.forEach(({ name }, i) => { test(name, BODY); });",
    "ROWS\nLOOPfor (const r of rows) test('again ' + r.name, BODY);",
    "ROWS\ntest('n', () => { assert.equal(rows.length, 2); });\nLOOP",
    "ROWS\nfunction other(rows) { return rows.length; }\nLOOP",
    "ROWS\ntest('n', () => { assert.deepEqual(rows.map((r) => r.name), ['a', 'b']); });\nLOOP",
    "ROWS\ntest('n', () => { assert.equal(rows[0].name, 'a'); const o = { rows: 1 }; o.rows = 2; });\nLOOP",
    "ROWS\nmodule.exports = { rows };\nLOOP",
    "ROWS\ntest('m', () => { const seen = []; seen.push('TITLE'); const o = {}; o.total = 'TITLE'; });\nLOOP",
    "for (const n of ['a', 'b']) test(n, BODY);",
    "const names = ['a', 'b'];\nfor (const n of names) test(n, BODY);",
    "const rows = [['a', 1], ['b', 2]];\nfor (const [n, m] of rows) test(n, BODY);",
    "ROWS\ntest.each(rows)('$name', BODY);",
    "const T = { a: 'a', b: 'b' };\ntest(T.a, BODY);",
];

/// Nothing changes the list `rows` here either, but that is not known: the
/// file gives the name twice or writes `rows =` somewhere, or names the length.
/// Nor was it in 1.0.0-rc.13.
const IN_DOUBT: &[&str] = &[
    "test('n', () => { expect(rows.length).toBe(2); });",
    "const total = (all) => all.length;\ntotal(rows);",
    "const count = (rows) => rows.length;\ncount([1]);",
    "describe('b', () => { const rows = [{ n: 1 }]; rows.push(2); });",
    "describe('b', () => { const rows = [{ code: 1 }]; for (const r of rows) test(`n ${r.code}`, () => {}); });",
    "(function () { var rows = [1]; return rows; })();",
    "class Fake { rows = []; }",
    "class Fake { run() { return 1; } static readonly rows = [1]; }",
    "type rows = number[];",
    "const el = <Badge rows={rows} />;",
    "const f = (x, rows = []) => x;",
    "const set = (rows) => { rows = []; };",
    "const f = (x = (rows = [{ code: 3 }])) => x;",
    "class Fake extends (rows = [{ code: 3 }], Object) {}",
    "const el = <Badge>first class {rows = [{ code: 3 }]}</Badge>;",
    "const x = on ? (rows = [{ code: 3 }]) : { a: 1 };",
    "switch (1) { case Boolean(rows = [{ code: 3 }]): { run(); } }",
];

/// What healthy suites do beside a list whose titles say little of a test:
/// other lists, members of the same name, and uses of the list and its rows.
const BESIDE: &[&str] = &[
    "",
    "const seen: string[] = [];",
    "class Log { lines: string[] = []; }",
    "function keep(all: string[] = []) { return all; }",
    "const saved = {};\nfor (const k of ['A']) saved[k] = process.env[k];",
    "const err = new Error('x');\nerr.code = 'ENOENT';",
    "class E extends Error { constructor(c) { super('x'); this.code = c; } }",
    "const res = { code: 0 };\nbeforeEach(() => { res.code = 1; });",
    "const queue = [1];\nqueue.shift();\nconst calls = [];\ncalls[0] = 1;",
    "const names = ['b', 'a'];\nnames.sort();",
    "const keys = Reflect.ownKeys({ a: 1 });\nconst o = Object.assign({ a: 1 }, { b: 2 });",
    "const total = (all) => all.map(String);\ntotal(rows);",
    "const count = (rows) => rows.map(String);\ncount([1]);",
    "Math.max(...rows.map((r) => r.code));\nconst more = [...rows, { code: 404 }];\nmore.push(1);",
    "const first = rows[0];\nconst { key } = rows[0];\nconst [one] = rows;",
    "const codes = rows.map((r) => r.code).sort();\ncodes.reverse();",
    "for (const r of rows) r.seen = true;",
    "const n = `${rows.map((r) => r.key).join(', ')}`;",
    "describe('b', () => { const list = [{ n: 1 }]; list.push(2); });",
    "Array.prototype.slice.call(rows);",
    "class Fake { code = 1; static key = 'x'; }\nenum Kind { code = 1, key = 2 }\ntype code = number;",
    "class Fake { run() { return 1; } code = 1; static readonly list = [1]; }\nexport type list = number[];",
];

/// What the body of such a test does with its row `r`, `key` or `code`, and
/// changes none of them: a method on a string or on what a call gives makes
/// something new.
const WITHIN: &[&str] = &[
    "key.split('/').pop();",
    "const p = key.split('/'); p.pop(); p.push('x');",
    "String(code).split('').reverse();",
    "key.match(/o/g)?.sort();",
    "r.run?.().sort();",
    "r.key.trim().split('').sort();",
    "Object.prototype.hasOwnProperty.call(r, 'x');",
    "Object.prototype.toString.call(key);",
    "status.call(r, key); status.apply(r, [code]);",
    "r.req.code = 5;",
];

/// The same with a `code =` that is no change: nothing can change the variable
/// of a loop with `const`, and what a callback gets is in doubt.
const WITH_THE_NAME: &[&str] = &[
    "class Fake { code = 1; key = 'x'; }",
    "type code = number;",
    "render(<Badge label={key} code={code} />);",
    "const el = key && <Badge code={code} />;",
    "const el = key ? <Badge code=\"1\" /> : <b key={key}><Badge code={code} /></b>;",
    "const el = () => { return <Badge.Big on code={code} data-key={key}>x</Badge.Big>; };",
    "render(<Badge label=\"x\" code={code} key={key}><b code=\"1\">x</b></Badge>);",
];

// A constant's title was taken for that of a parameter with its name where the
// type after the brackets was not read to its end.
// @req(CP-81)
#[test]
fn a_parameter_hides_a_constant_whatever_the_function_gives_back() {
    let types = [
        "",
        ": void",
        ": Record<string, number>",
        ": Map<string, number>",
        ": Promise<[number, string]>",
        ": (number | string)[]",
        ": (a: number) => void",
        ": { a: number, b: number }",
        ": { a: number; b: () => void } | null",
        ": Promise<{ a: number }>",
        ": Array<{ a: number }> & { b: 1 }",
        ": 'a' | 'b' | 'c' | 'd' | 'e' | 'f' | 'g' | 'h' | 'i' | 'j' | 'k'",
    ];
    for of in types {
        for (before, name) in [("function ", "add"), ("const add = function ", "")] {
            let code = format!(
                "const title = 'a';\nrefund(title);\n{before}{name}(title: string){of} {{ test(title, BODY); return null as any; }}\nadd('TITLE');"
            );
            let (is, _) = judge_in("ts", &code);
            assert_ne!(is, Observation::Passed, "{code}");
        }
        // Nothing hides it here.
        let code = format!(
            "const title = 'a';\nfunction add(other: string){of} {{ test(title, BODY); return null as any; }}\nadd('x');"
        );
        assert_eq!(judge_in("ts", &code).0, Observation::Passed, "{code}");
    }
}

// The rows of a list were looked up by its name across the file: without
// regard to a parameter of that name, to a function that got the list, and to
// `rows[1].name = …`. A test of the loop then spoke for one that did not run.
// @req(CP-81)
#[test]
fn a_list_that_the_file_changes_says_nothing_of_the_titles() {
    let credited = |code: &&&str| judge(code).0 == Observation::Passed;
    let wrong: Vec<_> = CHANGED.iter().filter(credited).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    let lost: Vec<_> = KEPT.iter().filter(|c| !credited(c)).collect();
    assert!(lost.is_empty(), "{lost:#?}");
}

// Without semicolons, `rows = […]` below `a < b` was read as an attribute of a
// tag `b`, below `x.type` as a type, and in `reset = () => rows = […]` as a
// field: the list then seemed to be unchanged.
// @req(CP-81)
#[test]
fn a_change_is_seen_after_whatever_line_and_with_or_without_semicolons() {
    let own = "let rows = [{ name: 'a' }, { name: 'b' }];\nlet title = 'a';\n";
    let tests =
        "for (const r of rows) test(r.name, BODY);\ntest(title, BODY);\nconst last = 2 > 1;\n";
    let mut wrong = Vec::new();
    for extension in ["js", "jsx", "ts", "tsx"] {
        for before in BEFORE {
            // Each line before two changes and none, and one before them all.
            let of = if before.contains("length < 3") {
                WRITES
            } else {
                &WRITES[..2]
            };
            for write in of.iter().copied().chain([""]) {
                let code = format!("{own}{before}{write}{tests}");
                for code in [code.replace(";\n", "\n"), code] {
                    let credited = judge_in(extension, &code).0 == Observation::Passed;
                    if credited != write.is_empty() {
                        wrong.push(format!("{extension}: {code}"));
                    }
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{}: {:#?}",
        wrong.len(),
        &wrong[..wrong.len().min(9)]
    );
}

// A first form of that asked for each write in the file, of whatever object:
// a typed array (`string[] =`) or `err.code = …` took the credit of all tests
// whose title is `is $code`.
// @req(CP-81)
#[test]
fn what_else_a_file_writes_does_not_change_its_lists() {
    let rows = "[{ key: 'ok', code: 200 }, { key: 'bad', code: 400 }]";
    let body = "{ expect(status(key)).toBe(code); }";
    let each = format!("// @req(A-1)\ntest.each(rows)('is $code', ({{ key, code }}) => {body});\n");
    let each_of = each.replace("(rows)", &format!("({rows})"));
    let of = format!(
        "for (const {{ key, code }} of rows) {{\n  // @req(A-1)\n  test(`is ${{code}}`, () => {body});\n}}\n"
    );
    let own = format!("const rows = {rows};\n");
    let typed =
        format!("type Row = {{ key: string; code: number }};\nconst rows: Row[] = {rows};\n");
    let mut lost = Vec::new();
    for beside in BESIDE {
        for (list, tests) in [(&own, &each), (&own, &of), (&typed, &of), (&own, &each_of)] {
            let source = format!("{list}{beside}\n{tests}");
            if said_of(&source) != Observation::Passed {
                lost.push(source);
            }
        }
    }
    let mut wrong = Vec::new();
    for within in WITHIN.iter().chain(WITH_THE_NAME) {
        for head in [
            "for (const r of rows) {\n  const { key, code } = r;",
            "for (const { key, code, r } of rows) {",
            "rows.forEach(({ key, code, r }) => {",
        ] {
            let of_callback = head.starts_with("rows");
            let end = if of_callback { "})" } else { "}" };
            let test = "// @req(A-1)\n  test(`is ${code}`, () => {";
            let check = "expect(status(key)).toBe(code); });";
            let source = format!("{own}{head}\n  {test} {within} {check}\n{end};\n");
            let source = match head.contains("const r ") {
                true => source.replace("is ${code}", "is ${r.code}"),
                false => source,
            };
            let is_kept = !of_callback || WITHIN.contains(within);
            match (said_of(&source) == Observation::Passed, is_kept) {
                (false, true) => lost.push(source),
                (true, false) => wrong.push(source),
                _ => {}
            }
        }
    }
    // Without a loop, too.
    let first = format!("// @req(A-1)\ntest(`is ${{rows[0].code}}`, () => {body});\n");
    let assigned = format!("const x = (on, rows = [1]);\n{first}");
    for (doubt, of) in IN_DOUBT.iter().map(|d| (*d, &of)).chain([("", &assigned)]) {
        let source = format!("{own}{doubt}\n{of}");
        if said_of(&source) == Observation::Passed {
            wrong.push(source);
        }
    }
    // What a pattern gives where the row has none is not read.
    let default = "for (const { key, code = 200 } of [{ key: 'ok' }, { key: 'bad', code: 400 }]) {";
    let source = format!("{default}\n  // @req(A-1)\n  test(`is ${{code}}`, () => {body});\n}}\n");
    if said_of(&source) == Observation::Passed {
        wrong.push(source);
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(lost.is_empty(), "{lost:#?}");
}

/// What the results `is 200` and `is 400` say of the tagged test of a suite.
fn said_of(source: &str) -> Observation {
    let dir = tempfile::tempdir().unwrap();
    let head = "import { test, expect } from 'vitest';\nimport { status } from '../src/price';\n";
    let path = match source.contains("<Badge") {
        true => "test/price.test.tsx",
        false => "test/price.test.ts",
    };
    write(dir.path(), path, &format!("{head}{source}"));
    let (_, analyses) = codeproof::analyzer::analyze_repo(dir.path(), &Default::default()).unwrap();
    let tests: Vec<_> = analyses.into_iter().flat_map(|a| a.tests).collect();
    let ok = |n, title| {
        format!(
            "# Subtest: {title}\nok {n} - {title}\n  ---\n  duration_ms: 0.5\n  type: 'test'\n  ...\n"
        )
    };
    let out = format!(
        "TAP version 13\n{}{}1..2\n# tests 2\n# suites 0\n# pass 2\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n# duration_ms 60\n",
        ok(1, "is 200"),
        ok(2, "is 400")
    );
    let observed = parse_observed_tests_in(Some(dir.path()), &out, "", true).unwrap();
    let command = Some("node --test --test-reporter=tap");
    let matches =
        codeproof::observed_match::match_results_of(Some(dir.path()), command, &observed, &tests);
    let own = |t: &&codeproof::model::TestCase| t.requirement_ids[..] == ["A-1"];
    matches.of(tests.iter().find(own).expect("the tagged test"))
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
// @req(CP-81)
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
    grows_with_its_input("functions", |n| {
        let code = many(n, |i| {
            format!("const f{i} = (r) => r\nconst g{i} = [(r) => r, (r) => r]\n")
        });
        assert_eq!(judge(&format!("ROWS\nLOOP{code}")).0, Observation::Passed);
    });
    grows_with_its_input("shadows", |n| {
        let code = many(n, |i| {
            format!(
                "function f{i}(rows) {{ for (const r of rows) test(r.name + 'x{i}', BODY); }}\n"
            )
        });
        assert_eq!(judge(&format!("ROWS\nLOOP{code}")).0, Observation::Passed);
    });
    grows_with_its_input("nested", |n| {
        let code = "(a) => ".repeat(n * 60);
        judge(&format!("const f = {code}1;\nROWS\nLOOP"));
    });
    // Each change is followed through all names of the list, up to a limit.
    grows_with_its_input("names", |n| {
        let names = many(n, |i| format!("const a{} = a{i};\n", i + 1));
        let writes = many(n, |_| String::from("LAST.push(1);\n"));
        let writes = writes.replace("LAST", &format!("a{}", n * 30));
        judge(&format!("const a0 = [1];\n{names}{writes}ROWS\nLOOP"));
    });
}

const DROPS: &str = "exits 0 whatever `m.Run` returns";
const NEVER: &str = "never calls `m.Run`";
const UNSURE: &str = "may let a failure pass";
const FINE: &str = "";

/// What is said of a `TestMain` with this body.
fn main_of(body: &str) -> &'static str {
    let source = format!(
        "package x\n\nimport (\n\t\"fmt\"\n\t\"log\"\n\t\"os\"\n\t\"testing\"\n)\n\nfunc clean() {{}}\n\nvar exitCode int\n\nfunc shutdown() {{\n\tif exitCode != 0 {{\n\t\tos.Exit(exitCode)\n\t}}\n}}\n\nfunc all(m *testing.M) int {{\n\tcode := m.Run()\n\tfinish(code)\n\treturn code\n}}\n\nfunc goleak() int {{ return 0 }}\n\nfunc die(c int) {{ os.Exit(c) }}\n\nfunc report(c int) {{ println(\"code\", c) }}\n\nfunc soften(c int) int {{ return 0 }}\n\nfunc run(m *testing.M) int {{ return m.Run() }}\n\nfunc serve(m *testing.M) int {{\n\tgo func() {{\n\t\tos.Exit(0)\n\t}}()\n\treturn m.Run()\n}}\n\nfunc with(m *testing.M, f func()) int {{ return m.Run() }}\n\nfunc begin(m *testing.M, code *int) {{ *code = m.Run() }}\n\nvar lastCode int\n\nvar failed bool\n\nfunc note(c int) {{ failed = c != 0 }}\n\nfunc settle() {{\n\tif failed {{\n\t\tlog.Fatal(\"bad\")\n\t}}\n}}\n\nfunc tidy(m *testing.M) {{\n\tdefer os.Remove(\"x\")\n\tm.Run()\n}}\n\nfunc prepared(m *testing.M) {{\n\tclean()\n\tm.Run()\n}}\n\nfunc told(m *testing.M) {{\n\tcode := m.Run()\n\tfmt.Println(\"done\", code, len(os.Args))\n}}\n\nfunc first(m *testing.M) {{ prepared(m) }}\n\nfunc noted(m *testing.M) {{ note(m.Run()) }}\n\nfunc closed(m *testing.M) {{\n\tdefer db.Close()\n\tm.Run()\n}}\n\nfunc checked(m *testing.M) {{\n\tm.Run()\n\telsewhere()\n}}\n\nfunc guarded(m *testing.M) {{\n\tclean()\n\tif c := m.Run(); c != 0 {{\n\t\tif strict {{\n\t\t\tdie(c)\n\t\t}}\n\t}}\n}}\n\nfunc finish(c int) {{\n\tif c != 0 {{\n\t\tos.Exit(c)\n\t}}\n}}\n\nfunc TestMain(m *testing.M) {{\n\t{body}\n}}\n\n// @req(A-1)\nfunc TestAdd(t *testing.T) {{\n\tif add(1, 2) != 3 {{\n\t\tt.Fatal(\"add\")\n\t}}\n}}\n"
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
// not found where it asks for that: `if code != 0 { … }`. Where 1.0.0-rc.13
// found one, it still is: a helper that may exit was once taken for one that
// does, also with an `os.Exit` for its own errors or behind a flag.
// @req(CP-81)
#[test]
fn a_test_main_that_ends_with_0_after_a_failure_is_reported() {
    let cases: &[(&str, &[&str])] = &[
        (
            DROPS,
            &[
                "m.Run(); os.Exit(0)",
                "run(m); os.Exit(0)",
                "_ = run(m); os.Exit(0)",
                "func() { defer clean(); m.Run(); return }(); os.Exit(0)",
                "done := make(chan bool); go func() { m.Run(); close(done); return }(); <-done; os.Exit(0)",
                "run := func() { m.Run() }; all := func() { run() }; all(); os.Exit(0)",
                "if code := m.Run(); code != 0 { println(\"failed\", code) }; os.Exit(0)",
                "code := m.Run(); if code != 0 { fmt.Println(\"failed\") }; os.Exit(0)",
                "code := m.Run(); if code != 0 { log.Printf(\"failed: %d\", code) }; os.Exit(0)",
                "code := m.Run(); if code > 0 { println(\"x\") }; os.Exit(0)",
                "n := other.Run(); code := m.Run(); if n > 1 { os.Exit(code) }; os.Exit(0)",
                "n := other.Run(); code := m.Run(); if n == 2 { note(code) }; os.Exit(0)",
                "code := m.Run(); if 0 < code { println(\"x\") }; os.Exit(0)",
                "if m.Run() == 0 { println(\"ok\") } else { println(\"bad\") }; os.Exit(0)",
                "if m.Run() == 0 { os.Exit(0) } else { println(\"bad\") }; os.Exit(0)",
                "switch m.Run() { case 0: println(\"ok\"); default: println(\"bad\") }; os.Exit(0)",
                "code := m.Run(); switch { case code == 0: println(\"ok\"); case code != 0: println(\"bad\") }; os.Exit(0)",
                "if m.Run() != 0 { println(\"x\"); os.Exit(0) }; os.Exit(0)",
                "defer os.Exit(0); code := m.Run(); if code != 0 { println(code) }",
                "code := m.Run(); if code != 0 { fmt.Fprintln(os.Stderr, \"x\") }; os.Exit(0)",
                "tidy(m); os.Exit(0)",
                "prepared(m); os.Exit(0)",
                "told(m); os.Exit(0)",
                "first(m); os.Exit(0)",
                "noted(m); os.Exit(0)",
                "noted(m); clean(); os.Exit(0)",
                "lastCode = m.Run(); os.Exit(0)",
                "lastCode = m.Run(); clean(); os.Remove(\"x\"); os.Exit(0)",
                "lastCode = m.Run(); settle(); os.Exit(0)",
                "elsewhere(); m.Run(); settle(); os.Exit(0)",
                // Some of these end the process where a test fails, in what
                // they call. Whether that is so in each run is not read: the
                // `os.Exit` has to stand in `TestMain`.
                "all(m); os.Exit(0)",
                "_ = all(m); os.Exit(0)",
                "begin(m, &exitCode); if exitCode != 0 { os.Exit(exitCode) }; os.Exit(0)",
                "exitCode = m.Run(); shutdown(); os.Exit(0)",
                "exitCode = m.Run(); elsewhere(); os.Exit(0)",
                "defer os.Exit(0); defer shutdown(); exitCode = m.Run()",
                "noted(m); settle(); os.Exit(0)",
                "noted(m); if failed { os.Exit(1) }; os.Exit(0)",
                "closed(m); os.Exit(0)",
                "checked(m); os.Exit(0)",
                "guarded(m); os.Exit(0)",
                "m.Run(); if err := os.Remove(\"x\"); err != nil { log.Fatal(err) }; os.Exit(0)",
                "m.Run(); db.Close(); os.Exit(0)",
                "stop := func() { os.Exit(1) }; _ = stop; m.Run(); os.Exit(0)",
                "exitCode := m.Run(); fmt.Println(exitCode); shutdown(); os.Exit(0)",
                "exitCode = m.Run(); exitCode = 0; shutdown(); os.Exit(0)",
            ],
        ),
        (NEVER, &["os.Exit(0)", "if false { m.Run() }; os.Exit(0)"]),
        // Right or wrong, that is not known here, and the requirement says so.
        (
            UNSURE,
            &[
                "defer func() { os.Exit(0) }(); m.Run()",
                "code := m.Run(); if code == 0 { code = goleak() }; os.Exit(code)",
                "code := m.Run(); if code == 0 { code = 0 }; os.Exit(code)",
                "if c := m.Run(); c != 0 { die(c) }; os.Exit(0)",
                "finish(m.Run()); os.Exit(0)",
                "var code int; if m.Run() != 0 { code = 1 }; os.Exit(code)",
                "code := 0; begin(m, &code); os.Exit(code)",
                "code := 0; put(&code, m.Run()); os.Exit(code)",
                "code := m.Run(); { code := 0; _ = code }; os.Exit(code)",
                "code := m.Run(); if code != 0 { goto bad }; os.Exit(0); bad: os.Exit(code)",
                "for { if m.Run() != 0 { break }; os.Exit(0) }; os.Exit(1)",
                "ok := m.Run() == 0; if !ok { os.Exit(1) }; os.Exit(0)",
                "failed := false; if m.Run() != 0 { failed = true }; if failed { os.Exit(1) }; os.Exit(0)",
                "func() { if m.Run() != 0 { println(\"bad\"); return } }(); os.Exit(0)",
                "os.Exit(soften(m.Run()))",
                "os.Exit(min(m.Run(), 0))",
                "m.Run(); os.Exit(0x0)",
                "const good = 0; m.Run(); os.Exit(good)",
                "code := m.Run(); code = code &^ 1; os.Exit(code)",
                "if m.Run() == 0 { clean() }; os.Exit(0)",
                "code := m.Run(); if code != 0 { code = 0 }; os.Exit(code)",
                "code := m.Run(); code = 0; os.Exit(code)",
                "code := m.Run(); for code != 0 { code-- }; os.Exit(code)",
                "m.Run(); other.Exit(0)",
                "var code int; if m.Run() != 0 { println(\"bad\") }; os.Exit(code)",
                "if m.Run() != 0 { os.Exit(0) }",
                "code := m.Run(); os.Exit(code * 0)",
                "report(m.Run()); os.Exit(0)",
                "code := run(m); if code != 0 { report(code) }; os.Exit(0)",
                "code := m.Run(); if code == 0 { os.Exit(1) }; os.Exit(0)",
                "code := m.Run(); if code == 0 { return }; os.Exit(0)",
                "code := m.Run(); (func() { os.Exit(0) })(); os.Exit(code)",
                "code := m.Run(); if code != 0 && os.Getenv(\"STRICT\") != \"\" { os.Exit(code) }; os.Exit(0)",
                "code := m.Run(); if os.Getenv(\"SOFT\") != \"\" { os.Exit(0) }; os.Exit(code)",
                "code := m.Run(); if code != 0 { other.Stop(code) }; os.Exit(0)",
                "other.Finish(m.Run()); os.Exit(0)",
                "code := m.Run(); if flaky() { code = 0 }; os.Exit(code)",
                "code := m.Run(); if code := goleak(); code != 0 { os.Exit(code) }; os.Exit(0)",
                // What gets `m` ends the process itself, or is not in the file.
                "other.Run(m); os.Exit(0)",
                "code := all(m); if code != 0 { println(\"bad\") }; os.Exit(0)",
                // Only a comparison with 0 tells a failure from a pass.
                "code := m.Run(); if code < 0 { os.Exit(code) }; os.Exit(0)",
                "code := m.Run(); if code != 1 { os.Exit(code) }; os.Exit(0)",
                "code := m.Run(); if code >= 0 { os.Exit(1) }; os.Exit(0)",
                "code := m.Run(); if code == 1 { return }; os.Exit(0)",
                "switch code := m.Run(); code { case 3: os.Exit(3) }; os.Exit(0)",
                "switch code := m.Run(); code { case 0: println(\"ok\"); case 3: println(\"odd\"); default: os.Exit(code) }; os.Exit(0)",
                "code := m.Run(); switch { case code == 2: println(\"odd\"); case code != 0: os.Exit(code) }; os.Exit(0)",
                "code := m.Run(); if code != 0 { if os.Getenv(\"STRICT\") != \"\" { os.Exit(code) } }; os.Exit(0)",
                "code := m.Run(); if code == 0 { println(\"ok\") } else if code == 3 { os.Exit(3) }; os.Exit(0)",
                "code := m.Run(); code = 0; if code != 0 { panic(\"bad\") }; os.Exit(0)",
            ],
        ),
        (
            FINE,
            &[
                "os.Exit(m.Run())",
                "m.Run()",
                "code := m.Run(); clean(); os.Exit(code)",
                "code := m.Run(); if code != 0 { println(\"bad\"); os.Exit(code) }; os.Exit(0)",
                "if m.Run() != 0 { os.Exit(1) }; os.Exit(0)",
                "if 0 != run(m) { os.Exit(1) }; os.Exit(0)",
                "if m.Run() == 0 { os.Exit(0) }; os.Exit(1)",
                "if code := m.Run(); code == 0 { os.Exit(0) } else { os.Exit(1) }",
                "code := m.Run(); if code == 0 { println(\"ok\") } else { os.Exit(code) }; os.Exit(0)",
                "code := m.Run(); switch code { default: os.Exit(code); case 0: println(\"ok\") }; os.Exit(0)",
                "code := m.Run(); switch { case code == 0: println(\"ok\"); case code != 0: println(\"bad\"); os.Exit(code) }; os.Exit(0)",
                "if c := m.Run(); c != 0 { log.Fatal(\"bad\") }; os.Exit(0)",
                "if c := m.Run(); c != 0 { panic(\"bad\") }; os.Exit(0)",
                "code := m.Run(); if code != 0 { log.Panic(\"bad\") }; os.Exit(0)",
                "code := m.Run(); if code != 0 { log.Panicf(\"bad: %d\", code) }; os.Exit(0)",
                "if m.Run() != 0 { log.Panicln(\"bad\") }; os.Exit(0)",
                "if os.Getenv(\"NODB\") == \"zz\" { println(\"skip\"); os.Exit(0) }; os.Exit(m.Run())",
                "if os.Getenv(\"CHILD\") == \"1\" { os.Exit(0) }; code := m.Run(); if code != 0 { println(\"bad\") }; os.Exit(code)",
                "switch m.Run() { case 0: os.Exit(0); default: os.Exit(1) }",
                "switch code := m.Run(); { case code > 0: os.Exit(code) }; os.Exit(0)",
                "os.Exit(run(m))",
                "os.Exit(serve(m))",
                "os.Exit(with(m, func() { println(\"tool\"); os.Exit(0) }))",
                "var code int; done := make(chan bool); go func() { code = m.Run(); close(done) }(); <-done; os.Exit(code)",
                "code := 0; for i := 0; i < 2; i++ { code = m.Run(); if code == 0 { break } }; os.Exit(code)",
                "if m.Run() != 0 { return }; os.Exit(0)",
                "for i := 0; i < 2; i++ { if m.Run() != 0 { os.Exit(1) } }; os.Exit(0)",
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
// @req(CP-81)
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
// @req(CP-81)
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
    let expects = lib(
        "debug_assert!(super::refund(1, 1) == 0); (super::refund(9, 5) == 4).then_some(1).expect(\"four\");",
    );
    let out = |profile: &str| {
        format!(
            "    Finished {profile} target(s) in 0.23s\n     Running unittests src/lib.rs (target/x/deps/shop-e1dbc33868679f84)\n\nrunning 1 test\ntest tests::refund_lowers ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
        )
    };
    let (dev, release) = (
        "`test` profile [unoptimized + debuginfo]",
        "`release` profile [optimized]",
    );
    let program = format!(
        "    Finished {release} target(s) in 0.40s\n     Running `target/release/shop`\ntotal 4\n"
    );
    let quiet = "\nrunning 1 test\ntest tests::refund_lowers ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
    let manifest = "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    let test_off = "[profile.test]\ndebug-assertions = false\n";
    let dev_off = "[profile.dev]\ndebug-assertions = false\n";
    let release_on = "[profile.release]\ndebug-assertions = true\n";
    // The command, more of `Cargo.toml` and of `.cargo/config.toml`, what is
    // printed, the source, whether it is `tested` and what is said of it.
    let (says, off) = (Some("does nothing in a build"), Some("built without"));
    // A release build of another day, and a flag for each build.
    let release_off = "[profile.release]\ndebug-assertions=false\n";
    let flags_off = "[build]\nrustflags = [\"-C\", \"debug-assertions=off\"]\n";
    let beside = Some("is a `debug_assert!`");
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
        ("cat out.txt", "", release_off, out(dev), &only, true, says),
        (
            "cat out.txt",
            "",
            release_off,
            out(release),
            &only,
            false,
            off,
        ),
        ("cat out.txt", "", flags_off, out(dev), &only, false, off),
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
        // What another command builds, and debug assertions that are asked for.
        (
            "true cargo build --release && sh bin/cargo test",
            "",
            "",
            quiet.into(),
            &only,
            true,
            says,
        ),
        (
            "cat out.txt",
            "",
            "",
            format!("    Finished {release} target(s) in 0.23s\n{}", out(dev)),
            &only,
            true,
            says,
        ),
        (
            "CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true sh bin/cargo test --release",
            "",
            "",
            out(release),
            &only,
            true,
            says,
        ),
        (
            "sh bin/cargo test --release --config profile.release.debug-assertions=true",
            "",
            "",
            out(release),
            &only,
            true,
            says,
        ),
        // A program that is run beside the tests has a profile of its own.
        (
            "cat out.txt",
            "",
            "",
            out(dev) + &program,
            &only,
            true,
            says,
        ),
        (
            "cat out.txt",
            "",
            "",
            program.clone() + &out(dev),
            &only,
            true,
            says,
        ),
        (
            "RUSTFLAGS=\"-Cdebug-assertions\" sh bin/cargo test --release",
            "",
            "",
            out(release),
            &only,
            true,
            says,
        ),
        ("cat out.txt", "", "", out(release), &expects, true, beside),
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
                said.contains(want) && (said.contains("Use `assert!`") || beside == Some(want)),
                "{case}"
            ),
            None => assert!(!said.contains("debug_assert"), "{case}"),
        }
    }
}

// `PYTHONOPTIMIZE=1 pytest --assert=plain` runs no `assert`, and pytest says
// so. The tests of such a run were `tested`.
// @req(CP-81)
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
    // A check that is no `assert` is made, too; and a test may print the same.
    let unit = "import unittest\nfrom pay import refund\n\n\nclass Pay(unittest.TestCase):\n    # @req(A-1)\n    def test_refund(self):\n        self.assertEqual(refund(9, 5), 4)\n";
    let ran = out(warned).replace("::test_refund", "::Pay::test_refund");
    let (level, said) = verified("sh bin/pytest -v", &[files[0], ("test_pay.py", unit)], &ran);
    assert_eq!(level, "tested", "{said}");
    for (check, is_tested) in [
        ("if refund(9, 5) != 4:\n        pytest.fail('not 4')", true),
        (
            "if refund(9, 5) != 4:\n        raise AssertionError('not 4')",
            true,
        ),
        (
            "assert refund(9, 5) == 4  # as self.assertEqual does",
            false,
        ),
    ] {
        let source = files[1].1.replace("assert refund(9, 5) == 4", check);
        let source = format!("import pytest\n{source}");
        let of = [files[0], ("test_pay.py", &source)];
        let (level, said) = verified("sh bin/pytest -v", &of, &out(warned));
        assert_eq!(level == "tested", is_tested, "{check}: {said}");
    }
    let printed = format!(
        "ASSERTIONS ARE NOT EXECUTED and FAILING TESTS WILL PASS\n{}",
        out(plain)
    );
    let (level, said) = verified("sh bin/pytest -v", &files, &printed);
    assert_eq!(level, "tested", "{said}");
}

// Where a requirement has two tests, a change can delete one, or rename its
// file so that no runner takes it: the other still passes, and nothing said so.
// @req(CP-81)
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
    let noted = || {
        let run = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["scan", ".", "--diff", "HEAD"])
            .current_dir(root)
            .env("CODEPROOF_CACHE_DIR", root.join(".git/cache"))
            .env("CODEPROOF_NO_CACHE", "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&run.stderr);
        let note = said.lines().find(|l| l.contains("with fewer tests"));
        note.map(str::to_string)
    };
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
        let note = noted();
        match want {
            Some(want) => assert!(
                note.as_ref().is_some_and(|n| n.contains(want)),
                "{path}: {note:?}"
            ),
            None => assert_eq!(note, None, "{path}"),
        }
        let _ = std::fs::remove_file(root.join(path));
        git(&["checkout", "-q", "HEAD", "--", "."]);
    }
    let two = format!("{}\n\n{}", test("test_b"), test("test_c"));
    write(root, second, &two);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "base"]);
    std::fs::remove_file(root.join(second)).unwrap();
    git(&["add", "-A"]);
    let note = noted().expect("a note");
    let both = "test_b (tests/test_b.py), test_c (tests/test_b.py) no longer count.";
    assert!(note.contains(both), "{note}");
    // A requirement that nothing names any more is retired.
    std::fs::remove_file(root.join(first)).unwrap();
    git(&["add", "-A"]);
    assert_eq!(noted(), None);
}

// A Java class whose report has only the repetitions of another test was asked
// for the cases that it does not have, and the run ended with an internal error.
// @req(CP-81)
#[cfg(unix)]
#[test]
fn a_report_with_repetitions_alone_is_read_for_a_tagged_row() {
    let test = "package pay;\n\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nimport org.junit.jupiter.api.RepeatedTest;\nimport org.junit.jupiter.params.ParameterizedTest;\nimport org.junit.jupiter.params.provider.CsvSource;\n\nclass PayTest {\n    @ParameterizedTest\n    @CsvSource({\n        \"1, 2\", // @req(R1)\n        \"2, 4\"\n    })\n    void doubles(int a, int b) { assertEquals(b, a * 2); }\n\n    @RepeatedTest(2)\n    void again() { assertEquals(4, 2 * 2); }\n}\n";
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "src/test/java/pay/PayTest.java", test);
    write(
        d.path(),
        "ci.sh",
        "mkdir -p out\ncat > out/TEST-pay.PayTest.xml <<'X'\n<testsuite name=\"pay.PayTest\" tests=\"2\" skipped=\"0\" failures=\"0\" errors=\"0\">\n<testcase name=\"repetition 1 of 2\" classname=\"pay.PayTest\" time=\"0.01\"/>\n<testcase name=\"repetition 2 of 2\" classname=\"pay.PayTest\" time=\"0.01\"/>\n</testsuite>\nX\n# gradle test\n",
    );
    write(
        d.path(),
        "codeproof.toml",
        "[project]\nname = \"p\"\ntest_command = \"sh ci.sh\"\nresults = [\"out/*.xml\"]\n[[requirements]]\nid = \"R1\"\ntitle = \"doubles\"\n",
    );
    let mut o = codeproof::verifier::VerifyOptions::for_path(d.path().to_path_buf());
    o.use_cache = false;
    o.write_artifact = false;
    let report = codeproof::verifier::verify_project(&o).unwrap();
    let level = report.requirements[0].evidence_level.label().to_lowercase();
    assert!(level == "none" || level == "traced", "{level}");
}
