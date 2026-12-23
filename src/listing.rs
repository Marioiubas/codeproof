//! What a command asks a test runner for: to run the tests, or only to list
//! or compile them, or to leave them out.
//!
//! Such a run ends well and says nothing of it (`go test -c`), or counts what
//! it listed as if it had run (`mocha --dry-run`). The words of a command are
//! read as they stand, never expanded. One part that is not known, or that
//! may run something, and nothing is said of the whole: then only the output
//! counts.

/// What the parts of a command do, in all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    /// A runner that only lists or compiles.
    pub lists: bool,
    /// One that then prints a sum as if the tests had run.
    pub dry: bool,
    /// A build that leaves its tests out.
    pub leaves_out: bool,
    /// Anything else: a run, or what is not known.
    pub other: bool,
    /// The scripts of a package that it runs, by name, or without one if yarn
    /// or Bun runs them. All of these print what is in them.
    pub scripts: Vec<String>,
}

impl Plan {
    const OTHER: Self = Self {
        lists: false,
        dry: false,
        leaves_out: false,
        other: true,
        scripts: Vec::new(),
    };

    pub(crate) fn add(&mut self, next: Self) {
        self.lists |= next.lists;
        self.dry |= next.dry;
        self.leaves_out |= next.leaves_out;
        self.other |= next.other;
        self.scripts.extend(next.scripts);
    }

