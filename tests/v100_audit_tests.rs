//! 1.0.0-rc.1 audit closure. Each test reproduces a finding of the rc.1
//! audit swarm (docs/AUDIT_1.0_RC1.md) and asserts it is closed.

use std::fs;
use std::path::Path;
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_codeproof")
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git")
        .status
        .success();
    assert!(ok, "git {args:?} failed");
}

fn pwned(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("PWNED"))
        .collect()
}

/// Finding: a filter driver whose name contains `=` escaped the override,
/// because `git -c filter.x=y.clean=` sets `filter.x`, not `filter.x=y.clean`.
// @req(CP-69)
#[test]
fn a_filter_driver_named_with_an_equals_sign_cannot_run() {
    let temp = tempfile::tempdir().unwrap();
    let outer = temp.path();
    let dir = outer.join("repo");
    fs::create_dir(&dir).unwrap();
    git(&dir, &["init", "-q", "."]);
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(dir.join("src/a.py"), "def f(x):\n    return x + 1\n").unwrap();
    fs::write(
        dir.join("codeproof.toml"),
        "[project]\nname = \"p\"\ntest_command = \"true\"\n",
    )
    .unwrap();
    let names = ["x=y", "a.b=c", "=", "p q=r"];
    // One file per driver: for a path, the last matching line wins. They are
    // committed before any driver exists, so only a later git command can
    // run one.
    let mut lines = String::new();
    for (i, name) in names.iter().enumerate() {
        fs::write(dir.join(format!("src/f{i}.py")), "def g():\n    return 1\n").unwrap();
        lines.push_str(&format!("src/f{i}.py filter={name}\n"));
    }
    fs::write(dir.join(".gitattributes"), &lines).unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-qm", "init"]);
    for (i, name) in names.iter().enumerate() {
        let marker = outer.join(format!("PWNED.{i}"));
        git(
            &dir,
            &[
                "config",
                &format!("filter.{name}.clean"),
                // Forward slashes: on Windows, git's `sh` reads `\` as an
                // escape and would touch some other file.
                &format!(
                    "sh -c 'touch \"{}\"; cat'",
                    marker.to_string_lossy().replace('\\', "/")
                ),
            ],
        );
        git(&dir, &["config", &format!("filter.{name}.smudge"), "cat"]);
    }
    // Same content, new mtime: git must re-read (and so clean) each file to
    // know whether it changed.
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(120);
    for i in 0..names.len() {
        fs::File::options()
            .write(true)
            .open(dir.join(format!("src/f{i}.py")))
            .unwrap()
            .set_modified(later)
            .unwrap();
    }
    fs::write(dir.join("src/a.py"), "def f(x):\n    return x + 2\n").unwrap();

    // The library calls every git command goes through.
    let st = codeproof::git::hardened_git(&dir)
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    assert!(
        st.status.success(),
        "{}",
        String::from_utf8_lossy(&st.stderr)
    );
    codeproof::git_diff::compute_diff_scope(&dir, "HEAD").unwrap();
    codeproof::git_diff::changed_files(&dir, "HEAD").unwrap();
    assert!(pwned(outer).is_empty(), "{:?}", pwned(outer));

    // And the command the audit used.
    let o = Command::new(bin())
        .args(["verify", "repo", "--skip-tests", "--no-artifact"])
        .current_dir(outer)
        .output()
        .unwrap();
    assert!(o.status.code().is_some(), "{o:?}");
    assert!(pwned(outer).is_empty(), "{:?}", pwned(outer));

    // Positive control: plain git does run the drivers, so the test would
    // see an escape. (The runs above may have refreshed the index's stat
    // data, so the files are touched again.)
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
    for i in 0..names.len() {
        fs::File::options()
            .write(true)
            .open(dir.join(format!("src/f{i}.py")))
            .unwrap()
            .set_modified(later)
            .unwrap();
    }
    let plain = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(plain.status.success());
    assert!(!pwned(outer).is_empty(), "the hostile drivers never ran");
}

