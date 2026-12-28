//! 1.0.0-rc.9: what a tagged subtest runs, what a comparison with an earlier
//! commit is made against, and which code a call reaches (CP-76, the static
//! part of the 1.0.0-rc.8 audit, its findings T1 to T7, T9 and T10).
//!
//! The cases are in `fixtures/static/rc9_*.json`: small repositories, each
//! defect beside controls that keep their verdict. What a test runner printed
//! for them was recorded, so none has to be there.

use codeproof::analyzer::{PackageIndex, ScannedFile, analyze_source};
use codeproof::language::Language;
use serde_json::Value;
use std::path::Path;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

#[path = "support/served.rs"]
mod served;

fn write(root: &Path, files: &Value) {
    for (path, text) in files.as_object().unwrap() {
        let p = root.join(path);
        let Some(text) = text.as_str() else {
            std::fs::remove_file(p).unwrap();
            continue;
        };
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
}

fn codeproof(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(args)
        .current_dir(root)
        .output()
        .unwrap()
}

fn json(o: &Output) -> Value {
    serde_json::from_slice(&o.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&o.stderr)))
}

fn strings(v: &Value) -> Vec<&str> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// Runs `check` over the cases, some at a time, and reports all that differ.
fn each(cases: Vec<(&String, &Value)>, check: impl Fn(&str, &Value) -> Option<String> + Sync) {
    let next = AtomicUsize::new(0);
    let wrong = Mutex::new(Vec::new());
    served::hold();
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some((name, case)) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if let Some(why) = check(name, case) {
                        wrong.lock().unwrap().push(format!("{name}: {why}"));
                    }
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Verifies every subtest case of a language.
fn subtests(language: &str, at_least: usize) {
    let text = include_str!("../fixtures/static/rc9_subtest_cases.json");
    let all: Value = serde_json::from_str(text).unwrap();
    let cases: Vec<_> = all["cases"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, c)| c["lang"] == language)
        .collect();
    assert!(cases.len() >= at_least, "{} cases", cases.len());
    each(cases, |_, case| {
        let repo = tempfile::tempdir().unwrap();
        write(repo.path(), &all["common"][language]);
        write(repo.path(), &case["files"]);
        let report = served::verify(repo.path());
        let r = &report["requirements"][0];
        let status = r["status"].as_str().unwrap();
        let has = |of: &str, text: &str| strings(&r[of]).iter().any(|l| l.contains(text));
        let none = has("reasons", "no check was found");
        // Whatever was not followed, the report says so and what to do.
        let notes = strings(&r["limitations"]);
        let unread = notes
            .iter()
            .any(|l| l.contains("it is not known whether") && l.contains(" in the subtest"));
        let got = match status {
            _ if none => "unchecked",
            "verified" if unread => "unknown",
            s => s,
        };
        (got != case["want"] || none && status == "verified")
            .then(|| format!("want {}, got {got}: {}", case["want"], r))
    });
}

/// Repositories in which a subtest hands an object to the tested code: each way
/// of putting a function into it, under each name that it can have.
struct Handed {
    of: &'static Value,
    files: serde_json::Map<String, Value>,
    /// The function that is put in, the way, and the name.
    names: Vec<String>,
    toml: String,
    ran: String,
}

