//! Files of Node's test runner of which not every test was reported.
//!
//! Each file is a process of its own there. One that ends itself with
//! `process.exit(0)` counts as passed: what it did not report yet is lost, a
//! failure too. If it had reported nothing, the file is listed by its name as
//! one test; else there is no trace of the rest.
//!
//! The rule: **a test that the source declares under no condition, in a file
//! that surely ran, is in the list. If it is not, the run does not count.**
//!
//! - A file surely ran if it is listed by its name, or if a test of it is, by a
//!   title that no other file has (or that is listed as often as it is there).
//! - A test is declared under no condition if it stands in the file itself or in
//!   a `describe` that does, by a title that can be read, with no option that
//!   may skip it.
//! - Where the list may leave tests out (a pattern, `--test-only`, `| tail`), or
//!   one of the two is not certain, the report only says so.

use crate::exit_path::Started;
use crate::language::Language;
use crate::run_outcome::{By, some_of};
use crate::walk::{Visit, preorder};
use crate::zero_tests::{NODE_FILE, NODE_IMPORT, OWN_NAME, takes_node_tests};
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use tree_sitter::Node;

/// What Node's reporters list.
#[derive(Debug, Clone, Default)]
pub(crate) struct Listing {
    /// How often each title is there, by its [`key`].
    titles: HashMap<String, usize>,
    /// The files that are listed as a test, and how often.
    files: BTreeMap<String, usize>,
    /// How many sums there are.
    sums: usize,
    /// Something ran within the point that comes next.
    inner: bool,
    /// Some of the output was not read.
    pub is_part: bool,
    /// It is that of results files, which no filter cuts.
    pub is_file: bool,
}

/// What each reporter makes of a title is the same in its letters and digits,
/// but for JUnit's `&quot;`, which Node may write as `&amp;quot;`.
fn key(title: &str) -> String {
    static ENTITY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"&(?:amp;)*#?\w+;").expect("a pattern"));
    let title = ENTITY.replace_all(title, "");
    title.chars().filter(|c| c.is_alphanumeric()).collect()
}

impl Listing {
    /// A test may have printed something before the point, on the same line.
    pub(crate) fn read(&mut self, raw: &str) {
        static POINT: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(concat!(
                r"[✔✖﹣⚠] (?P<spec>.+) \(\d+(?:\.\d+)?ms\)(?: # .*)?$",
                r"|\bok \d+ - (?P<tap>.+?)(?P<skip> # (?:SKIP|TODO)\b.*)?$",
                r#"|<test(?:case|(?P<suite>suite)) name="(?P<junit>[^"]+)""#,
            ))
            .expect("a pattern")
        });
        static SUM: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?:#|ℹ|<!--) pass +\d+(?: -->)?$").expect("a pattern"));
        let raw = raw.trim_end();
        let Some(c) = POINT.captures(raw) else {
            self.sums += usize::from(raw.contains("pass ") && SUM.is_match(raw));
            return;
        };
        let junit = c.name("junit");
        let title = c.name("spec").or(c.name("tap")).or(junit);
        let title = title.map_or("", |m| m.as_str());
        *self.titles.entry(key(title)).or_default() += 1;
        // `web:test: ✔ a.test.js`, and a tab in JUnit.
        let before = &raw[..c.get(0).map_or(0, |m| m.start())];
        let indent = before.len() - before.trim_end().len();
        let is_inner = indent > usize::from(junit.is_some() || indent < before.len());
        // In JUnit, what is within a point comes behind it.
        if is_inner {
            self.inner |= junit.is_none() && c.name("skip").is_none();
        } else if !std::mem::take(&mut self.inner)
            && c.name("suite").is_none()
            && NODE_FILE.is_match(title)
        {
            *self.files.entry(title.replace('\\', "/")).or_default() += 1;
        }
    }

    fn count(&self, title: &str) -> usize {
        self.titles.get(&key(title)).copied().unwrap_or(0)
    }
}

/// What the lists say of the tests that did not run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Unlisted {
    /// Tests that surely ran and are not in the list, in words for a report.
    pub missing: Option<String>,
    /// What is not certain.
    pub limits: Vec<String>,
    /// Node ran, and there is no list of it on the console.
    pub has_no_list: bool,
}

