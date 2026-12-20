//! `codeproof bench --perf`: a synthetic repository generator and a timing
//! harness for the analysis pipeline.
//!
//! The generator writes a deterministic repository (the same file count
//! always gives the same bytes) with production and test files in all seven
//! supported languages. The harness times a cold scan with one worker, a
//! cold scan with N workers, a cache-filling scan, and three warm re-scans:
//! with no change, after a comment changed (the symbol index is replayed),
//! and after one file's definitions changed (the index is rebuilt). It
//! reports wall times, the time spent on the symbol index, the speed-up, the
//! cache hit rate and peak resident memory, and checks that every run
//! produced byte-identical analyses.

use crate::analyzer::{AnalysisOptions, AnalysisStats, analyze_repo_with};
use crate::config::CodeProofConfig;
use anyhow::{Context, Result};
use serde::Serialize;
use std::fs;
use std::path::Path;
use std::time::Instant;

/// File extensions the generator cycles through, one per language.
const KINDS: [&str; 7] = ["py", "js", "ts", "tsx", "rs", "go", "java"];

/// Writes a synthetic repository of `files` source files under `root`.
/// Half the files are production modules and half their tests; every
/// twentieth test holds a tautological assertion so the analysis has
/// findings to report.
pub fn generate_repo(root: &Path, files: usize) -> Result<()> {
    let pairs = files.div_ceil(2);
    for i in 0..pairs {
        let kind = KINDS[i % KINDS.len()];
        let dir = root.join(format!("pkg{:03}", i / 50));
        let taut = i % 20 == 0;
        let written = match kind {
            "py" => vec![
                (dir.join(format!("mod{i}.py")), python_prod(i)),
                (dir.join(format!("test_mod{i}.py")), python_test(i, taut)),
            ],
            "js" | "ts" | "tsx" => vec![
                (dir.join(format!("mod{i}.{kind}")), js_prod(i)),
                (dir.join(format!("mod{i}.test.{kind}")), js_test(i, taut)),
            ],
            "rs" => vec![
                (dir.join(format!("mod{i}.rs")), rust_prod(i)),
                (dir.join(format!("mod{i}_test.rs")), rust_test(i, taut)),
            ],
            "go" => {
                let d = dir.join(format!("g{i}"));
                vec![
                    (d.join("mod.go"), go_prod(i)),
                    (d.join("mod_test.go"), go_test(i, taut)),
                ]
            }
            _ => vec![
                (dir.join(format!("Mod{i}.java")), java_prod(i)),
                (dir.join(format!("Mod{i}Test.java")), java_test(i, taut)),
            ],
        };
        for (n, (path, body)) in written.into_iter().enumerate() {
            if 2 * i + n >= files {
                break;
            }
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&path, body).with_context(|| format!("writing {}", path.display()))?;
        }
    }
    Ok(())
}

fn python_prod(i: usize) -> String {
    format!(
        "def add{i}(a, b):\n    return a + b\n\n\ndef scale{i}(xs, k):\n    out = []\n    for x in xs:\n        if x > 0:\n            out.append(x * k)\n        else:\n            out.append(0)\n    return out\n"
    )
}

fn python_test(i: usize, taut: bool) -> String {
    let extra = if taut { "    assert 1 == 1\n" } else { "" };
    format!(
        "from mod{i} import add{i}, scale{i}\n\n\ndef test_add{i}():\n    assert add{i}(1, 2) == 3\n{extra}\n\ndef test_scale{i}():\n    assert scale{i}([1, -1], 2) == [2, 0]\n"
    )
}

fn js_prod(i: usize) -> String {
    format!(
        "export function add{i}(a, b) {{\n  return a + b;\n}}\n\nexport function scale{i}(xs, k) {{\n  return xs.map((x) => (x > 0 ? x * k : 0));\n}}\n"
    )
}

fn js_test(i: usize, taut: bool) -> String {
    let extra = if taut { "  expect(1).toBe(1);\n" } else { "" };
    format!(
        "import {{ add{i}, scale{i} }} from './mod{i}';\n\ntest('add{i}', () => {{\n  expect(add{i}(1, 2)).toBe(3);\n{extra}}});\n\ntest('scale{i}', () => {{\n  expect(scale{i}([1, -1], 2)).toEqual([2, 0]);\n}});\n"
    )
}

fn rust_prod(i: usize) -> String {
    format!(
        "pub fn add{i}(a: i64, b: i64) -> i64 {{\n    a + b\n}}\n\npub fn scale{i}(xs: &[i64], k: i64) -> Vec<i64> {{\n    xs.iter().map(|x| if *x > 0 {{ x * k }} else {{ 0 }}).collect()\n}}\n"
    )
}

