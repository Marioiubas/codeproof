//! Tests that a build tool did not run, as it has their result from before:
//! Gradle's `UP-TO-DATE` and `FROM-CACHE`, a cache hit of Turborepo and Nx.
//!
//! The rule: **such a pass stays, and the report says that it is one of an
//! earlier run.** What the tool keeps of that run is evidence against a test
//! only. Gradle leaves the results of the last run of each task in
//! `build/test-results/<task>`, and with `ignoreFailures` a second run says
//! nothing of the failures in them.

use crate::model::ObservedTests;
use crate::run_outcome::By;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Tool {
    Gradle,
    /// With `--quiet`, Gradle names no task: these are asked for.
    QuietGradle,
    Turbo,
    Nx,
}

/// The tasks that did not run again, by what the output says.
pub(crate) type Tasks = BTreeSet<(Tool, String)>;

/// How many are kept.
pub(crate) const MAX_TASKS: usize = 1000;

/// What Gradle is asked to run without saying what it does of it.
pub(crate) fn asked_quietly(runs: &[crate::exit_path::Run]) -> Tasks {
    let of_gradle = runs.iter().filter(|r| r.by == By::Gradle);
    let words = of_gradle.flat_map(|r| r.text.split_whitespace());
    let tests = words.filter(|w| {
        let name = w.rsplit(':').next().unwrap_or(w);
        !w.starts_with('-') && (name == "test" || name.ends_with("Test") || name.ends_with("Tests"))
    });
    let tests = tests.map(|w| (Tool::QuietGradle, w.to_string()));
    tests.collect()
}

/// What to say of the tasks, by tool.
pub(crate) fn notes(tasks: &Tasks, without_results: &BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    for tool in [Tool::Gradle, Tool::QuietGradle, Tool::Turbo, Tool::Nx] {
        let of = tasks.iter().filter(|(t, _)| *t == tool).map(|(_, n)| n);
        let of: Vec<&String> = of.collect();
        if of.is_empty() {
            continue;
        }
        let names = crate::run_outcome::some_of(&of);
        let (what, option) = match tool {
            Tool::Gradle => (
                "Gradle did not run it again (UP-TO-DATE or FROM-CACHE)",
                "--rerun-tasks",
            ),
            Tool::QuietGradle => (
                "Gradle wrote no results of it in this run, and with `--quiet` it does not say whether it ran",
                "--rerun-tasks",
            ),
            Tool::Turbo => ("Turborepo did not run it again (cache hit)", "--force"),
            Tool::Nx => ("Nx did not run it again (cache)", "--skip-nx-cache"),
        };
        let lost = of.iter().filter(|n| without_results.contains(**n)).count();
        let lost = match lost {
            0 => String::new(),
            n => format!(
                " Of {n} of them no results were found in `build/test-results`, so failures or skips of then are not known."
            ),
        };
        out.push(format!(
            "{names}: {what}, so a pass is that of an earlier run.{lost} Use `{option}` to run the tests now."
        ));
    }
    out
}

/// The failures and skips that Gradle keeps of these tasks, and what to say.
pub(crate) fn results(
    root: &Path,
    mut tasks: Tasks,
    started: SystemTime,
) -> (Option<ObservedTests>, Vec<String>) {
    let (mut patterns, mut quiet) = (Vec::new(), Vec::new());
    let mut lost = BTreeSet::new();
    for (tool, path) in &tasks {
        if !matches!(tool, Tool::Gradle | Tool::QuietGradle) {
            continue;
        }
        let mut dir: Vec<&str> = path.split(':').filter(|p| !p.is_empty()).collect();
        let task = dir.pop().unwrap_or_default();
        dir.extend(["build", "test-results", task]);
        let dir = dir.join("/");
        // The build may be below the root, and a bare `test` is of each module.
        let exact = root.join(&dir).is_dir() && (path.starts_with(':') || *tool == Tool::Gradle);
        let pattern = format!("{}/*.xml", globset::escape(&dir));
        let pattern = match exact {
            true => pattern,
            false => format!("**/{pattern}"),
        };
        if *tool == Tool::QuietGradle {
            quiet.push(pattern.clone());
        } else if !exact && read(root, std::slice::from_ref(&pattern), None).is_none() {
            lost.insert(path.clone());
        }
        patterns.push(pattern);
    }
    // What was written now is of this run.
    if !quiet.is_empty() && read(root, &quiet, Some(started)).is_some() {
        tasks.retain(|(tool, _)| *tool != Tool::QuietGradle);
    }
    let found = read(root, &patterns, None).map(against);
    let found =
        found.filter(|o| !(o.failed.is_empty() && o.ignored.is_empty() && o.located.is_empty()));
    (found, notes(&tasks, &lost))
}

fn read(root: &Path, patterns: &[String], since: Option<SystemTime>) -> Option<ObservedTests> {
    let since = since.unwrap_or(SystemTime::UNIX_EPOCH);
    crate::results_import::import(root, patterns, since).observed
}

/// Without what passed, and without being a list of all that ran.
fn against(mut o: ObservedTests) -> ObservedTests {
    o.located.retain(|r| r.outcome != "passed");
    ObservedTests {
        formats: Vec::new(),
        complete: false,
        passed: Vec::new(),
        failed: o.failed,
        ignored: o.ignored,
        located: o.located,
        hints: crate::model::ResultHints {
            failed_in_files: o.hints.failed_in_files,
            both: o.hints.both,
            ..Default::default()
        },
    }
}
