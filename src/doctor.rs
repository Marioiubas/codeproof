use crate::config::CodeProofConfig;
use crate::language::Language;
use anyhow::Result;
use owo_colors::OwoColorize;
use serde::Serialize;
use std::path::Path;
use std::process::Command;

/// Single environment or configuration diagnostic check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DoctorCheck {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

/// Aggregated environment diagnostic summary for `codeproof doctor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DoctorReport {
    pub checks: Vec<DoctorCheck>,
    pub healthy: bool,
}

/// Runs toolchain, config, and grammar diagnostics in `root`.
pub fn run_doctor(root: &Path) -> DoctorReport {
    let mut checks = Vec::new();

    // 1. Config check
    let cfg_path = root.join("codeproof.toml");
    let config_opt = if cfg_path.exists() {
        match CodeProofConfig::load(root, Some(&cfg_path)) {
            Ok((cfg, _)) if crate::config::unknown_keys(&cfg_path).is_ok_and(|k| !k.is_empty()) => {
                let keys = crate::config::unknown_keys(&cfg_path).unwrap_or_default();
                checks.push(DoctorCheck {
                    name: "codeproof.toml".to_string(),
                    ok: false,
                    detail: format!("Unknown key(s): {}", keys.join(", ")),
                });
                Some(cfg)
            }
            Ok((cfg, _)) => {
                checks.push(DoctorCheck {
                    name: "codeproof.toml".to_string(),
                    ok: true,
                    detail: std::iter::once(format!(
                        "Valid configuration ({} requirement(s))",
                        cfg.requirements.len()
                    ))
                    .chain(
                        cfg.small_percentages()
                            .iter()
                            .map(|p| format!("Warning: {p}")),
                    )
                    .collect::<Vec<_>>()
                    .join(". "),
                });
                Some(cfg)
            }
            Err(err) => {
                checks.push(DoctorCheck {
                    name: "codeproof.toml".to_string(),
                    ok: false,
                    detail: format!("Parse error: {err}"),
                });
                None
            }
        }
    } else {
        checks.push(DoctorCheck {
            name: "codeproof.toml".to_string(),
            ok: true,
            detail: "Not present (run `codeproof discover --write` or `codeproof init` to create)"
                .to_string(),
        });
        CodeProofConfig::load(root, None).ok().map(|(c, _)| c)
    };

    if let Some(cfg) = &config_opt {
        let unusable: Vec<&str> = cfg
            .requirements
            .iter()
            .filter(|r| !crate::analyzer::is_req_id(&r.id) && r.tests.iter().all(|t| *t == r.id))
            .map(|r| r.id.as_str())
            .collect();
        if !unusable.is_empty() {
            checks.push(DoctorCheck {
                name: "requirement ids".to_string(),
                ok: false,
                detail: format!(
                    "No test can be tagged with {}: use letters, digits and - _ . / # : + inside an id, or name the tests in `tests`",
                    unusable.join(", ")
                ),
            });
        }
    }

    if let Some(cfg) = &config_opt {
        let lost: Vec<String> = crate::contracts::of_no_requirement(cfg)
            .map(|c| format!("`{}` (`{}`)", c.name, c.requirement_id))
            .collect();
        if !lost.is_empty() {
            checks.push(DoctorCheck {
                name: "contracts".to_string(),
                ok: false,
                detail: format!(
                    "No requirement has the `requirement_id` of contract {}: it counts for none",
                    lost.join(", ")
                ),
            });
        }
    }

    // 2. Git check
    checks.push(check_binary("git", &["--version"]));
    let in_repo = crate::git::hardened_git(root)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .is_ok_and(|o| o.status.success());
    checks.push(DoctorCheck {
        name: "git repository".to_string(),
        ok: in_repo,
        detail: if in_repo {
            "Inside a git work tree (enables --diff, CP014 and commit-pinned reports)".to_string()
        } else {
            "Not a git work tree: --diff, CP014 invalidation and commit pinning are unavailable"
                .to_string()
        },
    });

    // 3. Stack-specific test runner check
    if root.join("Cargo.toml").exists() {
        checks.push(check_binary("cargo", &["--version"]));
    }
    if root.join("package.json").exists() {
        checks.push(check_binary("npm", &["--version"]));
    }
    if root.join("pyproject.toml").exists() || root.join("pytest.ini").exists() {
        checks.push(check_binary("python", &["-m", "pytest", "--version"]));
    }
    if root.join("go.mod").exists() {
        checks.push(check_binary("go", &["version"]));
    }
    if root.join("pom.xml").exists() {
        checks.push(check_binary("mvn", &["--version"]));
    }
    let results_configured = config_opt
        .as_ref()
        .is_some_and(|c| !c.project.results.is_empty());
    match config_opt.and_then(|cfg| cfg.project.test_command) {
        Some(cmd) => {
            checks.push(DoctorCheck {
                name: "test_command".to_string(),
                ok: true,
                detail: format!("Configured/detected: `{}`", crate::exec::redact_command(&cmd)),
            });
            checks.push(per_test_evidence_check(&cmd, results_configured));
        }
        None => checks.push(DoctorCheck {
            name: "test_command".to_string(),
            ok: false,
            detail: "No test command configured or detected: verify cannot collect runtime evidence (set [project].test_command)".to_string(),
        }),
    }

    // 4. Tree-sitter grammars
    checks.push(grammar_smoke_test());

    let healthy = checks.iter().all(|c| c.ok);
    DoctorReport { checks, healthy }
}