impl Handed {
    /// With the functions `values`, and the ways `ways` of the list `list`.
    fn new(of: &'static Value, values: &[usize], ways: &[(&str, &'static Value)]) -> Self {
        let text = |v: &'static Value| v.as_str().unwrap_or("");
        let list = |v: &'static Value| v.as_array().map_or(&[][..], Vec::as_slice);
        let mut out = Handed {
            of,
            files: of["files"].as_object().unwrap().clone(),
            names: Vec::new(),
            toml: text(&of["toml"]).into(),
            ran: text(&of["ran"][1]).into(),
        };
        let test = text(&of["test"][0]);
        let direct = text(&of["uses"][0][3]);
        for (value, (kind, way)) in values.iter().flat_map(|v| ways.iter().map(move |w| (v, w))) {
            let put = text(&way[1]);
            let fun = [text(&of["defs"][value]), text(&of["values"][value])];
            let itself = *kind == "more" && put.contains("Test::");
            let few = strings(&of["more_uses"]);
            let uses = list(&of["uses"]).iter().filter(|u| {
                let name = text(&u[0]);
                *kind == "puts" || few.contains(&name) && (name == "itself" || !itself)
            });
            for u in uses {
                let top = format!("{put}\n\n{}", text(&u[1]));
                let with = [&top, "", "", text(&u[2]), text(&u[3]), "gw", "gw"];
                let name = format!("{value}, {}, {}", text(&way[0]), text(&u[0]));
                out.add(name, test, with, fun);
            }
            let one = match (*kind, itself) {
                ("puts", _) => usize::MAX,
                (_, itself) => usize::from(!itself),
            };
            for f in list(&of["forms"]).iter().take(one) {
                let kit = f[1].as_object().unwrap();
                if kit.is_empty() && *kind == "more" {
                    continue;
                }
                let name = format!("{value}, {}, imported: {}", text(&way[0]), text(&f[0]));
                let object = text(&f[3]);
                let short = if object.ends_with(".Gw") { "Gw" } else { "gw" };
                let top = if kit.is_empty() { put } else { "" };
                let with = [top, text(&f[2]), text(&f[4]), "", direct, object, short];
                out.add(name, test, with, fun);
                let with = [put, text(&f[2]), text(&f[4]), "", direct, object, short];
                for (path, t) in kit {
                    out.fill(path, t.as_str().unwrap(), with, fun);
                }
            }
        }
        let end = text(&of["ran"][3]).replace("$I", &out.names.len().to_string());
        let ran = out.ran.clone() + &end;
        out.files.insert(text(&of["ran"][0]).into(), ran.into());
        out.files
            .insert("codeproof.toml".into(), out.toml.clone().into());
        out
    }

    fn add(&mut self, name: String, path: &str, with: [&str; 7], fun: [&str; 2]) {
        self.names.push(name);
        let (i, n) = (self.names.len(), format!("{:04}", self.names.len()));
        self.fill(path, self.of["test"][1].as_str().unwrap(), with, fun);
        let ran = self.of["ran"][2].as_str().unwrap();
        self.ran += &ran.replace("$N", &n).replace("$I", &i.to_string());
        self.toml += &format!(
            "\n[[requirements]]\nid = \"CASE-{n}\"\ntitle = \"{n}\"\nfiles = [\"{}\"]\ntests = [\"CASE-{n}\"]\n",
            self.of["src"].as_str().unwrap()
        );
    }

    fn fill(&mut self, path: &str, text: &str, with: [&str; 7], fun: [&str; 2]) {
        let n = format!("{:04}", self.names.len());
        let [top, import, extra, before, call, object, short] = with;
        let indent = self.of["indent"].as_u64().unwrap_or(0) as usize;
        let call = call.replace('\n', &format!("\n{}", " ".repeat(indent)));
        let all = [
            ("$T", top),
            ("$I", import),
            ("$X", extra),
            ("$P", before),
            ("$C", &call),
            ("$G", object),
            ("$W", short),
            ("$D", fun[0]),
            ("$V", fun[1]),
            ("$N", &n),
        ];
        let text = all
            .iter()
            .fold(text.to_string(), |t, (of, with)| t.replace(of, with));
        self.files.insert(path.replace("$N", &n), text.into());
    }

    /// The cases with another verdict than they may have, and how many of those
    /// whose function checks nothing are refused.
    fn wrong(&self) -> (Vec<String>, usize) {
        let repo = tempfile::tempdir().unwrap();
        write(repo.path(), &Value::Object(self.files.clone()));
        let report = served::verify(repo.path());
        let all = report["requirements"].as_array().unwrap();
        assert_eq!(all.len(), self.names.len());
        let (mut wrong, mut refused) = (Vec::new(), 0);
        for (name, r) in self.names.iter().zip(all) {
            let has = |of: &str, text: &str| strings(&r[of]).iter().any(|l| l.contains(text));
            let none = has("reasons", "no check was found");
            let checked = r["status"] == "verified";
            let note = has("limitations", "it is not known whether");
            let plain = name.starts_with("1, ");
            refused += usize::from(plain && none);
            let is_right = match plain {
                false => checked,
                true => none || checked && note,
            };
            if !is_right || none == checked {
                wrong.push(format!("{name}: {r}"));
            }
        }
        (wrong, refused)
    }
}

/// Each function that is put in with each way, in a repository of its own, and
/// all of a language in one.
fn handed(language: &str, refused: usize) {
    static ALL: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../fixtures/static/rc9_held_cases.json")).unwrap()
    });
    let of = &ALL[language];
    let of_list = |l: &'static str| of[l].as_array().into_iter().flatten().map(move |w| (l, w));
    let ways: Vec<_> = of_list("puts").chain(of_list("more")).collect();
    let single = ways
        .iter()
        .flat_map(|w| [0, 1].map(|v| (vec![v], vec![*w])));
    let all: Vec<_> = single.chain([(vec![0, 1], ways.clone())]).collect();
    let next = AtomicUsize::new(0);
    let sum = Mutex::new((Vec::new(), 0));
    served::hold();
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some((values, ways)) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let (wrong, n) = Handed::new(of, values, ways).wrong();
                    let mut sum = sum.lock().unwrap();
                    sum.0.extend(wrong);
                    // How many it is among all others depends on them.
                    sum.1 += if values.len() == 1 { n } else { 0 };
                }
            });
        }
    });
    let (wrong, n) = sum.into_inner().unwrap();
    let first = &wrong[..wrong.len().min(20)];
    assert!(wrong.is_empty(), "{}: {}", wrong.len(), first.join("\n"));
    assert!(n >= refused, "{language}: {n} without a check are refused");
}

// T1: a tag on `t.Run("refund", testRefund)` was verified though `testRefund`
// checks nothing: only a body written in the call was read. It is now followed
// to its definition: a function, a method value, a closure in a variable, a
// field of a table's row, what a wrapper is given. One that checks something
// stays verified, and one that is not found stays so too, with a note.
//
// Of what it runs, a test is refused only when nothing can fail it for
// certain: a helper with a small interface of its own, or one that panics, was
// taken for nothing, and a wrapper round an empty function for a check. Where
// a handle goes out of sight (another module, a fake that the tested code may
// call) the credit stays, with the note.
//
// Code under test that throws or panics is no check, as for a whole test: a
// subtest that only calls it was verified with a note. In a helper of the tests,
// and with a name like a check, there is a note.
//
// A fake that got its check only after it was made (`till.On = func…`, a map, a
// variable of the package, a function that fills it in) was read as it was
// declared, and refused. It has the note now; plain data that is put in changes
// nothing. The same for the languages below.
// @req(CP-76)
#[test]
fn what_a_go_subtest_runs_is_followed_to_its_definition() {
    subtests("go", 172);
}

