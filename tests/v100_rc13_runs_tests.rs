//! 1.0.0-rc.13: what a run is taken to mean (CP-80, the part on runs of the
//! 1.0.0-rc.12 audit). Files of Node's runner that ended themselves passed,
//! healthy runs of `pytest -q a && pytest -qq b` and of `pytest -v` in the
//! broker did not. Each refusal is checked beside a control. The outputs are as
//! Node 22.23 and pytest 9.1 print them; neither is needed here.
#![cfg(unix)]

use codeproof::verifier::{VerifyOptions, verify_project};
use serde_json::Value;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

/// A project, in a directory of this name.
struct Dir(tempfile::TempDir, &'static str);

impl Dir {
    /// A project whose `test_command` is `command`, with `bin` before all other
    /// programs.
    fn new(command: &str, more: &str, files: &[(&str, &str)]) -> Self {
        Self::called("repo", command, more, files)
    }

    fn called(name: &'static str, command: &str, more: &str, files: &[(&str, &str)]) -> Self {
        let d = Self(tempfile::tempdir().unwrap(), name);
        let config = format!(
            "[project]\nname = \"x\"\ntest_command = '''PATH=\"$PWD/bin:$PATH\"; {command}'''\n{more}"
        );
        d.write("codeproof.toml", &config);
        for (rel, text) in files {
            d.write(rel, text);
        }
        d
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.path().join(self.1).join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        if text.starts_with("#!") {
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn report(&self) -> Value {
        let mut opts = VerifyOptions::for_path(self.path(""));
        opts.write_artifact = false;
        serde_json::to_value(verify_project(&opts).unwrap()).unwrap()
    }
}

/// Prints what the file beside it has.
const PRINTS: &str = "#!/bin/sh\ncat \"$0.out\"\n";
const NO: &str = "inconclusive";
/// A pass with a remark on the exit code alone.
const BY_CODE: &str = "pass, by the exit code alone";

/// What a report says, in one of these words.
fn said(report: &Value) -> &'static str {
    let limits = report["limitations"].to_string();
    match report["verdict"].as_str().unwrap() {
        "pass" if limits.contains("printed no sum of its tests") => BY_CODE,
        "pass" => "pass",
        "inconclusive" => NO,
        _ => "fail",
    }
}

const SMALL: &str = "import { test } from \"node:test\";\nimport assert from \"node:assert\";\nimport { small } from \"../src/pay.js\";\ntest(\"small stays\", () => { assert.strictEqual(small(1), 1); });\n";
const HEAD: &str = "import { test, describe, it, after } from \"node:test\";\nimport assert from \"node:assert\";\nimport { small } from \"../src/pay.js\";\n";
const PAY: &str = "export function small(a) { return a; }\n";
const MAPPED: &str = "[thresholds]\nmax_skipped_tests = 9\n[[requirements]]\nid = \"R-1\"\ntitle = \"stays\"\ntests = [\"small stays\"]\n";

fn declares(title: &str) -> String {
    format!("test(\"{title}\", () => {{ assert.strictEqual(small(2), 2); }});\n")
}

/// What a reporter of Node 22 prints of these titles. One that begins with two
/// spaces is in a suite.
fn listed(reporter: &str, titles: &[&str]) -> String {
    let mut out = String::new();
    let n = titles.len();
    let indent = |t: &str| t.len() - t.trim_start().len();
    for (i, title) in titles.iter().enumerate() {
        let (by, title, i) = (indent(title), title.trim_start(), i + 1);
        let (name, mark) = title.split_once(" # ").unwrap_or((title, ""));
        let mark = if mark.is_empty() {
            String::new()
        } else {
            format!(" # {mark}")
        };
        out += &match reporter {
            "spec" => {
                let point = if mark == " # SKIP" { "﹣" } else { "✔" };
                format!("{:by$}{point} {name} (0.80{i}ms){mark}\n", "")
            }
            "tap" => {
                let p = " ".repeat(2 * by);
                format!(
                    "{p}# Subtest: {name}\n{p}ok {i} - {name}{mark}\n{p}  ---\n{p}  duration_ms: 0.80{i}\n{p}  type: 'test'\n{p}  ...\n"
                )
            }
            _ => {
                let p = if by > 0 { "\t\t" } else { "\t" };
                format!("{p}<testcase name=\"{name}\" time=\"0.00080{i}\" classname=\"test\"/>\n")
            }
        };
    }
    let sum = [
        ("tests", n),
        ("suites", 0),
        ("pass", n),
        ("fail", 0),
        ("cancelled", 0),
        ("skipped", 0),
        ("todo", 0),
        ("duration_ms", 50),
    ];
    let sum = |a: &str, z: &str| sum.map(|(k, n)| format!("{a} {k} {n}{z}\n")).concat();
    match reporter {
        "spec" => out + &sum("ℹ", ""),
        "tap" => format!("TAP version 13\n{out}1..{n}\n{}", sum("#", "")),
        _ => format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<testsuites>\n{out}{}</testsuites>\n",
            sum("\t<!--", " -->")
        ),
    }
}

/// Runs the project of `test/a.test.js`, which has one test, and of `b`. The
/// second requirement is about `title`.
fn run(command: &str, title: &str, files: &[(&str, &str)], out: &str) -> Value {
    let base = [
        ("src/pay.js", PAY),
        ("test/a.test.js", SMALL),
        ("bin/node", PRINTS),
        ("bin/make", PRINTS),
        ("bin/node.out", out),
        ("bin/make.out", out),
    ];
    let second = format!("[[requirements]]\nid = \"R-2\"\ntitle = \"x\"\ntests = ['{title}']\n");
    let more = match title {
        "" => MAPPED.to_string(),
        _ => format!("{MAPPED}{second}"),
    };
    Dir::new(command, &more, &[&base, files].concat()).report()
}

fn node(command: &str, b: &str, more: &[(&str, &str)], out: &str) -> (&'static str, String) {
    let files = [&[("test/b.test.js", b)], more].concat();
    let report = run(command, "", &files, out);
    (said(&report), report.to_string())
}

fn body(text: &str) -> String {
    format!("{HEAD}{text}")
}

// A file of Node's runner that ended itself with `process.exit(0)`, before a
// test of it was reported, counted as one test that passed.
// @req(CP-80)
#[test]
fn a_file_that_node_lists_by_its_name_did_not_run_its_tests() {
    let refund = declares("refund back");
    let own = |import: &str, text: &str| {
        let pay = "import { small } from \"../src/pay.js\";";
        format!("{import}\nimport assert from \"node:assert\";\n{pay}\n{text}")
    };
    let suite =
        "describe(\"s\", () => { it(\"refund back\", () => { assert.ok(small(1)); }); });\n";
    let whole = &["small stays", "test/b.test.js"][..];
    let with = |options: &str| {
        body(&format!(
            "test(\"later\", {options}, () => {{ assert.ok(small(1)); }});\n"
        ))
    };
    let mut wrong = Vec::new();
    let mut expect = |got: (&str, String), want: &str, says: &str, what: String| {
        if got.0 != want || !got.1.contains(says) {
            wrong.push(format!("{what}\n  {} {}", got.0, got.1));
        }
    };
    let bad = [
        body(&refund),
        body(&format!("after(() => process.exit(0));\n{refund}")),
        body(&format!("const at = import.meta.url;\n{refund}")),
        body(suite),
        body(&format!("await {refund}")),
        with("{ timeout: 9, 'skip': false }"),
        own(
            "import { test as check } from \"node:test\";",
            "check('refund back', () => { assert.ok(small(1)); });\n",
        ),
        own(
            "import nt from \"node:test\";",
            "nt.it(`refund back`, () => { assert.ok(small(1)); });\n",
        ),
        // It has the title of a test elsewhere.
        body(&declares("small stays")),
    ];
    for (i, b) in bad.iter().enumerate() {
        // Each form with one reporter, and the first with all.
        let all = ["spec", "tap", "junit"];
        for r in if i == 0 {
            &all[..]
        } else {
            &all[i % 3..=i % 3]
        } {
            let command = format!("node --test --test-reporter={r}");
            let got = node(&command, b, &[], &listed(r, whole));
            // The reason is the true one.
            assert!(!got.1.contains("printed no sum"), "{}", got.1);
            expect(got, NO, "`test/b.test.js` (", format!("{r} {b}"));
        }
    }
    let two = body(&(declares("one") + &refund));
    let part = &["small stays", "one"][..];
    let plain = "import assert from \"node:assert\";\nassert.ok(1);\n".to_string();
    let good = [
        ("", two.clone(), &["small stays", "one", "refund back"][..]),
        ("", body(suite), &["small stays", "  refund back", "s"]),
        // Nothing in it is a test, or what is there may not have run.
        ("", plain.clone(), whole),
        ("", with("{ skip: true }"), whole),
        ("", with("{ 'skip': \"no db\" }"), whole),
        ("", with("{ skip: !process.env.DB }"), whole),
        ("", with("{ ...options }"), whole),
        ("", with("{ skip: true }"), &["small stays", "later # SKIP"]),
        (
            "",
            body(&format!("describe.skip(\"s\", () => {{ {refund} }});\n")),
            whole,
        ),
        (
            "",
            body(&format!("if (process.platform === \"win32\") {refund}")),
            whole,
        ),
        (
            "",
            body(&format!("if (!process.env.DB) process.exit(0);\n{refund}")),
            whole,
        ),
        (
            "",
            body(&format!("process.env.DB || process.exit(0);\n{refund}")),
            whole,
        ),
        (
            "",
            body(&format!("export const helper = () => {{ {refund} }};\n")),
            whole,
        ),
        // It calls a test by its own name.
        (
            "",
            body(&format!(
                "test(import.meta.filename, () => {{ assert.ok(small(1)); }});\n{refund}"
            )),
            whole,
        ),
        (" --test-name-pattern=small", body(&refund), whole),
        (" $ARGS", body(&refund), whole),
        // The run was not given the file, or the test is of no requirement.
        ("", two.clone(), &["small stays"]),
        ("", two.clone(), part),
    ];
    for (i, (options, b, titles)) in good.iter().enumerate() {
        let r = ["spec", "tap"][i % 2];
        let command = format!("node --test --test-reporter={r}{options}");
        let got = node(&command, b, &[], &listed(r, titles));
        expect(got, "pass", "", format!("{command} {titles:?} {b}"));
    }
    // Titles that other files have in part, that no line can hold, or that are
    // the name of a file elsewhere; and a line that a test printed.
    let e2e = |a: &str| body(&(declares(a) + &declares("survives a restart")));
    let list = |titles: &[&str]| listed("spec", titles);
    let printed = format!(
        "ok 1 - test/b.test.js\n{}",
        list(&["small stays", "refund back"])
    );
    let options = (".npmrc", "node-options=--test-name-pattern=small\n");
    let comment = (".npmrc", "# node-options=--test-name-pattern=small\n");
    let got = node("node --test", &body(&refund), &[comment], &list(whole));
    expect(got, NO, "test/b.test.js", "a comment in .npmrc".into());
    let fixture = body(&declares("in it"));
    for (b, more, out) in [
        (declares("add returns -1"), ("test/e2e/c.test.js", e2e("add returns 1").as_str()), list(&["small stays", "add returns -1"])),
        ("for (const m of ['GET', 'PUT']) test(`${m} /`, () => { assert.ok(small(1)); });\n".into(), ("test/e2e/c.test.js", &e2e("GET /")), list(&["small stays", "GET /", "PUT /"])),
        ("test(`selects\n  rows`, () => { assert.ok(small(1)); });\ntest('a\\tb', () => { assert.ok(small(1)); });\n".into(), ("x.txt", ""), list(&["small stays", "selects\n  rows", "a\tb"])),
        (refund.clone(), options, list(whole)),
        (refund.clone(), ("x.txt", ""), printed),
        ("for (const f of files()) test(f, () => { assert.ok(small(1)); });\n".into(), ("fixtures/basic.js", &fixture), list(&["small stays", "basic.js"])),
    ] {
        let got = node("node --test", &body(&b), &[more], &out);
        expect(got, "pass", "", format!("{more:?} {out} {b}"));
    }
    // Beside another runner, in a script, and in a package below.
    let mocha = (
        "bin/mocha",
        "#!/bin/sh\necho '  ✔ refund back'\necho; echo '  1 passing (5ms)'\n",
    );
    let script = (
        "package.json",
        "{\"scripts\": {\"test\": \"node --test\"}}\n",
    );
    let npm = (
        "bin/npm",
        "#!/bin/sh\nprintf '\\n> x@1.0.0 test\\n> node --test\\n\\n'\nnode --test\n",
    );
    for (command, more) in [
        ("node --test && mocha spec", vec![mocha]),
        ("npm test", vec![script, npm]),
        ("make test # node --test", vec![]),
    ] {
        let got = node(command, &body(&refund), &more, &list(whole));
        expect(got, NO, "test/b.test.js", format!("{command}: ended"));
        let all = list(&["small stays", "refund back"]);
        let got = node(command, &body(&refund), &more, &all);
        expect(got, "pass", "", format!("{command}: whole"));
    }
    let other = body(&declares("other"));
    let below = list(&["small stays", "test/c.test.js"]);
    for (package, want) in [("web/package.json", NO), ("web/x.json", "pass")] {
        let more = [("web/test/c.test.js", other.as_str()), (package, "{}")];
        let got = node("node --test", &plain, &more, &below);
        expect(got, want, "", format!("below {package}"));
    }
    // It prints points only, or nothing: then the exit code is all there is.
    let dot = "node --test --test-reporter=dot";
    let got = node(dot, &body(&refund), &[], "..\n");
    expect(got, BY_CODE, "", "dot".into());
    let alone = "node --test --experimental-test-isolation=none";
    let got = node(alone, &body(&refund), &[], "");
    expect(got, BY_CODE, "", "nothing at all".into());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// A mapped test that Node's list does not have was credited, if the list is that
// of `spec` or JUnit on the console: its file ended partway.
// @req(CP-80)
#[test]
fn a_mapped_test_that_is_not_in_nodes_list_is_not_credited() {
    let refund = &declares("refund back");
    let options = refund.replace("\", () =>", "\", slow, () =>");
    assert_ne!(&options, refund);
    let forms = [
        refund.clone(),
        format!("const slow = {{ timeout: 9 }};\n{options}"),
        format!("if (!process.version) throw new Error(\"needs node\");\n{refund}"),
        format!("if (process.platform !== \"win32\") {{ {refund} }}\n"),
        format!("describe(\"s\", () => {{ {refund} }});\n"),
    ];
    let mut wrong = Vec::new();
    let mut expect = |command: &str, title: &str, files: &[(&str, &str)], out: &str, want: &str| {
        let report = run(command, title, files, out);
        let r = &report["requirements"][1];
        let open = r["limitations"]
            .to_string()
            .contains("Node's list does not show");
        let got = match r["status"].as_str().unwrap() {
            "verified" if open => OPEN,
            status => status,
        };
        if got != want {
            wrong.push(format!(
                "{command} {files:?}\n{out}\n  {got}, not {want}: {r}"
            ));
        }
    };
    const OPEN: &str = "verified, and it says that the list does not show it";
    let b = "test/b.test.js";
    for (i, form) in forms.iter().enumerate() {
        let text = body(&(declares("one") + form));
        // TAP has said so before.
        for r in if i == 0 {
            &["spec", "junit", "tap"][..]
        } else {
            &["spec", "junit"][i % 2..=i % 2]
        } {
            let command = format!("node --test --test-reporter={r}");
            let part = listed(r, &["small stays", "one"]);
            expect(&command, "refund back", &[(b, &text)], &part, "not_tested");
            let nested = i + 1 == forms.len();
            let titles = match nested {
                true => &["small stays", "one", "  refund back", "s"][..],
                false => &["small stays", "one", "refund back"],
            };
            let all = listed(r, titles);
            expect(&command, "refund back", &[(b, &text)], &all, "verified");
        }
    }
    let spec = "node --test --test-reporter=spec";
    let two = &body(&(declares("one") + refund));
    let part = &listed("spec", &["small stays", "one"]);
    // The command leaves it out: the reason names the option.
    for option in [
        "--test-name-pattern=one",
        "--test-skip-pattern=refund",
        "--test-only",
        "--test-shard=1/2",
    ] {
        let command = format!("{spec} {option}");
        expect(&command, "refund back", &[(b, two)], part, "not_tested");
        let report = run(&command, "refund back", &[(b, two)], part).to_string();
        let named = format!(
            "leaves tests out by `{}`",
            option.split('=').next().unwrap()
        );
        assert!(report.contains(&named), "{command} {report}");
    }
    // The list is cut: that is said.
    let cut = part.replace("✔ one (0.802ms)\n", "");
    assert_ne!(&cut, part);
    expect(
        &format!("{spec} | tail -10"),
        "refund back",
        &[(b, two)],
        &cut,
        OPEN,
    );
    // Its title is made when it runs, or has a character that no list shows.
    let made = &body(
        "for (const n of [1]) test(`adds ${n} up`, () => { assert.strictEqual(small(n), n); });\n",
    );
    expect(spec, "adds *", &[(b, made)], part, OPEN);
    expect(
        spec,
        "adds *",
        &[(b, made)],
        &listed("spec", &["small stays", "adds 1 up"]),
        "verified",
    );
    let odd = &body(&declares("a\\u0007b"));
    expect(spec, "a*b", &[(b, odd)], part, OPEN);
    // It was skipped, which the list says.
    let skipped = &body(
        "test(\"refund back\", (t) => { if (!process.env.DB) return t.skip(); assert.strictEqual(small(2), 2); });\n",
    );
    let list = &listed("spec", &["small stays", "refund back # SKIP"]);
    expect(spec, "refund back", &[(b, skipped)], list, "not_tested");
    // One with subtests looks like a suite, where there are suites.
    let parts = &body(
        "describe(\"s\", () => { it(\"refund back\", async (t) => { for (const n of [1, 2]) await t.test(`by ${n}`, () => { assert.strictEqual(small(n), n); }); assert.strictEqual(small(2), 2); }); });\n",
    );
    let list = "✔ small stays (0.8ms)\n▶ s\n  ▶ refund back\n    ✔ by 1 (0.1ms)\n    ✔ by 2 (0.1ms)\n  ✔ refund back (0.4ms)\n✔ s (0.5ms)\nℹ tests 4\nℹ suites 1\nℹ pass 4\nℹ fail 0\nℹ cancelled 0\nℹ skipped 0\nℹ todo 0\nℹ duration_ms 50.1\n";
    expect(spec, "refund back", &[(b, parts)], list, "verified");
    // Two runs, of which one has it.
    let runs = &format!("{part}{}", listed("spec", &["refund back"]));
    expect(
        &format!("{spec} test/a.test.js && true"),
        "refund back",
        &[(b, two)],
        runs,
        "verified",
    );
    // Both shards in one command, and one that ended partway in one of them.
    let shards = "#!/bin/sh\ncase \"$*\" in *=1/2*) cat \"$0.one\";; *silent*) ;; *dot*) echo ..;; *) cat \"$0.other\";; esac\n";
    let first = &listed("spec", &["small stays"]);
    let (one, other) = ("bin/node.one", "bin/node.other");
    let both = format!("{spec} --test-shard=1/2 && {spec} --test-shard=2/2");
    for (second, want) in [
        (&["one", "refund back"][..], "verified"),
        (&["one"], "not_tested"),
    ] {
        let second = &listed("spec", second);
        let files = [
            (b, &**two),
            ("bin/node", shards),
            (one, first),
            (other, second),
        ];
        expect(&both, "refund back", &files, "", want);
    }
    // The list is not that of the run which has the test.
    let first = &format!("{spec} --test-shard=1/2");
    let list = &listed("spec", &["small stays"]);
    let files = [
        (b, &**two),
        ("bin/node", shards),
        (one, list),
        (other, list),
    ];
    for more in [
        "node --test --test-reporter=dot b",
        "node --test b > /dev/null",
        "node --test --test-reporter=junit b > r.xml",
    ] {
        let command = format!("{first} && {more}");
        expect(&command, "refund back", &files, "", OPEN);
    }
    // Its title is that of a suite too, or of a test in another file.
    let suite = "✔ small stays (0.8ms)\n✔ one (0.8ms)\n▶ refund back\n  ✔ x (0.1ms)\n✔ refund back (0.4ms)\nℹ tests 3\nℹ suites 1\nℹ pass 3\nℹ fail 0\nℹ cancelled 0\nℹ skipped 0\nℹ todo 0\nℹ duration_ms 50.1\n";
    let c = "test/c.test.js";
    let x = &body(&format!(
        "describe(\"refund back\", () => {{ {} }});\n",
        declares("x")
    ));
    expect(spec, "refund back", &[(b, two), (c, x)], suite, OPEN);
    let same = &body(refund);
    let tagged = &two.replace("test(\"refund", "// @req(R-2)\ntest(\"refund");
    for (times, want) in [(1, OPEN), (2, "verified")] {
        let titles = [&["small stays", "one"][..], &["refund back"; 2][..times]].concat();
        let list = &listed("spec", &titles);
        expect(spec, "none", &[(b, tagged), (c, same)], list, want);
    }
    // It is one of another runner.
    let vitest = &two.replace("node:test", "vitest");
    let points = ("bin/vitest", "#!/bin/sh\necho ' Tests  2 passed (2)'\n");
    expect(
        &format!("{spec} && vitest run"),
        "refund back",
        &[(b, vitest), points],
        part,
        "verified",
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// A suite that is called like a file was taken for the file of its tests.
// @req(CP-80)
#[test]
fn a_suite_that_is_called_like_a_file_is_a_suite() {
    let mut wrong = Vec::new();
    for title in [
        "Node.js",
        "pay.js",
        "src/pay.js",
        "test/b.test.js",
        "${x}.js",
    ] {
        let quote = if title.contains('$') { '`' } else { '"' };
        let test = declares("refund back");
        let text = body(&format!(
            "const x = \"a\";\ntest(\"one\", () => {{ assert.ok(small(1)); }});\ndescribe({quote}{title}{quote}, () => {{ {test} }});\n"
        ));
        let title = title.replace("${x}", "a");
        for r in ["spec", "junit", "tap"] {
            let command = format!("node --test --test-reporter={r}");
            for ran in [true, false] {
                let inner = if ran { "refund back" } else { "x" };
                let sum = |a: &str, z: &str| {
                    format!(
                        "{a} tests 3{z}\n{a} suites 1{z}\n{a} pass 3{z}\n{a} fail 0{z}\n{a} skipped 0{z}\n{a} duration_ms 50{z}\n"
                    )
                };
                let kind = |p: &str, k: &str| {
                    format!("{p}  ---\n{p}  duration_ms: 0.8\n{p}  type: '{k}'\n{p}  ...\n")
                };
                let list = match r {
                    "spec" => format!(
                        "✔ small stays (0.8ms)\n✔ one (0.8ms)\n▶ {title}\n  ✔ {inner} (0.1ms)\n✔ {title} (0.4ms)\n{}",
                        sum("ℹ", "")
                    ),
                    "tap" => format!(
                        "TAP version 13\n# Subtest: small stays\nok 1 - small stays\n{0}# Subtest: one\nok 2 - one\n{0}# Subtest: {title}\n    # Subtest: {inner}\n    ok 1 - {inner}\n{1}    1..1\nok 3 - {title}\n{2}1..3\n{3}",
                        kind("", "test"),
                        kind("    ", "test"),
                        kind("", "suite"),
                        sum("#", "")
                    ),
                    _ => format!(
                        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<testsuites>\n\t<testcase name=\"small stays\" time=\"0.0008\" classname=\"test\"/>\n\t<testcase name=\"one\" time=\"0.0008\" classname=\"test\"/>\n\t<testsuite name=\"{title}\" time=\"0.0004\" disabled=\"0\" errors=\"0\" tests=\"1\" failures=\"0\" skipped=\"0\" hostname=\"h\">\n\t\t<testcase name=\"{inner}\" time=\"0.0001\" classname=\"test\"/>\n\t</testsuite>\n{}</testsuites>\n",
                        sum("\t<!--", " -->")
                    ),
                };
                let report = run(&command, "refund back", &[("test/b.test.js", &text)], &list);
                let status = &report["requirements"][1]["status"];
                let want = if ran { "verified" } else { "not_tested" };
                if status != want {
                    wrong.push(format!("{r} {title} {ran}: {}", report["requirements"][1]));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// A results file of Node lists the file that ended itself as well.
// @req(CP-80)
#[test]
fn a_results_file_of_node_is_read_for_that_too() {
    let b = format!("{HEAD}{}", declares("refund back"));
    let whole = listed("junit", &["small stays", "refund back"]);
    // A test with subtests.
    let (from, to) = ("<testcase name=\"refund", "<testsuite name=\"refund");
    let suite = whole.replace(from, to);
    assert_ne!(suite, whole);
    let junit = "node --test --test-reporter=junit";
    let to_file = format!("{junit} --test-reporter-destination=r.xml");
    let by_shell = format!("{junit} > r.xml");
    for (list, want) in [
        (&listed("junit", &["small stays", "test/b.test.js"]), NO),
        (&whole, "pass"),
        (&suite, "pass"),
    ] {
        let writes = "#!/bin/sh\ncat \"$0.out\" > r.xml\n";
        for (command, node) in [(&to_file, writes), (&by_shell, PRINTS)] {
            let more = format!("results = [\"r.xml\"]\n{MAPPED}");
            let files = [
                ("src/pay.js", PAY),
                ("test/a.test.js", SMALL),
                ("test/b.test.js", &b),
                ("bin/node", node),
                ("bin/node.out", list),
            ];
            let report = Dir::new(command, &more, &files).report();
            assert_eq!(said(&report), want, "{command} {list} {report}");
        }
        let (got, report) = node(junit, &b, &[], list);
        assert_eq!(got, want, "{list} {report}");
    }
}

// Each file that is listed is read once, whatever their number.
// @req(CP-80)
#[test]
fn reading_the_files_that_are_listed_grows_with_them() {
    let scan = |n: usize| {
        let names: Vec<String> = (0..n).map(|i| format!("test/f{i}.test.js")).collect();
        let texts: Vec<String> = (0..n)
            .map(|i| body(&(declares(&format!("first {i}")) + &declares(&format!("last {i}")))))
            .collect();
        let files = names.iter().zip(&texts);
        let files: Vec<(&str, &str)> = files.map(|(n, t)| (n.as_str(), t.as_str())).collect();
        let firsts: Vec<String> = (0..n).map(|i| format!("first {i}")).collect();
        let start = Instant::now();
        for (listed_as, title) in [(&names, ""), (&firsts, "last *")] {
            let mut titles: Vec<&str> = listed_as.iter().map(String::as_str).collect();
            titles.push("small stays");
            let report = run("node --test", title, &files, &listed("spec", &titles));
            assert_eq!(said(&report), NO, "{report}");
        }
        start.elapsed()
    };
    let within = |small: Duration, large: Duration| large < small * 8 + Duration::from_secs(1);
    let (mut small, mut large) = (Duration::MAX, Duration::MAX);
    for _ in 0..4 {
        small = small.min(scan(50));
        large = large.min(scan(200));
        if within(small, large) {
            break;
        }
    }
    assert!(
        within(small, large),
        "50 files took {small:?}, 200 took {large:?}"
    );
}

const DOTS: &str =
    "..                                                                       [100%]\n";
const SUM: &str = "2 passed in 0.01s\n";

const ADD: &str = "def add(a, b):\n    return a + b\n";
const TEST_ADD: &str = "from a import add\n\ndef test_add():\n    assert add(1, 2) == 3\n";

/// Prints what the directory that it is given, or is in, has for it.
const PYTEST: &str = "#!/bin/sh\nfor a; do :; done\n[ -d \"$a\" ] || a=.\ncat \"$a/out\"\n";

// The points of a run that prints no sum were taken for those of a run that did
// not end, if another run beside it has one; and if that run did not end, the
// report did not say that nothing showed it.
// @req(CP-80)
#[test]
fn each_run_of_pytest_is_asked_for_what_it_prints() {
    let whole = &format!("{DOTS}{SUM}");
    let quiet = "[pytest]\naddopts = -qq\n";
    let q = "[pytest]\naddopts = -q\n";
    let red = &DOTS.replace("..", "F.");
    let short = &DOTS.replace("[100%]", "[ 50%]");
    let twice = &format!("{DOTS}{DOTS}");
    let mut wrong = Vec::new();
    for (command, ini, a, b, want) in [
        ("pytest -q a && pytest -qq b", "", whole, DOTS, BY_CODE),
        ("pytest -qq b && pytest -q a", "", whole, DOTS, BY_CODE),
        ("pytest a && pytest b", quiet, whole, DOTS, BY_CODE),
        ("pytest -q a && pytest -q b", q, whole, DOTS, BY_CODE),
        (
            "(cd a && pytest -q) && (cd b && pytest)",
            quiet,
            whole,
            DOTS,
            BY_CODE,
        ),
        (
            "(cd a && pytest -q) && (cd b && pytest -q)",
            q,
            whole,
            DOTS,
            BY_CODE,
        ),
        ("pytest -v a && pytest -qq b", "", whole, DOTS, BY_CODE),
        (
            "pytest -qq a && pytest -qq b",
            "",
            &DOTS.to_string(),
            DOTS,
            BY_CODE,
        ),
        ("pytest -q a && pytest -q b", "", whole, whole, "pass"),
        // It ended after a test, and only the remark tells.
        ("pytest -q a && pytest -qq b", "", whole, ".", BY_CODE),
        ("pytest -v a && pytest -qq b", "", whole, "", BY_CODE),
        // A failure among the points, or points that stop.
        ("pytest -q a && pytest -qq b", "", whole, red, NO),
        ("pytest -q a && pytest -qq b", "", whole, "F", NO),
        ("pytest -q a && pytest -qq b", "", whole, short, NO),
        ("pytest -qq b", "", whole, red, NO),
        // One of them had to print a sum.
        ("pytest -q a && pytest -q b", "", whole, DOTS, NO),
        ("pytest -q a && pytest -q b", "", whole, ".", NO),
        (
            "pytest -q a && pytest -qq b",
            "",
            &DOTS.to_string(),
            DOTS,
            NO,
        ),
        (
            "pytest -qq b && pytest -q a",
            "",
            &DOTS.to_string(),
            DOTS,
            NO,
        ),
        ("pytest -q a && pytest -qq b", "", whole, twice, NO),
    ] {
        let d = Dir::new(
            command,
            "",
            &[
                ("a.py", ADD),
                ("a/test_a.py", TEST_ADD),
                ("a/out", a),
                ("b/out", b),
                ("b/pytest.ini", ini),
                ("bin/pytest", PYTEST),
            ],
        );
        let report = d.report();
        let limits = report["limitations"].to_string();
        // The remark names the run that it is about.
        let is_named = want != BY_CODE || limits.contains("`pytest");
        if said(&report) != want || !is_named {
            wrong.push(format!("{command} {ini:?} {a:?} {b:?}: {report}"));
        }
    }
    // Of other runners, too: each run that prints none is named.
    let dot = (
        "node --test --test-reporter=dot && pytest -q a",
        "`node --test --test-reporter=dot` printed no sum",
    );
    let mvn = ("mvn -q test && pytest -q a", "`mvn -q test` printed no sum");
    for (command, says) in [dot, mvn] {
        let d = Dir::new(
            command,
            "",
            &[
                ("a.py", ADD),
                ("a/test_a.py", TEST_ADD),
                ("a/out", whole),
                ("bin/pytest", PYTEST),
                ("bin/node", "#!/bin/sh\necho ..\n"),
                ("bin/mvn", "#!/bin/sh\n"),
            ],
        );
        let report = d.report();
        if said(&report) != BY_CODE || !report["limitations"].to_string().contains(says) {
            wrong.push(format!("{command}: {report}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A broker that runs the command where it is told to, without a sandbox.
const BROKER: &str = r#"#!/bin/sh
if [ "$1" = capabilities ]; then
  zeros=0000000000000000000000000000000000000000000000000000000000000000
  echo '{"contract_versions":["broker.exec/v1"],"isolation":["broker"],"layers":[{"name":"x","ok":true}],"policy_digest":"sha256:'$zeros'"}'
  exit
fi
PATH="$PWD/bin:$PATH"; pytest >&1
echo '{"version":"broker.exec/v1","state":"succeeded","exit_code":0}' > "$5"
"#;

// In the broker the tests run in a copy of the project, and the `rootdir` that
// pytest prints was taken for that of another project.
// @req(CP-80)
#[test]
fn a_run_in_the_broker_is_in_the_project() {
    let run = |name: &'static str, rootdir: &str, results: &str| {
        let pytest = format!(
            "#!/bin/sh\nd=$(cd \"{rootdir}\" && pwd -P)\necho '============================= test session starts =============================='\necho \"rootdir: $d\"\necho 'collected 1 item'\necho\necho \"tests/test_a.py::test_add PASSED [100%]\"\necho\necho '============================== 1 passed in 0.01s ==============================='\n{results}"
        );
        let more = "results = [\"r.xml\"]\n[[requirements]]\nid = \"R-1\"\ntitle = \"adds\"\ntests = [\"test_add\"]\n";
        let d = Dir::called(
            name,
            "pytest -v",
            more,
            &[
                ("a.py", ADD),
                ("tests/test_a.py", TEST_ADD),
                ("bin/pytest", &pytest),
                ("bin/broker", BROKER),
            ],
        );
        // The same test in a directory that is not in the project.
        std::fs::create_dir_all(d.path("../other/tests")).unwrap();
        let test = std::fs::read(d.path("tests/test_a.py")).unwrap();
        std::fs::write(d.path("../other/tests/test_a.py"), test).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["verify", ".", "--format", "json", "--exec-mode", "brokered"])
            .current_dir(d.path(""))
            .env("CODEPROOF_BROKER", d.path("bin/broker"))
            .env("CODEPROOF_CACHE_DIR", d.path("../cache"))
            .env("OTHER", d.path("../other"))
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let report: Value = serde_json::from_str(&text)
            .unwrap_or_else(|_| panic!("{text} {}", String::from_utf8_lossy(&out.stderr)));
        let r = &report["requirements"][0];
        let root = d.path("").canonicalize().unwrap();
        (
            r["evidence_level"].as_str().unwrap_or_default().to_string(),
            report.to_string(),
            root,
        )
    };
    let (level, report, root) = run("repo", ".", "");
    assert_eq!(level, "tested", "{report}");
    // The report names the project, and not the copy, which is gone.
    assert!(
        report.contains(&format!("rootdir: {}\\n", root.display())),
        "{report}"
    );
    // One that is elsewhere is none of this project.
    let (level, report, _) = run("repo", "$OTHER", "");
    assert_ne!(level, "tested", "{report}");
    // Also in a results file.
    let file = "echo '<testsuites><testsuite name=\"p\" tests=\"1\" failures=\"0\" errors=\"0\" skipped=\"0\"><testcase name=\"test_add\" file=\"'$PWD'/tests/test_a.py\" time=\"0.1\"/></testsuite></testsuites>' > r.xml\n";
    let (level, report, _) = run("repo", ".", file);
    assert_eq!(level, "tested", "{report}");
    // One in JSON, of a project with signs in its path that JSON writes in
    // another way.
    let json = "echo '{\"results\":{\"summary\":{\"tests\":1,\"passed\":1,\"failed\":0},\"tests\":[{\"name\":\"test_add\",\"status\":\"passed\",\"duration\":1,\"filePath\":\"'$PWD'/tests/test_a.py\"}]}}' > r.xml\n";
    for name in ["repo", "a\"b", "a\\Users"] {
        let (level, report, _) = run(name, "$OTHER", json);
        assert_eq!(level, "tested", "{name}: {report}");
    }
}

// `if code > 1` lets a failure pass, which `m.Run` tells with 1.
// @req(CP-80)
#[test]
fn a_test_main_that_only_stops_at_more_than_a_failure_is_reported() {
    for (body, drops) in [
        (
            "code := m.Run(); if code > 1 { os.Exit(code) }; os.Exit(0)",
            true,
        ),
        (
            "code := m.Run(); if code >= 2 { os.Exit(code) }; os.Exit(0)",
            true,
        ),
        (
            "code := m.Run(); if code == 2 { panic(code) }; os.Exit(0)",
            true,
        ),
        (
            "code := m.Run(); if code > 0 { os.Exit(code) }; os.Exit(0)",
            false,
        ),
        (
            "code := m.Run(); if code >= 1 { os.Exit(1) }; os.Exit(0)",
            false,
        ),
        (
            "code := m.Run(); if code == 1 { os.Exit(1) }; os.Exit(0)",
            false,
        ),
        (
            "code := m.Run(); if code > 1 { stop() } else { os.Exit(code) }; os.Exit(0)",
            false,
        ),
        (
            "code := m.Run(); if code > 1 { stop() }; os.Exit(code)",
            false,
        ),
        ("code := m.Run(); if code > 1 { stop() }", false),
        (
            "n := count(); if n > 1 { os.Exit(m.Run()) }; os.Exit(0)",
            false,
        ),
        (
            "code := m.Run(); if (1 < code) { os.Exit(code) }; os.Exit(0)",
            true,
        ),
        (
            "code := m.Run(); if 0 < code { os.Exit(code) }; os.Exit(0)",
            false,
        ),
        (
            "code := m.Run(); if code < 2 { os.Exit(code) }; os.Exit(0)",
            false,
        ),
        ("if !hasDB() { return }; os.Exit(m.Run())", false),
    ] {
        let source = format!(
            "package x\n\nimport (\n\t\"os\"\n\t\"testing\"\n)\n\nfunc TestMain(m *testing.M) {{ {body} }}\n\nfunc TestAdd(t *testing.T) {{\n\tif add(1, 2) != 3 {{\n\t\tt.Fatal(\"add\")\n\t}}\n}}\n"
        );
        let found = codeproof::analyzer::analyze_source(
            "x_test.go",
            codeproof::language::Language::Go,
            &source,
        )
        .unwrap();
        let is_found = format!("{:?}", found.findings).contains("exits 0 whatever `m.Run` returns");
        assert_eq!(is_found, drops, "{body}: {:?}", found.findings);
    }
}

// `min_line_coverage = 0.9` asks for 0.9 %, and nothing said so.
// @req(CP-80)
#[test]
fn a_share_in_the_place_of_a_percentage_is_pointed_out() {
    for (value, says) in [
        ("0.9", Some("If 90 % is meant, write 90")),
        ("0.005", Some("If 0.5 % is meant, write 0.5")),
        ("0", None),
        ("1", None),
        ("90", None),
    ] {
        for (key, table) in [
            ("min_line_coverage", "[requirements.evidence]"),
            ("min_branch_coverage", "[requirements.evidence]"),
            ("min_mutation_score", "[requirements.evidence]"),
            ("min_mutation_score", "[thresholds]"),
        ] {
            let more = format!(
                "[[requirements]]\nid = \"R-1\"\ntitle = \"adds\"\n{table}\n{key} = {value}\n"
            );
            let d = Dir::new("true", &more, &[]);
            let doctor = codeproof::doctor::run_doctor(&d.path(""));
            let config = doctor
                .checks
                .iter()
                .find(|c| c.name == "codeproof.toml")
                .unwrap();
            assert!(config.ok, "{config:?}");
            let limits = d.report()["limitations"].to_string();
            for text in [&config.detail, &limits] {
                let is_told = text.contains(&format!("{key} = {value} asks for {value} %"));
                assert_eq!(is_told, says.is_some(), "{key} = {value}: {text}");
                assert!(says.is_none_or(|s| text.contains(s)), "{text}");
            }
        }
    }
}
