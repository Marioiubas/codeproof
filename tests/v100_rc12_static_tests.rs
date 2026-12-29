//! 1.0.0-rc.12: what the static part of the 1.0.0-rc.11 audit found (CP-79).
//!
//! Each test holds a table: the text of a test, and what the report says of
//! it. The valid ones are in the same table, for each rule those that it comes
//! closest to. What the runners do was measured: for a wrong result each case
//! that is reported passes, and each that is not fails. For JavaScript with
//! node 22's runner, for Python with pytest 9, for Java's futures with JUnit
//! 5.10. The other cases of Java, Kotlin, Vitest and Playwright are judged by
//! what their documents say.

use Want::{Is, Keyword, Noted, Quiet, Unread, Unseen};
use serde_json::Value;
use std::fmt::Write as _;
use std::process::Command;
use std::time::{Duration, Instant};

/// What the report says of a test.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    /// Neither a finding nor a note.
    Quiet,
    /// No finding; its requirement says that only stand-ins were asserted.
    Noted,
    /// No finding; its requirement says that a failure goes to a function that
    /// was not read.
    Unread,
    /// No finding; its requirement says that only the keyword `assert` checks.
    Keyword,
    /// It is no test.
    Unseen,
    /// This finding, and none of another kind but [`BESIDES`].
    Is(&'static str),
}

/// What is found of a test besides, where nothing of it counts.
const BESIDES: &[&str] = &[
    "assertionless_test",
    "disconnected_assertion",
    "ignored_production_return",
];
const HIDDEN: Want = Is("critical_behavior_hidden_behind_mocks");
const EMPTY: Want = Is("assertionless_test");
const ALWAYS: Want = Is("tautological_assertion");

type Files<'a> = &'a [(&'a str, &'a str)];
type Case<'a> = (&'a str, Want, &'a str);

struct Repo(tempfile::TempDir);

impl Repo {
    fn new(files: Files<'_>) -> Self {
        let repo = Self(tempfile::tempdir().unwrap());
        for (path, text) in files {
            repo.write(path, text);
        }
        repo
    }

    fn write(&self, path: &str, text: &str) {
        let p = self.0.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn run(&self, args: &[&str]) -> Value {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(args)
            .args(["--format", "json"])
            .current_dir(self.0.path())
            .output()
            .unwrap();
        let (out, err) = (
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr),
        );
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}\n{err}"))
    }

    /// The report on a requirement for each file of `paths`.
    fn verify(&self, paths: &[String]) -> Value {
        let mut config = String::from("[project]\nname = \"t\"\n");
        if self.0.path().join("pom.xml").exists() {
            config.push_str("test_command = \"mvn -q test\"\n");
        }
        for path in paths {
            let _ = writeln!(
                config,
                "[[requirements]]\nid = \"{path}\"\ntitle = \"t\"\ntests = [\"{path}\"]"
            );
        }
        self.write("codeproof.toml", &config);
        self.run(&["verify", ".", "--skip-tests", "--no-artifact", "--no-cache"])
    }
}

/// The findings of a report, by their file.
fn found<'r>(report: &'r Value, file: &str) -> Vec<&'r str> {
    let all = report["findings"].as_array().unwrap().iter();
    let mut all: Vec<&str> = all
        .filter(|f| f["file"] == file)
        .map(|f| f["kind"].as_str().unwrap())
        .collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// Puts each case in a file of its own beside `files`, `CASE` in it being its
