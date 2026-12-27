//! Whether the exit code of a command is that of the test runner in it.
//!
//! The rule: **a runner that printed no sum is credited by the exit code only
//! if the command belongs to a small form that can be read, and 0 cannot come
//! of it when the runner failed or was passed over.** The form: simple
//! commands and blocks joined by `;`, a new line, `&&`, `||` and pipes, with
//! `set -e`, `pipefail` and `trap`; `sh -c` with a text of its own; and the
//! script of one package with those before and after it. What is substituted
//! or quoted is a word like any other. All else (`if`, loops, functions,
//! `eval`, `&`, what runs in several packages) is not read, and the run is
//! [`Fate::Unread`].
//!
//! No way through a command is followed twice: [`Tail`] goes once over what
//! comes after a runner that failed, and knows of each value only whether it
//! must be a failure.

use crate::listing::{self, Call, QUIET, in_shell, name_of, unwrapped};
use crate::run_config::{self, Place, scripts_at};
use crate::run_outcome::{By, names_runner, tests_of};
use crate::shell::{Chain, Command, Lost, Pipe, Word, commands};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::Path;

/// What the exit code of the command says of one run in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fate {
    /// It is 0 only if this run ended well.
    Own,
    /// It can be 0 although the run failed.
    Hidden,
    /// The same, as it is that of the last program of a pipe.
    Piped,
    /// The same, but for a program that reads what the runner printed, writes
    /// a results file of it and ends with a failure if there is one in it.
    Converted,
    /// It can be 0 although this never ran: the command left before it, or went
    /// past it by `||`.
    Skipped,
    /// The command could not be read; this is what.
    Unread(String),
}

/// A run of a runner; inside of this file also of a program that is not known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Run {
    pub by: By,
    pub fate: Fate,
    /// The command as it stands.
    pub text: String,
    /// It is on a branch that need not be taken.
    pub may_wait: bool,
}

impl Run {
    fn unread(by: By, why: &str, text: String) -> Self {
        Self {
            by,
            fate: Fate::Unread(why.to_string()),
            text,
            may_wait: true,
        }
    }
}

/// What a command starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Started {
    pub runs: Vec<Run>,
    /// How many programs could have written a results file. A script of a
    /// package is one.
    pub programs: usize,
    /// The one runner, if that and nothing else runs, scripts included.
    pub alone: Option<By>,
}

const NAMED: &str = "it names a runner, and no run of it is seen";

/// How deep scripts call each other, and how many programs are followed.
const MAX_CALLS: usize = 24;
const MAX_SITES: usize = 100;

/// Reads `command` as it runs in `root`. `echoes` are the scripts that a
/// package manager said it ran, with their names where it gives them.
pub(crate) fn read(command: &str, root: Option<&Path>, echoes: &[(String, String)]) -> Started {
    let scripts = Scripts {
        command,
        echoes,
        claimed: RefCell::default(),
    };
    let mut all = scripts.of_text(command, false, &Place::new(root), 0);
    // What converts the output of a run is a part of it.
    let converted = all.iter().filter(|s| s.run.fate == Fate::Converted).count();
    let programs = all.iter().map(|s| s.programs).sum::<usize>() - converted;
    // Scripts that another program started: `make test` with `npm test` in
    // it. Its own end counts for them if there is nothing else.
    let claimed = scripts.claimed.take();
    let left = echoes.iter().enumerate();
    let left = left.filter(|(i, _)| !claimed.contains(i));
    let left: BTreeSet<&str> = left.map(|(_, (_, s))| s.as_str()).collect();
    let outer = all.first().filter(|_| programs == 1);
    let outer = outer.map_or(Fate::Own, |s| s.run.fate.clone());
    for script in left.into_iter().take(50) {
        // `> nx run app:test` stands above what that prints.
        let words: Vec<Word> = script.split_whitespace().map(Word::new).collect();
        if listing::script_call(unwrapped(&words)).is_none() {
            let inner = scripts.of_text(script, false, &Place::new(None), 1);
            all.extend(inner.into_iter().map(|s| s.within(&outer)));
        }
    }
    let is_known = |r: &Run| r.by != By::Other;
    let is_sure = |r: &Run| is_known(r) && !matches!(r.fate, Fate::Unread(_));
    let alone = all.first().filter(|s| all.len() == 1 && is_sure(&s.run));
    let alone = alone.map(|s| s.run.by);
    let mut runs: Vec<Run> = all.into_iter().map(|s| s.run).filter(is_known).collect();
    if runs.is_empty() {
        runs.extend(names_runner(command).map(|(by, text)| Run::unread(by, NAMED, text)));
    }
    Started {
        alone,
        programs: programs.max(runs.len()),
        runs,
    }
}

