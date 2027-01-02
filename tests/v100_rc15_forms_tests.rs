//! 1.0.0-rc.15: forms of a test that were credited although they check
//! nothing, or refused although they check something (CP-82).
//!
//! `tests/data/rc15_static/forms.json` has each of them beside forms that are
//! almost the same and come out the other way, so that a rule which looks for
//! a word alone fails here.

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

const FORMS: &str = include_str!("data/rc15_static/forms.json");

fn write(dir: &Path, path: &str, text: &str) {
    let p = dir.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// The kinds of what a scan finds in `file`.
fn found(dir: &Path, file: &str) -> Vec<String> {
    let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["scan", ".", "--format", "json"])
        .current_dir(dir)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    let report: Value = serde_json::from_str(&out)
        .unwrap_or_else(|e| panic!("{e}: {out}{}", String::from_utf8_lossy(&o.stderr)));
    let all = report["findings"].as_array().unwrap().iter();
    all.filter(|f| f["file"] == file)
        .map(|f| f["kind"].as_str().unwrap().to_string())
        .collect()
}

// @req(CP-82)
#[test]
fn a_form_counts_only_where_it_can_fail() {
    let forms: Value = serde_json::from_str(FORMS).unwrap();
    let beside: BTreeMap<String, BTreeMap<String, String>> =
        serde_json::from_value(forms["beside"].clone()).unwrap();
    let cases = forms["cases"].as_array().unwrap();
    assert!(cases.len() >= 113, "{}", cases.len());
    let mut wrong = Vec::new();
    for case in cases {
        let (file, text) = (
            case["file"].as_str().unwrap(),
            case["text"].as_str().unwrap(),
        );
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "codeproof.toml", "[project]\nname = \"x\"\n");
        let language = file.rsplit('.').next().unwrap();
        for (path, text) in &beside[language] {
            write(d.path(), path, text);
        }
        write(d.path(), file, text);
        let got = found(d.path(), file);
        if got.is_empty() != case["checks"].as_bool().unwrap() {
            wrong.push(format!("{}: {got:?}", case["name"]));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// Each test read its whole file again for these: 2000 fields took over a minute.
// @req(CP-82)
#[test]
fn what_a_file_says_is_read_once() {
    let many = |n: usize, one: &dyn Fn(usize) -> String| (0..n).map(one).collect::<String>();
    let java = format!(
        "class PayTest {{\n{}{}}}\n",
        many(2000, &|i| format!(
            "  private SoftAssertions s{i} = new SoftAssertions();\n"
        )),
        many(500, &|i| format!(
            "  @Test void t{i}() {{ s{i}.assertThat(new Pay().refund({i})).isEqualTo({i}); }}\n"
        )),
    );
    let python = format!(
        "from asyncio import gather, create_task\nERRS = (KeyError,)\n{}",
        many(3000, &|i| format!(
            "def test_{i}():\n    try:\n        assert f({i}) == {i}\n    except ERRS:\n        raise\n"
        ))
    );
    for (file, text) in [("PayTest.java", java), ("test_pay.py", python)] {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "codeproof.toml", "[project]\nname = \"x\"\n");
        write(d.path(), file, &text);
        let began = std::time::Instant::now();
        found(d.path(), file);
        let took = began.elapsed();
        assert!(took.as_secs() < 30, "{file}: {took:?}");
    }
}