/// The tests that a file declares.
#[derive(Default)]
struct Declared {
    /// Those under no condition: their titles, as they are written.
    certain: Vec<String>,
    /// There are others that may have run.
    others: bool,
    /// A test can have the name of the file.
    names_itself: bool,
}

/// Whether a command asks for a reporter that may list less, or has words that
/// are not known: `node --test $ARGS`.
fn is_open(text: &str) -> bool {
    let words = text.split_whitespace();
    let words: Vec<&str> = words.map(|w| w.trim_matches(['\'', '"'])).collect();
    let asked = words.iter().enumerate().filter_map(|(i, w)| match *w {
        "--test-reporter" => words.get(i + 1).copied(),
        w => w.strip_prefix("--test-reporter="),
    });
    let mut asked = asked.peekable();
    let is_other = asked.peek().is_some() && !asked.any(|r| matches!(r, "spec" | "tap" | "junit"));
    let mut given = words.iter().skip_while(|w| **w != "--test");
    is_other || given.any(|w| w.starts_with('$'))
}

/// How many titles are looked for in all files, to tell whose they are.
const MAX_TITLES: usize = 2000;

/// Compares what is listed with the source below `root`. `texts` are the
/// command and the scripts that it starts.
pub(crate) fn unlisted(
    root: &Path,
    texts: &[&str],
    started: &Started,
    listed: &Listing,
) -> Unlisted {
    let mut out = Unlisted::default();
    let nodes = || started.runs.iter().filter(|r| r.by == By::Tap);
    let is_test = |t: &&str| {
        t.split_whitespace()
            .any(|w| w.trim_matches('\'') == "--test")
    };
    let runs = nodes().map(|r| r.text.as_str());
    let runs: Vec<&str> = texts.iter().copied().chain(runs).filter(is_test).collect();
    if listed.sums == 0 {
        out.has_no_list = !runs.is_empty();
        return out;
    }
    let files = Files::below(root);
    // Those that are listed by their names, of which nothing was reported.
    let mut gaps: BTreeMap<&Path, Vec<&str>> = BTreeMap::new();
    let mut doubtful: Vec<String> = Vec::new();
    let mut by_name: HashSet<&Path> = HashSet::new();
    for name in listed.files.keys() {
        let mut found = files.named(root, name);
        let lists_all = |d: &Declared| !d.certain.is_empty() && !d.lacks(listed);
        by_name.extend(&found);
        // Of several of one name, it is none that is listed as a whole.
        if found.len() > 1 {
            found.retain(|f| !lists_all(&files.declared[*f]));
        }
        let is_gap = |f: &&Path| {
            let d = &files.declared[*f];
            !d.certain.is_empty() && !(d.names_itself && lists_all(d))
        };
        if !found.is_empty() && found.iter().all(is_gap) {
            for f in found {
                gaps.insert(f, files.declared[f].titles());
            }
        } else if found.iter().any(|f| files.declared[*f].has_any()) {
            doubtful.push(name.clone());
        }
    }
    // Those of which a part is listed.
    if !listed.is_part {
        let (part, open) = files.partly(root, listed, &by_name);
        gaps.extend(part);
        doubtful.extend(open.iter().map(|f| slashed(f)));
    }
    let shown = |(file, titles): (&&Path, &Vec<&str>)| {
        let quoted: Vec<String> = titles.iter().map(|t| format!("\"{t}\"")).collect();
        let text = format!("`{}` ({})", slashed(file), some_of(&quoted));
        crate::term::sanitize(&crate::exec::redact_secrets(&text))
    };
    let named: Vec<String> = gaps.iter().map(shown).collect();
    const LEAVES_OUT: &[&str] = &["--test-name-pattern", "--test-skip-pattern", "--test-only"];
    let leaves_out = |t: &&str| LEAVES_OUT.iter().any(|o| t.contains(o));
    let may_leave_out = runs.is_empty()
        || texts.iter().chain(&runs).any(leaves_out)
        || runs.iter().any(|t| is_open(t))
        || !listed.is_file && nodes().any(|r| r.is_cut || !r.is_shown());
    if !named.is_empty() && may_leave_out {
        out.limits.push(format!(
            "Node's runner does not list each test of {}. That is so with a pattern, `--test-only` or a filter behind it, and also if the file ended its process itself (`process.exit(0)`), and then a failure in it is not seen.",
            some_of(&named)
        ));
    } else if !named.is_empty() {
        out.missing = Some(some_of(&named));
    }
    if !doubtful.is_empty() {
        doubtful.sort();
        doubtful.dedup();
        out.limits.push(format!(
            "Node's runner does not list each test that is in {}. It is not certain that they had to run there; if the file ended its process itself (`process.exit(0)`), a failure in it is not seen.",
            crate::term::sanitize(&some_of(&doubtful))
        ));
    }
    out
}