struct Scripts<'a> {
    command: &'a str,
    echoes: &'a [(String, String)],
    /// Which of them were found to be of a call.
    claimed: RefCell<BTreeSet<usize>>,
}

impl Scripts<'_> {
    /// The scripts that a call runs, with their names: by what the package
    /// says, or else by what was printed. Yarn and Bun print no name.
    fn find(&self, name: &str, more: &str, place: &Place) -> Vec<(String, String)> {
        let names = ["pre", "", "post"].map(|p| format!("{p}{name}"));
        let mut scripts = scripts_at(place).unwrap_or_default();
        let mut claimed = self.claimed.borrow_mut();
        let printed = || self.echoes.iter().enumerate();
        if let Some(own) = scripts.get_mut(name) {
            own.push_str(more);
            scripts.retain(|n, _| names.contains(n));
            let is = |s: &str| scripts.values().any(|o| o.trim() == s.trim());
            claimed.extend(printed().filter(|(_, (_, s))| is(s)).map(|(i, _)| i));
            return scripts.into_iter().collect();
        }
        let of = printed().filter(|(_, (n, _))| names.contains(n));
        let mut of: Vec<usize> = of.map(|(i, _)| i).collect();
        if of.is_empty() {
            let next = printed().find(|(i, (n, _))| n.is_empty() && !claimed.contains(i));
            of.extend(next.map(|(i, _)| i));
        }
        claimed.extend(&of);
        of.into_iter().map(|i| self.echoes[i].clone()).collect()
    }

    /// What a text starts that a shell of its own runs.
    fn of_text(&self, text: &str, is_bash: bool, place: &Place, depth: usize) -> Vec<Site> {
        let read = match depth < MAX_CALLS {
            true if has_sh() => commands(text, is_bash),
            true => Err("`cmd.exe` runs it, as there is no `sh.exe` of Git".into()),
            false => Err("its scripts call each other too often".into()),
        };
        let (list, lost) = match read {
            Ok(read) => read,
            Err(why) => {
                let run = names_runner(text).map(|(by, text)| Run::unread(by, &why, text));
                return run.into_iter().map(Site::new).collect();
            }
        };
        let mut walk = Walk {
            scripts: self,
            depth,
            lost,
            sites: Vec::new(),
            trap: false,
        };
        let state = State {
            place: place.clone(),
            strict: false,
            pipefail: false,
        };
        walk.list(&list, state, true);
        let trap = walk.trap;
        walk.sites.into_iter().map(|s| s.judged(trap)).collect()
    }
}

/// On Windows it is that of Git.
fn has_sh() -> bool {
    let var = std::env::var_os;
    !cfg!(windows) || crate::runner::windows_sh(var("PATH"), var("ProgramFiles")).is_some()
}

/// A program that a text starts, and what is known of its exit code so far.
struct Site {
    run: Run,
    programs: usize,
    /// What comes after it failed.
    after: Tail,
    piped: bool,
    converts: bool,
    skipped: bool,
    /// It stands behind a question: `[ -n "$CI" ] && pytest`.
    asks: bool,
    is_new: bool,
}

impl Site {
    fn new(run: Run) -> Self {
        Self {
            run,
            programs: 1,
            after: Tail::failed(),
            piped: false,
            converts: false,
            skipped: false,
            asks: false,
            is_new: true,
        }
    }

    /// The same in a text whose own end says this.
    fn within(mut self, outer: &Fate) -> Self {
        if self.run.fate == Fate::Own {
            self.run.fate = outer.clone();
        }
        self
    }