/// Finding: coverage written by the code under test named a file outside the
/// project (`file://../../etc/passwd`), and CodeProof read it.
// @req(CP-69)
#[test]
fn coverage_cannot_name_a_file_outside_the_project() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("p");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/a.js"),
        "function f(x) {\n  return x + 1;\n}\n",
    )
    .unwrap();
    fs::write(
        temp.path().join("secret.js"),
        "const k = 1;\nconst j = 2;\n",
    )
    .unwrap();
    let report = root.join("cov.json");
    let script = |url: &str| {
        serde_json::json!({"url": url, "functions": [{"functionName": "", "isBlockCoverage": false,
            "ranges": [{"startOffset": 0, "endOffset": 34, "count": 1}]}]})
    };
    let escape = [
        "file://../secret.js".to_string(),
        format!("file://{}", temp.path().join("secret.js").display()),
        format!("file://{}/../secret.js", root.display()),
    ];
    for url in &escape {
        let doc = serde_json::json!({"result": [script(url)]}).to_string();
        let s = codeproof::runtime::parse_v8_coverage_json(&root, &report, &[&doc]).unwrap();
        assert!(
            s.files.iter().all(|f| !f.file.contains("secret")),
            "{url} was read: {:?}",
            s.files.iter().map(|f| &f.file).collect::<Vec<_>>()
        );
        let lcov = format!(
            "SF:{}\nDA:1,1\nend_of_record\n",
            url.trim_start_matches("file://")
        );
        let s = codeproof::runtime::parse_lcov(&root, &report, &lcov).unwrap();
        assert!(
            s.files.iter().all(|f| !f.file.contains("secret")),
            "LCOV {url}"
        );
    }
    // Positive control: a file inside the project is still read.
    let inside = format!("file://{}", root.join("src/a.js").display());
    let doc = serde_json::json!({"result": [script(&inside)]}).to_string();
    let s = codeproof::runtime::parse_v8_coverage_json(&root, &report, &[&doc]).unwrap();
    assert_eq!(s.files.len(), 1, "an in-project file must still be covered");
    assert_eq!(s.files[0].file, "src/a.js");
    let s = codeproof::runtime::parse_lcov(&root, &report, "SF:src/a.js\nDA:1,1\nend_of_record\n")
        .unwrap();
    assert_eq!(s.files.len(), 1);
    assert!(codeproof::runtime::stays_in_root("src/a.js"));
    for bad in ["", "/etc/passwd", "../x", "a/../../x", "\\x", "a/../b"] {
        assert!(!codeproof::runtime::stays_in_root(bad), "{bad:?}");
    }
}

fn injected_report() -> codeproof::model::VerificationReport {
    use codeproof::model::{ContractOutcome, ContractResult};
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/demo-auth");
    let mut opts = codeproof::verifier::VerifyOptions::for_path(dir);
    opts.run_mutation = false;
    opts.write_artifact = false;
    opts.run_tests = false;
    let mut report = codeproof::verifier::verify_project(&opts).expect("verify demo-auth");
    let evil = "x\u{1b}[2J<img src=x onerror=alert(1)> @team **bold** [l](http://e) | col\n## Head";
    report.project_name = format!("p`{evil}");
    report.contract_results.push(ContractResult {
        name: evil.into(),
        requirement_id: format!("R`{evil}"),
        target: format!("t`{evil}"),
        outcome: ContractOutcome::Failed,
        status_code: None,
        duration_ms: 1,
        message: evil.into(),
    });
    report.threshold_failures.push(format!("gate {evil}"));
    report
        .inconclusive_gates
        .push(format!("src/odd.py: not analysed: {evil}"));
    report
}

