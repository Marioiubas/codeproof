use crate::model::Criticality;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Top-level `codeproof.toml` configuration.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CodeProofConfig {
    #[serde(default)]
    pub project: ProjectConfig,
    #[serde(default)]
    pub thresholds: ThresholdConfig,
    #[serde(default)]
    pub requirements: Vec<RequirementSpec>,
    #[serde(default, alias = "contracts_config")]
    pub contract_config: ContractGlobalConfig,
    #[serde(default)]
    pub contracts: Vec<ContractSpec>,
    /// A monorepo root: the member projects to verify, each with its own
    /// `codeproof.toml` (see [`WorkspaceConfig`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceConfig>,
    /// `[[framework_pack]]`: the project's own assertion vocabularies, on
    /// top of the built-in packs (see [`crate::packs`]).
    #[serde(
        default,
        rename = "framework_pack",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub framework_packs: Vec<crate::packs::FrameworkPack>,
}

/// `[workspace]`: the member projects of a monorepo.
///
/// ```toml
/// [workspace]
/// members = ["services/api", "libs/core"]
///
/// [workspace.depends_on]
/// "services/api" = ["libs/core"]
/// ```
///
/// A member is affected by a change when a file under it changed, or when
/// a member it depends on (directly or transitively) is affected.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct WorkspaceConfig {
    pub members: Vec<String>,
    #[serde(default)]
    pub depends_on: BTreeMap<String, Vec<String>>,
}

/// Project metadata, test command, and exclusion globs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectConfig {
    #[serde(default = "default_project_name")]
    pub name: String,
    #[serde(default)]
    pub test_command: Option<String>,
    #[serde(default)]
    pub coverage_command: Option<String>,
    #[serde(default)]
    pub coverage_path: Option<String>,
    #[serde(default)]
    pub container_image: Option<String>,
    #[serde(default = "default_excludes")]
    pub exclude: Vec<String>,
    /// Results files the test command writes (JUnit XML, CTRF, TRX, RSpec
    /// JSON), as globs relative to the project root, read for per-test
    /// evidence. Files older than the run are refused.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub results: Vec<String>,
    /// Seconds the test command may run, build included, before it is
    /// killed and the run is inconclusive. Defaults to 180; 1 to 86400.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_timeout_secs: Option<u64>,
}

impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            name: default_project_name(),
            test_command: None,
            coverage_command: None,
            coverage_path: None,
            container_image: None,
            exclude: default_excludes(),
            results: Vec::new(),
            test_timeout_secs: None,
        }
    }
}

/// Longest test-command budget a config may set: one day.
pub const MAX_TEST_TIMEOUT_SECS: u64 = 86_400;

fn default_project_name() -> String {
    "unnamed-project".to_string()
}

/// Where builds, package managers and caches put their output. Used when a
/// configuration has no `exclude`, and then only for files git does not
/// track (1.0.0-rc.4): a committed `build/release.py` is source.
pub fn default_excludes() -> Vec<String> {
    vec![
        "target/**".to_string(),
        "node_modules/**".to_string(),
        ".git/**".to_string(),
        ".codeproof/**".to_string(),
        "dist/**".to_string(),
        "build/**".to_string(),
        ".venv/**".to_string(),
        "__pycache__/**".to_string(),
        // Caches test runs write anywhere in the tree (v0.23): they are
        // outputs, not inputs.
        "**/__pycache__/**".to_string(),
        "**/.pytest_cache/**".to_string(),
        "**/.mypy_cache/**".to_string(),
        "**/.ruff_cache/**".to_string(),
        "**/.hypothesis/**".to_string(),
    ]
}

/// Verification pass/fail gate thresholds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThresholdConfig {
    #[serde(default)]
    pub min_mutation_score: Option<f64>,
    #[serde(default)]
    pub max_placeholders: usize,
    #[serde(default)]
    pub max_skipped_tests: usize,
    #[serde(default)]
    pub max_weak_tests: usize,
    #[serde(default)]
    pub max_secrets: usize,
    #[serde(default = "default_true")]
    pub require_all_requirements: bool,
    /// Minimum evidence level (`traced`, `tested`, `confirmed`) a requirement
    /// needs to count as Verified; below it the requirement is Inconclusive.
    #[serde(default)]
    pub min_evidence_level: Option<crate::model::EvidenceLevel>,
}