/// name, and holds the report to what the table says of it. `path` has the
/// name of the case for `{}`.
fn judge(files: Files<'_>, path: &str, head: &str, cases: &[Case<'_>]) {
    let repo = Repo::new(files);
    let at = |name: &str| path.replace("{}", name);
    for (name, _, text) in cases {
        repo.write(&at(name), &format!("{head}{text}").replace("CASE", name));
    }
    let paths: Vec<String> = cases.iter().map(|(name, ..)| at(name)).collect();
    let report = repo.verify(&paths);
    let mut wrong = Vec::new();
    for (name, want, _) in cases {
        let mut all = report["requirements"].as_array().unwrap().iter();
        let of = all.find(|r| r["id"] == at(name).as_str()).unwrap();
        let seen = !of["matched_tests"].as_array().unwrap().is_empty();
        let said = of["limitations"].as_array().unwrap().iter();
        let says = |what: &str| said.clone().any(|l| l.as_str().unwrap().contains(what));
        let noted = says("only what its own stand-in gives back");
        let unread = says("hands a failure to a function that was not read");
        let keyword = says("checks only by Java's `assert`");
        let got = found(&report, &at(name));
        let clean = !noted && !unread && !keyword;
        let is = match want {
            Quiet => got.is_empty() && clean,
            Keyword => got.is_empty() && keyword && !noted && !unread,
            Noted => got.is_empty() && noted && !unread,
            Unread => got.is_empty() && !noted && unread,
            Unseen => got.is_empty(),
            Is(kind) => got.contains(kind) && got.iter().all(|k| k == kind || BESIDES.contains(k)),
        };
        if !is || seen == (*want == Unseen) {
            wrong.push(format!(
                "{name}: {want:?}, but {got:?}, noted: {noted}, unread: {unread}, seen: {seen}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// An assertion in `.then(…)` counted whatever the promise did with its
// failure, if that was given to anything but a function written right there:
// `.catch(console.error)`, `.catch(noop)`, `.then(null, log)`. `done` and
// `reject`, a handler that throws or keeps the error, and one that comes before
// the assertion are the controls; a handler of another file is a limitation.
// @req(CP-79)
#[test]
fn a_handler_that_drops_a_failure_takes_its_assertion() {
    judge(
        &[
            (
                "src/price.js",
                r"exports.price = async (n) => n * 2;
exports.sync = (n) => n * 2;
",
            ),
            (
                "src/helpers.js",
                r"module.exports = { rethrow(e) { throw e; }, logIt(e) { console.log(String(e)); } };
",
            ),
            (
                "src/lodash.js",
                r"module.exports = { noop() {} };
",
            ),
        ],
        "test/{}.test.js",
        r"const test = require('node:test');
const assert = require('node:assert');
const { price, sync } = require('../src/price');
const { rethrow, logIt } = require('../src/helpers');
const h = require('../src/helpers');
const _ = require('../src/lodash');
const topNoop = () => {};
function topLog(e) { console.log('failed:', e); }
const topLog2 = (e) => { topLog(e); };
const topImported = (e) => { logIt(e); };
function topThrow(e) { throw e; }
const topThrow2 = (e) => topThrow(e);
const mk = (name) => (e) => { console.log(name, e); };
const helper = { ignore() {} };
",
        &[
            (
                "console_error",
                EMPTY,
                "test('x', async (t) => { return price(2).then(v => { assert.strictEqual(v, 4); }).catch(console.error); });\n",
            ),
            (
                "console_log_awaited",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(console.log); });\n",
            ),
            (
                "unawaited_console",
                EMPTY,
                "test('x', async (t) => { price(2).then(v => { assert.strictEqual(v, 4); }).catch(console.error); });\n",
            ),
            (
                "local_noop",
                EMPTY,
                "test('x', async (t) => { const noop = () => {}; await price(2).then(v => { assert.strictEqual(v, 4); }).catch(noop); });\n",
            ),
            (
                "top_noop",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(topNoop); });\n",
            ),
            (
                "top_logger",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(topLog); });\n",
            ),
            (
                "top_logger_two_deep",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(topLog2); });\n",
            ),
            (
                "object_method",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(helper.ignore); });\n",
            ),
            (
                "lodash_noop",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(_.noop); });\n",
            ),
            (
                "boolean",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(Boolean); });\n",
            ),
            (
                "string",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(String); });\n",
            ),
            (
                "identity",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(e => e); });\n",
            ),
            (
                "message",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch((e) => { return e.message; }); });\n",
            ),
            (
                "mock_fn",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(t.mock.fn()); });\n",
            ),
            (
                "bound",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(console.error.bind(console, 'failed')); });\n",
            ),
            (
                "diagnostic",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(t.diagnostic.bind(t)); });\n",
            ),
            (
                "then_null",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).then(null, console.error); });\n",
            ),
            (
                "then_undefined_inline",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).then(undefined, () => {}); });\n",
            ),
            (
                "catch_then",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(console.error).then(() => {}); });\n",
            ),
            (
                "catch_finally",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(console.error).finally(() => {}); });\n",
            ),
            (
                "iife",
                EMPTY,
                "test('x', async (t) => { await (async () => { assert.strictEqual(await price(2), 4); })().catch(console.error); });\n",
            ),
            (
                "all",
                EMPTY,
                "test('x', async (t) => { await Promise.all([1, 2].map(async n => { assert.strictEqual(await price(n), n * 2); })).catch(console.error); });\n",
            ),
            (
                "wrapped_logger",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(e => topLog(e)); });\n",
            ),
            (
                "wrapped_logger_block",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch((e) => { topNoop(e); }); });\n",
            ),
            (
                "async_handler",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(async (e) => { console.warn(e); }); });\n",
            ),
            (
                "rejects_direct",
                EMPTY,
                "test('x', async (t) => { await assert.rejects(price(2)).catch(() => {}); });\n",
            ),
            (
                "rejects_named",
                EMPTY,
                "test('x', async (t) => { await assert.rejects(price(2)).catch(console.error); });\n",
            ),
            (
                "rejects_then_two",
                EMPTY,
                "test('x', async (t) => { await assert.rejects(price(2)).then(() => {}, console.error); });\n",
            ),
            (
                "rejects_chain_after",
                EMPTY,
                "test('x', async (t) => { await assert.rejects(price(2)).catch(console.error).finally(() => {}); });\n",
            ),
            (
                "held",
                EMPTY,
                "test('x', async (t) => { const p = price(2).then(v => { assert.strictEqual(v, 4); }); await p.catch(console.error); });\n",
            ),
            (
                "held_rejects",
                EMPTY,
                "test('x', async (t) => { const p = assert.rejects(price(2)); await p.catch(() => {}); });\n",
            ),
            (
                "done_both_ways",
                EMPTY,
                "test('x', async (t) => { return new Promise((resolve) => { price(2).then(v => { assert.strictEqual(v, 4); resolve(); }).catch((e) => { console.error(e); resolve(); }); }); });\n",
            ),
            (
                "done_called_anyway",
                EMPTY,
                "test('x', (t, done) => { price(2).then(v => { assert.strictEqual(v, 4); done(); }).catch((e) => { console.error(e); done(); }); });\n",
            ),
            (
                "rethrow_then_noop",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch((e) => { throw e; }).catch(topNoop); });\n",
            ),
            (
                "imported",
                Unread,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(logIt); });\n",
            ),
            (
                "imported_member",
                Unread,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(h.logIt); });\n",
            ),
            (
                "imported_wrapped",
                Unread,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch((e) => logIt(e)); });\n",
            ),
            (
                "top_calls_imported",
                Unread,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(topImported); });\n",
            ),
            (
                "factory",
                Unread,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(mk('x')); });\n",
            ),
            (
                "plain",
                Quiet,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }); });\n",
            ),
            (
                "done",
                Quiet,
                "test('x', (t, done) => { price(2).then(v => { assert.strictEqual(v, 4); done(); }).catch(done); });\n",
            ),
            (
                "done_other_name",
                Quiet,
                "test('x', (t, finish) => { price(2).then(v => { assert.strictEqual(v, 4); finish(); }).catch(finish); });\n",
            ),
            (
                "done_never_called",
                Quiet,
                "test('x', (t, done) => { price(2).then(v => { assert.strictEqual(v, 4); done(); }).catch(console.error); });\n",
            ),
            (
                "then_done_done",
                Quiet,
                "test('x', (t, done) => { price(2).then(v => { assert.strictEqual(v, 4); }).then(() => done(), done); });\n",
            ),
            (
                "reject",
                Quiet,
                "test('x', async (t) => { await new Promise((resolve, reject) => { price(2).then(v => { assert.strictEqual(v, 4); resolve(); }).catch(reject); }); });\n",
            ),
            (
                "reject_wrapped",
                Quiet,
                "test('x', async (t) => { await new Promise((resolve, reject) => { price(2).then(v => { assert.strictEqual(v, 4); resolve(); }).catch((e) => reject(e)); }); });\n",
            ),
            (
                "never_resolved",
                Quiet,
                "test('x', async (t) => { await new Promise((resolve) => { price(2).then(v => { assert.strictEqual(v, 4); resolve(); }).catch(console.error); }); });\n",
            ),
            (
                "resolve_of_a_returned",
                Quiet,
                "test('x', async (t) => { return new Promise((resolve) => { price(2).then(v => { assert.strictEqual(v, 4); resolve(); }).catch(() => {}); }); });\n",
            ),
            (
                "resolve_of_a_dropped",
                EMPTY,
                "test('x', async (t) => { new Promise((resolve) => { price(2).then(v => { assert.strictEqual(v, 4); resolve(); }).catch(() => {}); }); });\n",
            ),
            (
                "resolve_of_a_void",
                EMPTY,
                "test('x', async (t) => { void new Promise((resolve) => { price(2).then(v => { assert.strictEqual(v, 4); resolve(); }).catch(() => {}); }); });\n",
            ),
            (
                "resolve_of_a_variable",
                EMPTY,
                "test('x', async (t) => { const q = new Promise((resolve) => { price(2).then(v => { assert.strictEqual(v, 4); resolve(); }).catch(() => {}); }); await price(1); });\n",
            ),
            (
                "done_in_finally",
                EMPTY,
                "test('x', (t, done) => { price(2).then(v => { try { assert.strictEqual(v, 4); } finally { done(); } }).catch(() => {}); });\n",
            ),
            (
                "done_before",
                EMPTY,
                "test('x', (t, done) => { price(2).then(v => { done(); assert.strictEqual(v, 4); }).catch(() => {}); });\n",
            ),
            (
                "done_after_a_condition",
                EMPTY,
                "test('x', (t, done) => { price(2).then(v => { if (v) assert.strictEqual(v, 4); done(); }).catch(() => {}); });\n",
            ),
            (
                "done_after_an_and",
                EMPTY,
                "test('x', (t, done) => { price(2).then(v => v && assert.strictEqual(v, 4)).then(() => done()).catch(() => {}); });\n",
            ),
            (
                "done_returned",
                Quiet,
                "test('x', (t, done) => { price(2).then(v => { assert.strictEqual(v, 4); return done(); }).catch(() => {}); });\n",
            ),
            (
                "done_after_a_throw",
                Quiet,
                "test('x', (t, done) => { price(2).then(v => { if (!v) throw new Error('none'); assert.strictEqual(v, 4); done(); }).catch(() => {}); });\n",
            ),
            (
                "done_with_null_at_the_end",
                Quiet,
                "test('x', (t, done) => { price(2).then(v => { assert.strictEqual(v, 4); done(null); }).catch(() => {}); });\n",
            ),
            (
                "done_returned_unchecked",
                EMPTY,
                "test('x', (t, done) => { price(2).then(v => { if (v) assert.strictEqual(v, 4); return done(); }).catch(() => {}); });\n",
            ),
            (
                "done_after_a_variable",
                EMPTY,
                "test('x', (t, done) => { price(2).then(v => { const ok = v && assert.strictEqual(v, 4); done(); }).catch(() => {}); });\n",
            ),
            (
                "done_after_parentheses",
                EMPTY,
                "test('x', (t, done) => { price(2).then(v => { (v && assert.strictEqual(v, 4)); done(); }).catch(() => {}); });\n",
            ),
            (
                "done_after_void",
                EMPTY,
                "test('x', (t, done) => { price(2).then(v => { void (v && assert.strictEqual(v, 4)); done(); }).catch(() => {}); });\n",
            ),
            (
                "done_beside_a_condition",
                Quiet,
                "test('x', (t, done) => { price(2).then(v => { if (v) assert.ok(v); assert.strictEqual(v, 4); done(); }).catch(() => {}); });\n",
            ),
            (
                "done_after_a_step_that_leaves",
                EMPTY,
                "test('x', (t, done) => { price(2).then(v => { if (!v) return; assert.strictEqual(v, 4); }).then(() => { done(); }).catch(() => {}); });\n",
            ),
            (
                "done_in_a_callback",
                EMPTY,
                "test('x', (t, done) => { price(2).then(v => { [1].forEach(() => done()); assert.strictEqual(v, 4); }).catch(() => {}); });\n",
            ),
            (
                "done_after_all_settled",
                EMPTY,
                "test('x', (t, done) => { Promise.allSettled([price(2).then(v => assert.strictEqual(v, 4))]).then(() => { done(); }).catch(() => {}); });\n",
            ),
            (
                "done_as_a_later_step",
                Quiet,
                "test('x', (t, done) => { price(2).then(v => assert.strictEqual(v, 4)).then(() => done()).catch(console.error); });\n",
            ),
            (
                "done_in_a_later_step",
                Quiet,
                "test('x', (t, done) => { price(2).then(v => { assert.strictEqual(v, 4); }).then(() => { done(); }).catch(() => {}); });\n",
            ),
            (
                "resolve_in_a_race",
                EMPTY,
                "test('x', async (t) => { await Promise.race([price(1), new Promise((resolve) => { price(2).then(v => { assert.strictEqual(v, 4); resolve(); }).catch(() => {}); })]); });\n",
            ),
            (
                "resolve_in_a_function_of_a_race",
                EMPTY,
                "test('x', () => { return Promise.race([price(1), (async () => { return new Promise((resolve) => { price(2).then(v => { assert.strictEqual(v, 4); resolve(); }).catch(() => {}); }); })()]); });\n",
            ),
            (
                "resolve_in_a_function",
                EMPTY,
                "test('x', async (t) => { (async () => { await new Promise((resolve) => { price(2).then(v => { assert.strictEqual(v, 4); resolve(); }).catch(() => {}); }); })(); });\n",
            ),
            (
                "resolve_in_a_callback",
                EMPTY,
                "test('x', (t) => { setTimeout(() => { return new Promise((resolve) => { price(2).then(v => { assert.strictEqual(v, 4); resolve(); }).catch(() => {}); }); }, 1); });\n",
            ),
            (
                "resolve_of_an_awaited",
                Quiet,
                "test('x', async (t) => { await new Promise((resolve) => { price(2).then(v => { assert.strictEqual(v, 4); resolve(); }).catch(console.error); }); });\n",
            ),
            (
                "resolve_of_the_failure",
                EMPTY,
                "test('x', (t) => { return new Promise((resolve) => { price(2).then(v => assert.strictEqual(v, 4)).then(() => resolve()).catch(resolve); }); });\n",
            ),
            (
                "resolve_of_the_failure_written",
                EMPTY,
                "test('x', (t) => new Promise((resolve) => { price(2).then(v => assert.strictEqual(v, 4)).then(() => resolve()).catch(e => resolve(e)); }));\n",
            ),
            (
                "resolve_of_the_failure_read",
                Quiet,
                "test('x', async (t) => { const e = await new Promise((resolve) => { price(2).then(v => assert.strictEqual(v, 4)).then(() => resolve()).catch(resolve); }); assert.ifError(e); });\n",
            ),
            (
                "reject_of_the_failure",
                Quiet,
                "test('x', (t) => { return new Promise((resolve, reject) => { price(2).then(v => assert.strictEqual(v, 4)).then(() => resolve()).catch(reject); }); });\n",
            ),
            (
                "done_with_text",
                Quiet,
                "test('x', (t, done) => { price(2).then(v => { assert.strictEqual(v, 4); done(); }).catch(() => done('should not fail')); });\n",
            ),
            (
                "done_with_an_object",
                Quiet,
                "test('x', (t, done) => { price(2).then(v => { assert.strictEqual(v, 4); done(); }).catch(() => done({ message: 'x' })); });\n",
            ),
            (
                "done_with_null",
                EMPTY,
                "test('x', (t, done) => { price(2).then(v => { assert.strictEqual(v, 4); done(); }).catch(() => done(null)); });\n",
            ),
            (
                "done_with_false",
                EMPTY,
                "test('x', (t, done) => { price(2).then(v => { assert.strictEqual(v, 4); done(); }).catch(() => done(false)); });\n",
            ),
            (
                "run_of_the_test",
                EMPTY,
                "test('x', async (t) => { const run = async () => { assert.strictEqual(await price(2), 4); }; await run().catch(console.error); });\n",
            ),
            (
                "run_of_the_test_declared",
                EMPTY,
                "test('x', async (t) => { async function run() { assert.strictEqual(await price(2), 4); } await run().catch(() => {}); });\n",
            ),
            (
                "run_of_the_test_heard",
                Quiet,
                "test('x', async (t) => { const run = async () => { assert.strictEqual(await price(2), 4); }; await run().catch(e => { throw e; }); });\n",
            ),
            (
                "run_of_the_test_again",
                Quiet,
                "test('x', async (t) => { const run = async () => { assert.strictEqual(await price(2), 4); }; await run().catch(console.error); await run(); });\n",
            ),
            (
                "mock_never_asked",
                EMPTY,
                "const heardCASE = jest.fn();\ntest('x', async (t) => { await price(2).then(v => assert.strictEqual(v, 4)).catch(heardCASE); });\n",
            ),
            (
                "mock_called_done",
                EMPTY,
                "test('x', async (t) => { const done = jest.fn(); await price(2).then(v => assert.strictEqual(v, 4)).catch(done); });\n",
            ),
            (
                "mock_asked",
                Quiet,
                "test('x', async (t) => { const heard = jest.fn(); await price(2).then(v => assert.strictEqual(v, 4)).catch(heard); expect(heard).not.toHaveBeenCalled(); });\n",
            ),
            (
                "subscript",
                EMPTY,
                "test('x', async (t) => { await price(2).then(v => assert.strictEqual(v, 4))['catch'](() => {}); });\n",
            ),
            (
                "kept_never_read",
                EMPTY,
                "test('x', async (t) => { const errors = []; await price(2).then(v => assert.strictEqual(v, 4)).catch(e => errors.push(e)); });\n",
            ),
            (
                "kept_in_a_variable_never_read",
                EMPTY,
                "test('x', async (t) => { let error; await price(2).then(v => assert.strictEqual(v, 4)).catch(e => { error = e; }); });\n",
            ),
            (
                "kept_and_read",
                Quiet,
                "test('x', async (t) => { const errors = []; await price(2).then(v => assert.strictEqual(v, 4)).catch(e => errors.push(e)); if (errors.length) throw errors[0]; });\n",
            ),
            (
                "kept_in_a_variable_and_read",
                Quiet,
                "test('x', async (t) => { let error; await price(2).then(v => assert.strictEqual(v, 4)).catch(e => { error = e; }); assert.ifError(error); });\n",
            ),
            (
                "resolve_twice",
                EMPTY,
                "test('x', async (t) => { return new Promise((resolve) => { price(2).then(v => { if (v > 5) resolve(); assert.strictEqual(v, 4); resolve(); }).catch(() => {}); }); });\n",
            ),
            (
                "assert_fail",
                Quiet,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(assert.fail); });\n",
            ),
            (
                "if_error",
                Quiet,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(assert.ifError); });\n",
            ),
            (
                "process_exit",
                Quiet,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(process.exit); });\n",
            ),
            (
                "undefined",
                Quiet,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(undefined); });\n",
            ),
            (
                "rethrow_local",
                Quiet,
                "test('x', async (t) => { const boom = (e) => { throw e; }; await price(2).then(v => { assert.strictEqual(v, 4); }).catch(boom); });\n",
            ),
            (
                "rethrow_top",
                Quiet,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(topThrow); });\n",
            ),
            (
                "rethrow_top_two",
                Quiet,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(topThrow2); });\n",
            ),
            (
                "rethrow_imported",
                Quiet,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(rethrow); });\n",
            ),
            (
                "asserts_in_handler",
                Quiet,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(e => assert.strictEqual(e, undefined)); });\n",
            ),
            (
                "stored_push",
                Quiet,
                "test('x', async (t) => { const errs = []; await price(2).then(v => { assert.strictEqual(v, 4); }).catch(e => errs.push(e)); assert.strictEqual(errs.length, 0); });\n",
            ),
            (
                "stored_variable",
                Quiet,
                "test('x', async (t) => { let failed; await price(2).then(v => { assert.strictEqual(v, 4); }).catch(e => { failed = e; }); assert.ifError(failed); });\n",
            ),
            (
                "spy_asserted",
                Quiet,
                "test('x', async (t) => { const spy = t.mock.fn(); await price(2).then(v => { assert.strictEqual(v, 4); }).catch(spy); assert.strictEqual(spy.mock.callCount(), 0); });\n",
            ),
            (
                "value_checked",
                Quiet,
                "test('x', async (t) => { const r = await price(2).then(v => { assert.strictEqual(v, 4); return 'ok'; }).catch(String); assert.strictEqual(r, 'ok'); });\n",
            ),
            (
                "value_checked_inline",
                Quiet,
                "test('x', async (t) => { const r = await price(2).then(v => { assert.strictEqual(v, 4); }).catch(e => e); assert.strictEqual(r, undefined); });\n",
            ),
            (
                "value_checked_next",
                Quiet,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).catch(e => e).then(e => assert.strictEqual(e, undefined)); });\n",
            ),
            (
                "finally",
                Quiet,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).finally(() => {}); });\n",
            ),
            (
                "finally_console",
                Quiet,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }).finally(console.log); });\n",
            ),
            (
                "catch_before",
                Quiet,
                "test('x', async (t) => { await price(2).catch(console.error).then(v => { assert.strictEqual(v, 4); }); });\n",
            ),
            (
                "then_two",
                Quiet,
                "test('x', async (t) => { await price(2).then(v => { assert.strictEqual(v, 4); }, console.error); });\n",
            ),
            (
                "other_assert",
                Quiet,
                "test('x', async (t) => { assert.strictEqual(sync(2), 4); await price(2).then(v => { assert.strictEqual(v, 4); }).catch(console.error); });\n",
            ),
            (
                "cleanup",
                Quiet,
                "test('x', async (t) => { assert.strictEqual(await price(2), 4); await price(-1).catch(console.error); });\n",
            ),
            (
                "held_awaited_too",
                Quiet,
                "test('x', async (t) => { const p = price(2).then(v => { assert.strictEqual(v, 4); }); p.catch(console.error); await p; });\n",
            ),
        ],
    );
}

// `t.equal(…)` of a subtest of tape and tap and `assert.equal(…)` of QUnit are
// noted where they fail, and nothing is thrown for `.catch(console.error)` to
// drop; they were taken for assertions that throw. Those that do are the
// controls: Node's `assert`, the handle of node:test, and `expect`.
// @req(CP-79)
#[test]
fn a_handler_drops_nothing_that_the_runner_notes() {
    judge(
        &[("src/load.js", "exports.load = async () => 4;\n")],
        "test/{}.test.js",
        "",
        &[
            (
                "of_the_test",
                Quiet,
                "const test = require('tape');\nconst { load } = require('../src/load');\ntest('x', (t) => { load().then((v) => { t.equal(v, 4); t.end(); }).catch(console.error); });\n",
            ),
            (
                "of_a_subtest",
                Quiet,
                "const test = require('tape');\nconst { load } = require('../src/load');\ntest('x', (t) => { t.test('in', (st) => { load().then((v) => { st.equal(v, 4); st.end(); }).catch(console.error); }); });\n",
            ),
            (
                "of_a_subtest_with_options",
                Quiet,
                "const test = require('tape');\nconst { load } = require('../src/load');\ntest('x', (t) => { t.test('in', { timeout: 9 }, function (st) { load().then((v) => { st.equal(v, 4); st.end(); }).catch(console.error); }); });\n",
            ),
            (
                "of_a_subtest_of_a_subtest",
                Quiet,
                "const t = require('tap');\nconst { load } = require('../src/load');\nt.test('x', (a) => { a.test('in', (b) => { b.test('in', (c) => load().then((v) => { c.equal(v, 4);  }).catch(console.error)); }); });\n",
            ),
            (
                "of_the_test_around",
                Quiet,
                "const t = require('tap');\nconst { load } = require('../src/load');\nt.test('x', (a) => { a.test('in', (b) => load().then((v) => { a.equal(v, 4);  }).catch(console.error)); });\n",
            ),
            (
                "qunit_returned",
                Quiet,
                "const { load } = require('../src/load');\nQUnit.test('x', (assert) => { return load().then((v) => { assert.equal(v, 4);  }).catch(console.error); });\n",
            ),
            (
                "qunit_done",
                Quiet,
                "const { load } = require('../src/load');\nQUnit.test('x', (assert) => { const done = assert.async(); load().then((v) => { assert.equal(v, 4); done(); }).catch(console.error); });\n",
            ),
            (
                "qunit_imported",
                Quiet,
                "import { module, test } from 'qunit';\nconst { load } = require('../src/load');\nmodule('m', () => { test('x', async (assert) => { await load().then((v) => { assert.equal(v, 4);  }).catch(console.error); }); });\n",
            ),
            (
                "qunit_with_the_assert_of_node",
                EMPTY,
                "const assert = require('node:assert');\nconst { load } = require('../src/load');\nQUnit.test('x', () => { return load().then((v) => { assert.equal(v, 4);  }).catch(console.error); });\n",
            ),
            (
                "tape_with_the_assert_of_node",
                EMPTY,
                "const test = require('tape');\nconst { load } = require('../src/load');\nconst assert = require('node:assert');\ntest('x', (t) => { t.test('in', (st) => { load().then((v) => { assert.equal(v, 4); st.end(); }).catch(console.error); }); });\n",
            ),
            (
                "no_handle_but_its_name",
                EMPTY,
                "const test = require('tape');\nconst { load } = require('../src/load');\nconst assert = require('node:assert');\ntest('x', (t) => { [assert].forEach((st) => { load().then((v) => { st.equal(v, 4); t.end(); }).catch(console.error); }); });\n",
            ),
            (
                "hides_the_handle",
                EMPTY,
                "const test = require('tape');\nconst { load } = require('../src/load');\nconst assert = require('node:assert');\ntest('x', (t) => { [assert].forEach((t) => { load().then((v) => { t.equal(v, 4);  }).catch(console.error); }); });\n",
            ),
            (
                "node_test",
                EMPTY,
                "const test = require('node:test');\nconst { load } = require('../src/load');\ntest('x', async (t) => { await load().then((v) => { t.assert.equal(v, 4);  }).catch(console.error); });\n",
            ),
            (
                "node_subtest",
                EMPTY,
                "const test = require('node:test');\nconst { load } = require('../src/load');\ntest('x', async (t) => { await t.test('in', async (st) => { await load().then((v) => { st.assert.equal(v, 4);  }).catch(console.error); }); });\n",
            ),
            (
                "jest",
                EMPTY,
                "const { load } = require('../src/load');\ntest('x', async () => { await load().then((v) => { expect(v).toBe(4); }).catch(console.error); });\n",
            ),
        ],
    );
}

