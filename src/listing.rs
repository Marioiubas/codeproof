//! What a command asks a test runner for: to run the tests, or only to list
//! or compile them, or to leave them out.
//!
//! Such a run ends well and says nothing of it (`go test -c`), or counts what
//! it listed as if it had run (`mocha --dry-run`). The words of a command are
//! read as they stand, never expanded, with those before them that the files
//! of the project add (see `run_config`). One part that is not known, or that
//! may run something, and nothing is said of the whole: then only the output
//! counts.
//!
//! A results file says nothing else of such a run: tests that are planned are
//! written down as tests that passed (`mocha --dry-run`). So where every part
//! of a command only lists or plans, no file lifts the zero
//! ([`Plan::only_plans`]). One that leaves its tests out (`gradle -x test`)
//! is another matter: a task of another name may have run some.

use crate::run_config::{self, Place};
pub(crate) use crate::shell::Word;
use crate::shell::{Op, Token, tokens};

/// What the parts of a command do, in all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    /// A runner that only lists or compiles.
    pub lists: bool,
    /// One that then prints a sum as if the tests had run.
    pub dry: bool,
    /// A build that leaves its tests out.
    pub leaves_out: bool,
    /// A script or a target in which nothing starts a test, or a runner that
    /// is never reached (`true || pytest`).
    pub idle: bool,
    /// Anything else: a run, or what is not known.
    pub other: bool,
    /// The scripts of a package that it runs, by name, or without one if yarn
    /// or Bun runs them. All of these print what is in them.
    pub scripts: Vec<String>,
    /// `make` or Task runs, with these goals, or `""` for the first of the
    /// Makefile. Of each for which there is nothing to do, they say so.
    pub goals: Vec<String>,
    /// Cargo runs tests, and says so of each harness.
    pub cargo: bool,
    /// A runner, or a program that is not known, runs beside those two.
    pub runs: bool,
    pub unknown: bool,
    /// A runner that is known is asked for tests, as `mvn -q test` is, which
    /// prints nothing of them. That is believed only of silence.
    pub tests: bool,
    /// Known to run no test only since 1.0.0-rc.14: see [`is_new_form`].
    pub new_form: bool,
}

impl Plan {
    /// A program that may do anything.
    fn other() -> Self {
        Self {
            other: true,
            unknown: true,
            ..Self::default()
        }
    }

    /// Nothing that could be a test.
    pub(crate) fn idle() -> Self {
        Self {
            idle: true,
            ..Self::default()
        }
    }

    /// As what a script or a target runs: with nothing in it, that is what is
    /// known of it.
    pub(crate) fn of_a_script(self) -> Self {
        if self == Self::default() {
            Self::idle()
        } else {
            self
        }
    }

    pub(crate) fn add(&mut self, next: Self) {
        self.lists |= next.lists;
        self.dry |= next.dry;
        self.leaves_out |= next.leaves_out;
        self.other |= next.other;
        self.idle |= next.idle;
        self.cargo |= next.cargo;
        self.runs |= next.runs;
        self.unknown |= next.unknown;
        self.tests |= next.tests;
        self.new_form |= next.new_form;
        self.scripts.extend(next.scripts);
        self.goals.extend(next.goals);
    }

    /// Whether some part ran no test, whatever the others did.
    pub(crate) fn has_listing(&self) -> bool {
        self.lists || self.dry || self.leaves_out || self.idle
    }

