//! Whether the exit code of a command is that of the test runner in it.
//!
//! The rule: **a runner that printed no sum is credited by the exit code only
//! if the command belongs to a small form that can be read, and 0 cannot come
//! of it when the runner failed or was passed over.** The form: simple
//! commands and blocks joined by `;`, a new line, `&&`, `||` and pipes, with
//! `set -e`, `pipefail` and `trap`; `sh -c` with a text of its own; and the
//! script of one package with those before and after it. What is substituted
//! or quoted is a word like any other. All else (`if`, loops, functions,
//! `eval`, a file that is sourced, `&`, what runs in several packages) is not
//! read, and the run is [`Fate::Unread`].
//!
//! No way through a command is followed twice: [`Tail`] goes once over what
//! comes after a runner that failed, and knows of each value only whether it
//! must be a failure.

use crate::listing::{self, Call, QUIET, in_shell, name_of, unwrapped};
use crate::run_config::{self, Place, scripts_at};
use crate::run_outcome::{By, names_runner, tests_of};
use crate::shell::{Block, Chain, Command, Lost, Pipe, Way, Word, commands};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::ops::Range;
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

/// Where a program prints one of its two streams to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum To {
    /// The streams of the command itself.
    Out,
    Err,
    /// A file that the command shows behind it: `> log; cat log`.
    Shown,
    /// A file that it names again, or, without a name, a program that may not
    /// show it.
    Away(String),
    /// A file that it does not name again, but for a run that failed.
    Gone(String),
}

/// When a command runs that stands behind a runner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    /// Where the runner ended with 0.
    Passed,
    /// Only where something failed: `|| cat log`.
    Failed,
    /// It depends on a question, or cannot be told: `[ $r = 0 ] || cat log`.
    Maybe,
}

/// Whether what a pipe says is an answer: `[ … ] && cat log`.
fn is_question(pipe: &Pipe) -> bool {
    let first = |c: &Command| match c {
        Command::Simple(words) => words.first().map(|w| w.text.clone()),
        Command::Block(_) => None,
    };
    let first = pipe.commands.iter().find_map(first);
    matches!(first.as_deref(), Some("[" | "test" | "[[" | "grep"))
}

/// A file as it is named, to compare it by: `./log`, `"${LOG}"`.
fn file(name: &str) -> String {
    let name = name.trim_start_matches(['>', '<', '|', '&']);
    name.trim_start_matches("./").replace(['{', '}'], "")
}

type Streams = [To; 2];

/// Where the streams end up of what runs within something that has its own.
fn through(within: Streams, own: Streams) -> Streams {
    within.map(|to| match to {
        To::Out => own[0].clone(),
        To::Err => own[1].clone(),
        to => to,
    })
}

/// A run of a runner; inside of this file also of a program that is not known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Run {
    pub by: By,
    pub fate: Fate,
    /// The command as it stands.
    pub text: String,
    streams: Streams,
    /// Of what it prints only the end is shown: `| tail -1`.
    pub is_cut: bool,
    /// It runs the tests of another once more, if that failed: `pytest -n auto
    /// || pytest`.
    pub again: bool,
    /// It is on one of several ways of which one is taken.
    pub way: Option<Way>,
    /// If it ran and failed, the command did not end with 0. Of one that is not
    /// [`Fate::Own`]: all that is open is whether it ran.
    pub keeps: bool,
    /// What decides whether it runs.
    pub asked: Option<String>,
    /// pytest prints no sum, as it is told to by its options, those in its
    /// configuration included; or it may, as not all of them could be read.
    pub is_mute: bool,
}

impl Run {
    fn new(by: By, fate: Fate, text: String) -> Self {
        Self {
            by,
            fate,
            text,
            streams: [To::Out, To::Err],
            is_cut: false,
            again: false,
            way: None,
            keeps: true,
            asked: None,
            is_mute: false,
        }
    }

    fn unread(by: By, why: &str, text: String) -> Self {
        Self {
            keeps: false,
            ..Self::new(by, Fate::Unread(why.to_string()), text)
        }
    }

    /// Whether it is only the first runner that the text names: there may be others.
    pub(crate) fn is_a_name(&self) -> bool {
        matches!(&self.fate, Fate::Unread(why) if why == NAMED)
    }