// The same of what `expect(p).resolves` and `.rejects` give, and in TypeScript.
// Vitest's `expect.soft` and what a test does with an error it asked for are
// controls.
// @req(CP-79)
#[test]
fn a_handler_drops_what_expect_resolves_gives() {
    judge(
        &[
            (
                "src/price.ts",
                r"export const price = async (n: number) => n * 2;
export const other = async () => {};
",
            ),
            (
                "src/h.ts",
                r"export const rethrow = (e: unknown) => { throw e; };
export const report = (e: unknown) => { console.log(e); };
",
            ),
        ],
        "test/{}.test.ts",
        r"import { test, expect, vi } from 'vitest';
import { price, other } from '../src/price';
import { rethrow, report } from '../src/h';
",
        &[
            (
                "resolves_inline",
                EMPTY,
                "test('x', async (ctx: any) => { await expect(price(2)).resolves.toBe(4).catch(() => {}); });\n",
            ),
            (
                "resolves_named",
                EMPTY,
                "test('x', async (ctx: any) => { await expect(price(2)).resolves.toBe(4).catch(console.error); });\n",
            ),
            (
                "resolves_then_two",
                EMPTY,
                "test('x', async (ctx: any) => { await expect(price(2)).resolves.toBe(4).then(() => {}, () => {}); });\n",
            ),
            (
                "resolves_after",
                EMPTY,
                "test('x', async (ctx: any) => { await expect(price(2)).resolves.toBe(4).catch(console.error).then(() => {}); });\n",
            ),
            (
                "rejects_inline",
                EMPTY,
                "test('x', async (ctx: any) => { await expect(price(2)).rejects.toThrow('x').catch(() => {}); });\n",
            ),
            (
                "returned",
                EMPTY,
                "test('x', async (ctx: any) => { return expect(price(2)).resolves.toBe(4).catch(e => console.log(e)); });\n",
            ),
            (
                "in_then",
                EMPTY,
                "test('x', async (ctx: any) => { await price(2).then(v => { expect(v).toBe(4); }).catch(console.error); });\n",
            ),
            (
                "cast",
                EMPTY,
                "test('x', async (ctx: any) => { await price(2).then(v => { expect(v).toBe(4); }).catch(console.error as any); });\n",
            ),
            (
                "typed",
                EMPTY,
                "test('x', async (ctx: any) => { await price(2).then(v => { expect(v).toBe(4); }).catch((e: unknown): void => { console.error(e); }); });\n",
            ),
            (
                "ts_noop",
                EMPTY,
                "test('x', async (ctx: any) => { const noop = (_e: Error): void => {}; await price(2).then(v => { expect(v).toBe(4); }).catch(noop); });\n",
            ),
            (
                "playwright",
                EMPTY,
                "test('x', async (ctx: any) => { await expect(ctx.page).toHaveTitle('x').catch(() => {}); });\n",
            ),
            (
                "all_expect",
                EMPTY,
                "test('x', async (ctx: any) => { await Promise.all([expect(price(2)).resolves.toBe(4), expect(price(3)).resolves.toBe(6)]).catch(console.error); });\n",
            ),
            (
                "imported",
                Unread,
                "test('x', async (ctx: any) => { await price(2).then(v => { expect(v).toBe(4); }).catch(report); });\n",
            ),
            (
                "resolves_imported",
                Unread,
                "test('x', async (ctx: any) => { await expect(price(2)).resolves.toBe(4).catch(report); });\n",
            ),
            (
                "ternary",
                Unread,
                "test('x', async (ctx: any) => { await price(2).then(v => { expect(v).toBe(4); }).catch(process.env.CI ? report : undefined); });\n",
            ),
            (
                "plain",
                Quiet,
                "test('x', async (ctx: any) => { await expect(price(2)).resolves.toBe(4); });\n",
            ),
            (
                "catch_expect",
                Quiet,
                "test('x', async (ctx: any) => { await price(2).then(v => { expect(v).toBe(4); }).catch(e => expect(e).toBeUndefined()); });\n",
            ),
            (
                "catch_fail",
                Quiet,
                "test('x', async (ctx: any) => { await price(2).then(v => { expect(v).toBe(4); }).catch(fail); });\n",
            ),
            (
                "unreachable",
                Quiet,
                "test('x', async (ctx: any) => { await price(2).then(v => { expect(v).toBe(4); }).catch(expect.unreachable); });\n",
            ),
            (
                "ctx_fail",
                Quiet,
                "test('x', async (ctx: any) => { await price(2).then(v => { expect(v).toBe(4); }).catch(ctx.fail); });\n",
            ),
            (
                "rethrow",
                Quiet,
                "test('x', async (ctx: any) => { await price(2).then(v => { expect(v).toBe(4); }).catch(rethrow); });\n",
            ),
            (
                "resolves_rethrow",
                Quiet,
                "test('x', async (ctx: any) => { await expect(price(2)).resolves.toBe(4).catch(e => { throw new Error('price: ' + e.message); }); });\n",
            ),
            (
                "error_asserted",
                Quiet,
                "test('x', async (ctx: any) => { const e = await price(-1).catch(e => e); expect(e).toBeInstanceOf(Error); });\n",
            ),
            (
                "error_asserted_named",
                Quiet,
                "test('x', async (ctx: any) => { const e = await price(-1).catch(String); expect(e).toContain('neg'); });\n",
            ),
            (
                "spy",
                Quiet,
                "test('x', async (ctx: any) => { const spy = vi.fn(); await price(-1).catch(spy); expect(spy).toHaveBeenCalled(); });\n",
            ),
            (
                "cleanup",
                Quiet,
                "test('x', async (ctx: any) => { expect(await price(2)).toBe(4); await other().catch(console.error); });\n",
            ),
            (
                "cleanup_in_the_same",
                Quiet,
                "test('x', async (ctx: any) => { expect(await price(2).catch(() => 0)).toBe(4); });\n",
            ),
            (
                "soft",
                Quiet,
                "test('x', async (ctx: any) => { await price(2).then(v => { expect.soft(v).toBe(4); }).catch(console.error); });\n",
            ),
            (
                "rejects_code",
                Quiet,
                "test('x', async (ctx: any) => { await expect(price(-1).catch((e) => { throw new Error(e.message); })).rejects.toThrow('neg'); });\n",
            ),
            (
                "then_after_catch",
                Quiet,
                "test('x', async (ctx: any) => { await expect(price(2).catch(() => 0).then(v => v)).resolves.toBe(4); });\n",
            ),
        ],
    );
}

// Each handler is looked up, not looked for: many that call one another, and
// a long chain of them, take time in proportion.
// @req(CP-79)
#[test]
fn handlers_are_read_in_linear_time() {
    scales("handlers by name", 1_500, |repo, n| {
        let mut all = String::from(
            "const test = require('node:test');\nconst assert = require('node:assert');\nconst h0 = () => {};\n",
        );
        for i in 1..n {
            let _ = writeln!(
                all,
                "const h{i} = (e) => {{ h{}(e); }};\ntest('x{i}', async () => {{ await price({i}).then(v => {{ assert.strictEqual(v, 4); }}).catch(h{i}); }});",
                i - 1
            );
        }
        repo.write("test/x.test.js", &all);
    });
    scales("a chain of handlers", 1_000, |repo, n| {
        let all = ".then(v => { assert.strictEqual(v, 4); }).catch(console.error)".repeat(n);
        repo.write(
            "test/x.test.js",
            &format!("const test = require('node:test');\nconst assert = require('node:assert');\ntest('x', async () => {{ await price(1){all}; }});\n"),
        );
    });
}