impl Default for ThresholdConfig {
    fn default() -> Self {
        Self {
            min_mutation_score: None,
            max_placeholders: 0,
            max_skipped_tests: 0,
            max_weak_tests: 0,
            max_secrets: 0,
            require_all_requirements: true,
            min_evidence_level: None,
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_min_assertions() -> usize {
    1
}

fn default_contract_kind() -> String {
    "http".to_string()
}

fn default_http_method() -> String {
    "GET".to_string()
}

fn default_contract_timeout_ms() -> u64 {
    5000
}

/// Requirement-specific evidence thresholds overriding or augmenting global gates.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RequirementEvidencePolicy {
    #[serde(default)]
    pub runtime_required: bool,
    #[serde(default)]
    pub min_line_coverage: Option<f64>,
    #[serde(default)]
    pub min_branch_coverage: Option<f64>,
    #[serde(default)]
    pub min_mutation_score: Option<f64>,
    #[serde(default)]
    pub min_conclusive_rate: Option<f64>,
    #[serde(default)]
    pub min_evaluated_mutants: Option<usize>,
    #[serde(default)]
    pub require_contracts: bool,
    /// Per-requirement override of `[thresholds].min_evidence_level`.
    #[serde(default)]
    pub min_level: Option<crate::model::EvidenceLevel>,
}

/// Global settings for optional behavioral contract verification.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContractGlobalConfig {
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub allow_remote: bool,
    #[serde(default = "default_contract_timeout_ms")]
    pub default_timeout_ms: u64,
}

impl Default for ContractGlobalConfig {
    fn default() -> Self {
        Self {
            base_url: None,
            allow_remote: false,
            default_timeout_ms: default_contract_timeout_ms(),
        }
    }
}

/// Declarative behavioral contract check linked to a requirement ID.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContractSpec {
    pub name: String,
    pub requirement_id: String,
    #[serde(default = "default_contract_kind")]
    pub kind: String,
    #[serde(default = "default_http_method")]
    pub method: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// 0 if it is not given: see [`ContractSpec::status`].
    #[serde(default)]
    pub expected_status: u16,
    #[serde(default)]
    pub expect_body_contains: Option<String>,
    #[serde(default)]
    pub expect_json_fields: BTreeMap<String, serde_json::Value>,
    #[serde(default = "default_contract_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub expected_exit_code: Option<i32>,
    #[serde(default)]
    pub expect_stdout_contains: Option<String>,
    #[serde(default)]
    pub expect_stderr_contains: Option<String>,
    #[serde(default)]
    pub db_path: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub expect_row_count: Option<usize>,
}

impl ContractSpec {
    /// The status that an HTTP contract expects: 200 if it names none.
    pub fn status(&self) -> u16 {
        if self.expected_status == 0 {
            200
        } else {
            self.expected_status
        }
    }
}

/// A requirement declared in `codeproof.toml` and mapped to code & tests.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequirementSpec {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub criticality: Criticality,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub tests: Vec<String>,
    #[serde(default = "default_min_assertions")]
    pub min_assertions: usize,
    #[serde(default)]
    pub evidence: RequirementEvidencePolicy,
}

impl CodeProofConfig {
    /// Loads `codeproof.toml` from `config_path`, or falls back to `<root>/codeproof.toml`
    /// if present, otherwise returns a default configuration inferred from the directory.
    pub fn load(root: &Path, config_path: Option<&Path>) -> Result<(Self, Option<PathBuf>)> {
        let candidate = match config_path {
            Some(p) => {
                if !p.exists() {
                    anyhow::bail!("Configuration file not found: {}", p.display());
                }
                Some(p.to_path_buf())
            }
            None => {
                let default_path = root.join("codeproof.toml");
                // The repository's own config is untrusted: a symlink could
                // point at /proc/self/environ or a host file, which a parse
                // error would then quote.
                if let Ok(meta) = fs::symlink_metadata(&default_path)
                    && !meta.file_type().is_file()
                {
                    anyhow::bail!(
                        "{} is not a regular file (a symlink?); refusing to read it",
                        default_path.display()
                    );
                }
                if default_path.exists() {
                    Some(default_path)
                } else {
                    None
                }
            }
        };

        let cfg = if let Some(ref path) = candidate {
            let raw = fs::read_to_string(path)
                .with_context(|| format!("Failed to read config file {}", path.display()))?;
            let cfg = Self::from_toml_str(&raw, path)?;
            // Not where the base of a change is read: it may be what the
            // change puts right.
            cfg.check_ids(path)?;
            cfg
        } else {
            CodeProofConfig::default()
        };
        Ok((cfg.for_project(root), candidate))
    }