    /// Where its sum goes: pytest prints it to the first of the streams, and
    /// unittest to the second. Of others that is not asked, and both count.
    fn sum_goes(&self) -> To {
        let [out, err] = self.streams.clone();
        match self.by {
            By::Pytest => out,
            By::Unittest if self.text.contains("unittest") => err,
            _ => out.max(err.min(To::Away(String::new()))),
        }
    }

    /// Its sum goes to a file, or to a program that may not show it.
    pub(crate) fn is_away(&self) -> bool {
        self.sum_goes() >= To::Shown
    }

    /// It is on the console all the same, or never left it.
    pub(crate) fn is_shown(&self) -> bool {
        self.sum_goes() <= To::Shown
    }

    /// It goes to a file that the command does not name again.
    pub(crate) fn is_gone(&self) -> bool {
        matches!(self.sum_goes(), To::Gone(_))
    }

    /// It is one of several, or many: nobody knows how many sums there are.
    pub(crate) fn is_several(&self) -> bool {
        matches!(&self.fate, Fate::Unread(why) if why == SEVERAL)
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

const ESCAPED: &str = "a `\\` in the name of a program";
const NAMED: &str = "it names a runner, and no run of it is seen";
const SEVERAL: &str = "scripts of several packages, or several at once";
/// Programs that get others: they start none of what they name.
const INSTALLERS: &[&str] = &[
    "pip", "pip3", "npm", "pnpm", "yarn", "bun", "uv", "poetry", "gem", "brew", "apk", "tool",
    "apt-get", "apt", "composer", "conda", "pipx",
];
const TOO_MANY: &str = "it starts too many programs";

/// How deep scripts call each other, how many programs are followed, and how
/// much is read for that: each text counts as [`TEXT`] and its length.
const MAX_CALLS: usize = 24;
const MAX_SITES: usize = 100;
const MAX_READ: usize = 600_000;
const TEXT: usize = 2_000;

/// Reads `command` as it runs in `root`. `echoes` are the scripts that a
/// package manager said it ran, with their names where it gives them.
pub(crate) fn read(command: &str, root: Option<&Path>, echoes: &[(String, String)]) -> Started {
    let scripts = Scripts {
        command,
        echoes,
        claimed: RefCell::default(),
        left: Cell::new(MAX_READ),
        texts: Cell::new(0),
    };
    let mut all = scripts.of_text(command, false, &Place::new(root), 0);
    // What converts the output of a run is a part of it.
    let converted = all.iter().filter(|s| s.run.fate == Fate::Converted).count();
    let programs = all.iter().map(|s| s.programs).sum::<usize>() - converted;
    // Scripts that another program started: `make test` with `npm test` in
    // it. Its own end counts for them if there is nothing else.
    let claimed = scripts.claimed.take();
    let left = echoes.iter().enumerate();
    // What runs in several packages prints theirs, and is one run here.
    let is_several = all.iter().any(|s| s.run.is_several());
    let left = left.filter(|(i, _)| !is_several && !claimed.contains(i));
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
    /// How much may still be read.
    left: Cell<usize>,
    /// How many texts were: so the ways in one are told from those in another.
    texts: Cell<usize>,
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
        let named = |why: &str| names_runner(text).map(|(by, text)| Run::unread(by, why, text));
        let start = || text.chars().take(80).collect();
        let too_many = || {
            let any = || Run::unread(By::Named, TOO_MANY, start());
            Site::new(named(TOO_MANY).unwrap_or_else(any))
        };
        let left = self.left.get().checked_sub(TEXT + text.len());
        self.left.set(left.unwrap_or(0));
        if depth >= MAX_CALLS || left.is_none() {
            // What it starts in the end is not known.
            return vec![too_many()];
        }
        let read = match has_sh() {
            true => commands(text, is_bash),
            false => Err("`cmd.exe` runs it, as there is no `sh.exe` of Git".into()),
        };
        let (list, lost) = match read {
            Ok(read) => read,
            Err(why) => return named(&why).into_iter().map(Site::new).collect(),
        };
        self.texts.set(self.texts.get() + 1);
        let mut walk = Walk {
            scripts: self,
            depth,
            text: self.texts.get(),
            lost,
            sites: Vec::new(),
            trap: false,
        };
        let mut place = place.clone();
        place.may_set_more |= text.contains(run_config::PYTEST_ADDOPTS);
        let state = State {
            place,
            strict: false,
            is_muted: false,
            pipefail: false,
            streams: [To::Out, To::Err],
            when: When::Passed,
            may_be_over: false,
        };
        walk.list(&list, state, true);
        let trap = walk.trap;
        if walk.sites.len() > MAX_SITES {
            // The rest was not looked at.
            for site in &mut walk.sites {
                site.run.fate = Fate::Unread(TOO_MANY.to_string());
            }
            if walk.sites.iter().all(|s| s.run.by == By::Other) {
                walk.sites.push(too_many());
            }
        }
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
    is_new: bool,
    /// What comes after it failed, with what is read of an `if`.
    whole: Option<Tail>,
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
            is_new: true,
            whole: None,
        }
    }