    /// Whether all that could run a test only lists or plans.
    pub(crate) fn only_plans(&self) -> bool {
        (self.lists || self.dry) && !self.other && !self.leaves_out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// Tests, which it may print nothing of.
    Tests,
    /// Something: a build tool, or one that may do anything.
    ToRun,
    Lists,
    DryRun,
    LeavesOut,
}

/// Reads a whole command line, without the files of a project.
#[cfg(test)]
fn plan(command: &str) -> Plan {
    plan_at(command, &mut Place::new(None))
}

/// Reads a whole command line, as it runs in `place`.
pub(crate) fn plan_at(command: &str, place: &mut Place) -> Plan {
    // The words may come from another command.
    if command.contains('`') || command.contains("$(") {
        return Plan::other();
    }
    let Some(parts) = split(command) else {
        return Plan::other();
    };
    let first = |p: &Part| p.words.first().map_or(String::new(), |w| w.text.clone());
    // In an `if` or a function, `exit` may not be reached.
    let plain = !parts.iter().any(|p| {
        const BLOCKS: &[&str] = &["if", "while", "until", "for", "case", "{", "function"];
        BLOCKS.contains(&first(p).as_str())
    });
    let mut all = Plan::default();
    // `(cd a && x)` stays where it was.
    let mut outside = Vec::new();
    let mut before = End::Next;
    // How the last command that ran ended, if that is known.
    let mut ended = None;
    let mut left = false;
    for p in &parts {
        let Part { words, end } = p;
        let opens =
            |w: &&Word| !w.quoted && one_of(&w.text, "if then elif else while until do { !");
        let words = &words[words.iter().take_while(opens).count()..];
        let piped = *end == End::Pipe;
        // `true || pytest`, `exit 0; pytest`
        let reached = !left
            && match before {
                End::Or => ended != Some(true),
                End::And => ended != Some(false),
                _ => true,
            };
        // Nor is the pipe behind `(…)` known to pass on what they print.
        let mut plan = if piped && words.is_empty() {
            Plan::other()
        } else {
            part(words, place)
        };
        if !plain {
            // It may be left out, or run more than once: then it has to show
            // what it did, and one answer of `make` is not all of them.
            plan.tests = false;
            plan.unknown |= !plan.goals.is_empty();
        }
        let hidden = piped || redirects_output(words);
        if hidden && !plan.scripts.is_empty() {
            // What a script prints of itself is not to be seen then, and that
            // of another could be taken for it.
            plan = Plan {
                tests: plan.tests,
                ..Plan::other()
            };
        }
        if hidden && std::mem::take(&mut plan.cargo) {
            plan.runs = true;
        }
        if reached {
            let first = first(p);
            left = first == "exit" && plain && before == End::Next && outside.is_empty() && !piped;
            ended = match first.as_str() {
                "true" | ":" | "echo" | "printf" => Some(true),
                "false" => Some(false),
                _ => None,
            };
        } else if plan != Plan::default() {
            plan = Plan::idle();
        }
        all.add(plan);
        match end {
            End::Open => outside.push(place.clone()),
            End::Close => {
                if let Some(back) = outside.pop() {
                    *place = back;
                }
            }
            _ => {}
        }
        before = *end;
    }
    all
}

/// Whether `word` is one of these, which stand between spaces.
fn one_of(word: &str, all: &str) -> bool {
    all.split_whitespace().any(|w| w == word)
}

/// Whether a command runs no test, as it only prepares for that: what it does
/// beside a run is not asked, and alone it is believed, as `true` is. Any other
/// that is not known may be a run. Maven and Gradle: see [`of_runner`].
fn sets_up(words: &[Word]) -> bool {
    const SHELL: &str = "cd echo printf export unset set true false : mkdir cat tee exit wait \
        sleep pwd ls date rm touch cp mv chmod test [ [[ which type uname for done fi }";
    const INSTALLS: &str = "add ci config dump-autoload i install update upgrade";
    // Of these any other word may be a script of the project.
    const WITH_SCRIPTS: &str = "bun bundle composer npm pnpm yarn";
    const OTHERS: &str = "apk apt apt-get brew cargo dotnet gem go pdm pip pip3 pipenv poetry \
        swift uv";
    const OTHERS_DO: &str = "build download fetch get lock mod restore sync venv";
    let words: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
    let words = match words[..] {
        ["sudo", ..] | ["uv", "pip", ..] => &words[1..],
        ["python" | "python3", "-m", "pip" | "venv", ..] => &words[2..],
        ref own => own,
    };
    let Some((first, rest)) = words.split_first() else {
        return false;
    };
    // `cargo +nightly build`, `bundle _2.5_ install`
    let mut own = rest.iter().filter(|w| !w.starts_with(['-', '+', '_']));
    let sub = own.next().unwrap_or(&"");
    match (name_of(first), rest) {
        _ if one_of(first, SHELL) => true,
        ("venv", _) | ("bundle" | "yarn", [] | ["check"]) | ("corepack", ["enable", ..]) => true,
        ("git", ["submodule", "init" | "update", ..]) | ("command", ["-v" | "-V", ..]) => true,
        ("source" | ".", [file, ..]) => file.ends_with("/activate"),
        ("cargo", _) if one_of(sub, "b c check clippy fmt") => true,
        (name, _) => {
            let other = one_of(name, OTHERS);
            (other || one_of(name, WITH_SCRIPTS)) && one_of(sub, INSTALLS)
                || other && one_of(sub, OTHERS_DO)
        }
    }
}

/// Whether 1.0.0-rc.13 took a command for one that starts nothing. Of any other
/// that sets a run up it is asked what a program is asked: with it, the output
/// and one results file do not tell what became of the run beside it.
pub(crate) fn starts_no_program(words: &[Word]) -> bool {
    const SHELL: &str = "cd echo printf export unset set true false : mkdir cat tee exit wait \
        sleep pwd ls date rm touch cp mv chmod test [ [[ which type uname";
    let own = words.iter().skip_while(|w| setting(w).is_some());
    let texts: Vec<&str> = own.map(|w| w.text.as_str()).collect();
    match texts[..] {
        [] => true,
        [first, ..] if one_of(first, SHELL) => true,
        ["command", second, ..] => matches!(second, "-v" | "-V"),
        ["source" | ".", second, ..] => second.ends_with("/activate"),
        ["npm" | "pnpm" | "yarn" | "pip" | "pip3", second, ..] => one_of(second, "ci install i"),
        ["cargo", ref rest @ ..] => {
            let sub = rest.iter().find(|w| !w.starts_with('+'));
            sub.is_some_and(|w| one_of(w, "build b check c clippy fmt"))
        }
        _ => false,
    }
}

/// Goals of Maven and Gradle that only build.
const BUILDS: &str = "assemble bundle classes clean compile go-offline install jar package \
    resolve test-compile testclasses testcompile validate";

/// What Maven or Gradle is to do, in small letters and without the module or
/// the plugin before it. What an option takes, and what it leaves out, is none.
fn tasks(words: &[&str]) -> Vec<String> {
    const TAKES: &str = "-pl -f -P -s -gs -t -T -rf -l -D -b -p -x -g -I -F --projects --file \
        --activate-profiles --settings --toolchains --threads --resume-from --log-file --define \
        --project-dir --exclude-task --build-file --settings-file --gradle-user-home \
        --init-script --include-build --tests --console --max-workers --warning-mode";
    let mut all = Vec::new();
    let mut rest = words.iter();
    while let Some(w) = rest.next() {
        if one_of(w, TAKES) {
            rest.next();
        } else if !w.starts_with('-') && !w.contains('>') {
            all.push(w.rsplit(':').next().unwrap_or(w).to_ascii_lowercase());
        }
    }
    all
}

/// Whether Maven or Gradle, given these words, does no more than build.
fn only_builds(words: &[Word]) -> bool {
    let words: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
    let goals = tasks(&words);
    !goals.is_empty() && goals.iter().all(|g| one_of(g, BUILDS))
}

/// Whether one of them runs tests by its name. `assembleAndroidTest` only
/// builds, as `testClasses` does.
fn asks_for_tests(words: &[&str]) -> bool {
    const RUN: &str = "build check connectedcheck deploy install package verify";
    tasks(words).iter().any(|t| {
        let named = t.starts_with("test") || t.ends_with("test") || t.ends_with("tests");
        one_of(t, RUN) || named && !BUILDS.split_whitespace().any(|b| t.starts_with(b))
    })
}

/// Whether a command is nothing but words that start nothing, as `true` is.
pub(crate) fn starts_nothing(command: &str) -> bool {
    plan_at(command, &mut Place::new(None)) == Plan::default()
}

/// Whether `name`, given these words, runs no test.
pub(crate) fn only_lists(name: &str, words: &[Word]) -> bool {
    runner(name, words).is_some_and(|a| !matches!(a, Asked::Tests | Asked::ToRun))
}

/// Whether anything but the errors goes elsewhere.
fn redirects_output(words: &[Word]) -> bool {
    words.iter().any(|w| {
        let errors = ["2>>", "2>"].iter().find_map(|p| w.text.strip_prefix(p));
        errors.unwrap_or(&w.text).contains('>')
    })
}

/// What ends a simple command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// `;`, a new line, `&`, or the end of all.
    Next,
    Pipe,
    Or,
    And,
    Open,
    Close,
}

struct Part {
    words: Vec<Word>,
    end: End,
}

/// What a command line starts, for one who reads the sums in its output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Shape {
    /// One program, with these words.
    One(Vec<String>),
    /// The same again if it failed, and its exit code is that of the last
    /// try: `pytest || pytest --lf`. With another setting (`DB=pg pytest`) it
    /// is another run.
    Again(Vec<String>),
    /// More than one, or what cannot be told.
    Several,
}