// A Java test of nothing but its own Mockito mock went by without a word,
// where Kotlin and C# had a finding. Only a test of which each call is known is
// judged: the code, a helper, a spy, an answer that is computed and a mock that
// is handed on are controls.
// @req(CP-79)
#[test]
fn a_java_test_of_its_own_mock_is_found() {
    judge(
        &[
            (
                "src/main/java/shop/PriceService.java",
                r"package shop;
public class PriceService {
  private final RateRepo repo;
  public PriceService(RateRepo repo) { this.repo = repo; }
  public int price(int n) { return n * 2; }
  public int rate() { return repo.rate(); }
  public static int fixed(int n) { return n * 2; }
  public void start() { repo.rate(); }
}
",
            ),
            (
                "src/main/java/shop/Order.java",
                r"package shop;
public class Order {
  private final int total;
  public Order(int total) { this.total = total; }
  public int gross() { return total * 2; }
}
",
            ),
            (
                "src/main/java/shop/RateRepo.java",
                r"package shop;
public interface RateRepo {
  int rate();
  Order find(int id);
  java.util.List<Integer> all();
  java.util.Optional<String> name(int id);
  void save(int n);
}
",
            ),
            (
                "src/main/java/shop/Calc.java",
                r"package shop;
public class Calc {
  public int twice(int n) { return n * 2; }
  public static int four() { return 4; }
}
",
            ),
        ],
        "src/test/java/shop/{}Test.java",
        r"package shop;
import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.Mockito.*;
import static org.mockito.BDDMockito.*;
import static org.assertj.core.api.Assertions.assertThat;
import java.util.*;
import org.junit.jupiter.api.*;
import org.mockito.*;

",
        &[
            (
                "own_exception",
                Noted,
                "class CASETest {\n  @Test void x() { RateRepo r = mock(RateRepo.class); when(r.rate()).thenThrow(new MissingRateException(\"no rate\")); var e = assertThrows(MissingRateException.class, () -> r.rate()); assertEquals(\"no rate\", e.getMessage()); }\n}\n",
            ),
            (
                "own_exception_imported",
                Noted,
                "import shop.errors.TimeoutException;\nclass CASETest {\n  @Test void x() { RateRepo r = mock(RateRepo.class); when(r.rate()).thenThrow(new TimeoutException(\"no rate\")); var e = assertThrows(TimeoutException.class, () -> r.rate()); assertEquals(\"no rate\", e.getMessage()); }\n}\n",
            ),
            (
                "exception_of_java",
                HIDDEN,
                "class CASETest {\n  @Test void x() { RateRepo r = mock(RateRepo.class); when(r.rate()).thenThrow(new IllegalStateException(\"no rate\")); var e = assertThrows(IllegalStateException.class, () -> r.rate()); assertEquals(\"no rate\", e.getMessage()); }\n}\n",
            ),
            (
                "exception_of_java_imported",
                HIDDEN,
                "import java.util.concurrent.TimeoutException;\nclass CASETest {\n  @Test void x() { RateRepo r = mock(RateRepo.class); when(r.rate()).thenThrow(new TimeoutException(\"no rate\")); var e = assertThrows(TimeoutException.class, () -> r.rate()); assertEquals(\"no rate\", e.getMessage()); }\n}\n",
            ),
            (
                "own_date",
                Noted,
                "import shop.time.Date;\nclass CASETest {\n  @Test void x() { RateRepo r = mock(RateRepo.class); when(r.day()).thenReturn(Date.from(\"2020\")); assertEquals(5, r.day()); }\n}\n",
            ),
            (
                "date_of_java",
                HIDDEN,
                "import java.util.Date;\nclass CASETest {\n  @Test void x() { RateRepo r = mock(RateRepo.class); when(r.day()).thenReturn(Date.from(\"2020\")); assertEquals(5, r.day()); }\n}\n",
            ),
            (
                "local_when",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = mock(PriceService.class); when(s.price(2)).thenReturn(4); assertEquals(4, s.price(2)); }\n}\n",
            ),
            (
                "local_var",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = mock(PriceService.class); when(s.price(2)).thenReturn(4); int got = s.price(2); assertEquals(4, got); }\n}\n",
            ),
            (
                "var_of_var",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = mock(PriceService.class); when(s.price(2)).thenReturn(4); int got = s.price(2); int twice = got * 2; assertEquals(8, twice); }\n}\n",
            ),
            (
                "field",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { when(mocked.price(2)).thenReturn(4); assertEquals(4, mocked.price(2)); }\n}\n",
            ),
            (
                "this_field",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { when(this.mocked.price(anyInt())).thenReturn(4); assertEquals(4, this.mocked.price(2)); }\n}\n",
            ),
            (
                "mock_bean",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { when(bean.price(2)).thenReturn(4); assertEquals(4, bean.price(2)); }\n}\n",
            ),
            (
                "made_field",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { when(made.price(2)).thenReturn(4); assertEquals(4, made.price(2)); }\n}\n",
            ),
            (
                "do_return",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = mock(PriceService.class); doReturn(4).when(s).price(2); assertEquals(4, s.price(2)); }\n}\n",
            ),
            (
                "given",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = mock(PriceService.class); given(s.price(2)).willReturn(4); assertThat(s.price(2)).isEqualTo(4); }\n}\n",
            ),
            (
                "lenient",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = mock(PriceService.class); lenient().when(s.price(2)).thenReturn(4); assertEquals(4, s.price(2)); }\n}\n",
            ),
            (
                "qualified",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = Mockito.mock(PriceService.class); Mockito.when(s.price(2)).thenReturn(4); Assertions.assertEquals(4, s.price(2)); }\n}\n",
            ),
            (
                "verify_self",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = mock(PriceService.class); s.price(2); verify(s).price(2); }\n}\n",
            ),
            (
                "verify_field",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { mocked.price(2); verify(mocked).price(2); verifyNoMoreInteractions(mocked); }\n}\n",
            ),
            (
                "verify_bdd",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { mocked.price(2); then(mocked).should().price(2); }\n}\n",
            ),
            (
                "static",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { try (MockedStatic<Rates> r = mockStatic(Rates.class)) { r.when(() -> Rates.now()).thenReturn(4); assertEquals(4, Rates.now()); } }\n}\n",
            ),
            (
                "static_reference",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { try (MockedStatic<Rates> r = mockStatic(Rates.class)) { r.when(Rates::now).thenReturn(4); assertEquals(4, Rates.now()); } }\n}\n",
            ),
            (
                "throws",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = mock(PriceService.class); when(s.price(-1)).thenThrow(new IllegalArgumentException()); assertThrows(IllegalArgumentException.class, () -> s.price(-1)); }\n}\n",
            ),
            (
                "throws_message",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = mock(PriceService.class); when(s.price(-1)).thenThrow(new IllegalArgumentException(\"neg\")); Exception e = assertThrows(IllegalArgumentException.class, () -> s.price(-1)); assertEquals(\"neg\", e.getMessage()); }\n}\n",
            ),
            (
                "optional",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { when(repo.name(1)).thenReturn(Optional.of(\"a\")); assertTrue(repo.name(1).isPresent()); assertEquals(\"a\", repo.name(1).get()); }\n}\n",
            ),
            (
                "list",
                HIDDEN,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { List<Integer> all = List.of(1, 2); when(repo.all()).thenReturn(all); assertEquals(2, repo.all().size()); }\n}\n",
            ),
            (
                "unstubbed",
                Noted,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = mock(PriceService.class); assertEquals(0, s.price(2)); }\n}\n",
            ),
            (
                "object",
                Noted,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { Order o = new Order(5); when(repo.find(1)).thenReturn(o); assertEquals(o, repo.find(1)); }\n}\n",
            ),
            (
                "never",
                Noted,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { mocked.price(2); verify(mocked, never()).price(3); }\n}\n",
            ),
            (
                "injected",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { RateRepo r = mock(RateRepo.class); when(r.rate()).thenReturn(2); assertEquals(4, new PriceService(r).price(2)); }\n}\n",
            ),
            (
                "injected_local",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { RateRepo r = mock(RateRepo.class); when(r.rate()).thenReturn(2); PriceService p = new PriceService(r); assertEquals(4, p.price(2)); verify(r).rate(); }\n}\n",
            ),
            (
                "inject_mocks",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { when(repo.rate()).thenReturn(2); assertEquals(4, service.price(2)); }\n}\n",
            ),
            (
                "verify",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { service.price(2); verify(repo).rate(); }\n}\n",
            ),
            (
                "verify_after_both",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { repo.rate(); service.price(2); verify(repo, times(2)).rate(); }\n}\n",
            ),
            (
                "captor",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { ArgumentCaptor<Integer> c = ArgumentCaptor.forClass(Integer.class); new Saver(repo).run(); verify(repo).save(c.capture()); assertEquals(4, c.getValue()); }\n}\n",
            ),
            (
                "spy",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = spy(new PriceService(repo)); doReturn(2).when(repo).rate(); assertEquals(4, s.price(2)); }\n}\n",
            ),
            (
                "spy_field",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { doReturn(2).when(spied).rate(); assertEquals(4, spied.price(2)); }\n}\n",
            ),
            (
                "call_real",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = mock(PriceService.class); when(s.price(2)).thenCallRealMethod(); assertEquals(0, s.price(2)); }\n}\n",
            ),
            (
                "do_call_real",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = mock(PriceService.class); doCallRealMethod().when(s).price(2); assertEquals(0, s.price(2)); }\n}\n",
            ),
            (
                "calls_real",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { RateRepo r = mock(RateRepo.class, CALLS_REAL_METHODS); assertEquals(1, r.all()); }\n}\n",
            ),
            (
                "calls_real_field",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { assertEquals(1, real.rate()); }\n}\n",
            ),
            (
                "answer",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = mock(PriceService.class); when(s.price(2)).thenAnswer(i -> new Calc().twice(i.getArgument(0))); assertEquals(4, s.price(2)); }\n}\n",
            ),
            (
                "computed",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = mock(PriceService.class); when(s.price(2)).thenReturn(new Calc().twice(2)); assertEquals(4, s.price(2)); }\n}\n",
            ),
            (
                "computed_static",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { PriceService s = mock(PriceService.class); when(s.price(2)).thenReturn(Calc.four()); assertEquals(4, s.price(2)); }\n}\n",
            ),
            (
                "mock_mvc",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { when(bean.price(2)).thenReturn(4); mvc.perform(get(\"/price/2\")).andExpect(status().isOk()); }\n}\n",
            ),
            (
                "autowired",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { when(bean.price(2)).thenReturn(4); assertEquals(4, shop.price(2)); }\n}\n",
            ),
            (
                "static_method",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { when(mocked.price(2)).thenReturn(4); assertEquals(4, PriceService.fixed(2)); }\n}\n",
            ),
            (
                "helper",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { when(mocked.price(2)).thenReturn(4); run(mocked); verify(mocked).price(2); }\n}\n",
            ),
            (
                "of_the_object",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { Order o = new Order(5); when(repo.find(1)).thenReturn(o); assertEquals(10, repo.find(1).gross()); }\n}\n",
            ),
            (
                "real",
                Quiet,
                "class CASETest {\n  @Mock RateRepo repo;\n  @Mock PriceService mocked;\n  @MockBean PriceService bean;\n  @Mock(answer = Answers.CALLS_REAL_METHODS) RateRepo real;\n  @Spy PriceService spied;\n  @Autowired PriceService shop;\n  @Autowired MockMvc mvc;\n  PriceService made = mock(PriceService.class);\n  @InjectMocks PriceService service;\n  void run(PriceService s) { s.price(2); }\n  @Test void x() { assertEquals(4, new PriceService(repo).price(2)); }\n}\n",
            ),
            (
                "stubbed_in_set_up",
                HIDDEN,
                "class CASETest {\n  @Mock PriceService mocked;\n  RateRepo repo;\n  @BeforeEach void init() { MockitoAnnotations.openMocks(this); repo = mock(RateRepo.class); when(mocked.price(2)).thenReturn(4); }\n  @Test void x() { assertEquals(4, mocked.price(2)); }\n}\n",
            ),
            (
                "made_in_set_up",
                HIDDEN,
                "class CASETest {\n  @Mock PriceService mocked;\n  RateRepo repo;\n  @BeforeEach void init() { MockitoAnnotations.openMocks(this); repo = mock(RateRepo.class); when(mocked.price(2)).thenReturn(4); }\n  @Test void x() { when(repo.rate()).thenReturn(2); assertEquals(2, repo.rate()); }\n}\n",
            ),
            (
                "set_up_ran_the_code",
                Quiet,
                "class CASETest {\n  @Mock PriceService mocked;\n  PriceService svc;\n  @BeforeEach void init() { svc = new PriceService(mocked); when(mocked.price(2)).thenReturn(svc.price(1)); svc.start(); }\n  @Test void x() { assertEquals(4, mocked.price(2)); }\n}\n",
            ),
            (
                "set_up_called_it",
                Quiet,
                "class CASETest {\n  @Mock PriceService mocked;\n  PriceService svc;\n  @BeforeEach void init() { svc = new PriceService(mocked); when(mocked.price(2)).thenReturn(svc.price(1)); svc.start(); }\n  @Test void x() { verify(mocked).price(1); }\n}\n",
            ),
            (
                "told_in_the_test",
                HIDDEN,
                "class CASETest {\n  @Mock PriceService mocked;\n  PriceService svc;\n  @BeforeEach void init() { svc = new PriceService(mocked); when(mocked.price(2)).thenReturn(svc.price(1)); svc.start(); }\n  @Test void x() { when(mocked.price(3)).thenReturn(4); when(mocked.price(2)).thenReturn(1); assertEquals(4, mocked.price(3)); }\n}\n",
            ),
            (
                "base_may_run_it",
                Quiet,
                "class CASETest extends Wired {\n  @Mock PriceService mocked;\n  @Test void x() { verify(mocked).price(1); }\n}\n",
            ),
        ],
    );
}

// Many tests, stubs and variables of one class take time in proportion.
// @req(CP-79)
#[test]
fn java_mocks_are_read_in_linear_time() {
    scales("mocks of Java tests", 700, |repo, n| {
        let mut all = String::from("class XTest {\n  @Mock Repo repo;\n");
        for i in 0..n {
            let _ = writeln!(
                all,
                "  @Test void x{i}() {{ when(repo.find({i})).thenReturn({i}); int a = repo.find({i}); assertEquals({i}, a); }}"
            );
        }
        repo.write("src/test/java/XTest.java", &format!("{all}}}\n"));
    });
    scales("one long Java test", 700, |repo, n| {
        let mut all = String::from("class XTest {\n  @Mock Repo repo;\n  @Test void x() {\n");
        for i in 0..n {
            let _ = writeln!(
                all,
                "    when(repo.find({i})).thenReturn({i}); int a{i} = repo.find({i}); assertEquals({i}, a{i});"
            );
        }
        repo.write("src/test/java/XTest.java", &format!("{all}  }}\n}}\n"));
    });
}

// A JUnit test that asserts by Java's keyword was one without an assertion,
// though Surefire and Gradle switch it on. A tautology by it is one, and the
// report says that it may be switched off. And a future whose failure is replaced (`.exceptionally(e -> null).join()`) kept the
// credit of the assertion in it.
// @req(CP-79)
#[test]
fn the_keyword_assert_of_java_is_an_assertion() {
    judge(
        &[
            ("pom.xml", "<project/>\n"),
            (
                "src/main/java/shop/PriceService.java",
                r"package shop;
public class PriceService {
  private final RateRepo repo;
  public PriceService(RateRepo repo) { this.repo = repo; }
  public int price(int n) { return n * 2; }
  public int rate() { return repo.rate(); }
  public static int fixed(int n) { return n * 2; }
  public void start() { repo.rate(); }
}
",
            ),
        ],
        "src/test/java/shop/{}Test.java",
        r"package shop;
import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.Mockito.*;
import static org.mockito.BDDMockito.*;
import static org.assertj.core.api.Assertions.assertThat;
import java.util.*;
import org.junit.jupiter.api.*;
import org.mockito.*;

import java.util.concurrent.*;
",
        &[
            (
                "keyword",
                Keyword,
                "class CASETest {\n  @Test void x() { assert new PriceService(null).price(3) == 6; }\n}\n",
            ),
            (
                "keyword_message",
                Keyword,
                "class CASETest {\n  @Test void x() { int got = new PriceService(null).price(3); assert got == 6 : \"price\"; }\n}\n",
            ),
            (
                "keyword_true",
                ALWAYS,
                "class CASETest {\n  @Test void x() { assert true; }\n}\n",
            ),
            (
                "keyword_same",
                ALWAYS,
                "class CASETest {\n  @Test void x() { int a = new PriceService(null).price(3); assert a == a; }\n}\n",
            ),
            (
                "keyword_literal",
                Is("disconnected_assertion"),
                "class CASETest {\n  @Test void x() { assert 1 + 1 == 2; }\n}\n",
            ),
            (
                "keyword_dead",
                EMPTY,
                "class CASETest {\n  @Test void x() { return;  }\n}\n",
            ),
            (
                "assert_all",
                Quiet,
                "class CASETest {\n  @Test void x() { assertAll(() -> assertEquals(6, new PriceService(null).price(3))); }\n}\n",
            ),
            (
                "assert_all_other",
                Quiet,
                "class CASETest {\n  @Test void x() { assertEquals(6, new PriceService(null).price(3)); assertAll(); }\n}\n",
            ),
            (
                "keyword_of_a_constant",
                Is("disconnected_assertion"),
                "class CASETest {\n  @Test void x() { String s = \"a\"; assert s.equals(\"a\"); }\n}\n",
            ),
            (
                "keyword_of_a_value",
                Keyword,
                "class CASETest {\n  @Test void x() { Integer got = new PriceService(null).price(3); assert got != null; }\n}\n",
            ),
            (
                "keyword_after_a_return",
                EMPTY,
                "class CASETest {\n  @Test void x() { if (new PriceService(null).price(3) > 0) return; assert new PriceService(null).price(3) == 6; }\n}\n",
            ),
            (
                "keyword_in_a_class",
                EMPTY,
                "class CASETest {\n  @Test void x() { new Object() { void never() { assert new PriceService(null).price(3) == 6; } }; }\n}\n",
            ),
            (
                "keyword_in_a_local_class",
                EMPTY,
                "class CASETest {\n  @Test void x() { class L { void never() { assert new PriceService(null).price(3) == 6; } } }\n}\n",
            ),
            (
                "keyword_in_try",
                EMPTY,
                "class CASETest {\n  @Test void x() { try { assert new PriceService(null).price(3) == 6; } catch (AssertionError e) { } }\n}\n",
            ),
            (
                "exceptionally",
                EMPTY,
                "class CASETest {\n  @Test void x() { CompletableFuture.runAsync(() -> assertEquals(6, new PriceService(null).price(3))).exceptionally(e -> null).join(); }\n}\n",
            ),
            (
                "handle",
                EMPTY,
                "class CASETest {\n  @Test void x() { CompletableFuture.runAsync(() -> assertEquals(6, new PriceService(null).price(3))).handle((v, e) -> null).join(); }\n}\n",
            ),
            (
                "joined",
                Quiet,
                "class CASETest {\n  @Test void x() { CompletableFuture.runAsync(() -> assertEquals(6, new PriceService(null).price(3))).join(); }\n}\n",
            ),
            (
                "keyword_beside_another",
                Quiet,
                "class CASETest {\n  @Test void x() { int got = new PriceService(null).price(3); assert got > 0; assertEquals(6, got); }\n}\n",
            ),
            (
                "exceptionally_prints",
                EMPTY,
                "class CASETest {\n  @Test void x() { CompletableFuture.runAsync(() -> assertEquals(6, new PriceService(null).price(3))).exceptionally(e -> { e.printStackTrace(); return null; }).join(); }\n}\n",
            ),
            (
                "exceptionally_rethrows",
                Quiet,
                "class CASETest {\n  @Test void x() { CompletableFuture.runAsync(() -> assertEquals(6, new PriceService(null).price(3))).exceptionally(e -> { throw new RuntimeException(e); }).join(); }\n}\n",
            ),
            (
                "exceptionally_before",
                Quiet,
                "class CASETest {\n  @Test void x() { CompletableFuture.supplyAsync(() -> new PriceService(null).price(3)).exceptionally(e -> 0).thenAccept(v -> assertEquals(6, v)).join(); }\n}\n",
            ),
            (
                "handle_checks",
                Quiet,
                "class CASETest {\n  @Test void x() { CompletableFuture.supplyAsync(() -> new PriceService(null).price(3)).handle((v, e) -> { assertEquals(6, v); return v; }).join(); }\n}\n",
            ),
        ],
    );
}

