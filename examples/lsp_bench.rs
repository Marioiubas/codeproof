//! Warm LSP diagnostics latency on a synthetic repository (v0.34 nightly).
//!
//! ```text
//! cargo run --release --example lsp_bench -- --files 10000 --target-ms 300
//! ```
//!
//! Generates `--files` Python files (half modules, half tests), runs one
//! cold scan to fill the per-file analysis cache, then edits one file and
//! times the diagnostics the language server would publish after a save
//! (`--runs` times). Prints p50/p99 against the target; a miss is reported
//! and exits 0, because shared runners are not dedicated hardware.

use std::time::Instant;

fn main() {
    let mut files = 10_000usize;
    let mut runs = 10usize;
    let mut target_ms = 300.0f64;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let v = args.next().unwrap_or_else(|| panic!("{a} needs a value"));
        match a.as_str() {
            "--files" => files = v.parse().expect("--files"),
            "--runs" => runs = v.parse().expect("--runs"),
            "--target-ms" => target_ms = v.parse().expect("--target-ms"),
            other => panic!("unknown argument {other}"),
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("pkg")).unwrap();
    std::fs::create_dir_all(root.join("tests")).unwrap();
    for i in 0..files / 2 {
        std::fs::write(
            root.join(format!("pkg/mod_{i}.py")),
            format!("def f_{i}(x):\n    if x > {i}:\n        return x - {i}\n    return x + 1\n"),
        )
        .unwrap();
        std::fs::write(
            root.join(format!("tests/test_mod_{i}.py")),
            format!(
                "from pkg.mod_{i} import f_{i}\n\ndef test_f_{i}():\n    assert f_{i}({i} + 2) == 2\n    assert f_{i}(0) == 1\n"
            ),
        )
        .unwrap();
    }
    codeproof::analyzer::set_default_analysis_options(codeproof::analyzer::AnalysisOptions::new(
        0,
        Some(cache.path().to_path_buf()),
    ));
    let t0 = Instant::now();
    let cold = codeproof::lsp::diagnostics(root).unwrap();
    let cold_ms = t0.elapsed().as_secs_f64() * 1e3;
    let mut warm = Vec::new();
    for r in 0..runs {
        std::fs::write(
            root.join("pkg/mod_0.py"),
            format!("def f_0(x):\n    return x + {r}\n"),
        )
        .unwrap();
        let t = Instant::now();
        let _ = codeproof::lsp::diagnostics(root).unwrap();
        warm.push(t.elapsed().as_secs_f64() * 1e3);
    }
    warm.sort_by(|a, b| a.total_cmp(b));
    let pct = |p: f64| warm[((p / 100.0) * (warm.len() as f64 - 1.0)).round() as usize];
    let (p50, p99) = (pct(50.0), pct(99.0));
    println!(
        "### LSP warm diagnostics, {files} files\n\nCold scan {cold_ms:.0} ms ({} files with diagnostics). Warm re-scan after one edit: p50 {p50:.0} ms, p99 {p99:.0} ms against a {target_ms:.0} ms target: {}\n",
        cold.len(),
        if p99 <= target_ms {
            "met"
        } else {
            "MISSED (reported; shared runners are not dedicated hardware)"
        }
    );
    println!(
        "{}",
        serde_json::json!({"files": files, "cold_ms": cold_ms, "warm_p50_ms": p50, "warm_p99_ms": p99, "target_ms": target_ms})
    );
}