// The same for `t.test("refund", refund)` of node:test.
// @req(CP-76)
#[test]
fn what_a_javascript_subtest_runs_is_followed_to_its_definition() {
    subtests("js", 140);
}

// The same for `with self.subTest("refund"):` of unittest. An assertion that is
// handed on by its name (`self.addCleanup(self.assertEqual, …)`) was refused.
// @req(CP-76)
#[test]
fn what_a_python_subtest_runs_is_followed_to_its_definition() {
    subtests("python", 37);
}

// The same for JUnit's dynamic tests: `this::refund`, a variable, a supplier.
// A lambda of one expression gave its value back, so a future that nobody waits
// for was taken for a check; `Executable` drops it.
// @req(CP-76)
#[test]
fn what_a_dynamic_test_runs_is_followed_to_its_definition() {
    subtests("java", 71);
    subtests("kotlin", 57);
}

// A subtest whose only check can never fail (`if false`, after a `return`, a
// value and itself, a closure that nobody calls) was verified without a note:
// for subtests the assertions were counted as they are written, and for whole
// tests as they can run. There is one reading now. Each shape of a check is a
// whole test, a body in the call, one that is handed over and a helper: where
// the test is flagged, no subtest is verified without the note, and where it is
// not, none is refused.
// @req(CP-76)
#[test]
fn a_check_counts_in_a_subtest_as_it_does_in_a_test() {
    let text = include_str!("../fixtures/static/rc9_shape_cases.json");
    let all: Value = serde_json::from_str(text).unwrap();
    let cases: Vec<_> = all.as_object().unwrap().iter().collect();
    assert_eq!(cases.len(), 5);
    each(cases, |_, case| {
        let repo = tempfile::tempdir().unwrap();
        write(repo.path(), &case["files"]);
        let report = served::verify(repo.path());
        let findings: Vec<_> = report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| {
                let kind = f["kind"].as_str().unwrap();
                kind.contains("assertion") || kind == "skipped_test"
            })
            .map(|f| f["symbol"].as_str().unwrap_or("").to_lowercase())
            .collect();
        let of = |form: &str, n: usize| {
            let id = format!("{form}-{n:02}");
            let all = report["requirements"].as_array().unwrap();
            all.iter().find(|r| r["id"] == id.as_str())
        };
        let shapes = strings(&case["shapes"]);
        let (mut flagged, mut wrong) = (0, Vec::new());
        for (i, shape) in shapes.iter().enumerate() {
            let n = i + 1;
            let names = ["", "_", " "].map(|s| format!("whole{s}{n:02}"));
            let none = findings.iter().any(|m| names.iter().any(|t| m.contains(t)));
            flagged += usize::from(none);
            for form in ["INLINE", "GIVEN", "CALLED"] {
                // `subTest` of Python is handed no function.
                let Some(r) = of(form, n) else { continue };
                let says = |of: &str, text: &str| strings(&r[of]).iter().any(|l| l.contains(text));
                let noted = says("limitations", "it is not known whether");
                let refused = says("reasons", "no check was found");
                if none && r["status"] == "verified" && !noted || !none && refused {
                    wrong.push(format!("{shape}, {form}, flagged: {none}: {r}"));
                }
            }
        }
        let some = flagged >= 10 && flagged < shapes.len();
        (!some || !wrong.is_empty()).then(|| format!("{flagged} flagged; {}", wrong.join("\n")))
    });
}

/// A project in JavaScript with `tests` in one file, and the status of each of
/// its `n` requirements, with whether it has the note.
fn verified(helpers: &str, tests: &[&str]) -> Vec<(String, bool)> {
    let repo = tempfile::tempdir().unwrap();
    let mut toml = String::from("[project]\nname = \"pay\"\ntest_command = \"cat saved.txt\"\n");
    let mut saved = String::from("TAP version 13\n");
    let mut source = format!(
        "import {{ test }} from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport {{ settle }} from \"../pay.js\";\n{helpers}\n"
    );
    for (i, fill) in tests.iter().enumerate() {
        source += &format!(
            "test(\"pays {i}\", async (t) => {{\n  const own = {{ charge() {{}} }};\n  {fill}\n  assert.equal(settle(own, 0), 0);\n  // @req(PAY-{i})\n  await t.test(\"sub\", () => {{ settle(own, 4); }});\n}});\n"
        );
        saved += &format!(
            "# Subtest: pays {i}\n    # Subtest: sub\n    ok 1 - sub\n    1..1\nok {} - pays {i}\n",
            i + 1
        );
        toml += &format!(
            "\n[[requirements]]\nid = \"PAY-{i}\"\ntitle = \"{i}\"\nfiles = [\"pay.js\"]\ntests = [\"PAY-{i}\"]\n"
        );
    }
    saved += &format!("1..{0}\n# tests {0}\n# pass {0}\n# fail 0\n", tests.len());
    let product =
        "export function settle(gateway, n) {\n  if (n > 0) gateway.charge(n);\n  return n;\n}\n";
    let files = serde_json::json!({
        "package.json": "{ \"name\": \"pay\", \"type\": \"module\" }\n",
        "pay.js": product,
        "test/pay.test.js": source,
        "saved.txt": saved,
        "codeproof.toml": toml,
    });
    write(repo.path(), &files);
    let report = served::verify(repo.path());
    let all = report["requirements"].as_array().unwrap().iter();
    all.map(|r| {
        let notes = strings(&r["limitations"]);
        let note = notes.iter().any(|l| l.contains("it is not known whether"));
        (r["status"].as_str().unwrap().to_string(), note)
    })
    .collect()
}