    /// What the end of the text says of it; `trap` can end it with 0.
    fn judged(mut self, trap: bool) -> Self {
        let is_own = self.after.is_own() && !trap;
        let fate = match &self.after.lost {
            Some(why) => Fate::Unread(why.clone()),
            None if !is_own && self.piped => Fate::Piped,
            None if !is_own => Fate::Hidden,
            None if self.skipped => Fate::Skipped,
            None if self.converts => Fate::Converted,
            None => Fate::Own,
        };
        self.run.may_wait |= self.asks && !is_own;
        self.within(&fate)
    }
}

#[derive(Clone)]
struct State {
    place: Place,
    strict: bool,
    pipefail: bool,
}

/// Finds what a text starts, and follows it to the end of the text.
struct Walk<'a> {
    scripts: &'a Scripts<'a>,
    depth: usize,
    lost: Option<Lost>,
    sites: Vec<Site>,
    trap: bool,
}

impl Walk<'_> {
    fn list(&mut self, list: &[Chain], mut state: State, is_outer: bool) -> State {
        for (i, chain) in list.iter().enumerate() {
            for (j, pipe) in chain.pipes.iter().enumerate() {
                let is_last = j + 1 == chain.pipes.len();
                for (k, command) in pipe.commands.iter().enumerate() {
                    let from = self.sites.len();
                    match command {
                        Command::Simple(words) => {
                            let is_sure = j == 0 && pipe.commands.len() == 1 && !chain.beside;
                            self.simple(words, is_sure, &mut state);
                        }
                        Command::Block(inner, own_shell) => {
                            let mut within = state.clone();
                            within.strict &= is_last;
                            let after = self.list(inner, within, false);
                            if !own_shell {
                                state.place = after.place;
                                state.strict &= after.strict;
                                state.pipefail &= after.pipefail;
                            }
                        }
                    }
                    if self.sites.len() > from {
                        self.go_on(from, (list, is_outer), (i, j, k), &state);
                    }
                }
            }
        }
        state
    }

    /// Follows what was found in one command to the end of its list.
    fn go_on(
        &mut self,
        from: usize,
        (list, is_outer): (&[Chain], bool),
        (i, j, k): (usize, usize, usize),
        state: &State,
    ) {
        let (pipes, pipe) = (&list[i].pipes, &list[i].pipes[j]);
        let lost = self.lost.as_ref().filter(|_| is_outer);
        let why = match lost.filter(|l| l.at <= i) {
            _ if list[i].beside => Some("`&`"),
            _ if self.sites.len() > MAX_SITES => Some("it starts too many programs"),
            lost => lost.map(|l| &*l.why),
        };
        if let Some(why) = why {
            for site in &mut self.sites[from..] {
                site.run.fate = Fate::Unread(why.to_string());
                site.run.may_wait = true;
            }
            return;
        }
        let mut before = Tail::failed();
        before.ended = None;
        before.list(&list[..i]);
        before.pipes(&pipes[..j], None);
        let last = j.checked_sub(1).map(|j| &pipes[j]);
        // Behind an `&&` it runs only if what is before did not fail.
        let may_pass = last.is_some() && !pipe.or && before.ended != Some(true);
        let hides = k + 1 < pipe.commands.len() && !state.pipefail;
        for site in &mut self.sites[from..] {
            let is_new = std::mem::take(&mut site.is_new);
            let next = &pipe.commands[k + 1..];
            site.converts |= is_new && hides && matches!(next, [c] if is_converter(c));
            site.piped |= hides;
            site.skipped |= before.can_be_0;
            if let Some(last) = last {
                site.run.may_wait |= pipe.or;
                site.asks |= is_question(last);
                site.skipped |= pipe.or && !is_same(last, pipe);
            }
            let after = &mut site.after;
            if pipe.commands.len() > 1 || matches!(pipe.commands[k], Command::Block(_, true)) {
                after.leave();
            }
            if hides && !(is_new && site.converts) {
                after.ended = None;
            }
            if after.is_own() && may_pass {
                // What is before failed, which ends no `set -e`.
                *after = Tail::failed();
            } else if after.is_own() {
                after.left |= is_new && state.strict && j + 1 == pipes.len();
            }
            after.pipes(&pipes[j + 1..], Some(pipe));
            after.list(&list[i + 1..lost.map_or(list.len(), |l| l.at)]);
            if let Some(lost) = lost.filter(|_| !after.left) {
                after.ended = None;
                after.lost = lost.may_fail.then(|| lost.why.clone());
            }
        }
    }

    fn simple(&mut self, all: &[Word], is_sure: bool, state: &mut State) {
        let words: Vec<Word> = all.iter().filter(|w| !w.redirects).cloned().collect();
        let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        match texts.first().copied() {
            Some("cd") => state.place.go(texts.get(1).copied()),
            Some("pushd" | "popd") => state.place.go(None),
            Some("set") => {
                for pair in texts.windows(2) {
                    let (before, w) = (pair[0], pair[1]);
                    let is_flags = w.starts_with(['-', '+']);
                    let on = if is_flags { w } else { before }.starts_with('-');
                    if is_flags && !w.starts_with("--") && w.contains('e') || w == "errexit" {
                        state.strict = on && (is_sure || state.strict);
                    } else if w == "pipefail" {
                        state.pipefail = on && (is_sure || state.pipefail);
                    }
                }
            }
            Some("trap") if texts.len() > 2 => {
                let mut tail = Tail::failed();
                match commands(texts[1], true) {
                    Ok((list, None)) => tail.list(&list),
                    _ => tail.can_be_0 = true,
                }
                // `"… $?"` is put in before anything ran.
                self.trap |= tail.can_be_0 || words[1].expands && texts[1].contains("exit");
            }
            _ => {}
        }
        for text in all.iter().flat_map(|w| &w.runs) {
            self.unread(text, "what `$(…)` runs", &state.place);
        }
        self.program(all, &words, &state.place);
    }

    /// Adds the runs in a text whose exit code is not followed.
    fn unread(&mut self, text: &str, why: &str, place: &Place) {
        let inner = self.scripts.of_text(text, true, place, self.depth + 1);
        let runs = inner
            .into_iter()
            .map(|s| s.run)
            .filter(|r| r.by != By::Other);
        let runs = runs.map(|r| Run::unread(r.by, why, r.text));
        self.sites.extend(runs.map(Site::new));
    }

    /// Adds what a text starts whose exit code is that of this command.
    fn called(&mut self, text: &str, is_bash: bool, place: &Place) {
        let inner = self.scripts.of_text(text, is_bash, place, self.depth + 1);
        self.sites.extend(inner.into_iter().map(|s| Site {
            programs: s.programs,
            ..Site::new(s.run)
        }));
    }

    fn program(&mut self, all: &[Word], words: &[Word], place: &Place) {
        let bare = unwrapped(words);
        let Some(first) = bare.first().map(|w| name_of(&w.text)) else {
            return;
        };
        if let Some((Some(script), _)) = in_shell(bare) {
            // It stands below the options.
            let is_it = |w: &&Word| script.ends_with(&format!("\n{}", w.text));
            if bare.iter().find(is_it).is_some_and(|w| w.expands) {
                let why = "a text of `sh -c` with a `$` in it that is not in `'…'`";
                self.unread(&script, why, place);
            } else {
                self.called(&script, matches!(first, "bash" | "zsh"), place);
            }
            return;
        }
        let text: Vec<&str> = all.iter().map(|w| w.text.as_str()).collect();
        let text = text.join(" ");
        match listing::script_call(bare) {
            Some(Call::Several) => {
                let why = "scripts of several packages, or several at once";
                self.sites
                    .push(Site::new(Run::unread(By::Named, why, text)));
                return;
            }
            Some(Call::One { name, more, dir }) => {
                let mut place = place.clone();
                if let Some(dir) = dir {
                    place.go(Some(&dir));
                }
                let scripts = self.scripts.find(&name, &more, &place);
                let told = self.scripts.command.replace('_', "-");
                let is_sh = !told.contains("script-shell") && !run_config::has_script_shell(&place);
                let from = self.sites.len();
                for (n, script) in &scripts {
                    if is_sh && (n.is_empty() || *n == name) {
                        self.called(script, false, &place);
                    } else {
                        let why = "a script that npm may leave out or give to another shell";
                        self.unread(script, why, &place);
                    }
                }
                // Together they are one that can write a file.
                let own = self.sites[from..].iter_mut().enumerate();
                own.for_each(|(i, s)| s.programs = usize::from(i == 0));
                if !scripts.is_empty() {
                    return;
                }
            }
            None => {}
        }
        let plan = listing::part(words, &mut Place::new(None));
        let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        let looks_up = matches!(texts[..], ["command", "-v" | "-V", ..]);
        if !(plan.other || !plan.scripts.is_empty()) || QUIET.contains(&first) || looks_up {
            return;
        }
        let forks = matches!(texts[..], ["setsid", "-f" | "--fork", ..]);
        let known = tests_of(bare).filter(|_| !forks);
        // `xargs pytest`, `sh -c true pytest`
        let named = || names_runner(&text).map(|(by, text)| Run::unread(by, NAMED, text));
        let run = known.is_none().then(named).flatten();
        self.sites.push(Site::new(run.unwrap_or(Run {
            by: known.unwrap_or(By::Other),
            fate: Fate::Own,
            text,
            may_wait: false,
        })));
    }
}