/// Warns when the test command's output will not name individual tests, so
/// requirements fall back to suite-level evidence.
fn per_test_evidence_check(cmd: &str, results_configured: bool) -> DoctorCheck {
    if results_configured {
        return DoctorCheck {
            name: "per-test evidence".to_string(),
            ok: true,
            detail: "Read from the results files in [project].results (written by this run only)"
                .to_string(),
        };
    }
    let names_tests = cmd.split("&&").all(|part| {
        let p = part.trim();
        p.starts_with("cargo test")
            || p.starts_with("cargo nextest")
            || (p.contains("pytest") && (p.contains("-rA") || p.contains(" -v")))
            || (p.starts_with("go test") && p.contains(" -v"))
            || p.contains("--test-reporter=tap")
    });
    DoctorCheck {
        name: "per-test evidence".to_string(),
        ok: names_tests,
        detail: if names_tests {
            "Runner output names each test, so mapped tests are checked individually".to_string()
        } else {
            "Runner output may not name each test; requirements will rely on the suite exit code. Use cargo test, pytest -rA, go test -v, or node --test --test-reporter=tap, or list the JUnit XML / CTRF / TRX / RSpec JSON files it writes in [project].results".to_string()
        },
    }
}

/// One small program per language, which each grammar must load (its ABI
/// matches the tree-sitter runtime) and parse without an error node.
const GRAMMAR_SAMPLES: &[(Language, &str)] = &[
    (Language::Rust, "fn main() { let x = 1 + 2; }"),
    (
        Language::TypeScript,
        "function f(x: number): number { return x + 1; }",
    ),
    (Language::Tsx, "const A = () => <div>{1}</div>;"),
    (Language::JavaScript, "function f(x) { return x + 1; }"),
    (Language::Python, "def f(x):\n    return x + 1\n"),
    (
        Language::Go,
        "package p\nfunc F(x int) int { return x + 1 }\n",
    ),
    (Language::Java, "class A { int f(int x) { return x + 1; } }"),
    (Language::Kotlin, "fun f(x: Int): Int = x + 1\n"),
    (
        Language::CSharp,
        "class A { int F(int x) { return x + 1; } }",
    ),
    (Language::Ruby, "def f(x)\n  x + 1\nend\n"),
];

/// Loads every grammar and parses a sample with it.
/// Languages whose cargo feature was off in this build: their files are
/// not scanned, so say so rather than let a repository look clean.
fn omitted_languages() -> String {
    let off: Vec<&str> = GRAMMAR_SAMPLES
        .iter()
        .filter(|(l, _)| !l.is_compiled_in())
        .map(|(l, _)| l.display_name())
        .collect();
    if off.is_empty() {
        String::new()
    } else {
        format!(
            "; not in this build, files skipped: {} (cargo features lang-*)",
            off.join(", ")
        )
    }
}