fn slashed(file: &Path) -> String {
    file.to_string_lossy().replace('\\', "/")
}

impl Declared {
    fn titles(&self) -> Vec<&str> {
        self.certain.iter().map(String::as_str).collect()
    }

    /// Whether one of these tests is not in the list at all.
    fn lacks(&self, listed: &Listing) -> bool {
        self.certain.iter().any(|t| listed.count(t) == 0)
    }

    fn has_any(&self) -> bool {
        self.others || !self.certain.is_empty()
    }

    fn of(file: &Path, source: &str) -> Self {
        let mut all = Self::default();
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let named = |q: char| source.contains(&format!("{name}{q}"));
        all.names_itself = OWN_NAME.is_match(source) || ['\'', '"', '`'].into_iter().any(named);
        let tree = Language::from_path(file)
            .and_then(|language| crate::analyzer::parse_guarded(language, source).ok());
        let Some(tree) = tree else {
            all.others = true;
            return all;
        };
        let names = Names::of(tree.root_node(), source);
        let mut read: HashSet<usize> = HashSet::new();
        let mut blocks = vec![tree.root_node()];
        while let Some(block) = blocks.pop() {
            let mut w = block.walk();
            for s in block.named_children(&mut w) {
                if s.kind() == "return_statement" || may_leave(s, source) {
                    break;
                }
                let mut call = s;
                for outer in ["expression_statement", "await_expression"] {
                    if call.kind() == outer {
                        call = call.named_child(0).unwrap_or(call);
                    }
                }
                if call.kind() != "call_expression" {
                    continue;
                }
                match names.declares(call, source) {
                    Some(Declares::Test(title)) => {
                        all.certain.push(title);
                        read.insert(call.id());
                    }
                    Some(Declares::Suite(body)) => {
                        blocks.extend(body);
                        read.insert(call.id());
                    }
                    _ => {}
                }
            }
        }
        preorder(tree.root_node(), |n, _| {
            if n.kind() == "call_expression" && !read.contains(&n.id()) {
                match names.declares(n, source) {
                    Some(Declares::Skipped) => return Visit::Skip,
                    Some(_) => all.others = true,
                    None => {}
                }
            }
            Visit::Descend
        });
        // By a helper of the project.
        all.others |= names.0.is_empty();
        all
    }
}

/// Whether what is behind a statement may never run: `if (!db) return;`,
/// `db || process.exit(0);`.
fn may_leave(s: Node<'_>, source: &str) -> bool {
    static LEAVES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(?:return|exit|throw)\b").expect("a pattern"));
    let inner = s
        .named_child(0)
        .filter(|_| s.kind() == "expression_statement");
    let kind = inner.unwrap_or(s).kind().split('_').next();
    let kinds = " if try switch for while do labeled binary ternary ";
    kind.is_some_and(|k| kinds.contains(&format!(" {k} ")))
        && LEAVES.is_match(crate::analyzer::node_text(s, source))
}

enum Declares<'t> {
    Test(String),
    /// With what is in it.
    Suite(Option<Node<'t>>),
    Skipped,
    /// One that may not run, or has no title that can be read.
    Other,
}

/// What a file calls that which it takes from `node:test`, and whether that is
/// a suite.
struct Names(HashMap<String, bool>);

/// What `node:test` has besides tests.
const OTHER: &str = " type mock before after beforeEach afterEach run assert snapshot ";

fn is_suite(name: &str) -> bool {
    matches!(name, "describe" | "suite")
}