/// What is known after a runner failed, or was passed over: whether the last
/// command must have failed (`Some(false)`) or not, and of which variables it
/// is known that they are not 0.
#[derive(Clone)]
struct Tail {
    ended: Option<bool>,
    failures: BTreeSet<String>,
    /// The shell has ended.
    left: bool,
    /// It could end so with 0.
    can_be_0: bool,
    /// What comes next is not read.
    lost: Option<String>,
}

impl Tail {
    fn failed() -> Self {
        Self {
            ended: Some(false),
            failures: BTreeSet::new(),
            left: false,
            can_be_0: false,
            lost: None,
        }
    }

    /// The shell that it is in has ended, and another goes on.
    fn leave(&mut self) {
        self.ended = self.ended.filter(|_| !self.can_be_0);
        (self.left, self.can_be_0) = (false, false);
        self.failures.clear();
    }

    fn is_own(&self) -> bool {
        !self.can_be_0 && self.ended == Some(false)
    }

    fn list(&mut self, list: &[Chain]) {
        for chain in list {
            self.pipes(&chain.pipes, None);
            if chain.beside && !self.left {
                self.ended = Some(true);
            }
        }
    }

    /// Goes on with these; behind `first`, if that is given.
    fn pipes(&mut self, pipes: &[Pipe], first: Option<&Pipe>) {
        for (i, pipe) in pipes.iter().enumerate() {
            if self.left {
                return;
            }
            let is_first = i == 0 && first.is_none();
            if is_first || self.ended == Some(!pipe.or) {
                self.pipe(pipe);
                // It fails as it did before.
                if pipe.or && first.is_some_and(|f| is_same(f, pipe)) {
                    self.ended = Some(false);
                }
            } else if self.ended.is_none() {
                // It may run, and then it is known how the last one ended.
                let mut other = self.clone();
                other.ended = Some(!pipe.or);
                other.pipe(pipe);
                self.can_be_0 |= other.can_be_0;
                self.failures
                    .retain(|f| other.failures.contains(f) || other.left);
            }
        }
    }

