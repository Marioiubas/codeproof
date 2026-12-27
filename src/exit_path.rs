//! Whether the exit code of a command is that of the test runner in it.
//!
//! The rule: **a runner is credited by the exit code only if the command was
//! read to its end, and on every way through it that ends with 0 the runner
//! ran and did not fail.** So nothing here looks for a way to hide an exit
//! code. Each command is followed once with every end that its programs can
//! have, and the one runner that is asked about may fail wherever it runs.
//! Where 0 can come of that, the code is not its own ([`Fate::Hidden`]).
//! Where 0 can come without it, nothing says that it ran ([`Fate::Skipped`]).
//! And what cannot be read is no proof ([`Fate::Unread`]).
//!
//! Known of a program is only that it ends with 0 or not; of a variable, what
//! the command itself puts in it. Followed are lists, pipes with and without
//! `pipefail`, `set -e`, blocks, loops, functions, `trap`, `eval` and
//! `sh -c`, and the scripts of a package that npm, pnpm, Yarn, Bun and the
//! like start, each in a shell of its own. Not read are files of a shell,
//! Makefiles, and what a program that is not known starts.

use crate::listing::{
    self, ONLY_FAILED, QUIET, ScriptCall, in_shell, name_of, script_call, setting, unwrapped,
};
use crate::run_config::{self, Place};
use crate::run_outcome::{By, runner_of};
use crate::shell::{List, Node, Piece, Token, UNKNOWN, Word, parse, tokens};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;

/// What the exit code of the command says of one run in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fate {
    /// It is 0 only if this run ended well.
    Own,
    /// It can be 0 although the run failed.
    Hidden,
    /// The same, but for a program that reads what the runner printed, writes
    /// a results file of it and ends with a failure if there is one in it.
    Converted,
    /// It can be 0 although this never ran.
    Skipped,
    /// The command could not be read; this is what.
    Unread(String),
}

/// A run of a known runner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Run {
    pub by: By,
    pub fate: Fate,
    /// The command as it stands.
    pub text: String,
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

/// Reads `command` as it runs in `root`. `echoes` are the scripts that a
/// package manager said it ran, with their names where it gives them.
pub(crate) fn read(command: &str, root: Option<&Path>, echoes: &[(String, String)]) -> Started {
    let place = Place::new(root);
    let scripts = Scripts {
        echoes,
        claimed: RefCell::default(),
        packages: RefCell::default(),
        place,
    };
    let mut all = of_text(command, &scripts);
    // Scripts that another program started: `make test` with `npm test` in
    // it. Its own end counts for them if there is nothing else.
    let claimed = scripts.claimed.borrow().clone();
    let outer = match &all.programs[..] {
        [only] => Some(only.1.clone()),
        _ => None,
    };
    let left = echoes.iter().enumerate();
    let left = left.filter(|(i, _)| !claimed.values().any(|c| c.contains(i)));
    // `> nx run app:test` stands above what that prints.
    let calls = |s: &str| {
        let words = tokens(s).unwrap_or_default().into_iter();
        let words: Option<Vec<Word>> = words.map(Token::word).collect();
        let call = words.and_then(|w| script_call(unwrapped(&w)));
        call.is_some_and(|c| echoes.iter().any(|(n, _)| c.names.contains(n)))
    };
    let left = left.filter(|(_, (_, s))| !calls(s));
    let mut seen = BTreeSet::new();
    for (_, (_, script)) in left.filter(|(_, (_, s))| seen.insert(s.as_str())).take(50) {
        let inner = of_text(script, &scripts);
        all.runs
            .extend(inner.runs.into_iter().map(|r| match &outer {
                Some(fate) if r.fate == Fate::Own => Run {
                    fate: fate.clone(),
                    ..r
                },
                _ => r,
            }));
    }
    Started {
        alone: match &all.runs[..] {
            [only] if all.sites == 1 => Some(only.by),
            _ => None,
        },
        programs: all.programs.len().max(all.runs.len()),
        runs: all.runs,
    }
}

/// What one text starts.
#[derive(Default)]
struct Found {
    runs: Vec<Run>,
    /// The programs of the text itself that are more than quiet.
    programs: Vec<(Key, Fate)>,
    /// All programs, those in scripts too.
    sites: usize,
}

fn of_text(text: &str, scripts: &Scripts<'_>) -> Found {
    let mut r = Reader::new(scripts);
    let (_, skipped) = r.judge(text, None, false);
    if let Some(why) = r.lost.take() {
        let named = r
            .sites
            .values()
            .filter_map(|s| Some((s.by?, s.text.clone())));
        let mut named: Vec<_> = named.collect();
        if named.is_empty() {
            named.extend(names_runner(text));
        }
        let runs = named.into_iter().map(|(by, text)| Run {
            by,
            fate: Fate::Unread(why.clone()),
            text,
        });
        return Found {
            runs: runs.collect(),
            ..Found::default()
        };
    }
    let sites: Vec<(Key, Site)> = r.sites.clone().into_iter().collect();
    let mut found = Found {
        sites: sites.iter().filter(|(_, s)| !s.is_call).count(),
        ..Found::default()
    };
    // What a program that is not known does counts only if it is alone.
    let tops = sites.iter().filter(|(_, s)| !s.in_script).count();
    for (key, site) in sites {
        let of_interest = site.by.is_some() || tops == 1 && !site.in_script;
        let mut fate = Fate::Own;
        if of_interest {
            let (hidden, not_run) = r.judge(text, Some(&key), false);
            // `skipped` is of any known runner, and `make` is none.
            let skipped = if site.by.is_some() { skipped } else { not_run };
            if hidden {
                fate = match site.converted && !r.judge(text, Some(&key), true).0 {
                    true => Fate::Converted,
                    false => Fate::Hidden,
                };
            } else if skipped {
                fate = Fate::Skipped;
            }
            if let Some(why) = r.lost.take() {
                fate = Fate::Unread(why);
            }
        }
        if let Some(by) = site.by {
            found.runs.push(Run {
                by,
                fate: fate.clone(),
                text: site.text,
            });
        }
        if !site.in_script {
            found.programs.push((key, fate));
        }
    }
    let converts = found.runs.iter().any(|r| r.fate == Fate::Converted);
    if converts {
        found.programs.retain(|(k, _)| !r.converters.contains(k));
    }
    found
}

/// The first runner that a text names, with some words behind it.
fn names_runner(text: &str) -> Option<(By, String)> {
    let words = text.split(|c: char| c.is_whitespace() || ";|&()\"'`{}".contains(c));
    let words: Vec<&str> = words.filter(|w| !w.is_empty()).take(20_000).collect();
    (0..words.len()).find_map(|i| {
        let from = |i: usize| &words[i..words.len().min(i + 8)];
        let by = runner_of(from(i))?;
        // `env)"; pytest -q`: the runner, and not what stands before it.
        let mut of_it = (i..words.len())
            .take(8)
            .filter(|j| runner_of(from(*j)) == Some(by));
        let some = from(of_it.next_back()?);
        Some((by, some[..some.len().min(3)].join(" ")))
    })
}

/// The scripts of the packages.
struct Scripts<'a> {
    echoes: &'a [(String, String)],
    /// Which of them were found to be of a call.
    claimed: RefCell<BTreeMap<Key, Vec<usize>>>,
    packages: RefCell<Option<Vec<Package>>>,
    place: Place,
}

type Package = Rc<run_config::Package>;