impl Names {
    fn of(root: Node<'_>, source: &str) -> Self {
        let mut names = HashMap::new();
        let mut w = root.walk();
        for s in root.named_children(&mut w) {
            let text = match s.kind() {
                "import_statement" | "lexical_declaration" | "variable_declaration" => {
                    crate::analyzer::node_text(s, source)
                }
                _ => continue,
            };
            let imports = NODE_IMPORT.captures_iter(text);
            for c in imports.filter(|c| &c[3] == "node:test") {
                let taken = c.get(1).or(c.get(2)).map_or("", |m| m.as_str());
                for one in taken.split([',', '{', '}']) {
                    let mut words = one.split([' ', ':', '\n', '\t']).filter(|w| !w.is_empty());
                    let Some(first) = words.next() else { continue };
                    if !OTHER.contains(&format!(" {first} ")) {
                        let own = words.next_back().unwrap_or(first);
                        names.insert(own.to_string(), is_suite(first));
                    }
                }
            }
        }
        Self(names)
    }

    /// What a call declares, if it is one of a function of `node:test`.
    fn declares<'t>(&self, call: Node<'t>, source: &str) -> Option<Declares<'t>> {
        let text = |n: Node<'_>| crate::analyzer::node_text(n, source).to_string();
        let f = call.child_by_field_name("function")?;
        let suite = match f.kind() {
            "identifier" => *self.0.get(&text(f))?,
            "member_expression" => {
                let of = f.child_by_field_name("object")?;
                let of = *self.0.get(&text(of).replace(".default", ""))?;
                match text(f.child_by_field_name("property")?).as_str() {
                    "test" | "it" => false,
                    name if is_suite(name) => true,
                    "only" => of,
                    "skip" | "todo" => return Some(Declares::Skipped),
                    _ => return None,
                }
            }
            _ => return None,
        };
        let args = call.child_by_field_name("arguments")?;
        let mut w = args.walk();
        let args: Vec<Node<'t>> = args.named_children(&mut w).collect();
        let args: Vec<Node<'t>> = args.into_iter().filter(|a| a.kind() != "comment").collect();
        let (title, body) = match &args[..] {
            [title, body] => (*title, *body),
            [title, options, body] if options.kind() == "object" => {
                match self.may_skip(*options, source) {
                    None => (*title, *body),
                    Some(true) => return Some(Declares::Skipped),
                    Some(false) => return Some(Declares::Other),
                }
            }
            _ => return Some(Declares::Other),
        };
        let is_function = matches!(
            body.kind(),
            "arrow_function" | "function_expression" | "function"
        );
        if suite && is_function {
            let block = body.child_by_field_name("body");
            return Some(Declares::Suite(
                block.filter(|b| b.kind() == "statement_block"),
            ));
        }
        let title = (!suite && body.kind() != "object").then_some(title);
        let title = title.and_then(|t| match t.kind() {
            "string" => Some(text(t)),
            "template_string" => Some(text(t)).filter(|t| !t.contains("${")),
            _ => None,
        });
        // `\n`, `\u00e9`
        let has_escape = |t: &String| {
            let mut after = t.split('\\').skip(1);
            after.any(|t| t.starts_with(|c: char| c.is_alphanumeric() || c == '\n'))
        };
        let title = title.filter(|t| t.len() < 500 && !has_escape(t) && !key(t).is_empty());
        Some(title.map_or(Declares::Other, |t| {
            Declares::Test(t[1..t.len() - 1].to_string())
        }))
    }

    /// Whether options skip a test: surely, perhaps, or (`None`) not at all.
    fn may_skip(&self, options: Node<'_>, source: &str) -> Option<bool> {
        let mut w = options.walk();
        let mut found = None;
        for pair in options.named_children(&mut w) {
            let text = |f| {
                pair.child_by_field_name(f)
                    .map(|n| crate::analyzer::node_text(n, source))
            };
            match (pair.kind(), text("key"), text("value")) {
                ("comment", ..) | (_, Some("skip" | "todo"), Some("false")) => {}
                (_, Some("skip" | "todo"), Some(v)) => {
                    return Some(v == "true" || v.starts_with(['\'', '"', '`']));
                }
                ("pair", Some(key), _) if !key.starts_with('[') => {}
                _ => found = Some(false),
            }
        }
        found
    }
}

/// The scripts of a project, and the tests of those that use Node's runner.
struct Files {
    all: Vec<PathBuf>,
    declared: BTreeMap<PathBuf, Declared>,
    by_name: HashMap<String, Vec<PathBuf>>,
}