    /// Refuses two requirements with one id. A test or a contract names its
    /// requirement in any case of the letters, so `R1` and `r1` are one: the
    /// tests of either would count for both.
    fn check_ids(&self, path: &Path) -> Result<()> {
        let mut seen = std::collections::HashMap::new();
        for r in &self.requirements {
            if let Some(other) = seen.insert(r.id.to_ascii_lowercase(), &r.id) {
                anyhow::bail!(
                    "{}: requirements `{other}` and `{}` have the same id (upper and lower case count as equal), so the tests of one would count for the other; give each its own",
                    path.display(),
                    r.id
                );
            }
        }
        Ok(())
    }

    /// The configuration that [`CodeProofConfig::load`] gave at the base of a
    /// change, to be called within [`crate::earlier::scope`].
    pub fn load_earlier(root: &Path, config_path: Option<&Path>) -> Result<Self> {
        let path = match config_path {
            None => root.join("codeproof.toml"),
            // By the name that git has for it, if it is in the project.
            Some(p) => {
                let p = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
                let top = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
                match p.strip_prefix(&top) {
                    Ok(rel) => root.join(rel),
                    Err(_) => p,
                }
            }
        };
        let cfg = if crate::earlier::is_file(&path) {
            let raw = crate::earlier::read_text(&path, 4 << 20)
                .with_context(|| format!("Failed to read config file {}", path.display()))?;
            Self::from_toml_str(&raw, &path)?
        } else {
            CodeProofConfig::default()
        };
        Ok(cfg.for_project(root))
    }

    /// With what the project's directory says where the file is silent.
    fn for_project(self, root: &Path) -> Self {
        let mut cfg = self;
        if cfg.project.name == default_project_name()
            && let Some(dir_name) = root.file_name().and_then(|s| s.to_str())
        {
            cfg.project.name = dir_name.to_string();
        }

        if cfg.project.test_command.is_none() {
            cfg.project.test_command = detect_test_command(root);
        }
        cfg
    }

    /// The settings that are percentages, as they are named in a message.
    fn percentages(&self) -> Vec<(String, Option<f64>)> {
        let whole = self.thresholds.min_mutation_score;
        let mut all = vec![("thresholds.min_mutation_score".to_string(), whole)];
        for r in &self.requirements {
            let e = &r.evidence;
            let own = [
                ("min_line_coverage", e.min_line_coverage),
                ("min_branch_coverage", e.min_branch_coverage),
                ("min_mutation_score", e.min_mutation_score),
                ("min_conclusive_rate", e.min_conclusive_rate),
            ];
            all.extend(own.map(|(key, v)| (format!("requirement {}: evidence.{key}", r.id), v)));
        }
        all
    }

    /// What to say of those that look like a share: `0.9` is 0.9 %, which
    /// nearly any run reaches.
    pub(crate) fn small_percentages(&self) -> Vec<String> {
        let small = |(key, v): (String, Option<f64>)| {
            let v = v.filter(|v| *v >= 1e-4 && *v < 1.0)?;
            let whole = (v * 1e4).round() / 100.0;
            Some(format!(
                "{} = {v} asks for {v} %, which nearly any run reaches: the setting is a percentage. If {whole} % is meant, write {whole}.",
                crate::term::sanitize(&key)
            ))
        };
        self.percentages().into_iter().filter_map(small).collect()
    }