// Helpers that hand an object on in a circle were judged by what had been found
// when the first of them was still open: whether a subtest was refused depended
// on the test before it. And after eight helpers the search ended as if there
// were nothing. A limit that is reached says that it is not known, and nothing
// is kept that is not complete.
// @req(CP-76)
#[test]
fn a_chain_of_helpers_is_followed_in_any_order_of_the_tests() {
    let chain = |n: usize, circle: bool, fills: Option<usize>, one_name: bool| {
        rep(n, |i| {
            let x = if one_name {
                "x".into()
            } else {
                format!("x{i}")
            };
            let fill = match fills {
                Some(at) if at == i => format!("{x}.charge = (n) => {{ assert.equal(n, 5); }};"),
                _ => format!("{x}.limit = 4;"),
            };
            let next = match i + 1 {
                next if next < n => format!("f{next}({x}, d - 1);"),
                _ if circle => format!("f0({x}, d - 1);"),
                _ => String::new(),
            };
            format!("function f{i}({x}, d) {{\n  {fill}\n  if (d > 0) {{ {next} }}\n}}\n")
        })
    };
    let known = ("verified".to_string(), true);
    for (n, circle, at) in [
        (3, true, 1),
        (4, true, 0),
        (9, false, 8),
        (40, false, 39),
        (40, true, 20),
    ] {
        for one_name in [true, false] {
            let calls: Vec<String> = (0..n.min(4)).map(|i| format!("f{i}(own, 60);")).collect();
            let calls: Vec<&str> = calls.iter().map(String::as_str).collect();
            // Each that comes to the helper which fills it, whatever is before.
            let calls = if circle { &calls[..] } else { &calls[..1] };
            let turned: Vec<&str> = calls.iter().rev().copied().collect();
            for calls in [calls, &turned[..]] {
                let got = verified(&chain(n, circle, Some(at), one_name), calls);
                assert!(
                    got.iter().all(|g| *g == known),
                    "{n} {circle} {calls:?}: {got:?}"
                );
                let none = verified(&chain(n, circle, None, one_name), calls);
                let refused = none.iter().all(|(status, _)| status != "verified");
                assert!(refused, "{n} {circle} {calls:?}: {none:?}");
            }
        }
    }
}

// A subtest that hands an object of the tests to the tested code was refused
// wherever no change to that object was seen, and there was always one more way
// to put a check into one: under another name, by an import with `as`, in a
// class or a loop, by a helper. It is refused now only when all that is done
// with the object is understood and none of it brings a check; otherwise it
// keeps its credit with the note. Each way of putting a function in is tried
// under each name: one that checks is never refused, and one that does not is
// never credited without a note. How many of those are refused may only grow.
// @req(CP-76)
#[test]
fn an_object_of_a_javascript_test_holds_no_check_only_for_certain() {
    handed("js", 786);
    handed("ts", 84);
}

// The same in Python: attributes, `setattr`, `vars`, mocks, hooks of a class.
// @req(CP-76)
#[test]
fn an_object_of_a_python_test_holds_no_check_only_for_certain() {
    handed("python", 416);
}

// The same in Go: fields, methods, what is embedded, another file or package.
// @req(CP-76)
#[test]
fn an_object_of_a_go_test_holds_no_check_only_for_certain() {
    handed("go", 293);
}

// The same in Java and Kotlin: fields, setters, what a class inherits, `apply`.
// @req(CP-76)
#[test]
fn an_object_of_a_jvm_test_holds_no_check_only_for_certain() {
    handed("java", 259);
    handed("kotlin", 294);
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let to = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), &to).unwrap();
        }
    }
}

fn git(root: &Path, args: &[&str]) {
    let o = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "maintenance.auto=false"])
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

// T6: `scan --diff` judged the base by the configuration of the change. A
// finding that the change causes, by dropping `asyncio_mode = auto` or
// `python_files`, was then "there before" and hidden. The base is read as it
// was, with all its files. T10: of two findings in one line only the kind was
// compared. What is really old stays hidden.
// @req(CP-76)
#[test]
fn a_finding_was_there_before_only_if_the_base_has_it() {
    let text = include_str!("../fixtures/static/rc9_diff_cases.json");
    let all: Value = serde_json::from_str(text).unwrap();
    let cases: Vec<_> = all.as_object().unwrap().iter().collect();
    assert!(cases.len() >= 34, "{} cases", cases.len());
    // One empty repository, copied for each case.
    let empty = tempfile::tempdir().unwrap();
    git(empty.path(), &["init", "-q", "-b", "main", "--template="]);
    each(cases, |_, case| {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path();
        copy(empty.path(), root);
        write(root, &case["base"]);
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "base"]);
        write(root, &case["change"]);
        let args = ["scan", ".", "--no-cache", "--diff", "HEAD", "--format"];
        let o = codeproof(root, &[&args[..], &["json"]].concat());
        let report = json(&o);
        let mut shown: Vec<String> = report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                let file = Path::new(f["file"].as_str().unwrap()).file_name().unwrap();
                format!("{}:{}", file.to_string_lossy(), f["line"])
            })
            .collect();
        shown.sort();
        let said = String::from_utf8_lossy(&o.stderr);
        let hidden = case["hidden"].as_u64().unwrap_or(0);
        let hides = match hidden {
            0 => !said.contains(" finding(s) in files"),
            n => said.contains(&format!("{n} finding(s) in files")),
        };
        let noted = said.contains(case["note"].as_str().unwrap_or(""));
        (shown != strings(&case["shown"]) || !hides || !noted)
            .then(|| format!("want {}, got {shown:?}: {said}", case["shown"]))
    });
}