/// Programs that run no test, and do not change what another one printed.
pub(crate) const QUIET: &[&str] = &[
    "true", ":", "echo", "printf", "cd", "export", "set", "exit", "tee", "cat", "head", "tail",
    "grep", "mkdir", "rm", "cp", "mv", "touch", "sleep", "date", "test", "[",
];

/// Options with which a runner takes only the tests that failed before.
const ONLY_FAILED: &[&str] = &[
    "--lf",
    "--last-failed",
    "--ff",
    "--failed-first",
    "--only-failures",
    "--onlyFailures",
    "--rerun-failed",
];

pub(crate) fn shape(command: &str) -> Shape {
    let Some(parts) = split(command) else {
        return Shape::Several;
    };
    let parts: Vec<&Part> = parts.iter().filter(|p| !p.words.is_empty()).collect();
    let mut runs: Vec<(usize, Vec<String>, Vec<String>)> = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        let mut words: Vec<String> = p.words.iter().map(|w| w.text.clone()).collect();
        let settings = p.words.iter().take_while(|w| setting(w).is_some());
        let settings: Vec<String> = words.drain(..settings.count()).collect();
        const BLOCKS: &[&str] = &["if", "while", "until", "for", "case", "{", "function", "!"];
        match words.first() {
            Some(w) if BLOCKS.contains(&w.as_str()) => return Shape::Several,
            Some(w) if !QUIET.contains(&name_of(w)) => runs.push((i, words, settings)),
            _ => {}
        }
    }
    let without = |words: &[String]| -> Vec<String> {
        let words = words.iter();
        let left = words.filter(|w| !ONLY_FAILED.contains(&w.as_str()));
        left.cloned().collect()
    };
    match runs.as_slice() {
        [(_, words, _)] => Shape::One(words.clone()),
        [(from, first, settings), .., (to, ..)] => {
            let mut all = runs.iter();
            let same = all.all(|(_, w, s)| without(w) == without(first) && s == settings);
            let if_failed = parts[*from..*to].iter().all(|p| p.end == End::Or);
            let is_last = to + 1 == parts.len() && parts[*to].end != End::Pipe;
            match same && if_failed && is_last {
                true => Shape::Again(first.clone()),
                false => Shape::Several,
            }
        }
        [] => Shape::Several,
    }
}

/// Whether the second runs the tests of the first once more, or those that
/// failed: `pytest`, `pytest --lf`.
pub(crate) fn is_again(first: &[Word], next: &[Word]) -> bool {
    let all = |words: &[Word]| -> Vec<String> {
        let words = words.iter().map(|w| w.text.as_str());
        let left = words.filter(|w| !ONLY_FAILED.contains(w));
        left.map(str::to_string).collect()
    };
    all(first) == all(next)
}

/// The words of a line that is no command, such as the options in a file.
pub(crate) fn words_of(line: &str) -> Vec<Word> {
    let parts = split(line).unwrap_or_default();
    parts.into_iter().flat_map(|p| p.words).collect()
}

/// The simple commands of a line; or `None` if it cannot be read.
fn split(command: &str) -> Option<Vec<Part>> {
    let new = || Part {
        words: Vec::new(),
        end: End::Next,
    };
    let mut parts = vec![new()];
    for token in tokens(command).ok()? {
        let part = parts.last_mut()?;
        match token {
            Token::Word(w) => part.words.push(w),
            Token::Op(op) => {
                part.end = match op {
                    Op::Next | Op::Beside | Op::EndCase => End::Next,
                    Op::And => End::And,
                    Op::Or => End::Or,
                    Op::Pipe => End::Pipe,
                    Op::Open => End::Open,
                    Op::Close => End::Close,
                };
                parts.push(new());
            }
        }
    }
    Some(parts)
}

/// What stands before a runner and runs just that, with those of its options
/// that take the next word.
const WRAPPERS: &[(&str, &[&str])] = &[
    ("npx", &["-p", "--package"]),
    ("bunx", &[]),
    ("pnpx", &[]),
    ("uvx", &["--with", "--from", "-p", "--python"]),
    ("env", &["-u", "--unset", "-C", "--chdir"]),
    ("time", &["-f", "-o"]),
    ("nice", &["-n"]),
    ("ionice", &["-c", "-n"]),
    ("stdbuf", &["-i", "-o", "-e"]),
    ("exec", &["-a"]),
    ("command", &[]),
    (
        "xvfb-run",
        &[
            "-e",
            "-f",
            "-n",
            "-p",
            "-s",
            "-w",
            "--server-args",
            "--server-num",
        ],
    ),
    ("poetry", &["-C", "--directory", "-P", "--project"]),
    ("pipenv", &[]),
    (
        "uv",
        &[
            "--with",
            "--extra",
            "--group",
            "-p",
            "--python",
            "--package",
            "--directory",
            "--project",
        ],
    ),
    ("pdm", &["-p", "--project"]),
    ("hatch", &["-e", "--env"]),
    ("rye", &[]),
    ("run", &[]),
    ("bundle", &[]),
    ("python", &["-W", "-X", "-c"]),
    ("py", &["-W", "-X", "-c"]),
    (
        "coverage",
        &[
            "--source",
            "--rcfile",
            "--omit",
            "--include",
            "--data-file",
            "--context",
            "--concurrency",
        ],
    ),
    ("nyc", &["-r", "--reporter"]),
    ("c8", &["-r", "--reporter"]),
    ("php", &["-c", "-d"]),
    ("node", &[]),
    ("ruby", &[]),
    ("sudo", &["-u", "-g", "-h", "-p", "-C", "-D"]),
    ("timeout", &["-k", "-s", "--kill-after", "--signal"]),
    ("nohup", &[]),
    ("setsid", &[]),
    ("cross-env", &[]),
    ("dotenv", &["-f", "-e"]),
    ("npm", &[]),
    ("pnpm", &[]),
    ("yarn", &[]),
    ("bun", &[]),
];

/// The options that a program takes a value for, if it is one of those.
fn wrapper(name: &str) -> Option<&'static [&'static str]> {
    // `python3.12`
    let version = |v: &str| v.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    let name = match name.strip_prefix("python") {
        Some(v) if version(v) => "python",
        _ => name,
    };
    let known = WRAPPERS.iter().find(|(n, _)| *n == name);
    known.map(|(_, values)| *values)
}