    /// Whether some part ran no test, whatever the others did.
    pub(crate) fn has_listing(&self) -> bool {
        self.lists || self.dry || self.leaves_out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    ToRun,
    Lists,
    DryRun,
    LeavesOut,
}

/// Reads a whole command line.
pub(crate) fn plan(command: &str) -> Plan {
    // The words may come from another command.
    if command.contains('`') || command.contains("$(") {
        return Plan::OTHER;
    }
    let Some(parts) = split(command) else {
        return Plan::OTHER;
    };
    let mut all = Plan::default();
    for (words, piped) in &parts {
        // Nor is the pipe behind `(…)` known to pass on what they print.
        let mut plan = if *piped && words.is_empty() {
            Plan::OTHER
        } else {
            part(words)
        };
        // What a script prints of itself is not to be seen then, and that of
        // another could be taken for it.
        if !plan.scripts.is_empty() && (*piped || redirects_output(words)) {
            plan = Plan::OTHER;
        }
        all.add(plan);
    }
    all
}

/// Whether anything but the errors goes elsewhere.
fn redirects_output(words: &[Word]) -> bool {
    words.iter().any(|w| {
        let errors = ["2>>", "2>"].iter().find_map(|p| w.text.strip_prefix(p));
        errors.unwrap_or(&w.text).contains('>')
    })
}

/// A word, and whether it was in quotes: then it is no option, but what one
/// is given (`-k "not --co"`).
struct Word {
    text: String,
    quoted: bool,
}

/// The simple commands of a line, and whether their output goes into the
/// next one; or `None` if a quote does not end.
fn split(command: &str) -> Option<Vec<(Vec<Word>, bool)>> {
    let mut parts = vec![(Vec::new(), false)];
    let mut word: Option<Word> = None;
    let mut chars = command.chars().peekable();
    let mut before = ' ';
    while let Some(c) = chars.next() {
        let next = chars.peek().copied();
        // `2>&1` and `&>log` are no ends.
        let redirects = c == '&' && (before == '>' || next == Some('>'));
        let ends = matches!(c, '\n' | ';' | '|' | '(' | ')') || c == '&' && !redirects;
        if ends || c.is_whitespace() || c == '\\' && next == Some('\n') {
            if c == '\\' {
                chars.next();
            }
            let part = parts.last_mut()?;
            part.0.extend(word.take());
            if ends {
                part.1 = c == '|' && before != '|' && next != Some('|');
                parts.push((Vec::new(), false));
            }
        } else if c == '#' && word.is_none() {
            while chars.peek().is_some_and(|c| *c != '\n') {
                chars.next();
            }
        } else {
            let w = word.get_or_insert(Word {
                text: String::new(),
                quoted: false,
            });
            if matches!(c, '"' | '\'') {
                w.quoted = true;
                loop {
                    match chars.next()? {
                        q if q == c => break,
                        inner => w.text.push(inner),
                    }
                }
            } else {
                w.text.push(c);
            }
        }
        before = c;
    }
    parts.last_mut()?.0.extend(word);
    Some(parts)
}

/// What stands before a runner and runs just that.
const WRAPPERS: &[&str] = &[
    "npx",
    "bunx",
    "pnpx",
    "env",
    "time",
    "nice",
    "exec",
    "command",
    "xvfb-run",
    "poetry",
    "pipenv",
    "uv",
    "pdm",
    "hatch",
    "rye",
    "run",
    "bundle",
    "python",
    "python2",
    "python3",
    "py",
    "coverage",
    "php",
    "node",
    "ruby",
    "sudo",
    "cross-env",
    "dotenv",
    "npm",
    "pnpm",
    "yarn",
    "bun",
];

/// What one simple command does.
fn part(words: &[Word]) -> Plan {
    let sets = |w: &Word| {
        // `CI=1 jest`
        w.text.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
    };
    let start = words.iter().position(|w| !sets(w)).unwrap_or(words.len());
    let words = &words[start..];
    let Some(first) = words.first().map(|w| w.text.as_str()) else {
        return Plan::default();
    };
    let second = words.get(1).map_or("", |w| w.text.as_str());
    let harmless = match first {
        "cd" | "echo" | "printf" | "export" | "set" | "true" | ":" | "mkdir" | "cat" | "tee" => {
            true
        }
        "source" | "." => second.ends_with("/activate"),
        "npm" | "pnpm" | "yarn" | "pip" | "pip3" => matches!(second, "ci" | "install" | "i"),
        _ => false,
    };
    if harmless {
        return Plan::default();
    }
    if let ("sh" | "bash" | "dash" | "zsh", [_, option, script]) = (name_of(first), words) {
        let runs = option.text.starts_with('-') && option.text.ends_with('c');
        return if runs {
            plan(&script.text)
        } else {
            Plan::OTHER
        };
    }
    for (i, word) in words.iter().enumerate() {
        let name = name_of(&word.text);
        // `npm run jest` is a script that may be anything.
        let scripts = first == "npm" && !matches!(second, "exec" | "x");
        if !scripts && let Some(asked) = runner(name, &words[i + 1..]) {
            let mut plan = Plan::default();
            match asked {
                Asked::ToRun => plan.other = true,
                Asked::Lists => plan.lists = true,
                Asked::DryRun => plan.dry = true,
                Asked::LeavesOut => plan.leaves_out = true,
            }
            return plan;
        }
        let passes = WRAPPERS.contains(&name)
            || word.text.starts_with('-')
            || word.text.bytes().all(|b| b.is_ascii_digit())
            || sets(word)
            || scripts && i == 1;
        if !passes {
            break;
        }
    }
    if matches!(first, "npm" | "pnpm" | "yarn" | "bun")
        && let Some(name) = script_of(first, &words[1..])
    {
        return Plan {
            scripts: vec![name],
            ..Plan::default()
        };
    }
    Plan::OTHER
}

/// The script that `npm test`, `yarn run unit` and the like run. With an
/// option it may run in several packages, or without a word.
fn script_of(manager: &str, words: &[Word]) -> Option<String> {
    let mut own = words
        .iter()
        .map(|w| w.text.as_str())
        .take_while(|w| *w != "--");
    if own.clone().any(|w| w.starts_with('-')) {
        return None;
    }
    let name = match own.next()? {
        "run" | "run-script" => own.next()?,
        "test" if manager != "bun" => "test",
        "t" | "tst" if manager == "npm" => "test",
        "exec" | "dlx" | "x" | "workspace" | "workspaces" => return None,
        name if manager == "yarn" => name,
        _ => return None,
    };
    let says_which = matches!(manager, "npm" | "pnpm");
    Some(if says_which { name } else { "" }.to_string())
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
fn runner(name: &str, all: &[Word]) -> Option<Asked> {
    let plain = |w: &Word| if w.quoted { "" } else { w.text.as_str() }.to_string();
    let all: Vec<String> = all.iter().map(plain).collect();
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    // What follows `--` is for another program (`tox -- -l`), or a file.
    let words = all.split(|w| *w == "--").next().unwrap_or(&[]);
    // The options, `--key=value` by its key.
    let options = || {
        words
            .iter()
            .map(|w| w.split_once('=').map_or(*w, |(k, _)| k))
    };
    let any = |of: &[&str]| options().any(|w| of.contains(&w));
    let sub = words.first().copied().unwrap_or("");
    let help = any(&["--help", "--version"]);
    let dry = any(&["--dry-run"]);
    let lists = match name {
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
        "mocha" if dry => return Some(Asked::DryRun),
        "mocha" => help || any(&["--list-interfaces", "--list-reporters", "-h", "-V"]),
        "playwright" => help || any(&["--list", "-h", "-V"]),
        "cucumber-js" | "cucumber" | "behave" => help || dry || any(&["-d", "-h"]),
        "rspec" if dry => return Some(Asked::DryRun),
        "rspec" => help || any(&["--init", "-h", "-v"]),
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
            let is = |of: &[&str]| {
                flags().any(|w| {
                    let (key, value) = w.split_once('=').unwrap_or((w, ""));
                    of.contains(&key) && value != "false"
                })
            };
            // Of these it says `ok` for each package.
            if replaced || is(&["list", "test.list"]) {
                return Some(Asked::DryRun);
            }
            is(&["c", "n"])
        }
        "cargo" => {
            let sub = words.iter().find(|w| !w.starts_with(['+', '-']));
            let nextest = sub == Some(&"nextest");
            if !nextest && !matches!(sub, Some(&("test" | "t"))) {
                return None;
            }
            let mut to_tests = all.iter().skip_while(|w| **w != "--");
            help || any(&["--no-run", "-h"])
                || to_tests.any(|w| *w == "--list")
                || nextest
                    && words
                        .iter()
                        .skip_while(|w| **w != "nextest")
                        .nth(1)
                        .is_some_and(|w| matches!(*w, "list" | "archive" | "show-config"))
        }
        "gradle" | "gradlew" => {
            if dry || help || any(&["-m", "-h", "-v"]) {
                return Some(Asked::Lists);
            }
            let is_test = |w: &str| w.rsplit(':').next() == Some("test");
            let mut left_out = false;
            let mut known = true;
            let mut words = words.iter();
            while let Some(w) = words.next() {
                match *w {
                    "-x" | "--exclude-task" => left_out |= words.next().is_some_and(|w| is_test(w)),
                    // Then it does not name what else it ran.
                    "-q" | "--quiet" => known = false,
                    w if w.starts_with('-') => {}
                    w => {
                        known &= matches!(
                            w.rsplit(':').next(),
                            Some("build" | "assemble" | "clean" | "check" | "classes" | "jar")
                        );
                    }
                }
            }
            return Some(if left_out && known {
                Asked::LeavesOut
            } else {
                Asked::ToRun
            });
        }
        "mvn" | "mvnw" => {
            let left_out = words.iter().any(|w| {
                ["-DskipTests", "-Dmaven.test.skip"].iter().any(|o| {
                    let value = w.strip_prefix(o);
                    value.is_some_and(|v| v.is_empty() || v == "=true")
                })
            });
            // `exec:java` can run anything.
            let goal = |w: &&str| !w.starts_with('-') && w.contains(':');
            if left_out && !words.iter().any(goal) {
                return Some(Asked::LeavesOut);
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
        "make" | "gmake" if dry || any(&["-n", "--just-print", "--recon"]) => true,
        "node" if matches!(sub, "--check" | "-c") => true,
        "php" if sub == "-l" => true,
        "ruby" if matches!(sub, "-c" | "-wc" | "-cw") => true,
        _ => return None,
    };
    Some(if lists { Asked::Lists } else { Asked::ToRun })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_read_as_it_stands() {
        for (command, wanted) in [
            ("python3 -m pytest --co", "lists"),
            ("cd api && CI=1 npx jest --listTests", "lists"),
            ("jest --listTests | xargs jest", "other, lists"),
            ("jest $(jest --listTests)", "other"),
            ("jest -t 'shows --help'", "other"),
            ("jest -t 'a; b", "other"),
            ("sh -c 'pytest --co -q 2>&1 | tee log'", "lists"),
            ("./ci.sh pytest --co", "other"),
            ("docker run x pytest --co", "other"),
            ("go test -c && ./pay.test", "other, lists"),
            ("go test -n 1 -args", "lists"),
            ("go test ./... -args -n", "other"),
            ("go test -list .", "dry"),
            ("pytest -n 4 -v", "other"),
            ("cargo test --no-run && cargo test", "other, lists"),
            ("cargo +nightly test -- --list", "lists"),
            ("cargo nextest list", "lists"),
            ("cargo nextest run list", "other"),
            ("tox -- -l", "other"),
            ("tox -l", "lists"),
            ("./gradlew build -x test", "leaves out"),
            ("./gradlew -q build -x test", "other"),
            ("./gradlew -x test :app:integrationTest", "other"),
            ("mvn -DskipTests verify", "leaves out"),
            ("mvn -DskipTests=false verify", "other"),
            ("mvn -DskipTests compile exec:java", "other"),
            ("ruby -c a.rb; ruby test_a.rb", "other, lists"),
            ("make -n test", "lists"),
            ("npm ci && npm test", "a script"),
            ("npm test --workspaces", "other"),
            ("npm run jest", "a script"),
            ("npm test 2>&1", "a script"),
            ("npm test 2> err || true", "a script"),
            ("npm test > log", "other"),
            ("npm test>log", "other"),
            ("npm test &> log", "other"),
            ("npm test | grep x", "other"),
            ("(npm test) | grep x", "a script, other"),
            ("(npm test) > log", "a script, other"),
            ("sh -c 'npm test' > log", "other"),
            ("jest --listTests > log", "lists"),
            ("yarn jest --listTests", "lists"),
            ("echo a # pytest", ""),
            ("sh test.sh", "other"),
        ] {
            let p = plan(command);
            let mut got = Vec::new();
            for (is, what) in [
                (p.scripts.len() == 1, "a script"),
                (p.other, "other"),
                (p.lists, "lists"),
                (p.dry, "dry"),
                (p.leaves_out, "leaves out"),
            ] {
                got.extend(is.then_some(what));
            }
            assert_eq!(got.join(", "), wanted, "{command}");
        }
    }
}