impl Scripts<'_> {
    /// What a call runs, for each package in turn: the texts, and where they
    /// run. By what the package says, or else by what was printed.
    fn find(&self, call: &ScriptCall, key: &Key, dir: Option<&Path>) -> Vec<(PathBuf, String)> {
        let mut out = Vec::new();
        let mut packages: Vec<Package> = Vec::new();
        let dir = dir.map(|d| self.place.at(d)).and_then(|mut place| {
            if let Some(to) = &call.dir {
                place.go(Some(to));
            }
            place.here()
        });
        match dir {
            Some(dir) if !call.everywhere => {
                let own = run_config::scripts_at(&self.place.at(&dir));
                packages.extend(own.map(Rc::new));
            }
            _ => {
                let mut all = self.packages.borrow_mut();
                let all = all.get_or_insert_with(|| {
                    let all = run_config::all_scripts(&self.place);
                    all.into_iter().map(Rc::new).collect()
                });
                packages.extend(all.iter().cloned());
                let named = |p: &Package| {
                    let is =
                        |n: &String| p.name == *n || p.dir.ends_with(n.trim_start_matches("./"));
                    call.only.iter().any(is)
                };
                // What is no name of one is a pattern: any of them.
                if packages.iter().any(named) {
                    packages.retain(named);
                }
                // `"test": "turbo run test"` is no script that this runs, and
                // what is for the workspaces is not for the root.
                let own = dir.and_then(|d| run_config::scripts_at(&self.place.at(&d)));
                let own = own.map(|own| own.dir);
                packages.retain(|p| {
                    let calls = |tool: &String| {
                        let mut of = call.names.iter().filter_map(|n| p.scripts.get(n));
                        of.any(|s| s.contains(tool))
                    };
                    Some(&p.dir) != own.as_ref() || call.tool.as_ref().is_some_and(|t| !calls(t))
                });
            }
        }
        for name in &call.names {
            for package in &packages {
                let run_config::Package { dir, scripts, .. } = &**package;
                let of = |n: &str| match n.split_once('*') {
                    Some((start, end)) => {
                        let end = end.trim_start_matches('*');
                        let fits = |k: &&String| k.starts_with(start) && k.ends_with(end);
                        scripts.keys().filter(fits).cloned().collect()
                    }
                    None => vec![n.to_string()],
                };
                for name in of(name) {
                    let Some(own) = scripts.get(&name) else {
                        continue;
                    };
                    let around = |w: &str| scripts.get(&format!("{w}{name}")).cloned();
                    let own = Some(format!("{own}{}", call.more));
                    let all = [around("pre"), own, around("post")];
                    out.extend(all.into_iter().flatten().map(|s| (dir.clone(), s)));
                }
            }
        }
        // The call is known by now, so what is printed of it is no news.
        let mut claimed = self.claimed.borrow_mut();
        let printed = self.echoes.iter().enumerate();
        if out.is_empty() && !claimed.contains_key(key) {
            let named = |n: &String| {
                call.names.iter().any(|c| {
                    let own = n.strip_prefix("pre").or(n.strip_prefix("post"));
                    n == c || own == Some(c)
                })
            };
            let mut of: Vec<usize> = printed
                .clone()
                .filter(|(_, (n, _))| named(n))
                .map(|(i, _)| i)
                .collect();
            if of.is_empty() {
                // Yarn and Bun give no name: in their order.
                let taken = |i: &usize| claimed.values().any(|c| c.contains(i));
                let nameless = printed.filter(|(_, (n, _))| n.is_empty()).map(|(i, _)| i);
                of.extend(nameless.filter(|i| !taken(i)).take(1));
            }
            claimed.insert(key.clone(), of);
        } else if !out.is_empty() {
            let same = |a: &str, b: &str| a.trim() == b.trim();
            let of = printed.filter(|(_, (_, s))| out.iter().any(|(_, o)| same(o, s)));
            let of: Vec<usize> = of.map(|(i, _)| i).collect();
            // Of several packages, those that ran were printed.
            if call.everywhere && !of.is_empty() {
                out.retain(|(_, o)| of.iter().any(|i| same(o, &self.echoes[*i].1)));
            }
            claimed.insert(key.clone(), of);
        }
        if out.is_empty() {
            let of = claimed.get(key).into_iter().flatten();
            out.extend(of.map(|i| (PathBuf::new(), self.echoes[*i].1.clone())));
        }
        out
    }
}

/// Which command of which text this is: the numbers of those that called it,
/// its own, and what it was given.
type Key = (Vec<usize>, String);

#[derive(Debug, Clone)]
struct Site {
    by: Option<By>,
    text: String,
    /// It calls scripts that were found.
    is_call: bool,
    in_script: bool,
    /// A converter reads what it prints.
    converted: bool,
}

/// What is known of a value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Value {
    Known(String),
    /// The exit code of something that failed.
    Bad,
    Unknown,
}

impl Value {
    fn code(n: i64) -> Self {
        Self::Known(n.to_string())
    }