    fn pipe(&mut self, pipe: &Pipe) {
        match &pipe.commands[..] {
            [Command::Simple(words)] => self.simple(words),
            [Command::Block(list, false)] => self.list(list),
            [Command::Block(list, true)] => {
                let mut inner = self.clone();
                inner.can_be_0 = false;
                inner.list(list);
                inner.leave();
                self.ended = inner.ended;
            }
            _ => self.ended = None,
        }
    }

    fn simple(&mut self, all: &[Word]) {
        let words = all.iter().filter(|w| !w.redirects);
        let words: Vec<&str> = words.map(|w| w.text.as_str()).collect();
        let redirects = words.len() < all.len();
        let sets = words.iter().take_while(|w| listing::is_setting(w));
        let (settings, own) = words.split_at(sets.count());
        let passes = |w: &&&str| matches!(**w, "command" | "builtin" | "-p");
        let own = &own[own.iter().take_while(passes).count()..];
        let name = own.first().map_or("", |w| w.trim_start_matches('\\'));
        let given = own.get(1..).unwrap_or_default();
        let assigned = if name == "export" { given } else { settings };
        let new = assigned.iter().filter_map(|w| w.split_once('='));
        let new = new.filter(|(_, v)| self.is_failure(v));
        let new: Vec<String> = new.map(|(n, _)| n.to_string()).take(50).collect();
        // A variable is known no more once a command names it, but for its
        // value: `read rc`, `: $((rc = 0))`. What `echo` prints is a text.
        self.failures.retain(|v| {
            words.iter().all(|w| {
                let is_text = name == "echo" && !w.contains("((") && !w.contains(":=");
                let value = [format!("${{{v}}}"), format!("${{{v}:-"), format!("${v}")];
                let left = value.iter().fold(w.to_string(), |w, v| w.replace(v, " "));
                let is_name = |c: char| c.is_alphanumeric() || c == '_';
                is_text || left.split(|c| !is_name(c)).all(|n| n != v)
            })
        });
        if matches!(name, "" | "export") {
            self.failures.extend(new);
        }
        self.ended = match name {
            "" => Some(true).filter(|_| all.iter().all(|w| w.runs.is_empty())),
            "exit" => {
                let failed = match given.first() {
                    Some(value) => self.is_failure(value),
                    None => self.ended == Some(false),
                };
                self.can_be_0 |= !failed;
                self.left = true;
                Some(false).filter(|_| failed)
            }
            // What it runs may end all.
            "exec" if !given.is_empty() => {
                self.can_be_0 = true;
                None
            }
            "false" => Some(false),
            // A file that cannot be written is a failure.
            _ if redirects => None,
            "true" | ":" | "echo" | "printf" | "set" | "trap" | "unset" | "export" => Some(true),
            "test" | "[" => match given.strip_suffix(&["]"]).unwrap_or(given) {
                [value, "-eq" | "=" | "==", "0"] if self.is_failure(value) => Some(false),
                [value, "-ne" | "!=" | "-gt", "0"] if self.is_failure(value) => Some(true),
                _ => None,
            },
            _ => None,
        };
    }