impl Files {
    fn below(root: &Path) -> Self {
        let mut all = crate::artifact::project_files(root).unwrap_or_default();
        all.retain(|f| f.to_str().is_some_and(|f| NODE_FILE.is_match(f)));
        let mut declared = BTreeMap::new();
        let mut by_name: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for f in &all {
            let at = root.join(f);
            let source = crate::analyzer::read_source_lossy(&at).unwrap_or_default();
            if takes_node_tests(&at, &source, 0) {
                declared.insert(f.clone(), Declared::of(f, &source));
                let last = f.file_name().unwrap_or_default().to_string_lossy();
                let same = by_name.entry(last.into_owned()).or_default();
                same.push(f.clone());
            }
        }
        Self {
            all,
            declared,
            by_name,
        }
    }

    /// The files that a name in the list can be of, which may be told from a
    /// directory below `root`.
    fn named(&self, root: &Path, name: &str) -> Vec<&Path> {
        let path = Path::new(name);
        let path = path.strip_prefix(root).unwrap_or(path);
        if let Some((known, _)) = self.declared.get_key_value(path) {
            return vec![known.as_path()];
        }
        if root.join(path).is_file() {
            return Vec::new();
        }
        let last = name.rsplit('/').next().unwrap_or(name);
        let same = self.by_name.get(last).into_iter().flatten();
        let same = same.filter(|f| f.ends_with(path)).take(100);
        same.map(PathBuf::as_path).collect()
    }

    /// The files, but for those in `without`, of which some tests are listed
    /// and others not as often as they are there: those that surely ran, with
    /// these tests, and the others.
    fn partly<'a>(
        &'a self,
        root: &Path,
        listed: &Listing,
        without: &HashSet<&Path>,
    ) -> (Vec<(&'a Path, Vec<&'a str>)>, Vec<&'a Path>) {
        let of = |files: &[&'a Path]| {
            let mut all: HashMap<String, usize> = HashMap::new();
            for title in files.iter().flat_map(|f| &self.declared[*f].certain) {
                *all.entry(key(title)).or_default() += 1;
            }
            all
        };
        let is_short = |t: &str, all: &HashMap<String, usize>| {
            listed.count(t) < all.get(&key(t)).copied().unwrap_or(0)
        };
        let mut files: Vec<&Path> = self.declared.keys().map(PathBuf::as_path).collect();
        files.retain(|f| !without.contains(f));
        let all = of(&files);
        files.retain(|f| {
            let titles = &self.declared[*f].certain;
            titles.iter().any(|t| is_short(t, &all)) && titles.iter().any(|t| listed.count(t) > 0)
        });
        // Whose title is it?
        let anchors = files.iter().flat_map(|f| &self.declared[*f].certain);
        let anchors =
            anchors.filter(|t| listed.count(t) > 0 && !t.contains(['\\', '\'', '"', '`']));
        let anchors: HashSet<&str> = anchors.take(MAX_TITLES).map(String::as_str).collect();
        let there = self.occurrences(root, &anchors);
        let surely = |f: &&Path| {
            self.declared[*f].certain.iter().any(|t| {
                let n = there.get(t.as_str()).copied().unwrap_or(0);
                n == 1 && listed.count(t) > 0 || n > 1 && listed.count(t) >= n * listed.sums
            })
        };
        let (sure, mut open): (Vec<&Path>, Vec<&Path>) = files.into_iter().partition(surely);
        open.retain(|f| self.declared[*f].lacks(listed));
        let all = of(&sure);
        let gap = |f: &&'a Path| {
            let mut titles = self.declared[*f].titles();
            titles.retain(|t| is_short(t, &all));
            (!titles.is_empty()).then_some((*f, titles))
        };
        (sure.iter().filter_map(gap).collect(), open)
    }

    /// How often each of these stands in quotes in all scripts.
    fn occurrences<'t>(&self, root: &Path, titles: &HashSet<&'t str>) -> HashMap<&'t str, usize> {
        let mut there = HashMap::new();
        for f in self.all.iter().filter(|_| !titles.is_empty()) {
            let source = crate::analyzer::read_source_lossy(&root.join(f)).unwrap_or_default();
            for quote in ['\'', '"', '`'] {
                // An apostrophe in a comment shifts the pairs: each piece counts.
                for piece in source.split(quote) {
                    if let Some(title) = titles.get(piece) {
                        *there.entry(*title).or_default() += 1;
                    }
                }
            }
        }
        there
    }
}