// All that a comparison touches was kept in memory. Only a part of it is now,
// and what comes after that is read when it is asked for: here `pytest.ini`.
// @req(CP-76)
#[test]
fn a_large_comparison_still_reads_the_base_of_its_configuration() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    let line = "\"a line of a large file\",\n".repeat(120_000);
    let data = |end: &str| {
        for i in 0..6 {
            std::fs::write(root.join(format!("data{i}.json")), format!("[{line}{end}]")).unwrap();
        }
    };
    let ini = |line: &str| serde_json::json!({ "pytest.ini": format!("[pytest]\n{line}\n") });
    git(root, &["init", "-q", "-b", "main"]);
    write(
        root,
        &serde_json::json!({
            "tests/test_empty.py": "from price import total\n\n\ndef test_empty():\n    assert total([]) == 0\n",
            "tests/price_checks.py": "from price import total\n\n\ndef test_total():\n    assert total([1, 2]) == 3\n",
            "price.py": "def total(p):\n    return sum(p)\n",
            "codeproof.toml": "[project]\nname = \"shop\"\ntest_command = \"pytest -v\"\n",
        }),
    );
    write(root, &ini("python_files = *_checks.py"));
    data("1");
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "base"]);
    data("2");
    let shown = || {
        let args = ["scan", ".", "--no-cache", "--diff", "HEAD", "--format"];
        let report = json(&codeproof(root, &[&args[..], &["json"]].concat()));
        report["findings"].as_array().unwrap().len()
    };
    // Still collected.
    write(root, &ini("python_files = *_checks.py *_more.py"));
    assert_eq!(shown(), 0);
    // The change leaves the file out, which it was not before.
    write(root, &ini("addopts = -q"));
    assert_eq!(shown(), 1);
    // It was left out before.
    git(root, &["commit", "-qam", "base"]);
    data("3");
    write(root, &ini("addopts = -v"));
    assert_eq!(shown(), 0);
}

/// Scans every case of an item.
fn item(id: &str, at_least: usize) {
    let text = include_str!("../fixtures/static/rc9_tags_cases.json");
    let all: Value = serde_json::from_str(text).unwrap();
    let cases: Vec<_> = all[id].as_object().unwrap().iter().collect();
    assert!(cases.len() >= at_least, "{id}: {} cases", cases.len());
    each(cases, |_, case| {
        let repo = tempfile::tempdir().unwrap();
        write(repo.path(), &case["files"]);
        // The exit code counts too, so by the command, though without git.
        let mut scan = served::quiet(Command::new(env!("CARGO_BIN_EXE_codeproof")));
        scan.args(["scan", ".", "--format", "json", "--no-cache"])
            .current_dir(repo.path());
        let o = scan.output().unwrap();
        let report = json(&o);
        let all = report["findings"].as_array().unwrap();
        let mut got: Vec<String> = all
            .iter()
            .map(|f| {
                let text = |k: &str| f[k].as_str().unwrap();
                format!("{}:{}:{}", text("kind"), text("file"), f["line"])
            })
            .collect();
        got.sort();
        let says = |text: &str| all.iter().any(|f| f["message"] == text);
        let missing: Vec<_> = strings(&case["says"])
            .into_iter()
            .filter(|t| !says(t))
            .collect();
        (got != strings(&case["findings"])
            || !missing.is_empty()
            || report["test_cases_found"] != case["tests"]
            || o.status.code() != case["exit"].as_i64().map(|c| c as i32))
        .then(|| {
            format!(
                "got {got:?}, expected {}; not said: {missing:?}",
                case["findings"]
            )
        })
    });
}

/// By test: how many assertions it has, and whether it is skipped.
fn tests(path: &str, language: Language, source: &str) -> Vec<(String, usize, bool)> {
    let all = analyze_source(path, language, source).unwrap().tests;
    all.into_iter()
        .map(|t| (t.name, t.assertions, t.skipped))
        .collect()
}

// T2: a Go test whose table has one row that skips was taken to skip as a
// whole. The row is reported as what it is, a subtest, and the test keeps its
// checks. A test of which every row skips stays skipped.
// @req(CP-76)
#[test]
fn a_row_that_skips_does_not_skip_its_table() {
    item("T2", 2);
    let table = |rows: &str| {
        let source = format!(
            "package a\n\nimport \"testing\"\n\nfunc TestA(t *testing.T) {{\n\tfor n, run := range map[string]func(*testing.T){{\n{rows}\t}} {{\n\t\tt.Run(n, run)\n\t}}\n}}\n"
        );
        tests("a_test.go", Language::Go, &source).remove(0)
    };
    let skips = "\t\t\"b\": func(t *testing.T) { t.Skip(\"later\") },\n";
    let checks = "\t\t\"a\": func(t *testing.T) { if F(1) != 1 { t.Fatal() } },\n";
    let both = format!("{checks}{skips}");
    assert_eq!(table(&both), ("TestA".into(), 1, false));
    assert_eq!(table(skips), ("TestA".into(), 0, true));
    assert_eq!(table(checks), ("TestA".into(), 1, false));
}