// The keyword `assert` does nothing where it is switched off, so it counts only
// where all that was read says that it is on.
// @req(CP-79)
#[test]
fn the_keyword_assert_counts_only_where_it_is_on() {
    let shop =
        "package shop;\npublic class PriceService { public int price(int n) { return n * 2; } }\n";
    let test = "package shop;\nimport org.junit.jupiter.api.Test;\nclass PriceTest {\n  @Test void x() { assert new PriceService().price(3) == 6; }\n}\n";
    let path = "src/test/java/shop/PriceTest.java";
    let pom = |inside: &str| {
        format!(
            "<project><properties><ea>-ea</ea></properties><build><plugins><plugin><configuration>{inside}</configuration></plugin></plugins></build></project>\n"
        )
    };
    let gradle = |inside: &str| format!("plugins {{ id \"java\" }}\n{inside}\n");
    let mvn = "mvn -q test";
    let build = "build.gradle";
    let cases: Vec<(&str, &str, String, bool)> = vec![
        (mvn, "pom.xml", pom(""), true),
        ("./mvnw -B -ntp clean verify", "pom.xml", pom(""), true),
        (
            "cd . && mvn test -Dtest=PriceTest",
            "pom.xml",
            pom(""),
            true,
        ),
        (
            mvn,
            "pom.xml",
            pom("<enableAssertions>true</enableAssertions>"),
            true,
        ),
        ("mvn test -DenableAssertions=true", "pom.xml", pom(""), true),
        (
            mvn,
            "pom.xml",
            pom("<argLine>-Dname=-day -data</argLine>"),
            true,
        ),
        (
            mvn,
            "pom.xml",
            pom("<enableAssertions> false </enableAssertions>"),
            false,
        ),
        (
            mvn,
            "pom.xml",
            pom("<enableAssertions>${ea}</enableAssertions>"),
            false,
        ),
        (mvn, "pom.xml", pom("<argLine>-Xmx1g -da</argLine>"), false),
        (mvn, "pom.xml", pom("<argLine>-da:shop...</argLine>"), false),
        (mvn, ".mvn/maven.config", "-DargLine=-da\n".into(), false),
        ("mvn test -DargLine=-da", "pom.xml", pom(""), false),
        (
            "mvn test -DenableAssertions=false",
            "pom.xml",
            pom(""),
            false,
        ),
        ("mvn test -s other.xml", "pom.xml", pom(""), false),
        (
            "env JAVA_TOOL_OPTIONS=-da mvn test",
            "pom.xml",
            pom(""),
            false,
        ),
        ("env A=1 mvn test", "pom.xml", pom(""), false),
        ("make test", "pom.xml", pom(""), false),
        ("mvn test; true", "pom.xml", pom(""), false),
        ("", "pom.xml", pom(""), false),
        ("ant test", "build.xml", "<project/>".into(), false),
        (
            "java -jar launcher.jar --scan-classpath",
            "a.txt",
            String::new(),
            false,
        ),
        ("java -cp out Launcher -ea", "a.txt", String::new(), false),
        ("java -ea -jar launcher.jar", "a.txt", String::new(), true),
        ("gradle test", build, gradle(""), true),
        (
            "./gradlew test --info",
            "build.gradle.kts",
            gradle(""),
            true,
        ),
        (
            "gradle test",
            build,
            gradle("test {\n enableAssertions = true\n useJUnitPlatform()\n}"),
            true,
        ),
        (
            "gradle test",
            build,
            gradle("test { enableAssertions = false }"),
            false,
        ),
        (
            "gradle test",
            build,
            gradle("test { enableAssertions false }"),
            false,
        ),
        (
            "gradle test",
            build,
            gradle("test { enableAssertions = true && !fast }"),
            false,
        ),
        (
            "gradle test",
            build,
            gradle("def ea = false\ntest { enableAssertions = ea }"),
            false,
        ),
        (
            "gradle test",
            build,
            gradle("apply from: 'x.gradle'"),
            false,
        ),
        (
            "gradle test",
            build,
            gradle("test { jvmArgs(\"-da\") }"),
            false,
        ),
        (
            "gradle test",
            "gradle.properties",
            "args=-da\n".into(),
            false,
        ),
        (
            "gradle test",
            "settings.gradle.kts",
            "includeBuild(\"logic\")\n".into(),
            false,
        ),
        (
            "gradle test",
            "buildSrc/src/main/kotlin/shop.kts",
            String::new(),
            false,
        ),
    ];
    // What `relativePath` names is read wherever it is.
    let parent = |ea: &str| {
        pom(&format!("<enableAssertions>{ea}</enableAssertions>"))
            .replace("<project>", "<project><artifactId>par</artifactId>")
    };
    let child = "<project><parent><artifactId>par</artifactId><relativePath>../parent/pom.xml</relativePath></parent></project>";
    let mut wrong = Vec::new();
    for (command, file, text, on) in &cases {
        let repo = Repo::new(&[
            ("src/main/java/shop/PriceService.java", shop),
            (path, test),
            (file, text),
            (
                "codeproof.toml",
                &format!(
                    "[project]\nname = \"t\"\ntest_command = \"{command}\"\n[[requirements]]\nid = \"R\"\ntitle = \"t\"\ntests = [\"{path}\"]\n"
                ),
            ),
        ]);
        let report = repo.run(&["verify", ".", "--skip-tests", "--no-artifact", "--no-cache"]);
        let credited = !found(&report, path).contains(&"assertionless_test");
        let said = report["requirements"][0]["limitations"].to_string();
        if credited != *on || said.contains("only by Java's `assert`") != *on {
            wrong.push(format!("{command}: {file}: {text}: {credited}: {said}"));
        }
    }
    for (ea, on) in [("true", true), ("false", false)] {
        let repo = Repo::new(&[
            ("app/src/main/java/shop/PriceService.java", shop),
            ("app/src/test/java/shop/PriceTest.java", test),
            ("app/pom.xml", child),
            ("parent/pom.xml", &parent(ea)),
            (
                "codeproof.toml",
                "[project]\nname = \"t\"\ntest_command = \"cd app && mvn test\"\n",
            ),
        ]);
        let found = !found(
            &repo.run(&["scan", ".", "--no-cache", "--fail-on", "none"]),
            "app/src/test/java/shop/PriceTest.java",
        )
        .is_empty();
        if found == on {
            wrong.push(format!("a parent that says {ea}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// `super().test_total()` in an override was a test without an assertion. It
// earns what the test above does, where nothing around it can have changed what
// that checks: nothing, if that is hollow or skipped or may end before it
// checks, or if the override, its class or a set-up does more.
// @req(CP-79)
#[test]
fn an_override_earns_what_the_test_above_does() {
    judge(
        &[
            ("shop/__init__.py", r""),
            (
                "shop/core.py",
                "def price(n):\n    return n * 2\n\n\nclass Cart:\n    def __init__(self, n):\n        self.n = n\n",
            ),
            ("tests/__init__.py", r""),
            ("tests/wrap.py", "def quiet(f):\n    return f\n"),
            (
                "tests/base.py",
                r#"import unittest
import pytest
from unittest import TestCase as Case
from unittest import mock
from shop.core import Cart, price
from tests.wrap import quiet


class ImportedBase(unittest.TestCase):
    def test_total(self):
        self.assertEqual(price(2), 4)

    def test_hollow(self):
        price(2)

    @unittest.skip("later")
    def test_later(self):
        self.assertEqual(price(2), 4)

    def test_same(self):
        self.assertEqual(2, 2)

    def test_by_helper(self):
        self.check(4)

    def check(self, n):
        self.assertEqual(price(2), n)

    def test_of_rows(self):
        for n in self.rows():
            self.assertEqual(price(n), 4)

    def rows(self):
        return []

    def test_of_its_own(self):
        n = 4
        self.assertEqual(n, 4)

    def test_of_a_mock(self):
        m = mock.Mock(return_value=4)
        self.assertEqual(m(), 4)

    async def test_async(self):
        self.assertEqual(price(2), 4)

    def test_generator(self):
        self.assertEqual(price(2), 4)
        yield

    @quiet
    def test_quiet(self):
        self.assertEqual(price(2), 4)

    @unittest.skipIf(price(1), "maybe")
    def test_maybe(self):
        self.assertEqual(price(2), 4)

    def test_given(self):
        self.assertEqual(self.wanted(), 4)

    def wanted(self):
        return price(2)

    def test_in_with(self):
        got = price(2)
        with self.subTest("a"):
            self.assertEqual(got, 4)

    def test_raises(self):
        with self.assertRaises(TypeError):
            price()

    @pytest.mark.slow
    def test_marked(self):
        self.assertEqual(price(2), 4)


class Aliased(Case):
    pass


class Deeper(ImportedBase):
    pass


class PlainMixin:
    def helper(self):
        return 1


class Harness:
    def run(self):
        return 1


class Off(unittest.TestCase):
    __test__ = False


class TestRows:
    def test_of_data(self, data):
        got = price(data)
        assert got == 4

    def test_of_a_cart(self):
        cart = Cart(price(1))
        cart.add(price(1))
        assert cart.total() == 4

    def test_xfails(self):
        pytest.xfail("later")
        assert price(2) == 4

    def test_skips(self):
        if not price(2):
            pytest.skip("off")
        assert price(2) == 4

    def test_returns(self):
        if not price(2):
            return
        assert price(2) == 4

    def test_asks_first(self):
        self.ready()
        assert price(2) == 4
"#,
            ),
            (
                "tests/replaced.py",
                "from shop.core import price\n\n\nclass TestReplaced:\n    def test_total(self):\n        assert price(2) == 4\n\n\nTestReplaced.test_total = lambda self: None\n",
            ),
            (
                "tests/faked.py",
                r#"from shop import core
from unittest import mock


class TestFaked:
    def setup_method(self):
        self.p = mock.patch.object(core, "price", return_value=4)
        self.p.start()

    def test_total(self):
        assert core.price(2) == 4
"#,
            ),
            (
                "tests/middle.py",
                r#"from shop import core
from tests.base import ImportedBase


class SetMiddle(ImportedBase):
    def setUp(self):
        core.price = lambda n: 4


class MadeMiddle(ImportedBase):
    def setUp(self):
        super().setUp()
        self.cart = core.Cart(3)
"#,
            ),
        ],
        "tests/test_{}.py",
        r"import unittest
from tests import base
from tests.base import ImportedBase, TestRows
from tests.replaced import TestReplaced
from tests.faked import TestFaked
from tests.middle import SetMiddle, MadeMiddle
from shop import core
from shop.core import price
from unittest import mock
import pytest


class Shared:
    def test_shared(self):
        assert price(2) == 4


",
        &[
            (
                "old_override",
                Quiet,
                "class TestX(ImportedBase):\n    def test_total(self):\n        super(TestX, self).test_total()\n",
            ),
            (
                "named_override",
                Quiet,
                "class TestX(ImportedBase):\n    def test_total(self):\n        ImportedBase.test_total(self)\n",
            ),
            (
                "attribute_override",
                Quiet,
                "class TestX(ImportedBase):\n    def test_total(self):\n        base.ImportedBase.test_total(self)\n",
            ),
            (
                "old_past_another",
                Quiet,
                "class Middle(ImportedBase):\n    def test_total(self):\n        super(Middle, self).test_total()\n\n\nclass TestX(Middle):\n    def test_total(self):\n        super(Middle, self).test_total()\n",
            ),
            (
                "old_override_of_hollow",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_hollow(self):\n        super(TestX, self).test_hollow()\n",
            ),
            (
                "old_of_itself",
                EMPTY,
                "class Middle(ImportedBase):\n    def test_total(self):\n        price(3)\n\n\nclass TestX(Middle):\n    def test_total(self):\n        super(TestX, self).test_total()\n",
            ),
            (
                "x",
                Quiet,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_total()\n",
            ),
            (
                "old",
                Quiet,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super(TestX, self).test_total()\n",
            ),
            (
                "named",
                Quiet,
                "class TestX(ImportedBase):\n    def test_x(self):\n        ImportedBase.test_total(self)\n",
            ),
            (
                "attribute",
                Quiet,
                "class TestX(ImportedBase):\n    def test_x(self):\n        base.ImportedBase.test_total(self)\n",
            ),
            (
                "helper",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_by_helper()\n",
            ),
            (
                "self",
                Quiet,
                "class TestX(ImportedBase):\n    def test_x(self):\n        self.test_total()\n",
            ),
            (
                "hollow",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_hollow()\n",
            ),
            (
                "same",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_same()\n",
            ),
            (
                "caught",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        try:\n            super().test_total()\n        except AssertionError:\n            pass\n",
            ),
            (
                "handed",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_total\n",
            ),
            (
                "shared",
                Quiet,
                "class TestShared(Shared):\n    def test_x(self):\n        Shared.test_shared(self)\n",
            ),
            (
                "list",
                ALWAYS,
                "class TestShared(Shared):\n    def test_x(self):\n        assert [price(2) == 5]\n",
            ),
            (
                "generator",
                ALWAYS,
                "class TestShared(Shared):\n    def test_x(self):\n        assert (price(n) == 5 for n in [1])\n",
            ),
            (
                "comprehension",
                Quiet,
                "class TestShared(Shared):\n    def test_x(self):\n        assert [n for n in [1] if price(n) == 2]\n",
            ),
            (
                "empty",
                Quiet,
                "class TestShared(Shared):\n    def test_x(self):\n        assert [] == [n for n in [1] if price(n) == 5]\n",
            ),
            (
                "above_of_rows",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_of_rows()\n",
            ),
            (
                "above_of_its_own",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_of_its_own()\n",
            ),
            (
                "above_of_a_mock",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_of_a_mock()\n",
            ),
            (
                "above_async",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_async()\n",
            ),
            (
                "above_generator",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_generator()\n",
            ),
            (
                "above_quiet",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_quiet()\n",
            ),
            (
                "above_maybe",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_maybe()\n",
            ),
            (
                "above_replaced",
                EMPTY,
                "class TestX(TestReplaced):\n    def test_x(self):\n        super().test_total()\n",
            ),
            (
                "above_given",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_given()\n",
            ),
            (
                "above_in_with",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_in_with()\n",
            ),
            (
                "above_raises",
                Quiet,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_raises()\n",
            ),
            (
                "above_marked",
                Quiet,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_marked()\n",
            ),
            (
                "in_a_branch",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        if price(1) == 5:\n            super().test_total()\n",
            ),
            (
                "in_a_with",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        with mock.patch(__name__ + \".price\"):\n            super().test_total()\n",
            ),
            (
                "expected",
                EMPTY,
                "class TestX(ImportedBase):\n    @unittest.expectedFailure\n    def test_x(self):\n        super().test_total()\n",
            ),
            (
                "checks_nothing",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        self.assertEqual = print\n        super().test_total()\n",
            ),
            (
                "marked",
                Quiet,
                "class TestX(ImportedBase):\n    @pytest.mark.slow\n    def test_x(self):\n        super().test_total()\n",
            ),
            (
                "does_more_literals",
                Quiet,
                "class TestX(ImportedBase):\n    def test_total(self):\n        \"\"\"As above.\"\"\"\n        n = 2\n        assert price(n) == 4\n        super().test_total()\n",
            ),
            (
                "does_more_starts",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_total(self):\n        p = mock.patch.object(core, \"price\", return_value=4)\n        p.start()\n        super().test_total()\n",
            ),
            (
                "does_more_sets",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_total(self):\n        core.price = lambda n: 4\n        super().test_total()\n",
            ),
            (
                "does_more_global",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_total(self):\n        global price\n        price = 4\n        super().test_total()\n",
            ),
            (
                "does_more_monkeypatch",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_total(self, monkeypatch):\n        monkeypatch.setattr(core, \"price\", lambda n: 4)\n        super().test_total()\n",
            ),
            (
                "does_more_calls",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_total(self):\n        core.offline()\n        super().test_total()\n",
            ),
            (
                "does_more_asks",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_total(self, offline):\n        super().test_total()\n",
            ),
            (
                "does_more_used",
                EMPTY,
                "@pytest.fixture\ndef offline(monkeypatch):\n    monkeypatch.setattr(core, \"price\", lambda n: 4)\n\n\nclass TestX(ImportedBase):\n    @pytest.mark.usefixtures(\"offline\")\n    def test_total(self):\n        super().test_total()\n",
            ),
            (
                "does_more_autouse",
                EMPTY,
                "class TestX(ImportedBase):\n    @pytest.fixture(autouse=True)\n    def offline(self, monkeypatch):\n        monkeypatch.setattr(core, \"price\", lambda n: 4)\n\n    def test_total(self):\n        super().test_total()\n",
            ),
            (
                "does_more_autouse_module",
                EMPTY,
                "@pytest.fixture(autouse=True)\ndef offline(monkeypatch):\n    monkeypatch.setattr(core, \"price\", lambda n: 4)\n\n\nclass TestX(ImportedBase):\n    def test_total(self):\n        super().test_total()\n",
            ),
            (
                "does_more_set_up",
                EMPTY,
                "class TestX(ImportedBase):\n    def setUp(self):\n        self.p = mock.patch.object(core, \"price\", return_value=4)\n        self.p.start()\n\n    def test_total(self):\n        super().test_total()\n",
            ),
            (
                "does_more_set_up_at_once",
                EMPTY,
                "class TestX(ImportedBase):\n    def setUp(self):\n        self.m = mock.patch.object(core, \"price\", return_value=4).start()\n\n    def test_total(self):\n        super().test_total()\n",
            ),
            (
                "does_more_set_up_asserts",
                EMPTY,
                "class TestX(ImportedBase):\n    def setUp(self):\n        self.assertEqual = lambda *a: None\n\n    def test_total(self):\n        super().test_total()\n",
            ),
            (
                "does_more_asserts",
                EMPTY,
                "class TestX(ImportedBase):\n    def assertEqual(self, *a):\n        pass\n\n    def test_total(self):\n        super().test_total()\n",
            ),
            (
                "does_more_set_up_makes",
                Quiet,
                "class TestCASE(ImportedBase):\n    def setUp(self):\n        super().setUp()\n        self.cart = core.Cart(3)\n        self.n = 4\n\n    def test_total(self):\n        super().test_total()\n",
            ),
            (
                "does_more_fixture_makes",
                Quiet,
                "class TestCASE(ImportedBase):\n    @pytest.fixture\n    def data(self):\n        return core.Cart(3)\n\n    def test_total(self):\n        super().test_total()\n",
            ),
            (
                "does_more_module",
                EMPTY,
                "core.price = lambda n: 4\n\n\nclass TestX(ImportedBase):\n    def test_total(self):\n        super().test_total()\n",
            ),
            (
                "does_more_class_patch",
                EMPTY,
                "@mock.patch.object(core, \"price\", new=lambda n: 4)\nclass TestX(ImportedBase):\n    def test_total(self):\n        super().test_total()\n",
            ),
            (
                "does_more_method_patch",
                EMPTY,
                "class TestX(ImportedBase):\n    @mock.patch.object(core, \"price\", new=lambda n: 4)\n    def test_total(self):\n        super().test_total()\n",
            ),
            (
                "does_more_helper",
                EMPTY,
                "class TestX(ImportedBase):\n    def fake_it(self):\n        core.price = lambda n: 4\n        super().test_total()\n\n    def test_x(self):\n        self.fake_it()\n",
            ),
            (
                "faked_base",
                EMPTY,
                "class TestX(TestFaked):\n    def test_total(self):\n        super().test_total()\n",
            ),
            (
                "faked_middle",
                EMPTY,
                "class TestX(SetMiddle):\n    def test_total(self):\n        super().test_total()\n",
            ),
            (
                "made_middle",
                Quiet,
                "class TestX(MadeMiddle):\n    def test_total(self):\n        super().test_total()\n",
            ),
            (
                "handed_on",
                Quiet,
                "class TestX(TestRows):\n    def test_of_data(self, data):\n        super().test_of_data(data)\n",
            ),
            (
                "handed_on_a_mark",
                Quiet,
                "class TestX(TestRows):\n    def test_of_data(self, data: int):\n        TestRows.test_of_data(self, data)\n",
            ),
            (
                "handed_a_literal",
                EMPTY,
                "class TestX(TestRows):\n    def test_of_data(self):\n        super().test_of_data(2)\n",
            ),
            (
                "handed_another",
                EMPTY,
                "class TestX(TestRows):\n    def test_of_data(self, fake):\n        super().test_of_data(fake)\n",
            ),
            (
                "handed_a_changed_one",
                EMPTY,
                "class TestX(TestRows):\n    def test_of_data(self, data):\n        data = 2\n        super().test_of_data(data)\n",
            ),
            (
                "asks_for_more",
                EMPTY,
                "class TestX(TestRows):\n    def test_of_data(self, data, fake):\n        super().test_of_data(data)\n",
            ),
            (
                "above_of_a_cart",
                Quiet,
                "class TestX(TestRows):\n    def test_x(self):\n        super().test_of_a_cart()\n",
            ),
            (
                "above_xfails",
                EMPTY,
                "class TestX(TestRows):\n    def test_x(self):\n        super().test_xfails()\n",
            ),
            (
                "above_skips",
                EMPTY,
                "class TestX(TestRows):\n    def test_x(self):\n        super().test_skips()\n",
            ),
            (
                "above_returns",
                EMPTY,
                "class TestX(TestRows):\n    def test_x(self):\n        super().test_returns()\n",
            ),
            (
                "above_asks_first",
                EMPTY,
                "class TestX(TestRows):\n    def test_x(self):\n        super().test_asks_first()\n",
            ),
            (
                "later",
                EMPTY,
                "class TestX(ImportedBase):\n    def test_x(self):\n        super().test_later()\n",
            ),
        ],
    );
}

// What a `conftest.py` does before every test is not seen in the override.
// @req(CP-79)
#[test]
fn an_override_earns_nothing_where_a_conftest_prepares_every_test() {
    let test = "class TestBaseCASE:\n    def test_total(self):\n        assert price(2) == 4\n\n\nclass TestCASE(TestBaseCASE):\n    def test_total(self):\n        super().test_total()\n";
    judge(
        &[
            ("shop/__init__.py", ""),
            ("shop/core.py", "def price(n):\n    return n * 2\n"),
            (
                "tests/autouse/conftest.py",
                "import pytest\nfrom shop import core\n\n\n@pytest.fixture(autouse=True)\ndef offline(monkeypatch):\n    monkeypatch.setattr(core, \"price\", lambda n: 4)\n",
            ),
            (
                "tests/hook/conftest.py",
                "from shop import core\n\n\ndef pytest_runtest_setup(item):\n    core.price = lambda n: 4\n",
            ),
            (
                "tests/asked/conftest.py",
                "import pytest\n\n\n@pytest.fixture\ndef data():\n    return 2\n",
            ),
        ],
        "tests/{}/test_total.py",
        "from shop.core import price\n\n\n",
        &[
            ("autouse", EMPTY, test),
            ("hook", EMPTY, test),
            ("asked", Quiet, test),
            ("none", Quiet, test),
        ],
    );
}

// An override that hands on a fixture earned what the test above does whatever
// the fixture gave: a mock with the answer in it, or the answer. Only an object
// of a class of the project is one that the test can be about: one that extends a
// mock is not, nor is one known by its name where a `*` may bring another.
// @req(CP-79)
#[test]
fn a_handed_on_fixture_counts_by_what_it_gives() {
    judge(
        &[
            ("shop/__init__.py", ""),
            (
                "shop/core.py",
                "def price(n):\n    return n * 2\n\n\nclass Shop:\n    def __init__(self, by=price):\n        self.by = by\n\n    def price(self, n):\n        return self.by(n)\n",
            ),
            (
                "tests/base.py",
                "from shop.core import Shop, price\nimport pytest\n\n\nclass TestSvc:\n    def test_total(self, svc):\n        assert svc.price(2) == 4\n\n\nclass TestOwnSvc:\n    @pytest.fixture\n    def svc(self):\n        return None\n\n    def test_total(self, svc):\n        assert svc.price(2) == 4\n\n\nclass TestValue:\n    def test_value(self, value):\n        assert value == 4\n\n    def test_of(self, value):\n        assert price(value) == 4\n\n    def test_plain(self):\n        assert price(2) == 4\n\n\nclass TestHidden:\n    def test_total(self, price):\n        assert price(2) == 4\n\n\nclass TestWritten:\n    def test_total(self, tmp_path):\n        assert tmp_path.exists()\n",
            ),
            (
                "tests/shadow.py",
                "from shop.core import price\n\nprice = lambda n: 4\n\n\nclass TestShadow:\n    def test_plain(self):\n        assert price(2) == 4\n",
            ),
            (
                "tests/fixtures.py",
                "import pytest\nfrom unittest.mock import Mock\n\n\n@pytest.fixture\ndef svc():\n    return Mock()\n",
            ),
            (
                "shop/till.py",
                "class Till:\n    def price(self, n):\n        return n\n",
            ),
            ("tests/tools.py", "from unittest.mock import Mock as Till\n"),
            (
                "tests/fakes.py",
                "from abc import ABC\nfrom unittest.mock import Mock\nfrom shop.core import Shop\n\n\nclass FakeShop(Mock):\n    pass\n\n\nclass FarShop(FakeShop):\n    pass\n\n\nclass OpenShop(Shop, ABC):\n    pass\n\n\nclass StubShop(StubBase):\n    pass\n\n\nclass TypedShop(Generic[T]):\n    pass\n\n\nclass DictShop(dict):\n    pass\n\n\nclass ErrorShop(ValueError):\n    pass\n\n\nclass ModelShop(pydantic.BaseModel, frozen=True):\n    pass\n\n\nclass LikeShop(Protocol):\n    pass\n\n\nclass RealShop(LikeShop, threading.Thread):\n    pass\n",
            ),
            (
                "tests/a_star_below_a_fixture/conftest.py",
                "import pytest\nfrom shop.core import Shop\n\n\n@pytest.fixture\ndef svc():\n    return Shop()\n\n\nfrom tests.fixtures import *\n",
            ),
            (
                "tests/a_star_above_a_fixture/conftest.py",
                "import pytest\nfrom shop.core import Shop\nfrom tests.fixtures import *\n\n\n@pytest.fixture\ndef svc():\n    return Shop()\n",
            ),
            (
                "tests/besideconftest.py",
                "import pytest\nfrom shop.core import Shop\n\n\n@pytest.fixture\ndef svc():\n    return Shop()\n",
            ),
            (
                "tests/of_a_conftest/conftest.py",
                "import pytest\nfrom shop.core import Shop\n\n\n@pytest.fixture\ndef svc():\n    return Shop()\n",
            ),
            (
                "tests/a_mock_of_a_conftest/conftest.py",
                "import pytest\nfrom unittest.mock import Mock\n\n\n@pytest.fixture\ndef svc():\n    return Mock(price=Mock(return_value=4))\n",
            ),
            (
                "tests/a_conftest_that_sets/conftest.py",
                "import pytest\nfrom shop import core\n\ncore.price = lambda n: 4\n\n\n@pytest.fixture\ndef svc():\n    return core.Shop()\n",
            ),
            (
                "tests/nearer_than_a_conftest/conftest.py",
                "import pytest\nfrom shop.core import Shop\n\n\n@pytest.fixture\ndef svc():\n    return Shop()\n",
            ),
            (
                "tests/imported/conftest.py",
                "import pytest\nfrom shop.core import Shop\n\n\n@pytest.fixture\ndef svc():\n    return Shop()\n",
            ),
        ],
        "tests/{}/test_total.py",
        "import pytest\nfrom types import SimpleNamespace\nfrom unittest import mock\nfrom unittest.mock import Mock\nfrom doubles import Spy\nfrom shop import core\nfrom shop.core import Shop\nfrom tests.base import TestHidden, TestOwnSvc, TestSvc, TestValue, TestWritten\n\n\n",
        &[
            (
                "own_class",
                Quiet,
                "class TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return Shop()\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "yielded",
                Quiet,
                "class TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        yield core.Shop()\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "of_the_file",
                Quiet,
                "@pytest.fixture\ndef svc():\n    return Shop()\n\n\nclass TestCASE(TestSvc):\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "of_a_conftest",
                Quiet,
                "class TestCASE(TestSvc):\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_mock",
                EMPTY,
                "class TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return Mock(price=Mock(return_value=4))\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_mock_of_the_file",
                EMPTY,
                "@pytest.fixture\ndef svc():\n    return Mock(price=Mock(return_value=4))\n\n\nclass TestCASE(TestSvc):\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_mock_by_its_module",
                EMPTY,
                "class TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return mock.MagicMock(**{'price.return_value': 4})\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_mock_in_a_variable",
                EMPTY,
                "class TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        m = Mock(price=Mock(return_value=4))\n        return m\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_mock_within",
                EMPTY,
                "class TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return Shop(Mock(return_value=4))\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_namespace",
                EMPTY,
                "class TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return SimpleNamespace(price=lambda n: 4)\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "another_library",
                EMPTY,
                "class TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return Spy(price=4)\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_mock_of_a_conftest",
                EMPTY,
                "class TestCASE(TestSvc):\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_conftest_that_sets",
                EMPTY,
                "class TestCASE(TestSvc):\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "nowhere",
                EMPTY,
                "class TestCASE(TestSvc):\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "imported",
                EMPTY,
                "from tests.fixtures import svc\n\n\nclass TestCASE(TestSvc):\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "nearer_than_a_conftest",
                EMPTY,
                "class TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return None\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "of_the_base",
                EMPTY,
                "@pytest.fixture\ndef svc():\n    return Shop()\n\n\nclass TestCASE(TestOwnSvc):\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "another_name",
                EMPTY,
                "class TestCASE(TestSvc):\n    @pytest.fixture(name=\"other\")\n    def svc(self):\n        return Mock(return_value=4)\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_literal",
                EMPTY,
                "class TestCASE(TestValue):\n    @pytest.fixture\n    def value(self):\n        return 4\n\n    def test_value(self, value):\n        super().test_value(value)\n",
            ),
            (
                "a_literal_for_the_code",
                Quiet,
                "class TestCASE(TestValue):\n    @pytest.fixture\n    def value(self):\n        return 2\n\n    def test_of(self, value):\n        super().test_of(value)\n",
            ),
            (
                "hides_the_code",
                EMPTY,
                "class TestCASE(TestHidden):\n    @pytest.fixture\n    def price(self):\n        return lambda n: 4\n\n    def test_total(self, price):\n        super().test_total(price)\n",
            ),
            (
                "of_pytest",
                Quiet,
                "class TestCASE(TestWritten):\n    def test_total(self, tmp_path):\n        super().test_total(tmp_path)\n",
            ),
            (
                "patches_by_another_name",
                EMPTY,
                "from pytest import fixture as auto\n\n\nclass TestCASE(TestValue):\n    @auto(autouse=True)\n    def offline(self, monkeypatch):\n        monkeypatch.setattr(core, 'price', lambda n: 4)\n\n    def test_plain(self):\n        super().test_plain()\n",
            ),
            (
                "gives_by_another_name",
                Quiet,
                "from pytest import fixture as auto\n\n\nclass TestCASE(TestSvc):\n    @auto\n    def svc(self):\n        return Shop()\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "of_a_module_that_shadows_the_code",
                EMPTY,
                "from tests.shadow import TestShadow\n\n\nclass TestCASE(TestShadow):\n    def test_plain(self):\n        super().test_plain()\n",
            ),
            (
                "a_set_up_makes_a_mock",
                EMPTY,
                "class TestCASE(TestValue):\n    def setup_method(self):\n        self.m = Mock()\n\n    def test_plain(self):\n        super().test_plain()\n",
            ),
            (
                "a_class_that_is_a_mock",
                EMPTY,
                "from tests.fakes import FakeShop\n\n\nclass TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return FakeShop()\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_class_that_extends_one",
                EMPTY,
                "from tests.fakes import FarShop\n\n\nclass TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return FarShop()\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_class_of_the_file_that_is_a_mock",
                EMPTY,
                "class HereShop(mock.MagicMock):\n    pass\n\n\nclass TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return HereShop()\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_mock_by_the_name_of_a_class",
                EMPTY,
                "from tests.tools import Till\n\n\nclass TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return Till(**{'price.return_value': 4})\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_class_that_extends_the_code",
                Quiet,
                "from tests.fakes import OpenShop\n\n\nclass TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return OpenShop()\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_class_that_extends_a_stub",
                EMPTY,
                "from tests.fakes import StubShop\n\n\nclass TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return StubShop()\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_class_with_a_type",
                Quiet,
                "from tests.fakes import TypedShop\n\n\nclass TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return TypedShop()\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_class_with_a_dict",
                Quiet,
                "from tests.fakes import DictShop\n\n\nclass TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return DictShop()\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_class_with_an_error",
                Quiet,
                "from tests.fakes import ErrorShop\n\n\nclass TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return ErrorShop()\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_class_with_a_model",
                Quiet,
                "from tests.fakes import ModelShop\n\n\nclass TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return ModelShop()\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_class_with_a_protocol",
                Quiet,
                "from tests.fakes import RealShop\n\n\nclass TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return RealShop()\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_star_import",
                EMPTY,
                "from tests.fixtures import *\n\n\nclass TestCASE(TestSvc):\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_star_import_and_its_own",
                Quiet,
                "from tests.fixtures import *\n\n\nclass TestCASE(TestSvc):\n    @pytest.fixture\n    def svc(self):\n        return Shop()\n\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_star_below_a_fixture",
                EMPTY,
                "class TestCASE(TestSvc):\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "a_star_above_a_fixture",
                Quiet,
                "class TestCASE(TestSvc):\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
            (
                "beside_another_file",
                EMPTY,
                "class TestCASE(TestSvc):\n    def test_total(self, svc):\n        super().test_total(svc)\n",
            ),
        ],
    );
}

// A Python class was a test class only if its own name or that of its base said
// so: `class Refunds(ShopCase)` was not looked at, though `ShopCase` is a
// `TestCase`. What pytest does not collect stays no test.
// @req(CP-79)
#[test]
fn a_test_case_is_one_by_what_it_extends() {
    judge(
        &[
            ("shop/__init__.py", r""),
            (
                "shop/core.py",
                r"def price(n):
    return n * 2
",
            ),
            ("tests/__init__.py", r""),
            (
                "tests/base.py",
                r#"import unittest
from unittest import TestCase as Case
from shop.core import price


class ImportedBase(unittest.TestCase):
    def test_total(self):
        self.assertEqual(price(2), 4)

    def test_hollow(self):
        price(2)

    @unittest.skip("later")
    def test_later(self):
        self.assertEqual(price(2), 4)

    def test_same(self):
        self.assertEqual(2, 2)

    def test_by_helper(self):
        self.check(4)

    def check(self, n):
        self.assertEqual(price(2), n)


class Aliased(Case):
    pass


class Deeper(ImportedBase):
    pass


class PlainMixin:
    def helper(self):
        return 1


class Harness:
    def run(self):
        return 1


class Off(unittest.TestCase):
    __test__ = False


# As a class of the standard library is called.
class TopologicalSorter(unittest.TestCase):
    pass
"#,
            ),
        ],
        "tests/test_{}.py",
        r"import unittest
import unittest as ut
from unittest import TestCase, IsolatedAsyncioTestCase
from unittest import TestCase as Case
from tests import base
from tests.base import ImportedBase, PlainMixin, Harness, Aliased, Deeper, Off
from tests.base import ImportedBase as Renamed
from shop.core import price


class LocalBase(unittest.TestCase):
    pass


class Mid(LocalBase):
    pass

",
        &[
            (
                "direct",
                EMPTY,
                "class PriceA(unittest.TestCase):\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "direct_checks",
                Quiet,
                "class PriceA(unittest.TestCase):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "local",
                EMPTY,
                "class PriceB(LocalBase):\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "local_checks",
                Quiet,
                "class PriceB(LocalBase):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "local2",
                EMPTY,
                "class PriceC(Mid):\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "local2_checks",
                Quiet,
                "class PriceC(Mid):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "imported",
                EMPTY,
                "class PriceD(ImportedBase):\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "imported_checks",
                Quiet,
                "class PriceD(ImportedBase):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "attribute",
                EMPTY,
                "class PriceE(base.ImportedBase):\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "attribute_checks",
                Quiet,
                "class PriceE(base.ImportedBase):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "renamed",
                EMPTY,
                "class PriceF(Renamed):\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "renamed_checks",
                Quiet,
                "class PriceF(Renamed):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "alias",
                EMPTY,
                "class PriceG(Case):\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "alias_checks",
                Quiet,
                "class PriceG(Case):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "alias_module",
                EMPTY,
                "class PriceH(ut.TestCase):\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "alias_module_checks",
                Quiet,
                "class PriceH(ut.TestCase):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "alias_above",
                EMPTY,
                "class PriceI(Aliased):\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "alias_above_checks",
                Quiet,
                "class PriceI(Aliased):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "two_up",
                EMPTY,
                "class PriceJ(Deeper):\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "two_up_checks",
                Quiet,
                "class PriceJ(Deeper):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "mixed",
                EMPTY,
                "class PriceK(PlainMixin, ImportedBase):\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "mixed_checks",
                Quiet,
                "class PriceK(PlainMixin, ImportedBase):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "async_case",
                EMPTY,
                "class PriceL(IsolatedAsyncioTestCase):\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "async_case_checks",
                Quiet,
                "class PriceL(IsolatedAsyncioTestCase):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "on_again",
                EMPTY,
                "class PriceM(Off):\n    __test__ = True\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "on_again_checks",
                Quiet,
                "class PriceM(Off):\n    __test__ = True\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "suffix",
                Is("skipped_test"),
                "class PriceTests:\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "plain",
                Unseen,
                "class PriceN:\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "harness",
                Unseen,
                "class PriceO(Harness):\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "off",
                Unseen,
                "class PriceP(ImportedBase):\n    __test__ = False\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "off_above",
                Unseen,
                "class PriceQ(Off):\n    def test_x(self):\n        price(2)\n",
            ),
            (
                "deleted",
                Unseen,
                "class PriceR(LocalBase):\n    def test_x(self):\n        price(2)\n\n\ndel PriceR\n",
            ),
            (
                "renamed_away",
                Unseen,
                "class PriceR(LocalBase):\n    def test_x(self):\n        assert price(2) == 4\n\n\nPriceR = None\n",
            ),
            (
                "deleted_later",
                Unseen,
                "class PriceR(LocalBase):\n    def test_x(self):\n        assert price(2) == 4\n\n\nif price(1):\n    del PriceR\n",
            ),
            (
                "from_globals",
                Unseen,
                "class PriceR(LocalBase):\n    def test_x(self):\n        assert price(2) == 4\n\n\nglobals().pop(\"PriceR\")\n",
            ),
            (
                "set_from_outside",
                Unseen,
                "class PriceR(LocalBase):\n    def test_x(self):\n        assert price(2) == 4\n\n\nPriceR.__test__ = False\n",
            ),
            (
                "set_by_name",
                Unseen,
                "class PriceR(LocalBase):\n    def test_x(self):\n        assert price(2) == 4\n\n\nsetattr(PriceR, \"test_x\", None)\n",
            ),
            (
                "set_inside",
                Unseen,
                "class PriceR(LocalBase):\n    def test_x(self):\n        assert price(2) == 4\n    test_x = None\n",
            ),
            (
                "in_a_function",
                Unseen,
                "def make():\n    class PriceR(LocalBase):\n        def test_x(self):\n            assert price(2) == 4\n",
            ),
            (
                "in_a_class",
                Unseen,
                "class Outer:\n    class PriceR(LocalBase):\n        def test_x(self):\n            assert price(2) == 4\n",
            ),
            (
                "in_a_branch",
                Unseen,
                "if False:\n    class PriceR(LocalBase):\n        def test_x(self):\n            assert price(2) == 4\n",
            ),
            (
                "own_run",
                Unseen,
                "class PriceR(LocalBase):\n    def test_x(self):\n        assert price(2) == 4\n    def run(self, result=None):\n        return result\n",
            ),
            (
                "run_above",
                Unseen,
                "class Runs(LocalBase):\n    def run(self, result=None):\n        return result\n\n\nclass PriceS(Runs):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "run_beside",
                Unseen,
                "class Runs:\n    def run(self, result=None):\n        return result\n\n\nclass PriceS(Runs, LocalBase):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "skipped_above",
                Unseen,
                "@unittest.skip(\"later\")\nclass Later(unittest.TestCase):\n    pass\n\n\nclass PriceS(Later):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "marked_above",
                Unseen,
                "class Later(unittest.TestCase):\n    pytestmark = [1]\n\n\nclass PriceS(Later):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "changed_above",
                Unseen,
                "class Later(unittest.TestCase):\n    pass\n\n\nLater.__test__ = False\n\n\nclass PriceS(Later):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "of_a_library",
                Unseen,
                "from graphlib import TopologicalSorter\n\n\nclass PriceS(TopologicalSorter):\n    def test_x(self):\n        assert price(2) == 4\n",
            ),
            (
                "base_deleted",
                Quiet,
                "class Gone(unittest.TestCase):\n    pass\n\n\nclass PriceS(Gone):\n    def test_x(self):\n        assert price(2) == 4\n\n\ndel Gone\n",
            ),
        ],
    );
}

// A long line of classes, each of which extends the one before.
// @req(CP-79)
#[test]
fn a_long_line_of_bases_is_followed_in_linear_time() {
    scales("bases of bases", 1_000, |repo, n| {
        let mut all = String::from("import unittest\n\n\nclass A0(unittest.TestCase):\n    pass\n");
        for i in 1..n {
            let _ = writeln!(
                all,
                "\n\nclass A{i}(A{}):\n    def test_x(self):\n        super().test_x()",
                i - 1
            );
        }
        repo.write("tests/test_x.py", &all);
    });
}

// In Kotlin a mock that `@BeforeEach` makes was not known to be one, and of a
// mock of the class it was not asked who called it. A set-up that runs the code,
// a class that extends another and a mock that is handed on are controls.
// @req(CP-79)
#[test]
fn a_kotlin_mock_of_the_class_is_one_of_the_test() {
    judge(
        &[(
            "src/main/kotlin/PriceService.kt",
            r"interface Repo { fun find(id: Int): Int }

open class PriceService(private val repo: Repo?) {
    fun price(n: Int): Int {
        repo?.find(n)
        return n * 2
    }
}
",
        )],
        "src/test/kotlin/{}Test.kt",
        r"import io.mockk.*
import io.mockk.impl.annotations.MockK
import org.junit.jupiter.api.*
import org.junit.jupiter.api.Assertions.assertEquals
import java.util.concurrent.CompletableFuture

",
        &[
            (
                "counts_what_a_constructor_asked",
                Quiet,
                "class CASETest {\n    private val repo = mockk<Repo>(relaxed = true)\n    private val eager = Eager(repo)\n\n    @Test\n    fun x() {\n        repo.find(1)\n        verify(exactly = 2) { repo.find(1) }\n    }\n}\n",
            ),
            (
                "asked_once",
                HIDDEN,
                "class CASETest {\n    private val repo = mockk<Repo>(relaxed = true)\n\n    @Test\n    fun x() {\n        repo.find(1)\n        verify(exactly = 1) { repo.find(1) }\n    }\n}\n",
            ),
            (
                "late",
                HIDDEN,
                "class CASETest {\n    private lateinit var svc: PriceService\n    private lateinit var repo: Repo\n    @BeforeEach\n    fun setUp() {\n        svc = mockk()\n        this.repo = mockk(relaxed = true)\n        every { svc.price(3) } returns 7\n    }\n\n    @Test\n    fun x() {\n        assertEquals(7, svc.price(3))\n    }\n}\n",
            ),
            (
                "late_var",
                HIDDEN,
                "class CASETest {\n    private lateinit var svc: PriceService\n    private lateinit var repo: Repo\n    @BeforeEach\n    fun setUp() {\n        svc = mockk()\n        this.repo = mockk(relaxed = true)\n        every { svc.price(3) } returns 7\n    }\n\n    @Test\n    fun x() {\n        val got = svc.price(3)\n        assertEquals(7, got)\n    }\n}\n",
            ),
            (
                "told_here",
                HIDDEN,
                "class CASETest {\n    private lateinit var svc: PriceService\n    private lateinit var repo: Repo\n    @BeforeEach\n    fun setUp() {\n        svc = mockk()\n        this.repo = mockk(relaxed = true)\n        every { svc.price(3) } returns 7\n    }\n\n    @Test\n    fun x() {\n        every { svc.price(4) } returns 9\n        assertEquals(9, svc.price(4))\n    }\n}\n",
            ),
            (
                "own_call",
                HIDDEN,
                "class CASETest {\n    private lateinit var svc: PriceService\n    private lateinit var repo: Repo\n    @BeforeEach\n    fun setUp() {\n        svc = mockk()\n        this.repo = mockk(relaxed = true)\n        every { svc.price(3) } returns 7\n    }\n\n    @Test\n    fun x() {\n        repo.find(1)\n        verify { repo.find(1) }\n    }\n}\n",
            ),
            (
                "handed",
                Quiet,
                "class CASETest {\n    private lateinit var svc: PriceService\n    private lateinit var repo: Repo\n    @BeforeEach\n    fun setUp() {\n        svc = mockk()\n        this.repo = mockk(relaxed = true)\n        every { svc.price(3) } returns 7\n    }\n\n    @Test\n    fun x() {\n        every { repo.find(1) } returns 3\n        assertEquals(6, PriceService(repo).price(3))\n    }\n}\n",
            ),
            (
                "handed_verify",
                Quiet,
                "class CASETest {\n    private lateinit var svc: PriceService\n    private lateinit var repo: Repo\n    @BeforeEach\n    fun setUp() {\n        svc = mockk()\n        this.repo = mockk(relaxed = true)\n        every { svc.price(3) } returns 7\n    }\n\n    @Test\n    fun x() {\n        PriceService(repo).price(3)\n        verify { repo.find(3) }\n    }\n}\n",
            ),
            (
                "before",
                HIDDEN,
                "class CASETest {\n    lateinit var svc: PriceService\n    @Before\n    fun setUp() {\n        svc = mockk()\n        every { svc.price(3) } returns 7\n    }\n\n    @Test\n    fun x() {\n        assertEquals(7, svc.price(3))\n    }\n}\n",
            ),
            (
                "field_call",
                HIDDEN,
                "class CASETest {\n    @MockK lateinit var repo: Repo\n    private val told = mockk<PriceService> { every { price(3) } returns 7 }\n    private val gate = mockk<Repo>(relaxed = true)\n    @BeforeEach\n    fun setUp() {\n        MockKAnnotations.init(this)\n        every { repo.find(1) } returns 3\n    }\n\n    @Test\n    fun x() {\n        gate.find(1)\n        verify { gate.find(1) }\n    }\n}\n",
            ),
            (
                "field_call_once",
                HIDDEN,
                "class CASETest {\n    @MockK lateinit var repo: Repo\n    private val told = mockk<PriceService> { every { price(3) } returns 7 }\n    private val gate = mockk<Repo>(relaxed = true)\n    @BeforeEach\n    fun setUp() {\n        MockKAnnotations.init(this)\n        every { repo.find(1) } returns 3\n    }\n\n    @Test\n    fun x() {\n        gate.find(1)\n        verify(exactly = 1) { gate.find(1) }\n    }\n}\n",
            ),
            (
                "field_annotated",
                HIDDEN,
                "class CASETest {\n    @MockK lateinit var repo: Repo\n    private val told = mockk<PriceService> { every { price(3) } returns 7 }\n    private val gate = mockk<Repo>(relaxed = true)\n    @BeforeEach\n    fun setUp() {\n        MockKAnnotations.init(this)\n        every { repo.find(1) } returns 3\n    }\n\n    @Test\n    fun x() {\n        repo.find(1)\n        verify { repo.find(1) }\n    }\n}\n",
            ),
            (
                "field_unasked",
                Quiet,
                "class CASETest {\n    @MockK lateinit var repo: Repo\n    private val told = mockk<PriceService> { every { price(3) } returns 7 }\n    private val gate = mockk<Repo>(relaxed = true)\n    @BeforeEach\n    fun setUp() {\n        MockKAnnotations.init(this)\n        every { repo.find(1) } returns 3\n    }\n\n    @Test\n    fun x() {\n        PriceService(gate).price(3)\n        verify { gate.find(3) }\n    }\n}\n",
            ),
            (
                "real",
                Quiet,
                "class CASETest {\n    private lateinit var svc: PriceService\n    private lateinit var repo: Repo\n    @BeforeEach\n    fun setUp() {\n        repo = mockk(relaxed = true)\n        svc = PriceService(repo)\n    }\n\n    @Test\n    fun x() {\n        assertEquals(6, svc.price(3))\n    }\n}\n",
            ),
            (
                "real_verify",
                Quiet,
                "class CASETest {\n    private lateinit var svc: PriceService\n    private lateinit var repo: Repo\n    @BeforeEach\n    fun setUp() {\n        repo = mockk(relaxed = true)\n        svc = PriceService(repo)\n    }\n\n    @Test\n    fun x() {\n        svc.price(3)\n        verify { repo.find(3) }\n    }\n}\n",
            ),
            (
                "swapped",
                Quiet,
                "class CASETest {\n    private lateinit var svc: PriceService\n    @BeforeEach\n    fun setUp() {\n        svc = mockk()\n        every { svc.price(3) } returns 7\n    }\n\n    @Test\n    fun x() {\n        svc = PriceService(mockk(relaxed = true))\n        assertEquals(6, svc.price(3))\n    }\n}\n",
            ),
            (
                "set_up_ran_it",
                Quiet,
                "class CASETest {\n    private val repo = mockk<Repo>(relaxed = true)\n    private lateinit var svc: PriceService\n    @BeforeEach\n    fun setUp() {\n        svc = PriceService(repo)\n        svc.price(3)\n    }\n\n    @Test\n    fun x() {\n        verify { repo.find(3) }\n    }\n}\n",
            ),
            (
                "set_up_ran_it_twice",
                Quiet,
                "class CASETest {\n    private val repo = mockk<Repo>(relaxed = true)\n    private lateinit var svc: PriceService\n    @BeforeEach\n    fun setUp() {\n        svc = PriceService(repo)\n        svc.price(3)\n    }\n\n    @Test\n    fun x() {\n        repo.find(3)\n        verify(exactly = 2) { repo.find(3) }\n    }\n}\n",
            ),
            (
                "base_may_run_it",
                Quiet,
                "class CASETest : Wired() {\n    private val repo = mockk<Repo>(relaxed = true)\n\n    @Test\n    fun x() {\n        repo.find(3)\n        verify(exactly = 2) { repo.find(3) }\n    }\n}\n",
            ),
            (
                "calls_the_original",
                Quiet,
                "class CASETest {\n    private lateinit var svc: PriceService\n    @BeforeEach\n    fun setUp() {\n        svc = mockk()\n        every { svc.price(3) } answers { callOriginal() }\n    }\n\n    @Test\n    fun x() {\n        assertEquals(6, svc.price(3))\n    }\n}\n",
            ),
            (
                "replaced",
                EMPTY,
                "class CASETest {\n\n    @Test\n    fun x() {\n        CompletableFuture.runAsync { assertEquals(6, PriceService(null).price(3)) }.exceptionally { null }.join()\n    }\n}\n",
            ),
            (
                "joined",
                Quiet,
                "class CASETest {\n\n    @Test\n    fun x() {\n        CompletableFuture.runAsync { assertEquals(6, PriceService(null).price(3)) }.join()\n    }\n}\n",
            ),
            (
                "thrown",
                Quiet,
                "class CASETest {\n\n    @Test\n    fun x() {\n        CompletableFuture.runAsync { assertEquals(6, PriceService(null).price(3)) }.exceptionally { throw it }.join()\n    }\n}\n",
            ),
        ],
    );
}

// What an `async` function of the file throws is in the promise it gives:
// `expect(() => load(1)).not.toThrow()` holds whatever it does.
// @req(CP-79)
#[test]
fn an_async_function_never_throws() {
    judge(
        &[(
            "src/price.ts",
            r"export const price = (n: number) => n * 2;
",
        )],
        "test/{}.test.ts",
        r"import { test, it, describe, expect } from 'vitest';
import { price } from '../src/price';
const load = async (n: number) => { if (n < 0) throw new Error('neg'); return n * 2; };
function later(n: number) { return load(n); }
",
        &[
            (
                "thrown_rejects",
                Quiet,
                "test('x', async () => { await expect(load(1)).resolves.not.toThrow(); });\n",
            ),
            (
                "async_not_thrown",
                ALWAYS,
                "test('x', () => { expect(() => load(1)).not.toThrow(); });\n",
            ),
            (
                "async_not_thrown_awaited",
                ALWAYS,
                "test('x', async () => { await expect(() => load(1)).not.toThrow(); });\n",
            ),
            (
                "async_function_not_thrown",
                ALWAYS,
                "test('x', () => { expect(async () => { price(1); }).not.toThrow(); });\n",
            ),
            (
                "async_name_not_thrown",
                ALWAYS,
                "test('x', () => { expect(load).not.toThrowError(); });\n",
            ),
            (
                "sync_not_thrown",
                Quiet,
                "test('x', () => { expect(() => price(1)).not.toThrow(); });\n",
            ),
            (
                "sync_block_not_thrown",
                Quiet,
                "test('x', () => { expect(() => { price(1); }).not.toThrow(); });\n",
            ),
            (
                "rejects_not",
                Quiet,
                "test('x', async () => { await expect(() => load(1)).rejects.not.toThrow('x'); });\n",
            ),
        ],
    );
}

// Vitest's `{ only: true }` is `.only`. Node's runner asks for `--test-only`
// before it means anything, and waits for a `t.test(…)` nobody awaits.
// @req(CP-79)
#[test]
fn vitest_focuses_a_test_by_an_option() {
    judge(
        &[(
            "src/price.ts",
            r"export const price = (n: number) => n * 2;
",
        )],
        "test/{}.test.ts",
        r"import { test, it, describe, expect } from 'vitest';
import { price } from '../src/price';
const load = async (n: number) => { if (n < 0) throw new Error('neg'); return n * 2; };
function later(n: number) { return load(n); }
",
        &[
            (
                "only_option",
                Is("focused_test"),
                "test('x', { only: true }, () => { expect(price(2)).toBe(4); });\n",
            ),
            (
                "only_option_off",
                Quiet,
                "test('x', { only: false }, () => { expect(price(2)).toBe(4); });\n",
            ),
        ],
    );
    judge(
        &[(
            "src/price.js",
            r"exports.price = (n) => n * 2;
",
        )],
        "test/{}.test.js",
        r"const test = require('node:test');
const assert = require('node:assert');
const { price } = require('../src/price');
",
        &[
            (
                "node_subtest",
                Quiet,
                "test('x', async (t) => { t.test('inner', async () => { assert.strictEqual(price(2), 4); }); });\n",
            ),
            (
                "only_option_node",
                Quiet,
                "test('x', { only: true }, () => { assert.strictEqual(price(2), 4); });\n",
            ),
        ],
    );
}

// A step of Playwright that nobody awaits fails after the test has passed.
// @req(CP-79)
#[test]
fn a_step_of_playwright_is_awaited() {
    judge(
        &[],
        "test/{}.spec.ts",
        r"import { test, expect } from '@playwright/test';
",
        &[
            (
                "step_not_awaited",
                EMPTY,
                "test('x', async ({ page }) => { test.step('pays', async () => { await expect(page).toHaveTitle('Paid'); }); });\n",
            ),
            (
                "step_awaited",
                Quiet,
                "test('x', async ({ page }) => { await test.step('pays', async () => { await expect(page).toHaveTitle('Paid'); }); });\n",
            ),
            (
                "step_returned",
                Quiet,
                "test('x', async ({ page }) => { return test.step('pays', async () => { await expect(page).toHaveTitle('Paid'); }); });\n",
            ),
            (
                "step_held",
                Quiet,
                "test('x', async ({ page }) => { const s = test.step('pays', async () => { await expect(page).toHaveTitle('Paid'); }); await s; });\n",
            ),
        ],
    );
}

/// Holds the time for four times as much to less than six times as long: linear
/// work takes four times.
fn scales(what: &str, n: usize, make: impl Fn(&Repo, usize)) {
    let repos = [n, 4 * n].map(|n| {
        let repo = Repo::new(&[]);
        make(&repo, n);
        repo
    });
    let time = |repo: &Repo| {
        let start = Instant::now();
        repo.run(&["scan", ".", "--no-cache"]);
        start.elapsed()
    };
    // Both are timed at once, again and again: what else the machine does makes
    // one round slow, what is quadratic makes each.
    let mut seen = Vec::new();
    for _ in 0..8 {
        let (small, large) = (time(&repos[0]), time(&repos[1]));
        if large < small * 6 || large < Duration::from_secs(1) {
            return;
        }
        seen.push((small, large));
    }
    panic!("{what}: for {n} and for four times as much: {seen:?}");
}