fn rust_test(i: usize, taut: bool) -> String {
    let extra = if taut { "    assert_eq!(1, 1);\n" } else { "" };
    format!(
        "use super::mod{i}::{{add{i}, scale{i}}};\n\n#[test]\nfn add_works() {{\n    assert_eq!(add{i}(1, 2), 3);\n{extra}}}\n\n#[test]\nfn scale_works() {{\n    assert_eq!(scale{i}(&[1, -1], 2), vec![2, 0]);\n}}\n"
    )
}

fn go_prod(i: usize) -> String {
    format!(
        "package g{i}\n\nfunc Add(a, b int) int {{\n\treturn a + b\n}}\n\nfunc Scale(xs []int, k int) []int {{\n\tout := make([]int, 0, len(xs))\n\tfor _, x := range xs {{\n\t\tif x > 0 {{\n\t\t\tout = append(out, x*k)\n\t\t}} else {{\n\t\t\tout = append(out, 0)\n\t\t}}\n\t}}\n\treturn out\n}}\n"
    )
}

fn go_test(i: usize, taut: bool) -> String {
    let extra = if taut {
        "\tif 1 != 1 {\n\t\tt.Fatal(\"never\")\n\t}\n"
    } else {
        ""
    };
    format!(
        "package g{i}\n\nimport \"testing\"\n\nfunc TestAdd(t *testing.T) {{\n\tif Add(1, 2) != 3 {{\n\t\tt.Fatal(\"add\")\n\t}}\n{extra}}}\n\nfunc TestScale(t *testing.T) {{\n\tif got := Scale([]int{{1, -1}}, 2); got[0] != 2 {{\n\t\tt.Fatalf(\"scale %v\", got)\n\t}}\n}}\n"
    )
}

fn java_prod(i: usize) -> String {
    format!(
        "public class Mod{i} {{\n    public static int add(int a, int b) {{\n        return a + b;\n    }}\n\n    public static int clamp(int x) {{\n        if (x > 0) {{\n            return x;\n        }}\n        return 0;\n    }}\n}}\n"
    )
}

fn java_test(i: usize, taut: bool) -> String {
    let extra = if taut {
        "        assertEquals(1, 1);\n"
    } else {
        ""
    };
    format!(
        "import static org.junit.jupiter.api.Assertions.assertEquals;\nimport org.junit.jupiter.api.Test;\n\npublic class Mod{i}Test {{\n    @Test\n    void add() {{\n        assertEquals(3, Mod{i}.add(1, 2));\n{extra}    }}\n\n    @Test\n    void clamp() {{\n        assertEquals(0, Mod{i}.clamp(-1));\n    }}\n}}\n"
    )
}

/// One timed analysis run.
#[derive(Debug, Clone, Serialize)]
pub struct PerfRun {
    pub name: String,
    pub jobs: usize,
    pub cache: bool,
    pub wall_ms: u128,
    pub files: usize,
    pub cache_hits: usize,
    pub cache_misses: usize,
    /// Time spent on the symbol index, in milliseconds.
    pub index_ms: f64,
    /// True when the symbol index was replayed from the cache.
    pub index_reused: bool,
}

/// The result of `bench --perf`.
#[derive(Debug, Clone, Serialize)]
pub struct PerfReport {
    pub files: usize,
    pub lines: usize,
    pub jobs: usize,
    pub runs: Vec<PerfRun>,
    /// Cold single-worker wall time divided by cold N-worker wall time.
    pub speedup: f64,
    /// Lines analysed per second by the cold N-worker run.
    pub lines_per_sec: f64,
    /// Fraction of files replayed from the cache in the warm re-scan.
    pub warm_hit_rate: f64,
    /// Peak resident set size of this process, in MiB (Linux only).
    pub peak_rss_mib: Option<f64>,
    /// Whether every run produced byte-identical analyses.
    pub identical: bool,
}