    /// The same in a text whose own end says this.
    fn within(mut self, outer: &Fate) -> Self {
        self.run.keeps &= matches!(outer, Fate::Own | Fate::Skipped);
        if self.run.fate == Fate::Own {
            self.run.fate = outer.clone();
        }
        self
    }

    /// What the end of the text says of it; `trap` can end it with 0.
    fn judged(mut self, trap: bool) -> Self {
        let is_own = self.after.is_own() && !trap;
        let keeps = self.whole.as_ref().unwrap_or(&self.after).is_own();
        let keeps = self.run.keeps && keeps && !trap && !self.converts;
        if self.skipped && self.run.asked.is_none() {
            self.run.asked = Some("what stands before it".to_string());
        }
        let fate = match &self.after.lost {
            Some(why) => Fate::Unread(why.clone()),
            None if !is_own && self.piped => Fate::Piped,
            None if !is_own => Fate::Hidden,
            None if self.skipped => Fate::Skipped,
            None if self.converts => Fate::Converted,
            None => Fate::Own,
        };
        let mut site = self.within(&fate);
        site.run.keeps = keeps;
        site
    }
}

#[derive(Clone)]
struct State {
    place: Place,
    strict: bool,
    /// In a block before `&&` or `||`, where `set -e` has no effect.
    is_muted: bool,
    pipefail: bool,
    /// `exec > log`
    streams: Streams,
    when: When,
    /// The text may have ended before, with 0: `[ $r = 0 ] && exit 0`.
    may_be_over: bool,
}

/// Finds what a text starts, and follows it to the end of the text.
struct Walk<'a> {
    scripts: &'a Scripts<'a>,
    depth: usize,
    /// Which of the texts this is.
    text: usize,
    lost: Option<Lost>,
    sites: Vec<Site>,
    trap: bool,
}

