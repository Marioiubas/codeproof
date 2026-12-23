//! What a command asks a test runner for: to run the tests, or only to list
//! or compile them, or to leave them out.
//!
//! Such a run ends well and says nothing of it (`go test -c`), or counts what
//! it listed as if it had run (`mocha --dry-run`). The words of a command are
//! read as they stand, never expanded: what cannot be told is
//! [`Asked::Unknown`], and then only the output counts.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    Unknown,
    ToRun,
    /// Whatever is printed, no test ran.
    Nothing,
    /// The tests were left out, unless the output says that others ran.
    NoTests,
}

/// What a whole command line asks for. One part that lists the tests says
/// nothing of a part that runs them.
pub(crate) fn asked_all(command: &str) -> Asked {
    // The words may come from another command.
    if command.contains('`') || command.contains("$(") {
        return Asked::Unknown;
    }
    let mut all = Asked::Unknown;
    for part in command.split(['\n', ';', '&', '|']) {
        match asked(part) {
            None => {}
            Some(Asked::Unknown | Asked::ToRun) => return Asked::Unknown,
            Some(Asked::NoTests) => all = Asked::NoTests,
            Some(Asked::Nothing) if all == Asked::Unknown => all = Asked::Nothing,
            Some(Asked::Nothing) => {}
        }
    }
    all
}