/// The words from the runner on: `timeout 60 python3 -u -m pytest -q` is
/// `pytest -q`. What is given to Node or Ruby, or names a script of a
/// package, stays as it is.
pub(crate) fn unwrapped<T: AsRef<str>>(mut words: &[T]) -> &[T] {
    loop {
        let sets = words.iter().take_while(|w| is_setting(w.as_ref())).count();
        words = &words[sets..];
        let [first, rest @ ..] = words else {
            return words;
        };
        let name = name_of(first.as_ref());
        let sub = rest.first().map_or("", |w| w.as_ref());
        let is_own = match name {
            "node" | "ruby" => true,
            "npm" | "pnpm" | "yarn" | "bun" => !matches!(sub, "exec" | "x" | "dlx"),
            _ => false,
        };
        let Some(values) = wrapper(name).filter(|_| !is_own) else {
            return words;
        };
        words = rest;
        while let Some(w) = words.first().map(|w| w.as_ref()) {
            let passes = w.starts_with('-')
                || is_setting(w)
                || is_number(w)
                || matches!(w, "run" | "exec" | "x" | "dlx");
            // `python3 -mpytest`: see `name_of`.
            if !passes || w.len() > 2 && w.starts_with("-m") {
                break;
            }
            let taken = if values.contains(&w) { 2 } else { 1 };
            words = words.get(taken..).unwrap_or_default();
            if w == "-m" {
                break;
            }
        }
    }
}

/// What `sh -c '…'` runs, below its own options as `set` would give them; and
/// whether it only looks at the syntax (`sh -n x`). `None` if it is no shell.
pub(crate) fn in_shell<T: AsRef<str>>(words: &[T]) -> Option<(Option<String>, bool)> {
    let (first, rest) = words.split_first()?;
    if !matches!(name_of(first.as_ref()), "sh" | "bash" | "dash" | "zsh") {
        return None;
    }
    let mut runs = false;
    let mut set = String::from("set");
    let mut rest = rest.iter().map(AsRef::as_ref);
    let mut next = rest.next();
    while let Some(flags) = next.filter(|w| w.starts_with(['-', '+']) && *w != "--") {
        let letters = flags.starts_with('-') && !flags.starts_with("--");
        // `-euo pipefail`
        let named = (!flags.starts_with("--") && flags.contains('o'))
            .then(|| rest.next())
            .flatten();
        if letters && (flags.contains('n') || named == Some("noexec")) {
            return Some((None, true));
        }
        runs |= letters && flags.contains('c');
        for word in [Some(flags), named].into_iter().flatten() {
            set.push(' ');
            set.push_str(word);
        }
        next = rest.next();
    }
    let script = next.filter(|_| runs);
    Some((script.map(|script| format!("{set}\n{script}")), false))
}

/// `CI=1`
pub(crate) fn setting(w: &Word) -> Option<(&str, &str)> {
    let (name, value) = w.text.split_once('=')?;
    is_setting(&w.text).then_some((name, value))
}