    /// Parses and checks the text of a `codeproof.toml` read from `path`
    /// (named in errors only): unknown keys and out-of-range settings are
    /// errors. The reading half of [`CodeProofConfig::load`].
    #[doc(hidden)]
    pub fn from_toml_str(raw: &str, path: &Path) -> Result<Self> {
        let (mut parsed, unknown) = parse_with_unknown_keys(raw)
            .with_context(|| format!("Failed to parse TOML in {}", path.display()))?;
        // A misspelt key silently disables the setting it meant (a
        // threshold, a requirement's tests), so it is an error (v0.23).
        if !unknown.is_empty() {
            anyhow::bail!(
                "{}: unknown key(s) {}: a typo would silently disable the setting it meant; fix or remove them",
                path.display(),
                unknown
                    .iter()
                    .map(|k| format!("`{k}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if let Some(t) = parsed.project.test_timeout_secs
            && !(1..=MAX_TEST_TIMEOUT_SECS).contains(&t)
        {
            anyhow::bail!(
                "{}: project.test_timeout_secs = {t} is out of range (1 to {MAX_TEST_TIMEOUT_SECS})",
                path.display()
            );
        }
        for (key, v) in parsed.percentages() {
            if let Some(Err(why)) = v.map(|v| crate::accept::limits::Limit::Percent.check(v)) {
                anyhow::bail!(
                    "{}: {}: {why}; for no threshold, leave the key out",
                    path.display(),
                    crate::term::sanitize(&key)
                );
            }
        }
        // Text from the repository is shown in reports and terminals: it
        // must not carry control characters (escape sequences, newlines).
        parsed.project.name = crate::term::sanitize(&parsed.project.name);
        for r in &mut parsed.requirements {
            r.id = crate::term::sanitize(&r.id);
            r.title = crate::term::sanitize(&r.title);
        }
        Ok(parsed)
    }
}

/// Parses `codeproof.toml` text and returns the keys no setting reads,
/// usually typos: a misspelt threshold would otherwise disable its gate.
pub fn parse_with_unknown_keys(raw: &str) -> Result<(CodeProofConfig, Vec<String>)> {
    let mut unknown = Vec::new();
    // The error names the line and the problem but never quotes the
    // source: the file may not be what it claims to be.
    let cfg = serde_ignored::deserialize(toml::Deserializer::new(raw), |key| {
        unknown.push(crate::term::sanitize(&key.to_string()))
    })
    .map_err(|e: toml::de::Error| {
        let line = e
            .span()
            .map(|s| raw[..s.start.min(raw.len())].matches('\n').count() + 1);
        let msg = crate::term::sanitize(e.message());
        match line {
            Some(l) => anyhow::anyhow!("line {l}: {msg}"),
            None => anyhow::anyhow!("{msg}"),
        }
    })?;
    Ok((cfg, unknown))
}

/// Unknown keys in the `codeproof.toml` at `path` (see [`parse_with_unknown_keys`]).
pub fn unknown_keys(path: &Path) -> Result<Vec<String>> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file {}", path.display()))?;
    Ok(parse_with_unknown_keys(&raw)?.1)
}

/// Detects the test runner of every stack present at `root`, in a stable order.
///
/// Each command is chosen so its output names every executed test, which is
/// what per-test execution evidence needs (`pytest -rA`, `go test -v`).
pub fn detect_test_commands(root: &Path) -> Vec<String> {
    let there = |f: &str| crate::earlier::is_file(&root.join(f));
    let mut cmds = Vec::new();
    if there("Cargo.toml") {
        cmds.push("cargo test".to_string());
    }
    if package_json_has_test_script(root) {
        cmds.push("npm test".to_string());
    }
    if ["pyproject.toml", "pytest.ini", "setup.cfg", "tox.ini"]
        .iter()
        .any(|f| there(f))
    {
        cmds.push("python -m pytest -rA".to_string());
    }
    if there("go.mod") {
        cmds.push("go test -v ./...".to_string());
    }
    if there("pom.xml") {
        cmds.push("mvn -q test".to_string());
    } else if there("build.gradle") || there("build.gradle.kts") {
        cmds.push("./gradlew test".to_string());
    }
    cmds
}

fn package_json_has_test_script(root: &Path) -> bool {
    let Some(raw) = crate::earlier::read_text(&root.join("package.json"), 1 << 24) else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(&raw)
        .ok()
        .and_then(|v| v.get("scripts")?.get("test")?.as_str().map(str::to_owned))
        // npm's placeholder script fails on purpose; it is not a test suite.
        .is_some_and(|t| !t.contains("no test specified"))
}

/// Auto-detects the test command for a repository root, chaining every
/// detected stack in polyglot repositories. `None` when no runner is found.
pub fn detect_test_command(root: &Path) -> Option<String> {
    let cmds = detect_test_commands(root);
    (!cmds.is_empty()).then(|| cmds.join(" && "))
}

/// Quotes `s` as a TOML basic string, escaping quotes, backslashes and controls.
pub fn toml_string(s: &str) -> String {
    toml::Value::String(s.to_string()).to_string()
}