pub fn grammar_smoke_test() -> DoctorCheck {
    let mut failed = Vec::new();
    let samples: Vec<&(Language, &str)> = GRAMMAR_SAMPLES
        .iter()
        .filter(|(l, _)| l.is_compiled_in())
        .collect();
    for (lang, sample) in &samples {
        let mut parser = tree_sitter::Parser::new();
        let ok = parser.set_language(&lang.ts_language()).is_ok()
            && parser
                .parse(sample, None)
                .is_some_and(|t| !t.root_node().has_error());
        if !ok {
            failed.push(lang.display_name());
        }
    }
    let names: Vec<&str> = samples.iter().map(|(l, _)| l.display_name()).collect();
    let total = samples.len();
    DoctorCheck {
        name: "tree-sitter grammars".to_string(),
        ok: failed.is_empty(),
        detail: if failed.is_empty() {
            format!(
                "{total}/{total} load and parse ({}){}",
                names.join(", "),
                omitted_languages()
            )
        } else {
            format!(
                "{}/{total} load and parse; failing: {} (grammar ABI mismatch with the tree-sitter runtime?)",
                total - failed.len(),
                failed.join(", ")
            )
        },
    }
}

/// Asks a tool for its version from outside the repository: there, a
/// `rust-toolchain.toml`, a `pytest/` package or a `.mvn/` directory would
/// choose the program that answers (1.0.0-rc.2 audit).
fn check_binary(bin: &str, args: &[&str]) -> DoctorCheck {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    if let Some(top) = std::env::current_dir()
        .ok()
        .as_deref()
        .and_then(|d| d.ancestors().last())
    {
        cmd.current_dir(top);
    }
    match cmd.output() {
        Ok(out) if out.status.success() => {
            let line = String::from_utf8_lossy(&out.stdout)
                .lines()
                .next()
                .unwrap_or("available")
                .trim()
                .to_string();
            DoctorCheck {
                name: bin.to_string(),
                ok: true,
                detail: line,
            }
        }
        Ok(out) => DoctorCheck {
            name: bin.to_string(),
            ok: false,
            detail: format!("exited with status {:?}", out.status.code()),
        },
        Err(err) => DoctorCheck {
            name: bin.to_string(),
            ok: false,
            detail: format!("not found ({err})"),
        },
    }
}

/// Renders `DoctorReport` for terminal display.
pub fn render_doctor_terminal(report: &DoctorReport) -> String {
    let mut out = format!("{}\n\n", "CodeProof Environment Doctor".bold());
    for c in &report.checks {
        let icon = if c.ok {
            "✓".green().bold().to_string()
        } else {
            "✗".red().bold().to_string()
        };
        out.push_str(&format!("  {icon} {:<22} {}\n", c.name.bold(), c.detail));
    }
    out.push('\n');
    out
}

/// Renders the documentation and examples of one rule (by id or slug) or
/// of `all`, from the rule registry.
pub fn render_rule_explanation(rule: &str) -> Result<String> {
    if rule.trim().eq_ignore_ascii_case("all") {
        let mut out = format!("{}\n\n", "CodeProof Rules Reference".bold());
        for r in crate::rules::RULES {
            out.push_str(&format_rule(r));
            out.push('\n');
        }
        return Ok(out);
    }
    match crate::rules::lookup(rule) {
        Some(r) => Ok(format_rule(r)),
        None => anyhow::bail!(
            "Unknown rule `{rule}`. Try {}, or `all`.",
            crate::rules::id_summary()
        ),
    }
}

fn indent(s: &str) -> String {
    s.replace('\n', "\n    ")
}

fn format_rule(r: &crate::rules::Rule) -> String {
    let mut out = format!(
        "{} {}  [{}]\n  Slug       : {}\n  Evidence   : {}\n  Languages  : {}\n",
        r.id.cyan().bold(),
        r.name.bold(),
        r.severity.label().to_ascii_uppercase(),
        r.slug,
        r.evidence.label(),
        r.languages_text(),
    );
    if r.suppressible() {
        out.push_str(&format!(
            "  Suppress   : // codeproof:ignore[{}] (behind the line, or on a line of its own above)\n",
            r.slug
        ));
    }
    out.push_str(&format!(
        "  Detects    : {}\n  Meaning    : {}\n  Fix        : {}\n  Limits     : {}\n\n  Bad:\n    {}\n\n  Good:\n    {}\n",
        r.detects,
        r.rationale,
        r.remediation,
        r.false_positives,
        indent(r.example_bad),
        indent(r.example_good),
    ));
    out
}