pub(crate) fn is_setting(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

/// What one simple command does. `cd` and `export` count for those after it.
pub(crate) fn part(words: &[Word], place: &mut Place) -> Plan {
    let start = words.iter().position(|w| setting(w).is_none());
    let (sets, words) = words.split_at(start.unwrap_or(words.len()));
    let Some(first) = words.first().map(|w| w.text.as_str()) else {
        return Plan::default();
    };
    let second = words.get(1).map_or("", |w| w.text.as_str());
    match first {
        "cd" => place.go(Some(second)),
        "export" => place
            .vars
            .extend(words.iter().filter_map(setting).map(owned)),
        _ => {}
    }
    if sets_up(words) {
        return Plan::default();
    }
    let mut place = place.clone();
    place
        .vars
        .extend(sets.iter().filter_map(setting).map(owned));
    if let Some((script, only_reads)) = in_shell(words) {
        return match script {
            _ if only_reads => Plan {
                lists: true,
                ..Plan::default()
            },
            Some(script) => plan_at(&script, &mut place),
            None => Plan::other(),
        };
    }
    for (i, word) in words.iter().enumerate() {
        let name = name_of(&word.text);
        place.vars.extend(setting(word).map(owned));
        // `npm run jest` is a script that may be anything.
        let scripts = first == "npm" && !matches!(second, "exec" | "x");
        if !scripts && let Some(plan) = of_runner(name, &words[i + 1..], &place) {
            return plan;
        }
        let passes = wrapper(name).is_some()
            || word.text.starts_with('-')
            || is_number(&word.text)
            || setting(word).is_some()
            || scripts && i == 1;
        if !passes {
            break;
        }
    }
    match first {
        "npm" | "pnpm" | "yarn" | "bun" => of_script(first, &words[1..], &place),
        // `node --run test`
        "node" if second == "--run" => {
            let run = [Word::new("run")];
            of_script("node", &[&run, &words[2..]].concat(), &place)
        }
        _ => Plan::other(),
    }
}

fn owned((name, value): (&str, &str)) -> (String, String) {
    (name.to_string(), value.to_string())
}

/// The `4` of `make -j 4`, or the `2.5` of `make -l 2.5`.
fn is_load(word: &str) -> bool {
    word.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

/// `4`, or the `2.5s` of `timeout`. `sh` is none.
fn is_number(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit())
        && word
            .trim_end_matches(['s', 'm', 'h', 'd'])
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.')
}

/// What `name` does with these words, if it is a test runner.
fn of_runner(name: &str, words: &[Word], place: &Place) -> Option<Plan> {
    let given = name;
    let name = if name == "mvnd" { "mvn" } else { name };
    let mut asked = runner(name, words)?;
    let mut all = Vec::new();
    // Of these the last word on it counts, wherever that stands.
    if matches!(asked, Asked::Tests | Asked::ToRun) || matches!(name, "mocha" | "robot") {
        all = run_config::more_words(name, words, place);
        all.extend(words.iter().cloned());
        asked = runner(name, &all)?;
    }
    let mut plan = Plan::default();
    match asked {
        Asked::ToRun if matches!(name, "make" | "gmake" | "task") => {
            plan.other = true;
            plan.goals = goals(name, words);
        }
        Asked::ToRun if !matches!(name, "tox" | "nox") && only_builds(&all) => {}
        Asked::Tests | Asked::ToRun => {
            plan.other = true;
            plan.tests = asked == Asked::Tests;
            let mut texts = words.iter().map(|w| w.text.as_str());
            // Cargo speaks of each harness, unless it is told to use another
            // format, or a program that stands between.
            plan.cargo = name == "cargo"
                && !place.vars.keys().any(|k| k.ends_with("_RUNNER"))
                && !texts.any(|w| {
                    w.starts_with("--format")
                        || matches!(w, "nextest" | "hack")
                        || w.contains("runner")
                });
            plan.runs = !plan.cargo;
        }
        Asked::Lists => plan.lists = true,
        Asked::DryRun => plan.dry = true,
        Asked::LeavesOut => plan.leaves_out = true,
    }
    plan.new_form = !plan.other && is_new_form(given, words);
    Some(plan)
}

/// Whether 1.0.0-rc.13 took a command that only lists, plans or leaves tests out
/// for a program that may do anything. Then it stays one more that could have
/// written a results file (see [`starts_no_program`]).
fn is_new_form(name: &str, words: &[Word]) -> bool {
    let words = words.iter().map(|w| w.text.as_str());
    let words: Vec<&str> = words.take_while(|w| *w != "--").collect();
    let any = |of: &str| {
        let mut keys = words.iter().map(|w| w.split('=').next().unwrap_or(w));
        keys.any(|k| one_of(k, of))
    };
    match name {
        "pytest" | "py.test" => any("--setupplan --setuponly"),
        "rspec" => !any("--help --version --dry-run --init -h -v"),
        "mocha" => !any("--help --version --dry-run --list-interfaces --list-reporters -h -V"),
        "robot" => !any("--help --version --dryrun -h"),
        "cucumber-js" | "cucumber" | "behave" => !any("--help --version --dry-run -d -h"),
        "trial" => !any("--help --version --dry-run -n --help-reporters --help-orders"),
        "just" => !any("--help --version --dry-run -n -l --list --summary --show"),
        "rake" => !any("--help --version --dry-run -n -T --tasks -P --prereqs"),
        "turbo" => !any("--dry-run --dry"),
        "node" => any("--test"),
        "go" => words.iter().any(|w| w.contains("ginkgo.dry")),
        "dotnet" => any("vstest"),
        "gradle" | "gradlew" => {
            let known = "build assemble clean check classes jar";
            !any("--dry-run --help --version -m -h -v")
                && tasks(&words).iter().any(|t| !one_of(t, known))
        }
        _ => one_of(
            name,
            "mvnd cross tsx jasmine ginkgo gotestsum web-test-runner wtr doctest karma cypress \
                bun bazel bazelisk ng rails hatch dart flutter sbt mix dune zig nx lerna",
        ),
    }
}

/// Robot Framework takes its options in any case, with or without dashes, and
/// by their start; `--nodryrun` takes the other back.
fn robot_plans(words: &[&str]) -> bool {
    let mut names = words.iter().map(|w| run_config::robot_option(w));
    let last = names.rfind(|n| {
        let own = n.strip_prefix("no").unwrap_or(n);
        own.len() > 1 && "dryrun".starts_with(own)
    });
    last.is_some_and(|n| !n.starts_with("no"))
}

/// What `make` or Task is to make. A word too many only means that nothing is
/// said of it.
fn goals(name: &str, words: &[Word]) -> Vec<String> {
    let mut goals = Vec::new();
    let mut rest = words.iter().map(|w| w.text.as_str());
    while let Some(w) = rest.next() {
        let has_value = match (w.strip_prefix("--"), w.strip_prefix('-')) {
            (Some(long), _) => matches!(long, "directory" | "file" | "makefile" | "include-dir"),
            // The rest of the word is the value, if there is any: `-Cdemo`.
            (_, Some(letters)) => letters
                .find(['C', 'f', 'I', 'o', 'W', 'j', 'l', 'O'])
                .is_some_and(|i| letters[i..].len() == 1 && !letters.ends_with(['j', 'l', 'O'])),
            _ => false,
        };
        if has_value {
            rest.next();
        } else if !(w.starts_with('-') || w.contains(['=', '>', '<']) || is_load(w)) {
            goals.push(w.to_string());
        }
    }
    if goals.is_empty() {
        goals.push(if name == "task" { "default" } else { "" }.to_string());
    }
    goals
}

/// What npm and the like run as a script: by the package, or else by what
/// they print of it.
fn of_script(manager: &str, words: &[Word], place: &Place) -> Plan {
    let (own, given) = match words.iter().position(|w| w.text == "--") {
        Some(i) => (&words[..i], &words[i + 1..]),
        None => (words, &[][..]),
    };
    let is_option = |w: &&Word| w.text.starts_with('-');
    let name = script_of(manager, own);
    let options: Vec<&str> = own
        .iter()
        .filter(is_option)
        .map(|w| w.text.as_str())
        .collect();
    // `npm run` names the scripts, and `npm test --help` itself.
    let bare = own
        .iter()
        .all(|w| matches!(w.text.as_str(), "run" | "run-script"));
    let mut before = own.iter().take_while(|w| Some(&w.text) != name.as_ref());
    let asks = |w: &Word| matches!(w.text.as_str(), "--help" | "-h");
    let helps = if manager == "npm" {
        own.iter().any(asks)
    } else {
        before.any(asks)
    };
    if (bare && !own.is_empty() && manager != "yarn") || (helps && name.is_some()) {
        return Plan {
            lists: true,
            ..Plan::default()
        };
    }
    let known = |o: &str| {
        matches!(
            o,
            "--silent" | "-s" | "--quiet" | "-q" | "--if-present" | "--ignore-scripts"
        ) || o.starts_with("--loglevel=")
    };
    // Yarn and pnpm pass on what stands after the name.
    let at = |name: &String| {
        own.iter()
            .position(|w| w.text == *name)
            .map_or(own.len(), |i| i + 1)
    };
    let to_it = |name: &String| {
        if manager == "npm" {
            own.len()
        } else {
            at(name)
        }
    };
    let Some(name) = name.filter(|n| {
        let mut options = own[..to_it(n)].iter().filter(is_option);
        options.all(|w| known(&w.text))
    }) else {
        return Plan::other();
    };
    let passed_on: Vec<&Word> = if manager == "npm" {
        given.iter().collect()
    } else {
        own[at(&name)..].iter().chain(given).collect()
    };
    let more: String = passed_on.iter().map(|w| handed_on(w)).collect();
    if let Some(plan) = run_config::script(&name, &options, &more, place) {
        return plan;
    }
    if !options.is_empty() {
        return Plan::other();
    }
    let says_which = matches!(manager, "npm" | "pnpm");
    Plan {
        scripts: vec![if says_which { name } else { String::new() }],
        ..Plan::default()
    }
}

/// The script that `npm test`, `yarn run unit` and the like run. With an
/// option it may run in several packages: see [`of_script`].
fn script_of(manager: &str, words: &[Word]) -> Option<String> {
    let mut own = words
        .iter()
        .map(|w| w.text.as_str())
        .filter(|w| !w.starts_with('-'));
    let name = match own.next()? {
        "run" | "run-script" => own.next()?,
        "test" if manager != "bun" => "test",
        "t" | "tst" if manager == "npm" => "test",
        "exec" | "dlx" | "x" | "workspace" | "workspaces" => return None,
        name if manager == "yarn" => name,
        _ => return None,
    };
    Some(name.to_string())
}

/// A call of scripts of a package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Call {
    /// The package of the directory, or of `dir`; `more` is handed on.
    One {
        name: String,
        more: String,
        dir: Option<String>,
    },
    /// Those of several packages, or several at once: these are not opened.
    Several,
}

