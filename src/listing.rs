//! What a command asks a test runner for: to run the tests, or only to list
//! or compile them, or to leave them out.
//!
//! Such a run ends well and says nothing of it (`go test -c`), or counts what
//! it listed as if it had run (`mocha --dry-run`). The words of a command are
//! read as they stand, never expanded, with those before them that the files
//! of the project add (see `run_config`). One part that is not known, or that
//! may run something, and nothing is said of the whole: then only the output
//! counts.

use crate::run_config::{self, Place};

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
        self.scripts.extend(next.scripts);
        self.goals.extend(next.goals);
    }

    /// Whether some part ran no test, whatever the others did.
    pub(crate) fn has_listing(&self) -> bool {
        self.lists || self.dry || self.leaves_out || self.idle
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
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
        let hidden = piped || redirects_output(words);
        if hidden && !plan.scripts.is_empty() {
            // What a script prints of itself is not to be seen then, and that
            // of another could be taken for it.
            plan = Plan::other();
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

/// Whether `name`, given these words, runs no test.
pub(crate) fn only_lists(name: &str, words: &[Word]) -> bool {
    runner(name, words).is_some_and(|a| a != Asked::ToRun)
}

/// Whether anything but the errors goes elsewhere.
fn redirects_output(words: &[Word]) -> bool {
    words.iter().any(|w| {
        let errors = ["2>>", "2>"].iter().find_map(|p| w.text.strip_prefix(p));
        errors.unwrap_or(&w.text).contains('>')
    })
}

/// A word, and whether it was in quotes: then it is mostly no option, but
/// what one is given (`-k "not --co"`).
#[derive(Debug, Clone)]
pub(crate) struct Word {
    pub text: String,
    quoted: bool,
}

impl AsRef<str> for Word {
    fn as_ref(&self) -> &str {
        &self.text
    }
}

impl Word {
    pub(crate) fn new(text: &str) -> Self {
        Self {
            text: text.to_string(),
            quoted: false,
        }
    }

    /// The word, if it can be an option or the name of something.
    fn plain(&self) -> &str {
        let is_value = !self.text.starts_with('-') || self.text.contains(char::is_whitespace);
        if self.quoted && is_value {
            ""
        } else {
            &self.text
        }
    }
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

impl Part {
    fn text(&self, i: usize) -> &str {
        self.words.get(i).map_or("", |w| w.text.as_str())
    }

    /// The words behind those that only say when it runs.
    fn bare(&self) -> Vec<&str> {
        const WHEN: &[&str] = &["{", "if", "then", "else", "elif", "!"];
        let words = self.words.iter().map(|w| w.text.as_str());
        words.skip_while(|w| WHEN.contains(w)).collect()
    }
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
const QUIET: &[&str] = &[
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
    if command.contains('`') || command.contains("$(") {
        return Shape::Several;
    }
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

/// A program that a command starts in any case.
pub(crate) struct Start {
    pub words: Vec<String>,
    /// The command goes on without its exit code: `x || true`, `x; y`, `x |
    /// tee log`.
    pub hidden: bool,
}

/// What a command starts, but for what only lists tests, what is run if
/// another one failed, and what stands in an `if` or a loop. Nothing of a
/// command that repeats a runner: its last try has the say.
pub(crate) fn starts(command: &str) -> Vec<Start> {
    if command.contains('`') || command.contains("$(") || matches!(shape(command), Shape::Again(_))
    {
        return Vec::new();
    }
    let parts = split(command).unwrap_or_default();
    let mut all = Vec::new();
    let (mut strict, mut piped, mut trapped) = (false, false, false);
    for (i, p) in parts.iter().enumerate() {
        // `{ x; }` is `(x)` in the same shell.
        let block = usize::from(p.text(0) == "{");
        let words = unwrapped(&p.words[block..]);
        let Some(first) = words.first().map(|w| name_of(&w.text)) else {
            continue;
        };
        let has = |of: &[&str]| words.iter().any(|w| of.contains(&w.text.as_str()));
        if first == "set" {
            let short = |w: &Word| {
                let letters = w.text.strip_prefix('-').filter(|w| !w.starts_with('-'));
                letters.is_some_and(|l| l.contains('e'))
            };
            strict |= words.iter().any(short) || has(&["errexit"]);
            piped |= has(&["pipefail"]);
        }
        // `trap 'exit 0' EXIT`
        if first == "trap" && has(&["EXIT", "0"]) {
            let then = words.get(1).and_then(|w| split(&w.text));
            let is_zero = |p: &Part| p.text(0) == "exit" && p.text(1) == "0";
            trapped |= then.is_some_and(|parts| parts.iter().any(is_zero));
        }
        let if_failed = i > 0 && parts[i - 1].end == End::Or;
        let plan = part(words, &mut Place::new(None));
        let runs = plan.other || !plan.scripts.is_empty();
        // `} 2>&1`
        // `command -v pytest` looks for it.
        let looks_up = p.words[block..].iter().find(|w| setting(w).is_none());
        let looks_up = looks_up.is_some_and(|w| w.text == "command") && has_lookup(&p.words);
        let is_none =
            QUIET.contains(&first) || looks_up || first == "trap" || first.contains(['}', '>']);
        if !runs || if_failed || is_none {
            continue;
        }
        let hidden = trapped || hides(&parts[i..], strict, piped);
        if let Some((Some(script), _)) = in_shell(words) {
            all.extend(starts(&script).into_iter().map(|s| Start {
                hidden: s.hidden || hidden,
                ..s
            }));
        } else {
            let words = words.iter().map(|w| w.text.clone()).collect();
            all.push(Start { words, hidden });
        }
    }
    all
}

fn has_lookup(words: &[Word]) -> bool {
    let after = words.iter().skip_while(|w| w.text != "command").nth(1);
    after.is_some_and(|w| matches!(w.text.as_str(), "-v" | "-V"))
}

/// Whether the exit code of the block that ends in these gets lost, if there
/// is one: `(x || exit 1) | tee log`, `{ x; exit $?; } | tee log`.
fn block_hides(parts: &[Part], strict: bool, piped: bool) -> bool {
    let mut depth = 0;
    for (i, p) in parts.iter().enumerate() {
        match p.text(0) {
            "{" => depth += 1,
            // An `exit` in it leaves the shell, but for in a pipe.
            "}" if depth == 0 => {
                if p.end == End::Pipe {
                    return hides(&parts[i..], strict, piped);
                }
            }
            "}" => depth -= 1,
            _ => {}
        }
        match p.end {
            End::Open => depth += 1,
            End::Close if depth == 0 => return hides(&parts[i + 1..], strict, piped),
            End::Close => depth -= 1,
            _ => {}
        }
    }
    false
}

/// Whether the exit code of the first of these gets lost.
fn hides(parts: &[Part], strict: bool, piped: bool) -> bool {
    let mut direct = true;
    for (i, p) in parts.iter().enumerate() {
        let rest = &parts[i + 1..];
        let ends_block = p.end == End::Next && rest.first().is_some_and(|p| p.text(0) == "}");
        match p.end {
            _ if ends_block => direct = true,
            End::Close => direct = true,
            // `x && y | tee log` ends with `x` if that fails.
            End::Pipe if piped || !direct => {}
            End::And => direct = false,
            End::Open => {}
            End::Pipe => {
                // Of what stands in the pipe, `$?` is only the last.
                let end = rest.iter().position(|p| p.end != End::Pipe);
                let behind = end.map_or(&[][..], |i| &rest[i + 1..]);
                return !passes_on(behind, "PIPESTATUS") || block_hides(rest, strict, piped);
            }
            End::Next => {
                let is_last = rest.iter().all(|p| p.words.is_empty());
                let ends = rest.first().is_some_and(|p| p.bare() == ["exit"]);
                return !(is_last || ends || strict && direct || passes_on(rest, "$?"))
                    || block_hides(rest, strict, piped);
            }
            // `|| exit 1`, `|| { cat log; exit 1; }`, `|| false`
            End::Or => {
                let block = rest.iter().position(|p| match rest[0].text(0) {
                    "{" => p.text(0) == "}",
                    "" => p.end == End::Close,
                    _ => true,
                });
                let block = &rest[..block.map_or(rest.len(), |i| i + 1)];
                return !(block.iter().any(fails) || passes_on(rest, ""))
                    || block_hides(rest, strict, piped);
            }
        }
    }
    false
}

/// `exit 1`, `false`
fn fails(p: &Part) -> bool {
    match p.bare().as_slice() {
        ["exit" | "return", code, ..] => *code != "0",
        [name, ..] => matches!(*name, "exit" | "return" | "false"),
        [] => false,
    }
}

/// Whether what comes next looks at the exit code, which is `code` only right
/// here, or saves it for one that does: `rc=$?; …; exit $rc`. After `||`, any
/// value that is set is one (`|| failed=1`).
fn passes_on(parts: &[Part], code: &str) -> bool {
    let Some(next) = parts.first() else {
        return false;
    };
    let looks = |i: usize, at: &dyn Fn(&str) -> bool| {
        let words = parts[i].bare();
        let passes = match words.first() {
            Some(&("exit" | "return")) => true,
            // It is the last word, or something fails for it: `[ $? -eq 0 ] &&
            // echo ok`, `if [ $? -ne 0 ]; then exit 1; fi`.
            Some(&("test" | "[" | "[[")) => {
                let rest = parts[i..].iter().take_while(|p| p.end == End::And);
                let last = i + rest.count();
                let ends = parts.iter().skip(last + 1).all(|p| p.words.is_empty());
                let sets = |p: &Part| p.words.iter().any(|w| setting(w).is_some());
                ends || parts[i + 1..].iter().any(|p| fails(p) || sets(p))
            }
            _ => false,
        };
        passes && words.iter().any(|w| at(w))
    };
    if !code.is_empty() && looks(0, &|w| w.contains(code)) {
        return true;
    }
    let saved = next.words.iter().filter_map(setting);
    let saved: Vec<&str> = saved
        .filter(|(_, value)| value.contains(code))
        .map(|(name, _)| name)
        .collect();
    let reads = |w: &str| {
        let mut read = w.split('$').skip(1).map(|w| w.trim_start_matches('{'));
        read.any(|w| {
            let end = w.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
            saved.contains(&&w[..end.unwrap_or(w.len())])
        })
    };
    (1..parts.len()).any(|i| looks(i, &reads))
}

/// The words of a line that is no command, such as the options in a file.
pub(crate) fn words_of(line: &str) -> Vec<Word> {
    let parts = split(line).unwrap_or_default();
    parts.into_iter().flat_map(|p| p.words).collect()
}

/// The simple commands of a line; or `None` if a quote does not end.
fn split(command: &str) -> Option<Vec<Part>> {
    let new = || Part {
        words: Vec::new(),
        end: End::Next,
    };
    let mut parts = vec![new()];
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
            part.words.extend(word.take());
            if ends {
                let twice = next == Some(c) && matches!(c, '|' | '&');
                part.end = match c {
                    '|' if twice => End::Or,
                    '|' => End::Pipe,
                    '&' if twice => End::And,
                    '(' => End::Open,
                    ')' => End::Close,
                    _ => End::Next,
                };
                if twice {
                    chars.next();
                }
                parts.push(new());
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
    parts.last_mut()?.words.extend(word);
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
                || w.trim_end_matches(['s', 'm', 'h', 'd'])
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b == b'.')
                || matches!(w, "run" | "exec" | "x" | "dlx");
            if !passes {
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
fn in_shell<T: AsRef<str>>(words: &[T]) -> Option<(Option<String>, bool)> {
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
fn setting(w: &Word) -> Option<(&str, &str)> {
    let (name, value) = w.text.split_once('=')?;
    is_setting(&w.text).then_some((name, value))
}

fn is_setting(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

/// What one simple command does. `cd` and `export` count for those after it.
fn part(words: &[Word], place: &mut Place) -> Plan {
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
    let harmless = match first {
        "cd" | "echo" | "printf" | "export" | "unset" | "set" | "true" | "false" | ":"
        | "mkdir" | "cat" | "tee" | "exit" | "wait" | "sleep" | "pwd" | "ls" | "date" | "rm"
        | "touch" | "cp" | "mv" | "chmod" | "test" | "[" | "[[" | "which" | "type" | "uname" => {
            true
        }
        "command" => matches!(second, "-v" | "-V"),
        "source" | "." => second.ends_with("/activate"),
        "npm" | "pnpm" | "yarn" | "pip" | "pip3" => matches!(second, "ci" | "install" | "i"),
        // Beside `cargo test`. Alone it is believed, as `true` is.
        "cargo" => {
            let mut given = words[1..].iter().map(|w| w.text.as_str());
            let sub = given.find(|w| !w.starts_with('+'));
            matches!(sub, Some("build" | "b" | "check" | "c" | "clippy" | "fmt"))
        }
        _ => false,
    };
    if harmless {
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
    if matches!(first, "npm" | "pnpm" | "yarn" | "bun") {
        return of_script(first, &words[1..], &place);
    }
    Plan::other()
}

fn owned((name, value): (&str, &str)) -> (String, String) {
    (name.to_string(), value.to_string())
}

/// The `4` of `make -j 4`, or the `2.5` of `make -l 2.5`.
fn is_load(word: &str) -> bool {
    word.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

/// `4`, or the `30s` of `timeout`.
fn is_number(word: &str) -> bool {
    word.strip_suffix(['s', 'm', 'h'])
        .unwrap_or(word)
        .bytes()
        .all(|b| b.is_ascii_digit())
}

/// What `name` does with these words, if it is a test runner.
fn of_runner(name: &str, words: &[Word], place: &Place) -> Option<Plan> {
    let mut asked = runner(name, words)?;
    if asked == Asked::ToRun && matches!(name, "pytest" | "py.test") {
        let mut all = run_config::pytest_words(words, place);
        all.extend(words.iter().cloned());
        asked = runner(name, &all)?;
    }
    let mut plan = Plan::default();
    match asked {
        Asked::ToRun if matches!(name, "make" | "gmake" | "task") => {
            plan.other = true;
            plan.goals = goals(name, words);
        }
        Asked::ToRun => {
            plan.other = true;
            let mut texts = words.iter().map(|w| w.text.as_str());
            // Cargo speaks of each harness, unless it is told to use another
            // format, or a program that stands between.
            plan.cargo = name == "cargo"
                && !place.vars.keys().any(|k| k.ends_with("_RUNNER"))
                && !texts
                    .any(|w| w.starts_with("--format") || w == "nextest" || w.contains("runner"));
            plan.runs = !plan.cargo;
        }
        Asked::Lists => plan.lists = true,
        Asked::DryRun => plan.dry = true,
        Asked::LeavesOut => plan.leaves_out = true,
    }
    Some(plan)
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
            _ => w.ends_with(['>', '<']),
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
    let more: String = passed_on
        .iter()
        .map(|w| {
            if w.quoted {
                format!(" '{}'", w.text.replace('\'', " "))
            } else {
                format!(" {}", w.text)
            }
        })
        .collect();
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

/// `./node_modules/.bin/jest` and `jest.cmd` are `jest`.
pub(crate) fn name_of(word: &str) -> &str {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    match name.rsplit_once('.') {
        Some((stem, "js" | "mjs" | "cjs" | "cmd" | "exe" | "bat" | "phar")) => stem,
        _ => name,
    }
}

/// What `name` is asked for by the words after it, if it is a test runner.
fn runner(name: &str, all: &[Word]) -> Option<Asked> {
    // `-k '--co'`: what stands in quotes behind such a one is its value.
    let takes = |w: &Word| {
        !w.quoted
            && matches!(
                w.text.as_str(),
                "-k" | "-m"
                    | "-t"
                    | "-g"
                    | "-e"
                    | "-f"
                    | "-n"
                    | "-run"
                    | "--grep"
                    | "--filter"
                    | "--tests"
                    | "--testNamePattern"
                    | "--example"
            )
    };
    let value = |i: usize| i > 0 && all[i].quoted && takes(&all[i - 1]);
    let all: Vec<&str> = all
        .iter()
        .enumerate()
        .map(|(i, w)| if value(i) { "" } else { w.plain() })
        .collect();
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
    // One of these letters in `-kn`, before one that takes a value.
    let letter = |of: &[char], with_value: &[char]| {
        words.iter().any(|w| {
            let letters = w.strip_prefix('-').filter(|w| !w.starts_with('-'));
            let own = letters.unwrap_or("").split(with_value).next();
            own.is_some_and(|l| l.contains(of))
        })
    };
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
            ]) || letter(
                &['h', 'V'],
                &['k', 'm', 'n', 'p', 'c', 'o', 'r', 'W', 'd', 'f'],
            )
        }
        "unittest" | "ava" | "tap" => help || any(&["-h"]),
        "nose2" | "nosetests" => help || any(&["--collect-only", "-h", "-V"]),
        "trial" => help || dry || any(&["-n", "--help-reporters", "--help-orders"]),
        // It then says that they passed.
        "robot" if any(&["--dryrun"]) => return Some(Asked::DryRun),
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
        "php" if sub == "-l" => true,
        "ruby" | "perl" if matches!(sub, "-c" | "-wc" | "-cw") => true,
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
}