/// Generates a synthetic repository of `files` files in a temporary
/// directory and times the analysis pipeline on it with `jobs` workers.
pub fn run_perf(files: usize, jobs: usize) -> Result<PerfReport> {
    if files == 0 {
        anyhow::bail!("--files must be at least 1: the warm run edits one generated file");
    }
    let repo = tempfile::tempdir()?;
    let cache = tempfile::tempdir()?;
    generate_repo(repo.path(), files)?;
    let config = CodeProofConfig::default();
    let jobs = crate::analyzer::effective_jobs(jobs);

    let mut runs = Vec::new();
    let mut outputs = Vec::new();
    let mut timed = |name: &str, opts: AnalysisOptions| -> Result<usize> {
        let start = Instant::now();
        let (scanned, analyses, stats) = analyze_repo_with(repo.path(), &config, &opts)?;
        let wall_ms = start.elapsed().as_millis();
        let lines = scanned.iter().map(|f| f.source.lines().count()).sum();
        outputs.push(serde_json::to_vec(&analyses)?);
        runs.push(run_of(name, &opts, wall_ms, scanned.len(), stats));
        Ok(lines)
    };
    let lines = timed("cold, 1 worker", AnalysisOptions::new(1, None))?;
    timed("cold, N workers", AnalysisOptions::new(jobs, None))?;
    timed(
        "cache fill",
        AnalysisOptions::new(jobs, Some(cache.path().to_path_buf())),
    )?;
    // Nothing changed: the symbol index is replayed.
    timed(
        "warm, no change",
        AnalysisOptions::new(jobs, Some(cache.path().to_path_buf())),
    )?;
    // A comment changes one file but not what it contributes to the index.
    let changed = repo.path().join("pkg000").join("mod0.py");
    let mut body = fs::read_to_string(&changed)?;
    body.push_str("\n# a comment\n");
    fs::write(&changed, &body)?;
    timed(
        "warm, comment changed",
        AnalysisOptions::new(jobs, Some(cache.path().to_path_buf())),
    )?;
    let fresh_comment = analyze_repo_with(repo.path(), &config, &AnalysisOptions::new(jobs, None))?;
    // Touch one production file's definitions, then re-scan with the warm
    // cache: the index is rebuilt.
    body.push_str("\n\ndef extra0():\n    return 0\n");
    fs::write(&changed, body)?;
    timed(
        "warm, one file changed",
        AnalysisOptions::new(jobs, Some(cache.path().to_path_buf())),
    )?;

    // The first four runs saw the same tree; each later warm run must equal
    // a fresh uncached scan of its tree.
    let fresh = analyze_repo_with(repo.path(), &config, &AnalysisOptions::new(1, None))?;
    let identical = outputs[0] == outputs[1]
        && outputs[1] == outputs[2]
        && outputs[2] == outputs[3]
        && outputs[4] == serde_json::to_vec(&fresh_comment.1)?
        && outputs[5] == serde_json::to_vec(&fresh.1)?;

    let cold1 = runs[0].wall_ms.max(1) as f64;
    let coldn = runs[1].wall_ms.max(1) as f64;
    let warm = &runs[5];
    Ok(PerfReport {
        files: runs[0].files,
        lines,
        jobs,
        speedup: cold1 / coldn,
        lines_per_sec: lines as f64 / (coldn / 1000.0),
        warm_hit_rate: warm.cache_hits as f64 / (warm.cache_hits + warm.cache_misses).max(1) as f64,
        peak_rss_mib: peak_rss_mib(),
        identical,
        runs,
    })
}

fn run_of(
    name: &str,
    opts: &AnalysisOptions,
    wall_ms: u128,
    files: usize,
    stats: AnalysisStats,
) -> PerfRun {
    PerfRun {
        name: name.to_string(),
        jobs: opts.jobs,
        cache: opts.cache_dir.is_some(),
        wall_ms,
        files,
        cache_hits: stats.cache_hits,
        cache_misses: stats.cache_misses,
        index_ms: stats.index_micros as f64 / 1000.0,
        index_reused: stats.index_reused,
    }
}

/// Peak resident set size of this process (`VmHWM`), on Linux.
pub fn peak_rss_mib() -> Option<f64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kib: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib / 1024.0)
}

/// Renders a perf report for the terminal or Markdown.
pub fn render_perf(report: &PerfReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Synthetic repository: {} files, {} lines, 7 languages; {} workers\n\n",
        report.files, report.lines, report.jobs
    ));
    out.push_str(
        "| Run | Workers | Cache | Wall (ms) | Hits | Misses | Index (ms) | Index reused |\n",
    );
    out.push_str("|---|---:|---|---:|---:|---:|---:|---|\n");
    for r in &report.runs {
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {:.1} | {} |\n",
            r.name,
            r.jobs,
            if r.cache { "yes" } else { "no" },
            r.wall_ms,
            r.cache_hits,
            r.cache_misses,
            r.index_ms,
            if r.index_reused { "yes" } else { "no" }
        ));
    }
    out.push_str(&format!(
        "\nSpeed-up (cold, {} workers vs 1): {:.2}x\nThroughput (cold, {} workers): {:.0} lines/s\nWarm cache hit rate: {:.1}%\n",
        report.jobs,
        report.speedup,
        report.jobs,
        report.lines_per_sec,
        report.warm_hit_rate * 100.0
    ));
    if let Some(rss) = report.peak_rss_mib {
        out.push_str(&format!("Peak RSS: {rss:.0} MiB\n"));
    }
    out.push_str(&format!(
        "Byte-identical across worker counts and the cache: {}\n",
        if report.identical { "yes" } else { "NO" }
    ));
    out
}