    fn number(&self) -> Option<i64> {
        match self {
            Self::Known(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Flow {
    On,
    Break(usize),
    Continue(usize),
    Return,
    Exit,
    /// `exec`: there is no shell any more.
    Gone,
}

/// Where a command can be.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct State {
    status: Value,
    flow: Flow,
    /// The runner that is asked about failed, and any known one ran.
    failed: bool,
    ran: bool,
    /// Only what the command itself sets.
    vars: BTreeMap<String, Value>,
    pipes: Vec<Value>,
    strict: bool,
    pipefail: bool,
    /// What `trap` does at the end, and when something fails.
    at_end: Option<String>,
    at_failure: Option<String>,
    /// The exit code before a trap.
    before: Option<Value>,
    functions: BTreeMap<String, usize>,
    in_function: bool,
    /// How many loops this is in.
    loops: usize,
    /// It is read by `dash`, which knows neither `[[` nor `((`.
    is_dash: bool,
    arguments: Vec<Word>,
    dir: Option<PathBuf>,
}

impl State {
    fn new(dir: Option<PathBuf>) -> Self {
        Self {
            status: Value::code(0),
            flow: Flow::On,
            failed: false,
            ran: false,
            vars: BTreeMap::new(),
            pipes: Vec::new(),
            strict: false,
            pipefail: false,
            at_end: None,
            at_failure: None,
            before: None,
            functions: BTreeMap::new(),
            in_function: false,
            loops: 0,
            is_dash: *SH_IS_DASH,
            arguments: Vec::new(),
            dir,
        }
    }

    fn with(mut self, status: Value) -> Self {
        self.status = status;
        self
    }

    /// The same for each end that the last command can have had.
    fn ends(self) -> Vec<(bool, Self)> {
        match &self.status {
            Value::Known(s) => {
                // `exit 256`
                let good = s.trim().parse::<i64>().is_ok_and(|n| n % 256 == 0);
                vec![(good, self)]
            }
            Value::Bad => vec![(false, self)],
            Value::Unknown => vec![
                (true, self.clone().with(Value::code(0))),
                (false, self.with(Value::Bad)),
            ],
        }
    }

    fn set(&mut self, name: &str, value: Value) {
        match value {
            Value::Unknown => self.vars.remove(name),
            value => self.vars.insert(name.to_string(), value),
        };
    }
}

/// The `sh` of Debian and Ubuntu. That of others is bash, or takes the same.
static SH_IS_DASH: LazyLock<bool> =
    LazyLock::new(|| std::fs::canonicalize("/bin/sh").is_ok_and(|p| p.ends_with("dash")));

/// How many ways through a command are followed at once, how many steps are
/// taken for one runner and for all, and how often a loop is run before what it
/// counts is given up.
const MAX_STATES: usize = 600;
const MAX_STEPS: usize = 60_000;
const MAX_STEPS_IN_ALL: usize = 300_000;
const MAX_ROUNDS: usize = 6;
/// How deep texts call each other.
const MAX_CALLS: usize = 24;

struct Reader<'a> {
    scripts: &'a Scripts<'a>,
    /// Where a run of tests was found.
    sites: BTreeMap<Key, Site>,
    /// The one that may fail.
    asked: Option<Key>,
    /// A converter ends as what it reads did.
    converts: bool,
    converters: BTreeSet<Key>,
    calls: Vec<usize>,
    in_script: usize,
    functions: Vec<Rc<Node>>,
    texts: HashMap<String, Rc<List>>,
    number: usize,
    steps: usize,
    steps_in_all: usize,
    lost: Option<String>,
}

type Ends = Vec<State>;

impl<'a> Reader<'a> {
    fn new(scripts: &'a Scripts<'a>) -> Self {
        Self {
            scripts,
            sites: BTreeMap::new(),
            asked: None,
            converts: false,
            converters: BTreeSet::new(),
            calls: Vec::new(),
            in_script: 0,
            functions: Vec::new(),
            texts: HashMap::new(),
            number: 0,
            steps: 0,
            steps_in_all: 0,
            lost: None,
        }
    }

    /// Whether the command can end with 0 after `asked` failed, and whether it
    /// can without any run.
    fn judge(&mut self, text: &str, asked: Option<&Key>, converts: bool) -> (bool, bool) {
        self.asked = asked.cloned();
        self.converts = converts;
        self.steps = 0;
        let start = State::new(self.scripts.place.here());
        let ends = self.shell(text, start);
        let good = ends.into_iter().flat_map(State::ends).filter(|(ok, _)| *ok);
        good.fold((false, false), |(hidden, skipped), (_, s)| {
            (hidden || s.failed, skipped || !s.ran)
        })
    }

    fn give_up(&mut self, why: impl Into<String>) -> Ends {
        self.lost.get_or_insert(why.into());
        Vec::new()
    }

    fn list_of(&mut self, text: &str) -> Option<Rc<List>> {
        if let Some(list) = self.texts.get(text) {
            return Some(list.clone());
        }
        match parse(text, &mut self.number) {
            Ok(list) => {
                let list = Rc::new(list);
                self.texts.insert(text.to_string(), list.clone());
                Some(list)
            }
            Err(why) => {
                self.give_up(why);
                None
            }
        }
    }

    /// A shell of its own that reads this text to its end.
    fn shell(&mut self, text: &str, state: State) -> Ends {
        let Some(list) = self.list_of(text) else {
            return Vec::new();
        };
        let ends = self.list(&list, vec![state], false);
        self.finish(ends)
    }

    /// What `trap … EXIT` makes of the end of a shell.
    fn finish(&mut self, ends: Ends) -> Ends {
        self.each(ends, true, |r, mut s| {
            let trap = s.at_end.take().filter(|_| s.flow != Flow::Gone);
            let Some(list) = trap.and_then(|t| r.list_of(&t)) else {
                return vec![s];
            };
            let code = s.status.clone();
            s.flow = Flow::On;
            s.before = Some(code.clone());
            let ends = r.list(&list, vec![s], false).into_iter();
            ends.map(|s| match s.flow {
                Flow::Exit => s,
                _ => s.with(code.clone()),
            })
            .collect()
        })
    }

    /// Does this in each state, or only in those in which the command goes on.
    fn each(
        &mut self,
        states: Ends,
        all: bool,
        mut then: impl FnMut(&mut Self, State) -> Ends,
    ) -> Ends {
        let mut out = BTreeSet::new();
        for s in states {
            if self.lost.is_some() {
                return Vec::new();
            }
            self.steps += 1;
            self.steps_in_all += 1;
            let is_long = self.steps > MAX_STEPS || self.steps_in_all > MAX_STEPS_IN_ALL;
            if is_long || out.len() > MAX_STATES {
                return self.give_up("it has too many ways to its end");
            }
            match all || s.flow == Flow::On {
                true => out.extend(then(self, s)),
                false => {
                    out.insert(s);
                }
            }
        }
        out.into_iter().collect()
    }

    /// Runs these in turn. `guarded`: a failure is looked at, so `set -e`
    /// says nothing.
    fn list(&mut self, list: &[Node], mut states: Ends, guarded: bool) -> Ends {
        for node in list {
            states = self.each(states, false, |r, s| r.node(node, s, guarded));
        }
        states
    }

    /// In a copy of the shell, of which only the end is seen.
    fn copy(&mut self, list: &[Node], state: &State, guarded: bool) -> Ends {
        let mut inner = state.clone();
        inner.at_end = None;
        inner.at_failure = None;
        let ends = self.list(list, vec![inner], guarded);
        let ends = self.finish(ends).into_iter().map(|s| State {
            status: s.status,
            failed: s.failed,
            ran: s.ran,
            ..state.clone()
        });
        ends.collect()
    }

    fn node(&mut self, node: &Node, s: State, guarded: bool) -> Ends {
        let ends = match node {
            Node::And(a, b) | Node::Or(a, b) => {
                let and = matches!(node, Node::And(..));
                let failed = s.failed;
                let ends = self.node(a, s, true);
                let again = !and && repeats(a, b);
                return self.each(ends, false, |r, s| {
                    let mut out = Vec::new();
                    for (good, mut s) in s.ends() {
                        if good == and {
                            // The last try has the say.
                            s.failed &= !again || failed;
                            out.extend(r.node(b, s, guarded));
                        } else {
                            out.push(s);
                        }
                    }
                    out
                });
            }
            Node::Not(inner) => {
                let ends = self.node(inner, s, true);
                return self.each(ends, false, |_, s| {
                    let ends = s.ends().into_iter().map(|(good, s)| {
                        let status = Value::code(i64::from(good));
                        State {
                            pipes: vec![status.clone()],
                            ..s.with(status)
                        }
                    });
                    ends.collect()
                });
            }
            Node::Beside(inner) => return self.beside(inner, &s),
            // For `dash` this is `&` and `>log`.
            Node::Simple(_, words) if s.is_dash && words.iter().any(is_both) => {
                return self.beside(node, &s);
            }
            Node::Simple(number, words) => self.simple(*number, words, s, guarded),
            Node::Subshell(list) => self.copy(list, &s, guarded),
            Node::Group(list) => return self.list(list, vec![s], guarded),
            Node::If(arms, other) => {
                let (mut out, mut states) = (Vec::new(), vec![s]);
                for (cond, then) in arms {
                    let ends = self.list(cond, states, true);
                    states = Vec::new();
                    for s in ends {
                        if s.flow != Flow::On {
                            out.push(s);
                            continue;
                        }
                        for (good, s) in s.ends() {
                            match good {
                                true => out.extend(self.list(then, vec![s], guarded)),
                                false => states.push(s),
                            }
                        }
                    }
                }
                if other.is_empty() {
                    states = states.into_iter().map(|s| s.with(Value::code(0))).collect();
                }
                out.extend(self.list(other, states, guarded));
                return out;
            }
            Node::While(..) | Node::For(..) => {
                let loops = s.loops;
                let inner = State {
                    loops: loops + 1,
                    ..s
                };
                let mut ends = match node {
                    Node::While(cond, body, until) => {
                        self.repeat(cond, body, *until, inner, guarded)
                    }
                    Node::For(name, words, body) => {
                        let given = words.as_deref().unwrap_or_default();
                        let states = self.substituted(given, inner).into_iter();
                        let ends =
                            states.map(|(s, _)| self.for_each(name, words, body, s, guarded));
                        ends.flatten().collect()
                    }
                    _ => Vec::new(),
                };
                ends.iter_mut().for_each(|s| s.loops = loops);
                return ends;
            }
            Node::Case(of, all) => {
                let mut out = Vec::new();
                for (s, _) in self.substituted(std::slice::from_ref(of), s) {
                    let mut open = true;
                    for (patterns, list) in all {
                        let fits: Vec<_> = patterns.iter().map(|p| fits(of, p, &s)).collect();
                        let must = fits.contains(&Some(true));
                        if !open || !must && !fits.contains(&None) {
                            continue;
                        }
                        open &= !must;
                        let s = match list.is_empty() {
                            true => s.clone().with(Value::code(0)),
                            false => s.clone(),
                        };
                        out.extend(self.list(list, vec![s], guarded));
                    }
                    out.extend(open.then(|| s.with(Value::code(0))));
                }
                return out;
            }
            Node::Function(name, body) => {
                let mut s = s.with(Value::code(0));
                let known = self.functions.iter().position(|f| Rc::ptr_eq(f, body));
                let at = known.unwrap_or_else(|| {
                    self.functions.push(body.clone());
                    self.functions.len() - 1
                });
                s.functions.insert(name.clone(), at);
                return vec![s];
            }
            // Two subshells, and what is in them is no command.
            Node::Arith(_) if s.is_dash => vec![s.with(Value::Unknown)],
            Node::Test(_) if s.is_dash => vec![s.with(Value::Bad)],
            Node::Arith(text) => {
                let mut s = s;
                let status = match arithmetic(text, &mut s, 0) {
                    Value::Bad => Value::code(0),
                    Value::Known(n) => Value::code(i64::from(n.trim() == "0" || n.is_empty())),
                    Value::Unknown => Value::Unknown,
                };
                vec![s.with(status)]
            }
            Node::Test(words) => {
                let states = self.substituted(words, s).into_iter();
                let ends = states.map(|(s, _)| {
                    let status = tested(words, &s);
                    s.with(status)
                });
                ends.collect()
            }
            Node::Pipe(all) => self.pipe(all, &s, guarded),
        };
        let is_copy = matches!(node, Node::Subshell(_));
        let is_pipe = matches!(node, Node::Pipe(_));
        self.each(ends, false, |r, mut s| {
            if !is_pipe {
                s.pipes = vec![s.status.clone()];
            }
            r.failed(s, guarded, is_copy)
        })
    }

    /// `… &`
    fn beside(&mut self, node: &Node, s: &State) -> Ends {
        let alone = State {
            is_dash: false,
            ..s.clone()
        };
        let mut ends = self.copy(std::slice::from_ref(node), &alone, true);
        for end in &mut ends {
            // `$!`, and how that ended.
            let count = end.vars.keys().filter(|k| k.starts_with('!')).count();
            let name = format!("!{count}");
            let code = std::mem::replace(&mut end.status, Value::code(0));
            end.vars.insert(name.clone(), code);
            end.vars.insert("!".into(), Value::Known(name));
            end.is_dash = s.is_dash;
        }
        ends
    }

    /// What `set -e` and `trap … ERR` make of a failure.
    fn failed(&mut self, s: State, guarded: bool, is_copy: bool) -> Ends {
        if guarded || !s.strict && s.at_failure.is_none() {
            return vec![s];
        }
        let mut out = Vec::new();
        for (good, mut s) in s.ends() {
            if good {
                out.push(s);
                continue;
            }
            // `dash` knows no such trap.
            let trap = s.at_failure.clone().and_then(|t| self.list_of(&t));
            if let Some(list) = trap {
                let code = s.status.clone();
                let mut inner = s.clone();
                inner.at_failure = None;
                inner.before = Some(code.clone());
                let ends = self.list(&list, vec![inner], true).into_iter();
                out.extend(ends.filter(|s| s.flow == Flow::Exit));
            }
            // bash 3.2, the `sh` of macOS, goes on after `(…)`.
            if !s.strict || is_copy && cfg!(target_os = "macos") {
                out.push(s.clone());
            }
            if s.strict {
                s.flow = Flow::Exit;
                out.push(s);
            }
        }
        out
    }

    fn pipe(&mut self, all: &[Node], s: &State, guarded: bool) -> Ends {
        // With whether some part failed.
        let start = s.clone().with(Value::Unknown);
        let mut ways = vec![(start, Vec::new(), false)];
        for (i, node) in all.iter().enumerate() {
            let last = i + 1 == all.len();
            let mut next = BTreeSet::new();
            for (at, codes, bad) in ways {
                // What it reads is of a run that failed.
                let reads = at.failed && !s.failed && self.converts;
                let list = std::slice::from_ref(node);
                let ends = self.copy(list, &at, guarded);
                let converts = self.converter(node);
                if converts {
                    let before = all[..i].iter().map(numbers);
                    let before: BTreeSet<usize> = before.flatten().collect();
                    for ((path, _), site) in &mut self.sites {
                        site.converted |= path.last().is_some_and(|n| before.contains(n));
                    }
                }
                for end in ends {
                    for (good, mut end) in end.ends() {
                        if good && converts && reads {
                            continue;
                        }
                        let tells = end.failed != at.failed || end.ran != at.ran;
                        let mut codes = codes.clone();
                        codes.push(match tells {
                            true => end.status.clone(),
                            false => Value::Unknown,
                        });
                        if !last {
                            end.status = Value::Unknown;
                        }
                        next.insert((end, codes, bad || !good));
                    }
                }
            }
            if next.len() > MAX_STATES {
                return self.give_up("it has too many ways to its end");
            }
            ways = next.into_iter().collect();
        }
        let ways = ways.into_iter().map(|(mut s, codes, bad)| {
            let good = matches!(&s.status, Value::Known(n) if n == "0");
            if s.pipefail && bad && good {
                s.status = Value::Bad;
            }
            s.pipes = codes;
            s
        });
        ways.collect()
    }

    /// Whether this only turns the output of a runner into a results file, and
    /// fails if that says so.
    fn converter(&self, node: &Node) -> bool {
        let Node::Simple(_, words) = node else {
            return false;
        };
        let words = unwrapped(words);
        let name = words.first().map(|w| name_of(&w.text));
        let sets = |w: &Word| matches!(w.text.trim_start_matches('-'), "set-exit-code");
        name == Some("go-junit-report") && words.iter().any(sets)
    }

    fn repeat(&mut self, cond: &List, body: &List, until: bool, s: State, guarded: bool) -> Ends {
        let mut out = Vec::new();
        let start = s.clone();
        let mut seen = BTreeSet::new();
        let mut states = vec![(s, Value::code(0))];
        for round in 0.. {
            let mut next = Vec::new();
            for (s, last) in states {
                for s in self.list(cond, vec![s], true) {
                    if s.flow != Flow::On {
                        out.push(s);
                        continue;
                    }
                    for (good, s) in s.ends() {
                        if good == until {
                            out.push(s.with(last.clone()));
                            continue;
                        }
                        let ends = self.list(body, vec![s], guarded);
                        self.after_round(ends, &mut next, &mut out);
                    }
                }
            }
            states = Vec::new();
            for mut s in next {
                self.widen(round, &start, &mut s);
                if seen.insert(s.clone()) {
                    let last = s.status.clone();
                    states.push((s, last));
                }
            }
            if states.is_empty() || self.lost.is_some() {
                break;
            }
        }
        out
    }

    /// Of a loop that goes on, what it counts is not known.
    fn widen(&mut self, round: usize, start: &State, s: &mut State) {
        if round >= MAX_ROUNDS {
            s.vars.retain(|k, v| start.vars.get(k) == Some(v));
        }
        if round > 50 * MAX_ROUNDS {
            self.give_up("a loop in it has too many ways to its end");
        }
    }

    /// Sorts the ends of the body of a loop: those that go on, and the others.
    fn after_round(&mut self, ends: Ends, next: &mut Ends, out: &mut Ends) {
        for mut s in ends {
            match s.flow {
                Flow::On => next.push(s),
                Flow::Continue(n) if n <= 1 => {
                    s.flow = Flow::On;
                    next.push(s);
                }
                Flow::Break(n) if n <= 1 => {
                    s.flow = Flow::On;
                    out.push(s);
                }
                Flow::Continue(n) => {
                    s.flow = Flow::Continue(n - 1);
                    out.push(s);
                }
                Flow::Break(n) => {
                    s.flow = Flow::Break(n - 1);
                    out.push(s);
                }
                _ => out.push(s),
            }
        }
    }

    fn for_each(
        &mut self,
        name: &str,
        words: &Option<Vec<Word>>,
        body: &List,
        s: State,
        guarded: bool,
    ) -> Ends {
        let given = words.as_deref().unwrap_or_default();
        let is_text = |w: &Word| w.parts.iter().all(|p| matches!(p, Piece::Text(_)));
        let mut out = Vec::new();
        // `for d in api web`: each of them once.
        if words.is_some() && given.iter().all(is_text) && given.len() <= 30 {
            let mut states = vec![s.with(Value::code(0))];
            for w in given {
                let mut next = Vec::new();
                for mut s in states {
                    let value = match w.text.contains(['*', '?', '[']) {
                        true => Value::Unknown,
                        false => value_of(w, &s),
                    };
                    s.set(name, value);
                    let ends = self.list(body, vec![s], guarded);
                    self.after_round(ends, &mut next, &mut out);
                }
                states = self.each(next, false, |_, s| vec![s]);
            }
            out.extend(states);
            return out;
        }
        // Any number of times. A word in quotes is one, whatever it holds.
        let some = given.iter().any(|w| w.quoted || is_text(w));
        let mut s = s.with(Value::code(0));
        s.set(name, Value::Unknown);
        if !some {
            out.push(s.clone());
        }
        let (start, mut states) = (s.clone(), vec![s]);
        let mut seen = BTreeSet::new();
        for round in 0.. {
            let mut next = Vec::new();
            for s in states {
                let ends = self.list(body, vec![s], guarded);
                self.after_round(ends, &mut next, &mut out);
            }
            states = Vec::new();
            for mut s in next {
                s.set(name, Value::Unknown);
                self.widen(round, &start, &mut s);
                if seen.insert(s.clone()) {
                    out.push(s.clone());
                    states.push(s);
                }
            }
            if states.is_empty() || self.lost.is_some() {
                break;
            }
        }
        out
    }

    /// Runs what is in the `$(…)` of these words, where it is a run of tests,
    /// and says how the last one ended: an assignment ends so, and for
    /// anything else that is lost.
    fn substituted(&mut self, words: &[Word], s: State) -> Vec<(State, Option<Value>)> {
        let mut states = vec![(s, None)];
        for w in words {
            for p in &w.parts {
                if let Piece::Var(t, _) | Piece::Arith(t) = p
                    && t.contains(['(', '`'])
                    && names_runner(t).is_some()
                {
                    self.give_up("a runner is started within `${…}` or `$((…))`");
                }
                let Piece::Command(inner) = p else { continue };
                let runs = names_runner(inner).is_some();
                // What cannot be read in it is a text like any other.
                let list = runs.then(|| parse(inner, &mut 0).is_ok());
                let list = list.filter(|ok| *ok).and_then(|_| self.list_of(inner));
                let Some(list) = list else {
                    states.iter_mut().for_each(|s| s.1 = Some(Value::Unknown));
                    continue;
                };
                let mut next = Vec::new();
                for (s, _) in states {
                    let mut inner = s.clone();
                    // bash does not hand on `set -e`.
                    inner.strict = false;
                    let ends = self.copy(&list, &inner, false).into_iter();
                    next.extend(ends.map(|e| {
                        let code = e.status.clone();
                        let s = State {
                            status: s.status.clone(),
                            strict: s.strict,
                            ..e
                        };
                        (s, Some(code))
                    }));
                }
                states = next;
            }
        }
        states
    }

    fn simple(&mut self, number: usize, words: &[Word], s: State, guarded: bool) -> Ends {
        let states = self.substituted(words, s);
        let own: Vec<&Word> = words.iter().filter(|w| !w.redirects).collect();
        let sets = own.iter().take_while(|w| setting(w).is_some()).count();
        let mut out = Vec::new();
        for (mut s, code) in states {
            if sets == own.len() {
                for w in &own {
                    assign(w, &mut s);
                }
                s.status = code.unwrap_or(Value::code(0));
                out.push(s);
                continue;
            }
            let args = expanded(&own, &s);
            out.extend(self.command(number, args, words, s, guarded));
        }
        out
    }

    fn command(
        &mut self,
        number: usize,
        mut args: Vec<Word>,
        words: &[Word],
        mut s: State,
        guarded: bool,
    ) -> Ends {
        let ok = || Value::code(0);
        let sets = args.iter().take_while(|w| setting(w).is_some()).count();
        let mut is_function = true;
        let mut gone = false;
        let mut rest = &args[sets..];
        // What only says how it is started. `command -v` starts nothing.
        while let [first, next, ..] = rest
            && matches!(first.text.as_str(), "command" | "builtin" | "exec")
            && !next.text.starts_with('-')
        {
            is_function = false;
            gone |= first.text == "exec";
            rest = &rest[1..];
        }
        let cut = args.len() - rest.len();
        let settings: Vec<Word> = args.drain(..cut).take(sets).collect();
        let first = args[0].text.clone();
        if first == "exec" && args.len() == 1 {
            // Only `exec 3>&1`.
            return vec![s.with(ok())];
        }
        if gone {
            args.splice(..0, settings);
            let ends = self.command(number, args, words, s, true).into_iter();
            return ends
                .map(|s| State {
                    flow: Flow::Gone,
                    ..s
                })
                .collect();
        }
        if is_function && let Some(at) = s.functions.get(&first).copied() {
            return self.call(
                number,
                |r, mut s| {
                    let body = r.functions[at].clone();
                    let outer = std::mem::replace(&mut s.arguments, args[1..].to_vec());
                    let was_in = std::mem::replace(&mut s.in_function, true);
                    let mut ends = r.node(&body, s, guarded);
                    for s in &mut ends {
                        s.arguments.clone_from(&outer);
                        s.in_function = was_in;
                        if s.flow == Flow::Return {
                            s.flow = Flow::On;
                        }
                    }
                    ends
                },
                s,
            );
        }
        let second = args.get(1);
        // `exit $rc` without a value is `exit`.
        let value = |s: &State| {
            let value = second.map(|w| value_of(w, s));
            value.filter(|v| *v != Value::Known(String::new()))
        };
        match first.as_str() {
            "exit" => {
                let before = s.before.clone();
                s.status = value(&s).or(before).unwrap_or(s.status);
                s.flow = Flow::Exit;
                vec![s]
            }
            "return" => {
                let code = value(&s).unwrap_or(s.status.clone());
                // Outside of a function bash goes on, and dash ends.
                match s.in_function {
                    true => vec![State {
                        flow: Flow::Return,
                        ..s.with(code)
                    }],
                    false => vec![
                        s.clone().with(Value::Bad),
                        State {
                            flow: Flow::Exit,
                            ..s.with(code)
                        },
                    ],
                }
            }
            "break" | "continue" if s.loops > 0 => {
                let n = value(&s).and_then(|v| v.number()).unwrap_or(1).max(1) as usize;
                s.flow = match first == "break" {
                    true => Flow::Break(n),
                    false => Flow::Continue(n),
                };
                vec![s.with(ok())]
            }
            ":" | "true" | "echo" | "printf" | "break" | "continue" => vec![s.with(ok())],
            "false" => vec![s.with(Value::code(1))],
            "set" => {
                set(&args[1..], &mut s);
                vec![s.with(ok())]
            }
            "trap" => {
                let given: Vec<&Word> = args[1..].iter().filter(|w| w.text != "--").collect();
                let does = given.first().map(|w| w.text.clone());
                let does = does.filter(|t| !t.is_empty() && t != "-");
                for on in given.iter().skip(1).map(|w| w.text.to_uppercase()) {
                    match on.trim_start_matches("SIG") {
                        "EXIT" | "0" => s.at_end.clone_from(&does),
                        "ERR" => s.at_failure.clone_from(&does),
                        _ => {}
                    }
                }
                vec![s.with(ok())]
            }
            // `dash` takes this for a mistake.
            "test" | "[" if s.is_dash && args.iter().any(|w| w.text == "==") => {
                vec![s.with(Value::Bad)]
            }
            "test" | "[" => {
                let end = args.len() - usize::from(first == "[");
                let status = tested(args.get(1..end).unwrap_or_default(), &s);
                vec![s.with(status)]
            }
            "cd" | "pushd" | "popd" => {
                let away = s.dir.as_ref().and_then(|d| {
                    let mut place = self.scripts.place.at(d);
                    let known = second.filter(|w| first == "cd" && !w.text.contains(UNKNOWN));
                    place.go(known.map(|w| w.text.as_str()));
                    place.here()
                });
                let moved = State {
                    dir: away,
                    ..s.clone().with(ok())
                };
                vec![moved, s.with(Value::Bad)]
            }
            "export" | "local" | "declare" | "readonly" | "typeset" => {
                args[1..].iter().for_each(|w| assign(w, &mut s));
                vec![s.with(ok())]
            }
            "unset" => {
                let names = args[1..].iter().map(|w| w.text.as_str());
                names.for_each(|n| s.set(n, Value::Known(String::new())));
                vec![s.with(ok())]
            }
            "read" | "let" | "getopts" | "mapfile" | "readarray" | "shift" => {
                for w in &args[1..] {
                    let name = w.text.split(|c: char| !(c.is_alphanumeric() || c == '_'));
                    name.for_each(|n| s.set(n, Value::Unknown));
                }
                if first == "shift" {
                    s.arguments.drain(..s.arguments.len().min(1));
                }
                vec![s.with(Value::Unknown)]
            }
            "wait" => {
                let code = match second {
                    None => ok(),
                    Some(w) => s.vars.get(&w.text).cloned().unwrap_or(Value::Unknown),
                };
                vec![s.with(code)]
            }
            "eval" => {
                let text: Vec<&str> = args[1..].iter().map(|w| w.text.as_str()).collect();
                let text = text.join(" ");
                if text.contains(UNKNOWN) || text.contains(FAILURE) {
                    return self.give_up("`eval` runs a text in it that is not known");
                }
                self.call(
                    number,
                    |r, s| match r.list_of(&text) {
                        Some(list) => r.list(&list, vec![s], guarded),
                        None => Vec::new(),
                    },
                    s,
                )
            }
            _ => self.program(number, &settings, &args, words, s),
        }
    }

    /// Goes one text deeper.
    fn call(
        &mut self,
        number: usize,
        then: impl FnOnce(&mut Self, State) -> Ends,
        s: State,
    ) -> Ends {
        if self.calls.len() >= MAX_CALLS {
            return self.give_up("what it starts calls each other too often");
        }
        self.calls.push(number);
        let ends = then(self, s);
        self.calls.pop();
        ends
    }

    fn program(
        &mut self,
        number: usize,
        settings: &[Word],
        args: &[Word],
        words: &[Word],
        s: State,
    ) -> Ends {
        let bare = unwrapped(args);
        let Some(first) = bare.first().map(|w| name_of(&w.text)) else {
            return vec![s.with(Value::Unknown)];
        };
        if let Some((script, only_reads)) = in_shell(bare) {
            let from_document = || {
                let document = words.iter().rfind(|w| !w.document.is_empty())?;
                let has_file = bare[1..].iter().any(|w| !w.text.starts_with(['-', '+']));
                let given = bare[1..].iter().map(|w| w.text.as_str());
                let given: Vec<&str> = given.filter(|w| *w != "-s").collect();
                let text = text_of(&document.document, &s);
                (!has_file).then(|| format!("set {}\n{text}", given.join(" ")))
            };
            if only_reads {
                return vec![s.with(Value::Unknown)];
            }
            if let Some(script) = script.or_else(from_document) {
                let is_dash = match first {
                    "sh" => *SH_IS_DASH,
                    name => name == "dash",
                };
                return self.inner(number, &script, s.dir.clone(), is_dash, &s);
            }
        }
        let text: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        let key = |r: &Self| {
            let mut path = r.calls.clone();
            path.push(number);
            let given: Vec<&str> = settings
                .iter()
                .chain(args)
                .map(|w| w.text.as_str())
                .collect();
            (path, given.join(" "))
        };
        let key = key(self);
        let mut site = Site {
            by: None,
            text: text.join(" "),
            is_call: false,
            in_script: self.in_script > 0,
            converted: false,
        };
        let is_asked = self.asked.as_ref() == Some(&key);
        if let Some(call) = script_call(bare) {
            let scripts = self.scripts.find(&call, &key, s.dir.as_deref());
            if !scripts.is_empty() && !is_asked {
                site.is_call = true;
                self.sites.entry(key).or_insert(site);
                return self.run_scripts(number, scripts, s);
            }
        }
        let whole = [settings, args].concat();
        let plan = listing::part(&whole, &mut Place::new(None));
        let looks_up = args[0].text == "command"
            && matches!(args.get(1).map(|w| w.text.as_str()), Some("-v" | "-V"));
        let runs =
            (plan.other || !plan.scripts.is_empty()) && !(QUIET.contains(&first) || looks_up);
        if !runs {
            return vec![s.with(Value::Unknown)];
        }
        // `mvn clean`, `gradle --stop`: a goal that runs no test.
        const GOALS: &[&str] = &["verify", "install", "deploy", "package", "check", "build"];
        let tests = |w: &Word| w.text.to_lowercase().contains("test") || GOALS.contains(&&*w.text);
        site.by = runner_of(bare).filter(|by| !by.ignores_failures() || bare.iter().any(tests));
        let is_known = site.by.is_some();
        if self.converter(&Node::Simple(0, args.to_vec())) {
            self.converters.insert(key.clone());
        }
        self.sites.entry(key).or_insert(site);
        let mut good = s.with(Value::code(0));
        good.ran |= is_known || is_asked;
        let mut bad = good.clone().with(Value::Bad);
        bad.failed |= is_asked;
        vec![good, bad]
    }

    /// A shell that this one starts. It knows nothing of our variables.
    fn inner(
        &mut self,
        number: usize,
        text: &str,
        dir: Option<PathBuf>,
        is_dash: bool,
        s: &State,
    ) -> Ends {
        let start = State {
            is_dash,
            failed: s.failed,
            ran: s.ran,
            ..State::new(dir)
        };
        // It has its own `return`.
        let ends = self.call(number, |r, start| r.shell(text, start), start);
        let ends = ends.into_iter().map(|e| State {
            status: e.status,
            failed: e.failed,
            ran: e.ran,
            ..s.clone()
        });
        ends.collect()
    }

    /// One after another, until one fails.
    fn run_scripts(&mut self, number: usize, all: Vec<(PathBuf, String)>, s: State) -> Ends {
        self.in_script += 1;
        let mut out = Vec::new();
        let mut states = vec![s.with(Value::code(0))];
        for (i, (dir, text)) in all.into_iter().enumerate() {
            let dir = (!dir.as_os_str().is_empty()).then_some(dir);
            let ends = self.each(states, false, |r, s| {
                r.call(
                    number,
                    |r, s| r.inner(i, &text, dir.clone(), *SH_IS_DASH, &s),
                    s,
                )
            });
            states = Vec::new();
            for (good, s) in ends.into_iter().flat_map(State::ends) {
                match good {
                    true => states.push(s),
                    false => out.push(s),
                }
            }
        }
        self.in_script -= 1;
        out.extend(states);
        out
    }
}

/// The numbers of the simple commands in a part of a pipe.
fn numbers(node: &Node) -> Vec<usize> {
    let (mut out, mut left) = (Vec::new(), vec![node]);
    while let Some(node) = left.pop() {
        match node {
            Node::Simple(n, _) => out.push(*n),
            Node::And(a, b) | Node::Or(a, b) => left.extend([&**a, &**b]),
            Node::Not(a) | Node::Beside(a) => left.push(a),
            Node::Pipe(all) | Node::Subshell(all) | Node::Group(all) => left.extend(all),
            _ => {}
        }
    }
    out
}

/// Whether `b` runs again what failed in `a`, and nothing else: with the same
/// words and settings, but for an option that takes only what failed.
fn repeats(a: &Node, b: &Node) -> bool {
    let a = match a {
        Node::Or(_, last) => last,
        a => a,
    };
    let (Node::Simple(_, a), Node::Simple(_, b)) = (a, b) else {
        return false;
    };
    let of = |words: &[Word]| -> Vec<String> {
        let words = words.iter().map(|w| w.text.clone());
        words
            .filter(|w| !ONLY_FAILED.contains(&w.as_str()))
            .collect()
    };
    of(a) == of(b)
}

/// `&>log`
fn is_both(w: &Word) -> bool {
    w.redirects && w.text.starts_with("&>")
}

/// What `set` turns on and off.
fn set(args: &[Word], s: &mut State) {
    let mut args = args.iter().map(|w| w.text.as_str());
    while let Some(w) = args.next() {
        let on = w.starts_with('-');
        let Some(letters) = w.strip_prefix(['-', '+']).filter(|l| !l.starts_with('-')) else {
            break;
        };
        if letters.contains('e') {
            s.strict = on;
        }
        if letters.contains('o') {
            match args.next() {
                Some("errexit") => s.strict = on,
                Some("pipefail") => s.pipefail = on,
                _ => {}
            }
        }
    }
}

/// `rc=$?`
fn assign(w: &Word, s: &mut State) {
    let Some((name, _)) = setting(w) else { return };
    let mut value = w.clone();
    if let Some(Piece::Text(t)) = value.parts.first_mut() {
        *t = t.split_once('=').map_or(String::new(), |t| t.1.to_string());
    }
    let name = name.to_string();
    let value = value_of(&value, s);
    s.set(&name, value);
}

/// Stands for the code of a failure, in a text that another shell reads.
const FAILURE: &str = "\u{2}";

/// The words with what is known of their variables put in, as a shell does
/// before it looks at them. The rest is [`UNKNOWN`].
fn expanded(words: &[&Word], s: &State) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    for w in words {
        let whole = match &w.parts[..] {
            [Piece::Var(name, quoted)] => Some((name.as_str(), *quoted)),
            _ => None,
        };
        if let Some(("@" | "*", _)) = whole
            && !s.arguments.is_empty()
        {
            out.extend(s.arguments.iter().cloned());
            continue;
        }
        if w.parts.iter().all(|p| matches!(p, Piece::Text(_))) {
            out.push((*w).clone());
            continue;
        }
        let text = text_of(&w.parts, s);
        // `$PYTEST -q` is several words.
        if let Some((_, false)) = whole
            && text.contains(' ')
        {
            out.extend(text.split_whitespace().map(Word::new));
            continue;
        }
        // The value stays with its word, for what looks at that.
        out.push(Word {
            text,
            ..(*w).clone()
        });
    }
    out
}

fn text_of(parts: &[Piece], s: &State) -> String {
    let texts = parts.iter().map(|p| match p {
        Piece::Text(t) => t.clone(),
        p => match value_of_part(p, s) {
            Value::Known(t) => t,
            Value::Bad => FAILURE.into(),
            Value::Unknown => UNKNOWN.to_string(),
        },
    });
    texts.collect()
}

fn value_of(w: &Word, s: &State) -> Value {
    match &w.parts[..] {
        [] => Value::Known(String::new()),
        [one] => value_of_part(one, s),
        // `rc=` is cut off, and leaves an empty text.
        [Piece::Text(t), one] if t.is_empty() => value_of_part(one, s),
        parts => {
            let mut all = String::new();
            for p in parts {
                match value_of_part(p, s) {
                    Value::Known(t) => all.push_str(&t),
                    _ => return Value::Unknown,
                }
            }
            Value::Known(all)
        }
    }
}

fn of_word(text: &str) -> Value {
    match text {
        FAILURE => Value::Bad,
        t if t.contains(UNKNOWN) || t.contains(FAILURE) => Value::Unknown,
        t => Value::Known(t.to_string()),
    }
}

fn value_of_part(p: &Piece, s: &State) -> Value {
    match p {
        Piece::Text(t) => of_word(t),
        Piece::Var(name, _) => variable(name, s, 0),
        Piece::Command(_) => Value::Unknown,
        Piece::Arith(text) => arithmetic(text, &mut s.clone(), 0),
    }
}

/// `rc`, `?`, `rc:-0`, `PIPESTATUS[0]`
fn variable(text: &str, s: &State, depth: usize) -> Value {
    let end = text.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
    let (name, rest) = text.split_at(end.unwrap_or(text.len()));
    if text == "?" {
        return s.status.clone();
    }
    if text == "!" {
        return s.vars.get("!").cloned().unwrap_or(Value::Unknown);
    }
    if name == "PIPESTATUS" {
        let at = rest.trim_start_matches('[').trim_end_matches(']');
        let at = if at.is_empty() {
            Some(0)
        } else {
            at.parse().ok()
        };
        let code = at.and_then(|i: usize| s.pipes.get(i));
        return code.cloned().unwrap_or(Value::Unknown);
    }
    let known = match name.parse::<usize>() {
        Ok(i) => match i.checked_sub(1).and_then(|i| s.arguments.get(i)) {
            Some(w) => of_word(&w.text),
            None => Value::Unknown,
        },
        Err(_) => s.vars.get(name).cloned().unwrap_or(Value::Unknown),
    };
    if name.is_empty() {
        return Value::Unknown;
    }
    let or_else = |by: &str| {
        // `${rc:-$?}`
        let words = tokens(&format!("\"{by}\"")).unwrap_or_default();
        match &words[..] {
            [Token::Word(w)] if depth < 5 => match &w.parts[..] {
                [Piece::Var(name, _)] => variable(name, s, depth + 1),
                _ => value_of(w, s),
            },
            _ => Value::Unknown,
        }
    };
    let is_empty = known == Value::Known(String::new());
    match (rest, rest.trim_start_matches(':').chars().next()) {
        ("", _) => known,
        // What is not known may not be set.
        (_, Some('-' | '=' | '?')) if known == Value::Unknown => Value::Unknown,
        (_, Some('-' | '=')) if is_empty && rest.starts_with(':') => {
            or_else(&rest.trim_start_matches(':')[1..])
        }
        (_, Some('-' | '=' | '?')) => known,
        _ => Value::Unknown,
    }
}

/// The value of `$((…))`, as far as it is made of exit codes: a sum or an "or"
/// of them is bad if one is.
fn arithmetic(text: &str, s: &mut State, depth: usize) -> Value {
    let t = text.trim();
    if depth > 20 || t.len() > 1000 {
        return Value::Unknown;
    }
    let is_name = |t: &str| {
        t.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    if t.is_empty() {
        return Value::code(0);
    }
    if t == FAILURE {
        return Value::Bad;
    }
    if t.bytes().all(|b| b.is_ascii_digit()) {
        return t.parse().map_or(Value::Unknown, Value::code);
    }
    let number = |v: Value| match v {
        Value::Known(t) if t.trim().is_empty() => Value::code(0),
        Value::Known(t) => t.trim().parse().map_or(Value::Unknown, Value::code),
        v => v,
    };
    if is_name(t) {
        return number(s.vars.get(t).cloned().unwrap_or(Value::Unknown));
    }
    if let Some(name) = t.strip_prefix('$') {
        let inner = name.strip_prefix('{').and_then(|n| n.strip_suffix('}'));
        if inner.is_some() || name == "?" || is_name(name) {
            return number(variable(inner.unwrap_or(name), s, 0));
        }
    }
    // `rc=…`, `rc+=…`, `rc++`
    let name_end = t.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
    let (name, rest) = t.split_at(name_end.unwrap_or(0));
    let rest = rest.trim_start();
    if is_name(name) {
        let to = [("+=", "+"), ("|=", "|"), ("=", "")]
            .into_iter()
            .find_map(|(op, by)| {
                let value = rest.strip_prefix(op).filter(|v| !v.starts_with('='))?;
                Some(match by.is_empty() {
                    true => value.to_string(),
                    false => format!("{name} {by} ({value})"),
                })
            });
        let to = match rest {
            "++" => Some(format!("{name} + 1")),
            _ => to,
        };
        if let Some(to) = to {
            let value = arithmetic(&to, s, depth + 1);
            s.set(name, value.clone());
            // `rc++` is what it was before.
            return if rest == "++" { Value::Unknown } else { value };
        }
    }
    // The operators that are in no bracket, the weakest first.
    let mut level = 0usize;
    let outside: Vec<(usize, char)> = t
        .char_indices()
        .filter(|(_, c)| {
            level += usize::from(*c == '(');
            let is_outside = level == 0;
            level = level.saturating_sub(usize::from(*c == ')'));
            is_outside
        })
        .collect();
    let find = |op: &str| {
        let at = outside.iter().find(|(i, _)| t[*i..].starts_with(op));
        at.map(|(i, _)| (&t[..*i], &t[*i + op.len()..]))
    };
    let others = t.replace("$?", "");
    if others.contains(['?', '&', '-', '*', '/', '%', '^', '~', ','])
        || others.contains(">>")
        || others.contains("<<")
    {
        return Value::Unknown;
    }
    let bit = |b: Option<bool>| b.map_or(Value::Unknown, |b| Value::code(i64::from(b)));
    if let Some((a, b)) = find("||") {
        let both = [arithmetic(a, s, depth + 1), arithmetic(b, s, depth + 1)];
        return match both.each_ref().map(|v| v.number()) {
            _ if both.contains(&Value::Bad) => Value::code(1),
            [Some(a), Some(b)] => Value::code(i64::from(a != 0 || b != 0)),
            _ => Value::Unknown,
        };
    }
    const COMPARE: &[(&str, &str)] = &[
        ("==", "-eq"),
        ("!=", "-ne"),
        (">=", "-ge"),
        ("<=", "-le"),
        (">", "-gt"),
        ("<", "-lt"),
    ];
    for (op, name) in COMPARE {
        if let Some((a, b)) = find(op) {
            let (a, b) = (arithmetic(a, s, depth + 1), arithmetic(b, s, depth + 1));
            return bit(compared(&a, name, &b));
        }
    }
    for op in ["|", "+"] {
        if let Some((a, b)) = find(op) {
            let both = [arithmetic(a, s, depth + 1), arithmetic(b, s, depth + 1)];
            return match both.each_ref().map(|v| v.number()) {
                [Some(a), Some(b)] if op == "+" => Value::code(a.saturating_add(b)),
                [Some(a), Some(b)] => Value::code(a | b),
                _ if both.contains(&Value::Unknown) => Value::Unknown,
                _ => Value::Bad,
            };
        }
    }
    if let Some(inner) = t.strip_prefix('!') {
        return match arithmetic(inner, s, depth + 1) {
            Value::Bad => Value::code(0),
            v => v
                .number()
                .map_or(Value::Unknown, |n| Value::code(i64::from(n == 0))),
        };
    }
    match t.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        Some(inner) => arithmetic(inner, s, depth + 1),
        None => Value::Unknown,
    }
}

/// `a op b`, of numbers and texts.
fn compared(a: &Value, op: &str, b: &Value) -> Option<bool> {
    use std::cmp::Ordering;
    if let (Value::Known(x), "=" | "==" | "!=", Value::Known(y)) = (a, op, b) {
        return Some((x == y) == (op != "!="));
    }
    let is_text = |v: &Value| matches!(v, Value::Known(_)) && v.number().is_none();
    if matches!(op, "=" | "==" | "!=")
        && matches!((a, b), (Value::Bad, v) | (v, Value::Bad) if is_text(v))
    {
        return Some(op == "!=");
    }
    let order = match (a, b) {
        (Value::Bad, v) => {
            // From 1 to 255.
            match v.number()? {
                ..=0 => Ordering::Greater,
                256.. => Ordering::Less,
                1 if op == "-ge" => return Some(true),
                1 if op == "-lt" => return Some(false),
                _ => return None,
            }
        }
        (v, Value::Bad) if v.number()? <= 0 => Ordering::Less,
        _ => a.number()?.cmp(&b.number()?),
    };
    Some(match op {
        "=" | "==" | "-eq" => order == Ordering::Equal,
        "!=" | "-ne" => order != Ordering::Equal,
        "-gt" => order == Ordering::Greater,
        "-ge" => order != Ordering::Less,
        "-lt" => order == Ordering::Less,
        "-le" => order != Ordering::Greater,
        _ => return None,
    })
}

/// Whether a pattern of `case` is the one for this word, if that is known.
fn fits(of: &Word, pattern: &Word, s: &State) -> Option<bool> {
    let is_text = !pattern.text.contains(['*', '?', '[']) || pattern.quoted;
    match pattern.text.as_str() {
        "*" if !pattern.quoted => Some(true),
        _ if is_text => compared(&value_of(of, s), "=", &value_of(pattern, s)),
        _ => None,
    }
}

/// The exit code of `[ … ]`.
fn tested(words: &[Word], s: &State) -> Value {
    let (not, words) = match words {
        [w, rest @ ..] if w.text == "!" && !rest.is_empty() => (true, rest),
        _ => (false, words),
    };
    let value = |w: &Word| value_of(w, s);
    let is_empty = |v: Value| match v {
        Value::Known(t) => Some(t.is_empty()),
        Value::Bad => Some(false),
        Value::Unknown => None,
    };
    let is_true = match words {
        [] => Some(false),
        [w] => is_empty(value(w)).map(|e| !e),
        [op, w] if op.text == "-n" => is_empty(value(w)).map(|e| !e),
        [op, w] if op.text == "-z" => is_empty(value(w)),
        // A pattern of `[[` is no text.
        [_, _, w] if !w.quoted && w.text.contains(['*', '[']) && w.parts.len() == 1 => {
            match &w.parts[0] {
                Piece::Var(..) => compared(&value(&words[0]), &words[1].text, &value(w)),
                _ => None,
            }
        }
        [a, op, b] => compared(&value(a), &op.text, &value(b)),
        _ => None,
    };
    match is_true {
        Some(t) => Value::code(i64::from(t == not)),
        None => Value::Unknown,
    }
}