// T3: `#[ignore]` above one `#[case]` of an rstest test was taken for the
// whole test. It belongs to the case after it; only below the last `#[case]`,
// or above each, it skips the test.
// @req(CP-76)
#[test]
fn an_ignored_case_does_not_ignore_its_test() {
    item("T3", 2);
    for (attributes, skipped) in [
        ("#[case(1)]\n#[ignore]\n#[case(2)]", false),
        ("#[ignore]\n#[case(1)]\n#[case(2)]", false),
        ("#[case(1)]\n#[case(2)]\n#[ignore]", true),
        ("#[ignore]\n#[case(1)]\n#[ignore]\n#[case::two(2)]", true),
        ("#[ignore]", true),
    ] {
        let source = format!(
            "#[rstest]\n{attributes}\nfn t(#[case] n: i32) {{\n    assert_eq!(f(n), n);\n}}\n"
        );
        assert_eq!(
            tests("tests/a.rs", Language::Rust, &source),
            [("t".to_string(), 1, skipped)],
            "{attributes}"
        );
    }
}

// T4: testify's `assert.Fail(t, "refunded")` under a condition was reported as
// comparing constants. It compares nothing: what it checks is the condition,
// so `if 1 > 2` stays reported.
// @req(CP-76)
#[test]
fn a_failure_under_a_condition_checks_the_condition() {
    item("T4", 1);
}

// T5: a Rust test that returns its error (`bail!`, `Err` at the end of a
// `match` or an `if`) or demands one (`unwrap_err`) was refused as without a
// check. An error that is dropped, and a test that only succeeds, stay
// reported.
// @req(CP-76)
#[test]
fn an_error_that_a_test_returns_is_a_check() {
    item("T5", 2);
}

// T7: the methods of a Go harness that another package makes
// (`h := testutil.New(t)`) were not found, and valid tests refused. One that
// only logs stays reported.
// @req(CP-76)
#[test]
fn a_harness_of_another_go_package_is_found() {
    item("T7", 3);
}

// A test that hands on the error it is given (`Err(e) => Err(e.into())`, `if
// let Err(e)`) says no more than `?`, and one that makes its own error, or its
// own `bail!` that only prints, checks nothing: they passed as checks. What
// says which result is wrong is one.
// @req(CP-76)
#[test]
fn an_error_that_is_only_handed_on_is_no_check() {
    item("H1", 3);
}

// A Rust helper that gives an error is a check where that error is used, and
// was not seen as one. Of the code under test it says nothing. And what is
// left out under Miri alone was reported as skipped.
// @req(CP-76)
#[test]
fn a_helper_that_gives_an_error_is_a_check_where_it_is_used() {
    item("M6", 2);
}

// The harness of T7 was found only in a directory that is named for tests, or
// through `testing.T` itself. A table of the package, a `continue` before the
// failure, a skip in a closure that is called under a condition and a suite
// that is handed to a function were not understood.
// @req(CP-76)
#[test]
fn a_go_harness_is_known_by_what_it_is_given() {
    item("M5", 2);
    item("M7", 4);
}

// `onSuccess` of Kotlin's `runCatching` was taken for a place where a failure is
// lost; it is outside of what is caught, as `onFailure` is. Then any check in
// what follows counted for the block too, though what that asserts is still
// caught, and stays so unless the result is thrown again or looked at.
// @req(CP-76)
#[test]
fn a_check_in_on_success_counts() {
    item("L2b", 2);
}

// A `match` that only asks whether a call went well (`Ok(_) => Ok(()), other =>
// Err(…)`), and an `if` on what a test needs before it starts, were taken for
// checks of the result. A checking helper whose error is only worded anew, and a
// closure that gives one for each element, were not.
// @req(CP-76)
#[test]
fn a_test_that_only_asks_whether_it_went_well_checks_nothing() {
    item("L1", 2);
    // `Ok(true)` was read as a name that takes any value.
    item("L1b", 1);
}

// An interface of a product with the names of a test's methods, but not what
// they take (`Fail(error)`), made its package test code, and what is given one a
// check. One that a test fits is found as before.
// @req(CP-76)
#[test]
fn an_interface_is_a_handle_by_what_its_methods_take() {
    item("L3", 2);
}