impl Walk<'_> {
    fn list(&mut self, list: &[Chain], mut state: State, is_outer: bool) -> State {
        let mut moved = false;
        let when = state.when;
        for (i, chain) in list.iter().enumerate() {
            // What the pipe before starts.
            let mut last = 0..0;
            let start = state.clone();
            let lost = self.lost.as_ref().filter(|_| is_outer);
            let is_lost = lost.is_some_and(|l| l.at <= i && !l.is_plain);
            for (j, pipe) in chain.pipes.iter().enumerate() {
                let is_last = j + 1 == chain.pipes.len();
                state.when = match when {
                    When::Passed if is_lost || chain.pipes[..j].iter().any(is_question) => {
                        When::Maybe
                    }
                    When::Passed if pipe.or => When::Failed,
                    When::Passed if state.may_be_over => When::Maybe,
                    when => when,
                };
                let first = self.sites.len();
                for (k, command) in pipe.commands.iter().enumerate() {
                    let from = self.sites.len();
                    if from > MAX_SITES {
                        return state;
                    }
                    match command {
                        Command::Simple(words) => {
                            let is_sure = j == 0 && pipe.commands.len() == 1 && !chain.beside;
                            self.simple(words, is_sure, &mut state);
                            self.look_at(words, &pipe.commands[k + 1..], &state);
                        }
                        Command::Block(block) => {
                            let mut within = state.clone();
                            within.strict &= is_last;
                            within.is_muted |= !is_last;
                            let own = self.streams(&block.redirects);
                            within.streams = through(own, state.streams.clone());
                            let after = self.list(&block.list, within, false);
                            if !block.own_shell {
                                state.place = after.place;
                                state.strict &= after.strict;
                                state.pipefail &= after.pipefail;
                                state.may_be_over |= after.may_be_over;
                            }
                        }
                    }
                    if self.sites.len() > from {
                        let tried = if pipe.or { last.clone() } else { 0..0 };
                        self.show(from, chain, &pipe.commands[k + 1..], tried);
                        if let (true, Some(last)) = (pipe.or, chain.pipes[..j].last()) {
                            let asked = asked(last);
                            for site in &mut self.sites[from..] {
                                site.run.asked.get_or_insert_with(|| asked.clone());
                            }
                        }
                        self.go_on(from, (list, is_outer), (i, j, k), &state);
                    }
                }
                last = first..self.sites.len();
            }
            if chain.way.is_some() && self.lost.as_ref().is_some_and(|l| l.is_plain) {
                // The next way begins where this one did, and what is behind
                // them is in one of these places.
                moved |= !state.place.is_at(&start.place);
                state.place = start.place;
            }
        }
        if moved {
            state.place.go(None);
        }
        state
    }

    /// Whether what goes to these by a pipe is shown, and whether only its end.
    fn shows(&self, next: &[Command]) -> (bool, bool) {
        let mut is_cut = false;
        let shows = |c: &Command| match c {
            Command::Simple(words) => {
                let name = unwrapped(words).first().map(|w| name_of(&w.text));
                is_cut |= name == Some("tail");
                matches!(name, Some("tee" | "cat" | "tail" | "head"))
                    && self.streams(words)[0] == To::Out
            }
            Command::Block(_) => false,
        };
        (next.iter().all(shows), is_cut)
    }

    /// Notes of the runs before whose output is in a file that this command
    /// names. It counts as shown only if `cat` or `tail` surely runs where the
    /// runner passed: many show a log only if it failed.
    fn look_at(&mut self, words: &[Word], next: &[Command], state: &State) {
        let first = words.first().map(|w| w.text.as_str());
        if state.when == When::Failed || self.sites.is_empty() {
            return;
        }
        let shows = matches!(first, Some("cat" | "tail")) && state.when == When::Passed;
        let [to, _] = through(self.streams(words), state.streams.clone());
        let to = (shows && self.shows(next).0).then_some(to.max(To::Shown));
        let is_file = |w: &&Word| !w.redirects || w.text.starts_with('<');
        for name in words.iter().filter(is_file).map(|w| file(&w.text)) {
            for run in self.sites.iter_mut().map(|s| &mut s.run) {
                for stream in &mut run.streams {
                    if matches!(stream, To::Away(f) | To::Gone(f) if !f.is_empty() && *f == name) {
                        *stream = to.clone().unwrap_or_else(|| To::Away(name.clone()));
                        run.is_cut |= first == Some("tail");
                    }
                }
            }
        }
    }

    /// Notes of what was found in one command where it prints to, and which
    /// of several ways it is on. What was `tried` before it failed then.
    fn show(&mut self, from: usize, chain: &Chain, next: &[Command], tried: Range<usize>) {
        let (shows, is_cut) = self.shows(next);
        let (before, new) = self.sites.split_at_mut(from);
        for run in new.iter_mut().map(|s| &mut s.run) {
            if !shows {
                run.streams = through(run.streams.clone(), [To::Away(String::new()), To::Err]);
            }
            run.is_cut |= is_cut;
            run.way = run
                .way
                .or(chain.way.map(|(i, way)| (i + self.text * 10_000, way)));
            let mut tried = before[tried.clone()].iter();
            run.again |= tried.any(|s| is_second_try(&s.run, run));
        }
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
            lost => lost.map(|l| &*l.why),
        };
        if let Some(why) = why {
            for site in &mut self.sites[from..] {
                if !site.run.is_several() {
                    site.run.fate = Fate::Unread(why.to_string());
                }
            }
        }
        let is_plain = lost.is_some_and(|l| l.is_plain) && !list[i].beside;
        if why.is_some() && !is_plain {
            self.sites[from..]
                .iter_mut()
                .for_each(|s| s.run.keeps = false);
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
                site.skipped |= pipe.or && !is_same(last, pipe);
            }
            let after = &mut site.after;
            let own_shell = matches!(&pipe.commands[k], Command::Block(b) if b.own_shell);
            if pipe.commands.len() > 1 || own_shell {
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
            if list[i].way.is_some() {
                // The others are not taken.
                continue;
            }
            if lost.is_some() {
                let mut whole = after.clone();
                whole.list(&list[i + 1..]);
                site.whole = is_plain.then_some(whole);
            }
            if why.is_some() {
                continue;
            }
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
            None => {}
            Some("exec") if texts.len() == 1 => {
                state.streams = through(self.streams(all), state.streams.clone());
            }
            Some(_) if words.iter().all(|w| listing::setting(w).is_some()) => {
                state.place.set_again(&words);
            }
            // `exit 1` ends no run that passed.
            Some("exit") if state.when != When::Failed => {
                let code = texts.get(1).and_then(|code| code.parse::<u8>().ok());
                state.may_be_over |= code.is_none_or(|code| code == 0);
            }
            Some("cd") => state.place.go(texts.get(1).copied()),
            Some("export") => state.place.set(&words),
            Some("pushd" | "popd") => state.place.go(None),
            Some("set") => {
                let mut given = texts[1..].iter();
                // What follows `--` or the first word is `$1`.
                while let Some(w) = given.next().filter(|w| w.starts_with(['-', '+'])) {
                    if matches!(*w, "-" | "--") {
                        break;
                    }
                    let on = w.starts_with('-') && is_sure;
                    let off = w.starts_with('+');
                    let is_strict = on && !state.is_muted;
                    let name = w.contains('o').then(|| given.next()).flatten().copied();
                    if w.contains('e') || name == Some("errexit") {
                        state.strict = is_strict || state.strict && !off;
                    }
                    if name == Some("pipefail") {
                        state.pipefail = on || state.pipefail && !off;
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
        let from = self.sites.len();
        self.program(all, &words, &state.place);
        let own = through(self.streams(all), state.streams.clone());
        for run in self.sites[from..].iter_mut().map(|s| &mut s.run) {
            run.streams = through(run.streams.clone(), own.clone());
        }
        let from = self.sites.len();
        for text in all.iter().flat_map(|w| &w.runs) {
            self.unread(text, "what `$(…)` runs", &state.place);
        }
        for run in self.sites[from..].iter_mut().map(|s| &mut s.run) {
            let own = [To::Away(String::new()), state.streams[1].clone()];
            run.streams = through(run.streams.clone(), own);
        }
    }

    /// Where these redirects send the two streams. They are read in turn:
    /// `2>&1 > log` leaves the second on the console.
    fn streams(&self, words: &[Word]) -> Streams {
        let mut to = [To::Out, To::Err];
        for word in words.iter().filter(|w| w.redirects) {
            let of = word.text.trim_start_matches(|c: char| c.is_ascii_digit());
            let number = &word.text[..word.text.len() - of.len()];
            let both = of.starts_with('&');
            let Some(name) = of.trim_start_matches('&').strip_prefix('>') else {
                continue;
            };
            let goes = match name.trim_start_matches('|') {
                "&1" | "/dev/stdout" => to[0].clone(),
                "&2" | "/dev/stderr" => to[1].clone(),
                "/dev/tty" => To::Out,
                // What stands behind a `>>` is not all of this run.
                name if name.starts_with('>') => To::Gone(String::new()),
                name => To::Gone(file(name)),
            };
            // `>& log`
            let both = both
                || number.is_empty()
                    && name.starts_with('&')
                    && !name[1..].starts_with(|c: char| c.is_ascii_digit());
            if both {
                to = [goes.clone(), goes];
            } else if let "" | "1" = number {
                to[0] = goes;
            } else if number == "2" {
                to[1] = goes;
            }
        }
        to
    }

    /// Adds the runs in a text whose exit code is not followed.
    fn unread(&mut self, text: &str, why: &str, place: &Place) {
        let inner = self.scripts.of_text(text, true, place, self.depth + 1);
        let runs = inner
            .into_iter()
            .map(|s| s.run)
            .filter(|r| r.by != By::Other);
        let runs = runs.map(|r| Run {
            fate: Fate::Unread(why.to_string()),
            ..r
        });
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
        let before = &words[..words.len() - bare.len()];
        let mut place = place.clone();
        if let Some(dir) = listing::directory(before) {
            place.go(Some(dir));
        }
        let place = &place;
        // To a shell `py\test` is `pytest`; as it stands it may be a path of
        // Windows.
        if bare[0].text.trim_start_matches('\\').contains('\\') {
            let plain: Vec<String> = bare.iter().map(|w| w.text.replace('\\', "")).collect();
            if let Some(by) = tests_of(&plain) {
                let run = Run::unread(by, ESCAPED, plain.join(" "));
                self.sites.push(Site::new(run));
                return;
            }
        }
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
        let call = match listing::in_several(before) {
            true => Some(Call::Several),
            false => listing::script_call(bare),
        };
        match call {
            Some(Call::Several) => {
                let run = Run::unread(By::Named, SEVERAL, text);
                self.sites.push(Site::new(run));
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
                if place.is_lost() && tests_of(bare).is_none() {
                    let why = "the directory of a script is not known";
                    self.sites
                        .push(Site::new(Run::unread(By::Named, why, text)));
                    return;
                }
            }
            None => {}
        }
        let plan = listing::part(words, &mut Place::new(None));
        let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        let looks_up = matches!(texts[..], ["command", "-v" | "-V", ..]);
        // `for t in a b`
        let is_head = self.lost.is_some() && matches!(texts[..], [_, "in", ..]);
        // `mvn -f tests compile` is known to test nothing, and may fail.
        let builds = matches!(tests_of(bare), Some(By::Surefire | By::Gradle));
        // So may `uv sync`, and it is one more program that wrote something.
        let builds = (builds || !listing::starts_no_program(words)) && plan == Default::default();
        let is_program = plan.other || plan.new_form || !plan.scripts.is_empty() || builds;
        if !is_program || QUIET.contains(&first) || looks_up || is_head {
            return;
        }
        let forks = matches!(texts[..], ["setsid", "-f" | "--fork", ..]);
        let known = tests_of(bare).filter(|_| !forks);
        // `xargs pytest`, `sh -c true pytest`; not `pip install pytest`.
        let installs = |w: &[&str]| {
            matches!(w[1], "install" | "add" | "i" | "uninstall")
                && INSTALLERS.contains(&name_of(w[0]))
        };
        let named = || names_runner(&text).map(|(by, text)| Run::unread(by, NAMED, text));
        let is_named = known.is_none() && !texts.windows(2).any(installs);
        let run = is_named.then(named).flatten();
        let own = || Run::new(known.unwrap_or(By::Other), Fate::Own, text.clone());
        let mut run = run.unwrap_or_else(own);
        if run.by == By::Pytest {
            let mut place = place.clone();
            place.set(before);
            let given = bare.get(1..).unwrap_or_default();
            // `env $VARS pytest`
            let is_open = before.iter().any(|w| w.text.starts_with(['$', '`']));
            let level = run_config::pytest_level(given, &place).filter(|_| !is_open);
            run.is_mute = level.is_none_or(|level| level < -1);
        }
        self.sites.push(Site::new(run));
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
            // It ends another shell, and this one goes on: `exit $rc &`.
            if chain.beside && !self.left {
                self.ended = Some(true);
            } else {
                self.pipes(&chain.pipes, None);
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
            [Command::Block(block)] if !block.own_shell => self.list(&block.list),
            [Command::Block(Block { list, .. })] => {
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
        let name = own.first().copied().unwrap_or_default();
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
            "" => all.iter().all(|w| w.runs.is_empty()).then_some(true),
            "exit" => {
                let failed = match given.first() {
                    Some(value) => self.is_failure(value),
                    None => self.ended == Some(false),
                };
                self.can_be_0 |= !failed;
                self.left = true;
                failed.then_some(false)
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

/// What this asks: `[ -n $E2E ]`.
fn asked(pipe: &Pipe) -> String {
    let Some(Command::Simple(words)) = pipe.commands.last() else {
        return "what stands before it".to_string();
    };
    let words: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
    match words[..] {
        // As it stands for an `if`.
        ["[", text] => format!("`{text}`"),
        _ => format!("`{}`", words.join(" ")),
    }
}

/// Whether the second runs at least the tests of the first: it has the same
/// runner, and names nothing that the first does not. `pytest -n auto ||
/// pytest`, not `pytest a || pytest b`.
fn is_second_try(first: &Run, next: &Run) -> bool {
    let words = |r: &Run| -> Vec<String> {
        let words: Vec<&str> = r.text.split_whitespace().collect();
        unwrapped(&words).iter().map(|w| w.to_string()).collect()
    };
    let (known, next_words) = (words(first), words(next));
    let is_option = |w: &str| w.starts_with(['-', '>', '2']) && !w.contains('=');
    let is_number = |w: &str| w.parse::<u32>().is_ok();
    first.by == next.by
        && !matches!(first.by, By::Other | By::Named)
        && next_words[1.min(next_words.len())..]
            .iter()
            .all(|w| is_option(w) || is_number(w) || known.contains(w))
}