/// `--workspaces`, `--filter=web`
fn is_many(w: &Word) -> bool {
    const MANY: &[&str] = &[
        "-w",
        "--workspace",
        "--workspaces",
        "-ws",
        "-r",
        "--recursive",
        "--filter",
        "-F",
    ];
    MANY.contains(&w.text.split('=').next().unwrap_or_default())
}

/// `--prefix web`, `-C web`
fn is_directory(w: &Word) -> bool {
    const ALL: &[&str] = &["--prefix", "-C", "--dir", "--cwd", "--chdir", "--directory"];
    ALL.contains(&w.text.split('=').next().unwrap_or_default())
}

/// The directory that what stands before a program sends it to: `env -C web`.
pub(crate) fn directory(before: &[Word]) -> Option<&str> {
    let at = before.iter().position(is_directory)?;
    let value = before[at].text.split_once('=').map(|(_, v)| v);
    value.or(before.get(at + 1).map(|w| w.text.as_str()))
}

/// Whether what stands before a program starts it in several packages: `npm
/// exec --workspaces -- jest`.
pub(crate) fn in_several(before: &[Word]) -> bool {
    let is_manager = |w: &Word| matches!(name_of(&w.text), "npm" | "npx" | "pnpm" | "yarn");
    let at = before.iter().position(is_manager);
    at.is_some_and(|at| before[at..].iter().any(is_many))
}

/// What npm, pnpm, Yarn and Bun are told to run, and the tools that run
/// scripts by their names. Whether there is such a script, or `yarn jest` is a
/// program, only the package tells.
pub(crate) fn script_call(words: &[Word]) -> Option<Call> {
    let (first, mut rest) = words.split_first()?;
    let manager = name_of(&first.text);
    // npm takes its options behind the name, too.
    let mut sorted = rest.to_vec();
    let own = rest.iter().take_while(|w| w.text != "--").count();
    if manager == "npm"
        && let Some(at) = rest[..own].iter().position(is_directory)
    {
        let len = if rest[at].text.contains('=') { 1 } else { 2 };
        sorted[..own.min(at + len)].rotate_right(len.min(own - at));
        rest = &sorted;
    }
    let is_tool = matches!(
        manager,
        "turbo" | "nx" | "lerna" | "run-s" | "run-p" | "npm-run-all" | "npm-run-all2"
    );
    // `node --run test`
    if let ("node", [run, name, ..]) = (manager, rest)
        && run.text == "--run"
    {
        return Some(Call::One {
            name: name.text.clone(),
            more: String::new(),
            dir: None,
        });
    }
    if !is_tool && !matches!(manager, "npm" | "pnpm" | "yarn" | "bun") {
        return None;
    }
    let own = rest.iter().take_while(|w| w.text != "--").count();
    // Yarn and pnpm hand on what stands behind the name; npm no options.
    let is_npm = manager == "npm";
    let is_word = |w: &Word| !w.text.starts_with('-') && !w.text.starts_with("run");
    let before = rest[..own].iter().position(is_word).filter(|_| !is_npm);
    let several = is_tool
        || rest[..before.map_or(own, |i| i + 1)]
            .iter()
            .any(|w| is_many(w) || matches!(&*w.text, "workspace" | "workspaces" | "recursive"));
    if several {
        // `turbo run build` is no run of tests.
        const OTHER: &[&str] = &[
            "build", "lint", "format", "type", "clean", "install", "dev", "publish",
        ];
        let is = |w: &Word, of: &[&str]| of.iter().any(|o| w.text.contains(o));
        let tests = rest.iter().any(|w| is(w, &["test", "spec", "e2e"]));
        // `run-s lint unit`: there each word is a script.
        let mut names = rest.iter().filter(|w| !w.text.starts_with('-'));
        let is_other = match manager.starts_with("run-") || manager.starts_with("npm-") {
            true => names.all(|w| is(w, OTHER)),
            false => names.any(|w| is(w, OTHER)),
        };
        return (tests || !is_other).then_some(Call::Several);
    }
    let (mut name, mut dir) = (None, None);
    let mut at = 0;
    while name.is_none() && at < own {
        let word = rest[at].text.as_str();
        at += 1;
        let value = word.split_once('=').map(|(_, v)| v);
        if is_directory(&rest[at - 1]) {
            at += usize::from(value.is_none());
            dir = value.or(rest.get(at - 1).map(|w| w.text.as_str()));
        } else if !word.starts_with('-') {
            name = script_of(manager, &rest[at - 1..own]);
            at += usize::from(matches!(word, "run" | "run-script"));
            name.as_ref()?;
        }
    }
    let more = rest[at.min(own)..own].iter();
    let more = more.filter(|w| !is_npm || !w.text.starts_with('-'));
    let more = more.chain(rest.iter().skip(own + 1));
    Some(Call::One {
        name: name?,
        more: more.map(handed_on).collect(),
        dir: dir.map(str::to_string),
    })
}

fn handed_on(w: &Word) -> String {
    match w.quoted {
        true => format!(" '{}'", w.text.replace('\'', " ")),
        false => format!(" {}", w.text),
    }
}

/// `./node_modules/.bin/jest` and `jest.cmd` are `jest`, and so is `-mpytest`
/// `pytest`.
pub(crate) fn name_of(word: &str) -> &str {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    let name = name
        .strip_prefix("-m")
        .filter(|n| !n.is_empty())
        .unwrap_or(name);
    match name.rsplit_once('.') {
        Some((stem, "js" | "mjs" | "cjs" | "cmd" | "exe" | "bat" | "phar")) => stem,
        _ => name,
    }
}