// `Errorf` alone is what every logger has. A Go package with a function that
// takes such an interface was held for test code, and a test that gives it a
// logger that says nothing for one that checks. It is a check where the test's
// own handle is given (the cases of M5), and the package is judged as any other:
// it has the findings that it has with `Printf`.
// @req(CP-76)
#[test]
fn a_package_that_takes_a_logger_is_judged_as_any_other() {
    let product = |method: &str| {
        format!(
            r#"package pay

import "errors"

type Logger interface{{ {method}(string, ...any) }}

func Left(l Logger, due, paid int) (int, error) {{
	if paid > due {{
		l.{method}("paid %d of %d", paid, due)
		return 0, errors.New("paid too much")
	}}
	return due - paid, nil
}}

func Refund(l Logger, cents int) error {{
	panic("not implemented")
}}
"#
        )
    };
    let tests = |method: &str| {
        format!(
            r#"package pay

import "testing"

type quiet struct{{}}

func (quiet) {method}(string, ...any) {{}}

func TestSmoke(t *testing.T) {{ Left(quiet{{}}, 5, 3) }}

func TestApart(t *testing.T) {{
	Left(quiet{{}}, 5, 3)
	want := 2
	if want != 2 {{
		t.Fatal(want)
	}}
}}

func TestLeft(t *testing.T) {{
	left, err := Left(quiet{{}}, 5, 3)
	if err != nil || left != 2 {{
		t.Fatal(left, err)
	}}
}}
"#
        )
    };
    let found = |method: &str| -> Vec<String> {
        let repo = tempfile::tempdir().unwrap();
        let files = serde_json::json!({
            "go.mod": "module example.com/pay\n\ngo 1.24\n",
            "pay.go": product(method),
            "pay_test.go": tests(method),
        });
        write(repo.path(), &files);
        let args = ["scan", ".", "--no-cache", "--format", "json"];
        let report = json(&codeproof(repo.path(), &args));
        let all = report["findings"].as_array().unwrap().iter();
        all.map(|f| format!("{} {}:{}", f["kind"], f["file"], f["line"]))
            .collect()
    };
    let (logger, other) = (found("Errorf"), found("Printf"));
    assert_eq!(logger, other);
    for (kind, at) in [
        ("placeholder_impl", "pay.go\":16"),
        ("assertionless_test", "pay_test.go\":9"),
        ("disconnected_assertion", "pay_test.go"),
    ] {
        let has = |f: &&String| f.contains(kind) && f.contains(at);
        assert!(logger.iter().any(|f| has(&f)), "{kind}: {logger:?}");
    }
    assert!(!logger.iter().any(|f| f.contains(":19")), "{logger:?}");
}

// T9: a Rust helper that is called by its path (`support::refunds::verify`)
// was judged by another one of its name in the project. The path is followed
// through `mod`, `use`, `pub use`, `#[path]` and the crates of the workspace;
// a module that is declared twice, under conditions, says nothing.
// @req(CP-76)
#[test]
fn a_path_names_the_function_it_leads_to() {
    item("T9", 4);
}

// T10: with `using static` a call of an emptied `Verify` was credited by its
// name; NUnit's `.Returns(…)`, an `XunitException`, FsCheck's and bUnit's
// checks and a renamed macro were not; and `switch { default: t.Skip() }` was
// not seen as a skip.
// @req(CP-76)
#[test]
fn smaller_findings_of_the_audit() {
    item("T10 C#", 3);
    item("T10 other", 2);
}

fn rep(n: usize, f: impl Fn(usize) -> String) -> String {
    (0..n).map(f).collect()
}

fn over(small: Duration, large: Duration) -> bool {
    // Four times the size: 4 when linear, 16 when quadratic.
    large > Duration::from_millis(2500) && large.as_secs_f64() > small.as_secs_f64() * 9.0
}

/// Times four times the size, and once more where that took too long: a
/// shared machine may stall.
fn grows(name: &str, took: impl Fn(usize) -> Duration) {
    if over(took(250), took(1000)) {
        let (small, large) = (took(250), took(1000));
        assert!(!over(small, large), "{name}: {small:?}, then {large:?}");
    }
}