/// What one simple command asks for, or `None` if it runs nothing at all.
fn asked(part: &str) -> Option<Asked> {
    let words: Vec<&str> = part
        .split_whitespace()
        .map(|w| w.trim_matches(['"', '\'', '(', ')']))
        .filter(|w| !w.is_empty())
        .skip_while(|w| {
            // `CI=1 jest`
            w.split_once('=').is_some_and(|(name, _)| {
                !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
        })
        .collect();
    let first = words.first()?;
    if matches!(
        *first,
        "cd" | "echo" | "export" | "set" | "true" | ":" | "mkdir" | "cat" | "tee" | "source" | "."
    ) {
        return None;
    }
    let found = (0..words.len()).find_map(|i| runner(name_of(words[i]), &words[i + 1..]));
    Some(found.unwrap_or(Asked::Unknown))
}

/// `./node_modules/.bin/jest` and `jest.cmd` are `jest`.
fn name_of(word: &str) -> &str {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    match name.rsplit_once('.') {
        Some((stem, "js" | "mjs" | "cjs" | "cmd" | "exe" | "bat" | "phar")) => stem,
        _ => name,
    }
}

/// What `name` is asked for by the words after it, if it is a test runner.
fn runner(name: &str, words: &[&str]) -> Option<Asked> {
    // The options, `--key=value` by its key.
    let options = || {
        words
            .iter()
            .map(|w| w.split_once('=').map_or(*w, |(k, _)| k))
    };
    let any = |of: &[&str]| options().any(|w| of.contains(&w));
    let sub = words.first().copied().unwrap_or("");
    let help = any(&["--help", "--version"]);
    let nothing = match name {
        "pytest" | "py.test" => {
            help || any(&[
                "--co",
                "--collect-only",
                "--collectonly",
                "--setup-plan",
                "--setup-only",
                "--markers",
                "--fixtures",
                "--fixtures-per-test",
                "--cache-show",
                "-h",
                "-V",
            ])
        }
        "jest" => {
            help || any(&[
                "--listTests",
                "--showConfig",
                "--clearCache",
                "--listReporters",
                "--init",
                "-h",
                "-v",
            ])
        }
        "vitest" => help || sub == "list" || any(&["--clearCache", "-h", "-v"]),
        "mocha" => {
            help || any(&[
                "--dry-run",
                "--list-interfaces",
                "--list-reporters",
                "-h",
                "-V",
            ])
        }
        "playwright" => help || any(&["--list", "-h", "-V"]),
        "cucumber-js" | "cucumber" | "behave" => help || any(&["--dry-run", "-d", "-h"]),
        "rspec" => help || any(&["--dry-run", "--init", "-h", "-v"]),
        "phpunit" => help || any(&["-h"]) || options().any(|w| w.starts_with("--list-")),
        "bats" => help || any(&["--count", "-c", "-h", "-v"]),
        "prove" => help || any(&["--dry", "-D", "-h", "-V"]),
        "ctest" => help || any(&["-N", "--show-only", "--print-labels", "-H"]),
        "go" if sub == "test" => {
            // Go takes one dash or two. After `-args`, the test's own.
            let own = || {
                words
                    .iter()
                    .take_while(|w| !matches!(**w, "-args" | "--args"))
            };
            let flags = || own().filter_map(|w| Some(w.strip_prefix('-')?.trim_start_matches('-')));
            // `-exec true` runs `true` in place of each test binary.
            let idle = |program: &str| matches!(name_of(program), "true" | ":" | "echo");
            let replaced = own()
                .zip(own().skip(1))
                .any(|(w, next)| matches!(w.trim_start_matches('-'), "exec") && idle(next))
                || flags().any(|w| w.strip_prefix("exec=").is_some_and(idle));
            replaced
                || flags().any(|w| {
                    let (key, value) = w.split_once('=').unwrap_or((w, ""));
                    matches!(key, "c" | "n" | "list" | "test.list") && value != "false"
                })
        }
        "cargo" => {
            let sub = words.iter().find(|w| !w.starts_with(['+', '-']));
            let nextest = sub == Some(&"nextest");
            if !nextest && !matches!(sub, Some(&("test" | "t"))) {
                return None;
            }
            let own = words.iter().take_while(|w| **w != "--");
            let mut to_tests = words.iter().skip_while(|w| **w != "--");
            help || any(&["--no-run", "-h"])
                || to_tests.any(|w| *w == "--list")
                || nextest
                    && own
                        .skip_while(|w| **w != "nextest")
                        .nth(1)
                        .is_some_and(|w| matches!(*w, "list" | "archive" | "show-config"))
        }
        "gradle" | "gradlew" => {
            let left_out = words
                .windows(2)
                .filter(|w| matches!(w[0], "-x" | "--exclude-task"))
                .any(|w| w[1].rsplit(':').next() == Some("test"));
            if left_out {
                return Some(Asked::NoTests);
            }
            help || any(&["--dry-run", "-m", "-h", "-v"])
        }
        "mvn" | "mvnw" => {
            let left_out = words.iter().any(|w| {
                ["-DskipTests", "-Dmaven.test.skip"].iter().any(|o| {
                    let value = w.strip_prefix(o);
                    value.is_some_and(|v| v.is_empty() || v == "=true")
                })
            });
            if left_out {
                return Some(Asked::NoTests);
            }
            help
        }
        "dotnet" if sub == "test" => help || any(&["--list-tests", "-t", "-h"]),
        "swift" if sub == "test" => {
            help || any(&["--list-tests", "-l"]) || words.get(1) == Some(&"list")
        }
        "deno" if sub == "test" => help || any(&["--no-run", "-h"]),
        "tox" => help || any(&["--listenvs", "-l", "--notest", "-h"]),
        "nox" => help || any(&["--list", "-l", "-h"]),
        // Not runners, unless they only check the syntax, or only print.
        "make" | "gmake" if any(&["-n", "--dry-run", "--just-print", "--recon"]) => true,
        "node" if matches!(sub, "--check" | "-c") => true,
        "php" if sub == "-l" => true,
        "ruby" if matches!(sub, "-c" | "-wc" | "-cw") => true,
        _ => return None,
    };
    Some(if nothing {
        Asked::Nothing
    } else {
        Asked::ToRun
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_read_as_it_stands() {
        for (command, wanted) in [
            ("python3 -m pytest --co", Asked::Nothing),
            ("cd api && CI=1 npx jest --listTests", Asked::Nothing),
            ("jest --listTests | xargs jest", Asked::Unknown),
            ("jest $(jest --listTests)", Asked::Unknown),
            ("go test -c && ./pay.test", Asked::Unknown),
            ("go test -n 1 -args", Asked::Nothing),
            ("go test ./... -args -n", Asked::Unknown),
            ("pytest -n 4 -v", Asked::Unknown),
            ("cargo test --no-run && cargo test", Asked::Unknown),
            ("cargo +nightly test -- --list", Asked::Nothing),
            ("cargo nextest list", Asked::Nothing),
            ("cargo nextest run list", Asked::Unknown),
            ("./gradlew build -x test", Asked::NoTests),
            ("mvn -DskipTests=false verify", Asked::Unknown),
            ("ruby -c a.rb; ruby test_a.rb", Asked::Unknown),
            ("make -n test", Asked::Nothing),
            ("sh test.sh", Asked::Unknown),
        ] {
            assert_eq!(asked_all(command), wanted, "{command}");
        }
    }
}