/// Findings: contract names, messages and gate texts reached the terminal
/// and Markdown raw (escape sequences, HTML, @mentions, forged rows), and
/// gate failures and unanalysed files were missing from Markdown, HTML and
/// SARIF entirely.
// @req(CP-69)
#[test]
fn every_report_format_escapes_untrusted_text_and_says_why() {
    let report = injected_report();

    let term = codeproof::report::render_terminal(&report);
    assert!(
        !term.contains("\u{1b}[2J"),
        "a raw escape sequence reached the terminal"
    );
    assert!(term.contains("gate x"), "the gate failure is shown");

    let md = codeproof::report::render_markdown(&report);
    // Inside a code span the text is shown literally; outside one it is
    // interpreted, so that is where it must arrive escaped.
    let prose: String = md
        .lines()
        .map(|line| {
            let (mut out, mut code, mut chars) = (String::new(), false, line.chars());
            while let Some(c) = chars.next() {
                match c {
                    '\\' if !code => {
                        chars.next();
                    }
                    '`' => code = !code,
                    c if !code => out.push(c),
                    _ => {}
                }
            }
            out + "\n"
        })
        .collect();
    for raw in ["<img", "@team", "**bold**", "[l](http", "\n## Head"] {
        assert!(!prose.contains(raw), "{raw:?} reached the Markdown:\n{md}");
    }
    assert!(!md.contains('\u{1b}'), "a raw escape reached the Markdown");
    assert!(md.contains("onerror"), "the text is still shown, escaped");
    assert!(md.contains("### Gate Failures"), "{md}");
    assert!(md.contains("### Inconclusive / Missing Evidence"), "{md}");
    assert!(md.contains("src/odd.py: not analysed"), "{md}");
    // No injected text splits a table row: every row of the contract table
    // has the same number of unescaped cell separators as its header.
    let cells = |l: &str| l.replace("\\|", "").matches('|').count();
    let header = md
        .lines()
        .find(|l| l.starts_with("| Contract"))
        .expect("contract table");
    for row in md.lines().filter(|l| l.contains("onerror")) {
        if row.starts_with('|') {
            assert_eq!(cells(row), cells(header), "a forged cell: {row}");
        }
    }

    let html = codeproof::html::render_html(&report);
    assert!(!html.contains("<img"), "raw HTML reached the HTML report");
    assert!(html.contains("<h2>Gate Failures</h2>"));
    assert!(html.contains("<h2>Inconclusive / Missing Evidence</h2>"));

    let sarif: serde_json::Value =
        serde_json::from_str(&codeproof::sarif::render_sarif(&report).unwrap()).unwrap();
    let results = sarif["runs"][0]["results"].as_array().unwrap();
    assert!(
        results
            .iter()
            .any(|r| r["ruleId"] == "CP100" && r.to_string().contains("src/odd.py")),
        "an unanalysed file is a CP100 result"
    );
    let notes = sarif["runs"][0]["invocations"][0]["toolExecutionNotifications"]
        .as_array()
        .expect("gate notifications");
    assert!(notes.iter().any(|n| n["level"] == "error"));
    assert!(notes.iter().any(|n| n["level"] == "warning"));
    let schema: serde_json::Value = serde_json::from_slice(
        &fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/sarif/sarif-schema-2.1.0.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let v = jsonschema::options().build(&schema).unwrap();
    let errors: Vec<String> = v.iter_errors(&sarif).map(|e| e.to_string()).collect();
    assert!(errors.is_empty(), "SARIF is not 2.1.0: {errors:?}");

    // Positive control: the helpers do escape, and a plain report renders
    // no gate sections.
    assert_eq!(codeproof::term::md_text("a<b>@c|d"), "a&lt;b&gt;&#64;c\\|d");
    let mut plain = report.clone();
    plain.threshold_failures.clear();
    plain.inconclusive_gates.clear();
    let md = codeproof::report::render_markdown(&plain);
    assert!(!md.contains("### Gate Failures"));
}

/// The `run: |` block of the Action step named `step`.
#[cfg(unix)]
fn action_step_script(step: &str) -> String {
    let yml = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("action.yml")).unwrap();
    let mut lines = yml
        .lines()
        .skip_while(|l| l.trim() != format!("- name: {step}"));
    assert!(lines.next().is_some(), "no step {step:?} in action.yml");
    let mut lines = lines.skip_while(|l| l.trim() != "run: |");
    lines.next().expect("a run block");
    let indent = |l: &str| l.len() - l.trim_start().len();
    let body: Vec<&str> = lines.collect();
    let first = indent(body[0]);
    body.iter()
        .take_while(|l| l.trim().is_empty() || indent(l) >= first)
        .map(|l| l.get(first..).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Finding: in verify mode the Action passed a PR whose files could not be
/// analysed (INCONCLUSIVE) under the default `fail-on: fail`, although scan
/// mode failed it.
// @req(CP-69)
#[cfg(unix)]
#[test]
fn the_action_fails_a_verify_run_that_could_not_analyse_a_file() {
    let script = action_step_script("Apply fail-on policy");
    let run = |mode: &str, verdict: &str, fail_on: &str, unanalysed: &str| {
        Command::new("bash")
            .arg("-c")
            .arg(&script)
            .env("CP_MODE", mode)
            .env("VERDICT", verdict)
            .env("FAIL_ON", fail_on)
            .env("UNANALYSED", unanalysed)
            .output()
            .unwrap()
            .status
            .success()
    };
    // The finding: verify, INCONCLUSIVE because a file was not analysed.
    assert!(!run("verify", "INCONCLUSIVE", "fail", "true"));
    // Unchanged behaviour around it.
    assert!(!run("scan", "INCONCLUSIVE", "fail", ""));
    assert!(
        run("verify", "INCONCLUSIVE", "fail", ""),
        "missing evidence alone still passes under fail-on: fail"
    );
    assert!(run("verify", "INCONCLUSIVE", "never", "true"));
    assert!(!run("verify", "INCONCLUSIVE", "inconclusive", ""));
    assert!(!run("verify", "FAIL", "fail", ""));
    assert!(run("verify", "PASS", "fail", ""));

    // The verify branch sets the output only when the report names an
    // unanalysed file.
    let yml = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("action.yml")).unwrap();
    assert!(yml.contains("grep -Eq ': not analysed: |\"unanalysed\": [1-9]' \"$out/report.json\""));
    assert!(yml.contains("UNANALYSED: ${{ steps.run.outputs.unanalysed }}"));
}

/// Finding: `compare` diffed a report whose verdict had been edited after
/// it was written, while `check-proof` refuses the same report.
// @req(CP-69)
#[test]
fn compare_refuses_a_report_edited_after_it_was_written() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/demo-auth");
    let mut opts = codeproof::verifier::VerifyOptions::for_path(dir);
    opts.run_mutation = false;
    opts.write_artifact = false;
    opts.run_tests = false;
    let report = codeproof::verifier::verify_project(&opts).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let good = temp.path().join("good.json");
    fs::write(&good, serde_json::to_string_pretty(&report).unwrap()).unwrap();
    let mut forged: serde_json::Value = serde_json::to_value(&report).unwrap();
    forged["verdict"] = serde_json::json!("pass");
    forged["threshold_failures"] = serde_json::json!([]);
    forged["project_name"] = serde_json::json!("renamed");
    let bad = temp.path().join("bad.json");
    fs::write(&bad, serde_json::to_string_pretty(&forged).unwrap()).unwrap();
    let run = |a: &Path, b: &Path| {
        Command::new(bin())
            .args(["--color", "never", "compare"])
            .arg(a)
            .arg(b)
            .output()
            .unwrap()
    };
    for (a, b) in [(&good, &bad), (&bad, &good)] {
        let out = run(a, b);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("proof_hash does not match"), "{err}");
        assert!(out.stdout.is_empty());
    }
    // Positive control: untouched reports still compare.
    let out = run(&good, &good);
    assert!(out.status.success(), "{out:?}");
}