// Following each subtest to its body, each path to its module, and reading
// the base of a comparison may not read a repository once for each.
// @req(CP-76)
#[test]
fn what_is_followed_is_linear_in_the_size_of_a_repository() {
    let go = |n: usize, row: &dyn Fn(usize) -> String, more: &dyn Fn(usize) -> String| {
        let repo = tempfile::tempdir().unwrap();
        let ids = rep(n, |i| {
            format!("\n[[requirements]]\nid = \"P-{i}\"\ntitle = \"p\"\ntests = [\"P-{i}\"]\n")
        });
        let saved = rep(n, |i| format!("    --- PASS: TestA/s{i} (0.00s)\n"));
        let files = serde_json::json!({
            "codeproof.toml": format!("[project]\nname = \"p\"\ntest_command = \"cat saved.txt\"\n{ids}"),
            "saved.txt": format!("--- PASS: TestA (0.00s)\n{saved}PASS\nok  \tx\t0.003s\n"),
            "go.mod": "module x\n\ngo 1.24\n",
            "a_test.go": format!(
                "package a\n\nimport \"testing\"\n\n{}func TestA(t *testing.T) {{\n{}}}\n",
                rep(n, more),
                rep(n, row)
            ),
        });
        write(repo.path(), &files);
        let start = Instant::now();
        let mut verify = served::quiet(Command::new(env!("CARGO_BIN_EXE_codeproof")));
        verify
            .args(["verify", ".", "--no-cache", "--format", "json"])
            .current_dir(repo.path());
        let o = verify.output().unwrap();
        assert_eq!(json(&o)["requirements"].as_array().unwrap().len(), n);
        start.elapsed()
    };
    grows("a function for each subtest", |n| {
        go(
            n,
            &|i| format!("\t// @req(P-{i})\n\tt.Run(\"s{i}\", check{i})\n"),
            &|i| format!("func check{i}(t *testing.T) {{ if F({i}) != {i} {{ t.Fatal() }} }}\n\n"),
        )
    });
    grows("one that leads to the next", |n| {
        go(
            n,
            &|i| format!("\t// @req(P-{i})\n\tt.Run(\"s{i}\", check{i})\n"),
            &|i| format!("func check{i}(t *testing.T) {{ check{}(t) }}\n\n", i + 1),
        )
    });
    grows("an object of the tests for each subtest", |n| {
        go(
            n,
            &|i| {
                format!(
                    "\t// @req(P-{i})\n\tt.Run(\"s{i}\", func(t *testing.T) {{ Settle(newFake{i}(t)) }})\n"
                )
            },
            &|i| {
                format!(
                    "type fake{i} struct{{ t *testing.T }}\n\nfunc (f fake{i}) Put(n int) {{ if n != {i} {{ f.t.Fatal(n) }} }}\n\nfunc newFake{i}(t *testing.T) fake{i} {{ return fake{i}{{t}} }}\n\n"
                )
            },
        )
    });
    grows("a fake that gets a check for each subtest", |n| {
        go(
            n,
            &|i| {
                format!(
                    "\tg{i} := &Till{{}}\n\tg{i}.On = made(t)\n\tfill(g{i})\n\tshared.On{i} = made(t)\n\t// @req(P-{i})\n\tt.Run(\"s{i}\", func(t *testing.T) {{ Settle(g{i}); Settle(shared) }})\n"
                )
            },
            &|i| {
                format!(
                    "func fill{i}(to *Till) {{ to.On = nil; fill{}(to) }}\n\n",
                    i + 1
                )
            },
        )
    });
    let script = |helpers: &str, tests: Vec<String>| {
        let tests: Vec<&str> = tests.iter().map(String::as_str).collect();
        let start = Instant::now();
        assert_eq!(verified(helpers, &tests).len(), tests.len());
        start.elapsed()
    };
    grows("objects that one helper is given", |n| {
        let helpers =
            "const all = { limit: 4 };\nfunction arm(g, f) { g.charge = f; g.all = all; }";
        let test = |i| format!("arm(own, (n) => {{ assert.equal(n, {i}); }}); settle(all, 0);");
        script(helpers, (0..n).map(test).collect())
    });
    grows("objects that one list holds", |n| {
        let test = |_| "all.push(own); for (const g of all) g.limit = 4;".into();
        script("const all = [];", (0..n).map(test).collect())
    });
    let rust = |rel_path: String, source: String| ScannedFile {
        abs_path: Path::new("/repo").join(&rel_path),
        rel_path,
        language: Language::Rust,
        source,
    };
    grows("paths of Rust", |n| {
        let mut files = vec![
            rust(
                "src/lib.rs".into(),
                "pub fn f(n: i32) -> i32 { n }\n".into(),
            ),
            rust(
                "tests/support/mod.rs".into(),
                rep(n, |i| format!("pub mod m{i};\npub use m{i}::*;\n")),
            ),
        ];
        for i in 0..n {
            files.push(rust(
                format!("tests/support/m{i}.rs"),
                format!("pub fn check{i}(a: i32) {{ crate::support::m{}::check(a); }}\npub fn check(a: i32) {{ assert_eq!(a, 1); }}\n", (i + 1) % n),
            ));
            files.push(rust(
                format!("tests/t{i}.rs"),
                format!("mod support;\n#[test]\nfn t() {{\n    support::m{i}::check(1);\n    support::check{i}(1);\n}}\n"),
            ));
        }
        let start = Instant::now();
        let index = PackageIndex::build(&files, 1);
        assert_eq!(
            files.iter().filter_map(|f| index.for_file(f)).count(),
            files.len()
        );
        start.elapsed()
    });
    grows("helpers that give an error", |n| {
        let helpers = rep(n, |i| {
            format!(
                "fn left{i}(n: i64) -> Result<(), String> {{\n    left{}(n)?;\n    Ok(())\n}}\n",
                i + 1
            )
        });
        let tests = rep(n, |i| {
            format!(
                "#[test]\nfn t{i}() -> Result<(), String> {{\n    left{i}(6)?;\n    Ok(())\n}}\n"
            )
        });
        let source = format!(
            "{helpers}fn left{n}(n: i64) -> Result<(), String> {{\n    if n != 6 {{ return Err(\"wrong\".into()); }}\n    Ok(())\n}}\n{tests}"
        );
        let start = Instant::now();
        let found = analyze_source("tests/a.rs", Language::Rust, &source)
            .unwrap()
            .tests;
        assert!(found.iter().all(|t| t.assertions > 0));
        start.elapsed()
    });
    grows("the base of a comparison", |n| {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path();
        let files = |more: &str| {
            let all = (0..n).map(|i| {
                let test = format!("def test_{i}():\n    f({i})\n{more}");
                (format!("tests/test_{i}.py"), Value::String(test))
            });
            Value::Object(all.collect())
        };
        git(root, &["init", "-q", "-b", "main"]);
        write(root, &files(""));
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "base"]);
        write(root, &files("\n\nX = 1\n"));
        let start = Instant::now();
        let args = ["scan", ".", "--no-cache", "--diff", "HEAD", "--format"];
        json(&codeproof(root, &[&args[..], &["json"]].concat()));
        start.elapsed()
    });
}