    /// Whether this is the exit code of a failure, or a number that is one:
    /// `$?`, `${rc:-0}`, `$(( $? ))`. No sum is: 255 + 1 is 0.
    fn is_failure(&self, value: &str) -> bool {
        let value = value.trim();
        if value.starts_with("$(") && !value.starts_with("$((") {
            return false;
        }
        let name = value.trim_start_matches(['$', '(', '{', ' ']);
        let name = name.trim_end_matches([')', '}', ' ']);
        let name = name.split_once(":-").map_or(name, |(name, _)| name);
        match name.parse::<u64>() {
            // `$1` is no number.
            Ok(n) => n % 256 != 0 && (name == value || value.starts_with("$((")),
            Err(_) if !value.starts_with('$') => false,
            Err(_) => name == "?" && self.ended == Some(false) || self.failures.contains(name),
        }
    }
}

/// Whether the second is the first again: `pytest || pytest --lf`.
fn is_same(a: &Pipe, b: &Pipe) -> bool {
    match (&a.commands[..], &b.commands[..]) {
        ([Command::Simple(a)], [Command::Simple(b)]) => listing::is_again(a, b),
        _ => false,
    }
}

/// `go-junit-report -set-exit-code`
fn is_converter(command: &Command) -> bool {
    let Command::Simple(words) = command else {
        return false;
    };
    let words = unwrapped(words);
    let sets = |w: &Word| w.text.trim_start_matches('-') == "set-exit-code";
    words
        .first()
        .is_some_and(|w| name_of(&w.text) == "go-junit-report")
        && words.iter().any(sets)
}

/// Whether it only asks for something: what is behind it is on a branch.
fn is_question(pipe: &Pipe) -> bool {
    let [.., Command::Simple(words)] = &pipe.commands[..] else {
        return false;
    };
    let words: Vec<&str> = words.iter().map(|w| w.text.as_str()).take(2).collect();
    matches!(
        words[..],
        ["test" | "[" | "which" | "type", ..] | ["command", "-v"] | ["git", "diff"]
    )
}