/// What `name` is asked for by the words after it, if it is a test runner. This
/// is the one table of them: who is asked for tests is believed to have run
/// some, unless it says otherwise (see [`Plan::tests`]).
fn runner(name: &str, all: &[Word]) -> Option<Asked> {
    // `-k '--co'`: what stands in quotes behind such a one is its value.
    let takes = |w: &Word| {
        const ALL: &str = "-k -m -t -g -e -f -n -run --grep \
            --filter --tests --testNamePattern --example --fgrep --test";
        !w.quoted && one_of(&w.text, ALL)
    };
    let value = |i: usize| i > 0 && all[i].quoted && takes(&all[i - 1]);
    let all: Vec<&str> = all
        .iter()
        .enumerate()
        .map(|(i, w)| if value(i) { "" } else { w.plain() })
        .collect();
    // What follows `--` is for another program (`tox -- -l`), or a file.
    let words = all.split(|w| *w == "--").next().unwrap_or(&[]);
    // The options, `--key=value` by its key; `--dry-run=false` is none.
    let options = || {
        let given = words.iter().filter(|w| !w.ends_with("=false"));
        given.map(|w| w.split_once('=').map_or(*w, |(k, _)| k))
    };
    let any = |of: &[&str]| options().any(|w| of.contains(&w));
    let sub = words.first().copied().unwrap_or("");
    // One of these letters in `-kn`, before one that takes a value.
    let letter = |of: &[char], with_value: &[char]| {
        words.iter().any(|w| {
            let letters = w.strip_prefix('-').filter(|w| !w.starts_with('-'));
            let own = letters.unwrap_or("").split(with_value).next();
            own.is_some_and(|l| l.contains(of))
        })
    };
    let help = any(&["--help", "--version"]);
    // By its start, as Ruby's and Python's parsers of options take it.
    let dry = options().any(|w| run_config::is_ruby_option(w, "--dry-run", 5));
    let lists = match name {
        "pytest" | "py.test" => {
            help || any(&[
                "--co",
                "--collect-only",
                "--collectonly",
                "--setup-plan",
                "--setupplan",
                "--setup-only",
                "--setuponly",
                "--markers",
                "--fixtures",
                "--fixtures-per-test",
                "--cache-show",
            ]) || letter(
                &['h', 'V'],
                &['k', 'm', 'n', 'p', 'c', 'o', 'r', 'W', 'd', 'f'],
            )
        }
        "unittest" | "ava" | "tap" => help || any(&["-h"]),
        "nose2" | "nosetests" => help || any(&["--collect-only", "-h", "-V"]),
        "trial" => help || dry || any(&["-n", "--help-reporters", "--help-orders"]),
        // It then says that they passed.
        "robot" if robot_plans(words) => return Some(Asked::DryRun),
        "robot" => help || any(&["-h"]),
        "py_compile" | "compileall" => true,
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
        "mocha" if run_config::mocha_says(words.iter().copied()) == Some(true) => {
            return Some(Asked::DryRun);
        }
        "mocha" => help || any(&["--list-interfaces", "--list-reporters", "-h", "-V"]),
        "playwright" => help || any(&["--list", "-h", "-V"]),
        "cucumber-js" | "cucumber" | "behave" => help || dry || any(&["-d", "-h"]),
        "ginkgo" if dry || any(&["--dryRun", "-dryRun", "-dry-run"]) => {
            return Some(Asked::DryRun);
        }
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
            let ginkgo = all.iter().any(|w| {
                let (key, value) = w.split_once('=').unwrap_or((w, ""));
                let key = key.trim_start_matches('-');
                matches!(key, "ginkgo.dry-run" | "ginkgo.dryRun") && value != "false"
            });
            if replaced || ginkgo || is(&["list", "test.list"]) {
                return Some(Asked::DryRun);
            }
            is(&["c", "n"])
        }
        "cargo" | "cross" => {
            let mut own = words.iter().filter(|w| !w.starts_with(['+', '-']));
            let sub = own.find(|w| **w != "hack");
            let nextest = sub == Some(&"nextest");
            if !nextest && !matches!(sub, Some(&("test" | "t"))) {
                return None;
            }
            let mut to_tests = all.iter().skip_while(|w| **w != "--");
            help || any(&["--no-run", "-h"])
                || to_tests.any(|w| matches!(*w, "--list" | "--help" | "-h"))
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
            let given = words;
            let mut words = words.iter();
            while let Some(w) = words.next() {
                match *w {
                    "-x" | "--exclude-task" => left_out |= words.next().is_some_and(|w| is_test(w)),
                    // Then it does not name what else it ran.
                    "-q" | "--quiet" => known = false,
                    w if w.starts_with('-') => {}
                    w => {
                        let goal = w.rsplit(':').next().unwrap_or(w);
                        known &= one_of(goal, BUILDS) || matches!(goal, "build" | "check");
                    }
                }
            }
            return Some(if left_out && known {
                Asked::LeavesOut
            } else if asks_for_tests(given) {
                Asked::Tests
            } else {
                Asked::ToRun
            });
        }
        "mvn" | "mvnw" => {
            // The last one counts.
            let left_out = ["-DskipTests", "-Dmaven.test.skip"].iter().any(|o| {
                let mut values = words.iter().filter_map(|w| w.strip_prefix(o));
                let last = values.rfind(|v| v.is_empty() || v.starts_with('='));
                matches!(last, Some("" | "=true"))
            });
            // `exec:java` can run anything.
            let goal = |w: &&str| !w.starts_with('-') && w.contains(':');
            if left_out && !words.iter().any(goal) {
                return Some(Asked::LeavesOut);
            }
            if !help && !asks_for_tests(words) {
                return Some(Asked::ToRun);
            }
            help
        }
        "dotnet" if matches!(sub, "test" | "vstest") => help || any(&["--list-tests", "-t", "-h"]),
        "swift" if sub == "test" => {
            help || any(&["--list-tests", "-l"]) || words.get(1) == Some(&"list")
        }
        "deno" if sub == "test" => help || any(&["--no-run", "-h"]),
        // Their sessions may be of anything.
        "tox" | "nox" if !help && !any(&["--list", "--listenvs", "-l", "--notest", "-h"]) => {
            return Some(Asked::ToRun);
        }
        "tox" | "nox" => true,
        // Not runners, unless they only check the syntax, or only print.
        "make" | "gmake" => {
            // Of a long option, the start is enough. `-q` and `-t` run
            // nothing either.
            let long = ["dry-run", "just-print", "recon", "question", "touch"];
            help || letter(
                &['n', 'q', 't', 'v', 'h'],
                &['C', 'f', 'I', 'j', 'l', 'o', 'W', 'O', 'E'],
            ) || options()
                .filter_map(|w| w.strip_prefix("--"))
                .any(|w| w.len() > 1 && long.iter().any(|l| l.starts_with(w)))
        }
        "just" if help || dry || any(&["-n", "-l", "--list", "--summary", "--show"]) => true,
        "task" => help || any(&["-n", "--dry", "-l", "--list", "-a", "--list-all"]),
        "rake" if help || dry || any(&["-n", "-T", "--tasks", "-P", "--prereqs"]) => true,
        "ninja" if any(&["-n"]) => true,
        "meson" if sub == "test" && any(&["--list"]) => true,
        "turbo" if dry || any(&["--dry"]) => true,
        "node" if matches!(sub, "--check" | "-c") => true,
        "node" | "tsx" if sub.starts_with('-') && any(&["--test"]) => help || any(&["-h"]),
        "php" if sub == "-l" => true,
        "ruby" | "perl" if matches!(sub, "-c" | "-wc" | "-cw") => true,
        "jasmine" | "ginkgo" | "gotestsum" | "web-test-runner" | "wtr" | "doctest" => {
            const OTHERS: &str = "init examples version help build bootstrap generate";
            help || any(&["-h", "-v"]) && name != "ginkgo" || one_of(sub, OTHERS)
        }
        "karma" | "cypress" if matches!(sub, "start" | "run") => help || any(&["-h"]),
        "bun" | "bazel" | "bazelisk" | "ng" | "rails" | "hatch" | "dart" | "flutter" | "sbt"
        | "mix" | "dune" | "zig" | "nx" | "lerna" | "turbo" => {
            // `turbo run test`, `nx run web:test`; not `hatch run test`.
            let many = matches!(name, "nx" | "lerna" | "turbo");
            let mut own = words.iter().filter(|w| !w.starts_with('-'));
            let at = own.find(|w| {
                let is_test = w.rsplit(':').next() == Some("test") && (many || **w == "test");
                is_test || !many && matches!(**w, "run" | "build" | "serve") && name != "zig"
            });
            at.filter(|w| w.ends_with("test"))?;
            help || any(&["-h"])
        }
        _ => return None,
    };
    Some(match name {
        _ if lists => Asked::Lists,
        "make" | "gmake" | "task" => Asked::ToRun,
        _ => Asked::Tests,
    })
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
            ("mvn -DskipTests verify -DskipTests=false", "other"),
            ("mvn -DskipTests=$SKIP verify", "other"),
            ("mvn -DskipTests compile exec:java", "other"),
            ("ruby -c a.rb; ruby test_a.rb", "other, lists"),
            ("make -n test", "lists"),
            ("make -kn test", "lists"),
            ("make --just-pr test", "lists"),
            ("make -C n test", "other"),
            ("make -j4 test", "other"),
            ("make -t test", "lists"),
            ("pytest '--co'", "lists"),
            ("pytest -qh", "lists"),
            ("pytest -k h", "other"),
            ("pytest -rh", "other"),
            ("PYTEST_ADDOPTS='--co -q' pytest", "lists"),
            ("env PYTEST_ADDOPTS=--co python3.12 -m pytest -q", "lists"),
            ("export PYTEST_ADDOPTS=--co; pytest", "lists"),
            ("(export PYTEST_ADDOPTS=--co; true); pytest", "other"),
            ("PYTEST_ADDOPTS=--co true; pytest", "other"),
            ("GOFLAGS=-count=1 go test ./...", "other"),
            ("MAKEFLAGS=n make test", "other"),
            ("MAKEFLAGS=j4 make test", "other"),
            ("cargo check -q; pytest --co", "lists"),
            ("cargo run; pytest --co", "other, lists"),
            ("true || pytest", "idle"),
            ("true || pytest || jest; echo", "idle"),
            ("true || pytest && jest", "other, idle"),
            ("false && pytest", "idle"),
            ("false || pytest", "other"),
            ("exit 0; pytest", "idle"),
            ("cd x || exit 1; pytest", "other"),
            ("(exit 0); pytest", "other"),
            ("if a; then\nexit 0\nfi\npytest", "other"),
            ("if [ -f a ]; then pytest --co; fi", "lists"),
            ("if [ -f a ]; then pytest; fi", "other"),
            ("for i in 1 2; do ! pytest --co; done", "lists"),
            ("while a; do pytest --co; done", "other, lists"),
            ("bundle install && pytest --co", "lists"),
            ("bundle exec x && pytest --co", "other, lists"),
            ("go test -c && go vet ./...", "other, lists"),
            ("python3 -m pip install -q -e . && pytest --co", "lists"),
            ("uv pip install x; uv sync; pytest --co", "lists"),
            (
                "sudo apt-get -y install a; go mod download; go test -c",
                "lists",
            ),
            ("A=1 bundle _2.5_ install; pytest --co", "lists"),
            ("corepack enable; git submodule update; go test -c", "lists"),
            ("git submodule foreach x; pytest --co", "other, lists"),
            ("python3 -m test; pytest --co", "other, lists"),
            ("./test; pytest --co", "other, lists"),
            ("npm run build && pytest --co", "a script, lists"),
            ("yarn build && pytest --co", "a script, lists"),
            (
                "bundle check || bundle; python3 -m venv a; pytest --co",
                "lists",
            ),
            ("mvn -q -pl test compile && pytest --co", "lists"),
            ("mvn exec:java && pytest --co", "other, lists"),
            ("mvn -DskipTests compile", "leaves out"),
            ("gradle assemble && pytest --co", "lists"),
            ("go test -ginkgo.dry-run=true", "dry"),
            ("go test -ginkgo.dry-run=false", "other"),
            ("pytest || true", "other"),
            ("sh -n ci.sh", "lists"),
            ("sh -ec 'pytest --co'", "lists"),
            ("bash -euo pipefail -c 'pytest --co'", "lists"),
            ("bash -eu -o pipefail -c 'pytest --co'", "lists"),
            ("bash +o posix -c 'pytest --co'", "lists"),
            ("bash -o noexec ci.sh", "lists"),
            ("bash -euo pipefail ci.sh", "other"),
            ("bash --noprofile -c pytest", "other"),
            ("timeout 60s pytest --co", "lists"),
            ("command -v pytest", ""),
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
                (p.idle, "idle"),
            ] {
                got.extend(is.then_some(what));
            }
            assert_eq!(got.join(", "), wanted, "{command}");
        }
    }

    // `sh` was taken for a duration, so what `timeout` runs was not looked at.
    // @req(CP-78)
    #[test]
    fn a_duration_has_a_digit() {
        for (words, first) in [
            ("timeout 300 sh -c x", "sh"),
            ("timeout -k 5 2.5m pytest", "pytest"),
            ("timeout 1d d", "d"),
        ] {
            let words: Vec<&str> = words.split(' ').collect();
            assert_eq!(unwrapped(&words)[0], first, "{words:?}");
        }
    }
}
