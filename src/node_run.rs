//! Files of Node's test runner that ended themselves before a test reported.
//!
//! Each file is a process of its own there. One that ends itself with
//! `process.exit(0)` counts as passed: what it did not report yet is lost, a
//! failure too. If it had reported nothing, it is listed by its name, as one
//! test.
//!
//! The rule: **a file that is listed by its name has reported no test. If it
//! declares one under no condition, the run does not count.** Such a test stands
//! in the file itself or in a `describe` that does, with no option that may skip
//! it. A pattern and `--test-only` leave files behind that look the same: with
//! them nothing is asked.
//!
//! Of a file that ended later, only a test that is mapped is missed: see
//! `observed_match::skips`.

use crate::analyzer::node_text;
use crate::exit_path::Started;
use crate::language::Language;
use crate::run_outcome::some_of;
use crate::walk::{Visit, preorder};
use crate::zero_tests::{NODE_IMPORT, NodeFiles, OWN_NAME};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use tree_sitter::Node;

/// The options that leave out tests. A shard leaves out whole files.
pub(crate) const LEAVES: [&str; 4] = [
    "--test-name-pattern",
    "--test-skip-pattern",
    "--test-only",
    "--test-shard",
];

/// Whether one of these commands leaves out tests of the files that it runs, or
/// a file with options for Node does. A comment does not.
fn picks(root: &Path, texts: &[&str]) -> bool {
    let is_one = |l: &str| {
        let is = |o: &&str| l.contains(*o) || l.contains(&o.replace("--", "\""));
        !l.trim_start().starts_with(['#', ';']) && LEAVES[..3].iter().any(is)
    };
    let read = |f| std::fs::read_to_string(root.join(f)).unwrap_or_default();
    let read = [".npmrc", "node.config.json"].map(read);
    let texts = texts.iter().copied().chain(read.iter().map(String::as_str));
    texts.flat_map(str::lines).any(is_one)
}

/// The command, the scripts that it starts, and what these run.
pub(crate) fn all_texts<'a>(texts: &[&'a str], started: &'a Started) -> Vec<&'a str> {
    let runs = started.runs.iter().map(|r| r.text.as_str());
    texts.iter().copied().chain(runs).collect()
}

/// Whether a command starts Node's runner.
pub(crate) fn is_run(text: &str) -> bool {
    let mut words = text.split([' ', '\n']);
    words.any(|w| w.trim_matches('\'') == "--test")
}

/// Whether a command asks for a reporter that may list files in another way, or
/// has words that are not known: `node --test $ARGS`.
fn is_open(text: &str) -> bool {
    let words = text
        .split([' ', '\n', '='])
        .map(|w| w.trim_matches(['\'', '"']));
    let words: Vec<&str> = words.filter(|w| !w.is_empty()).collect();
    let mut asked = words.windows(2).filter(|w| w[0] == "--test-reporter");
    let is_other =
        asked.clone().next().is_some() && !asked.any(|w| matches!(w[1], "spec" | "tap" | "junit"));
    let mut given = words.iter().skip_while(|w| **w != "--test");
    is_other || given.any(|w| w.starts_with('$'))
}

/// The files among `names`, which the runner lists as a test each, that declare
/// a test which had to run, in words for a report.
pub(crate) fn ended(root: &Path, texts: &[&str], names: &BTreeSet<String>) -> Option<String> {
    let mut runs = texts.iter().filter(|t| is_run(t)).peekable();
    if names.is_empty() || runs.peek().is_none() || picks(root, texts) || runs.any(|t| is_open(t)) {
        return None;
    }
    let mut files = NodeFiles::new(Some(root));
    let mut found: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    for name in names.iter().map(|n| n.replace('\\', "/")) {
        // A title can be the name of a file as well: it is that of one if the
        // runner can have started where this leads to it.
        let starts = |f: &PathBuf| {
            let dir = f.ancestors().nth(Path::new(&name).components().count());
            let dir = dir.unwrap_or(root);
            let below = dir.strip_prefix(root).unwrap_or(dir).to_string_lossy();
            let goes = |t: &&str| t.contains("cd ") && !below.is_empty() && t.contains(&*below);
            *f == root.join(&name) || dir.join("package.json").is_file() || texts.iter().any(goes)
        };
        let at = files.find(root, &name).into_iter();
        let at = at.filter(|f| f.starts_with(root) && !name.contains("..") && starts(f));
        let tests: Vec<_> = at.map(|f| (certain(&f), f)).collect();
        if tests.iter().all(|(titles, _)| !titles.is_empty()) {
            found.extend(tests.into_iter().map(|(titles, f)| (f, titles)));
        }
    }
    let shown = |(file, titles): (&PathBuf, &Vec<String>)| {
        let file = file.strip_prefix(root).unwrap_or(file).to_string_lossy();
        let text = format!("`{}` ({})", file.replace('\\', "/"), some_of(titles));
        crate::term::sanitize(&crate::exec::redact_secrets(&text))
    };
    let named: Vec<String> = found.iter().map(shown).collect();
    (!named.is_empty()).then(|| some_of(&named))
}

/// A call that declares a test, or a suite.
struct Call<'t> {
    suite: bool,
    title: Node<'t>,
    options: Option<Node<'t>>,
    body: Node<'t>,
}

/// The titles of the tests that a file declares under no condition, as they are
/// written. None if a test of it can have the name of the file.
fn certain(file: &Path) -> Vec<String> {
    let mut all = Vec::new();
    let source = crate::analyzer::read_source_lossy(file).unwrap_or_default();
    let tree = Language::from_path(file)
        .and_then(|language| crate::analyzer::parse_guarded(language, &source).ok());
    let Some(tree) = tree else { return all };
    let names = names_of(tree.root_node(), &source);
    let last = file.file_name().unwrap_or_default().to_string_lossy();
    let asks_for_it = OWN_NAME.is_match(&source);
    let mut is_named = false;
    preorder(tree.root_node(), |n, _| {
        if let Some(call) = read_call(n, &names, &source) {
            let title = node_text(call.title, &source);
            is_named |= match call.title.kind() == "string" {
                true => title.trim_matches(['\'', '"']).ends_with(&*last),
                false => asks_for_it || title.contains(&*last),
            };
        }
        Visit::Descend
    });
    let mut blocks = vec![tree.root_node()];
    while let Some(block) = blocks.pop().filter(|_| !is_named) {
        let mut w = block.walk();
        for s in block.named_children(&mut w) {
            if s.kind() == "return_statement" || may_leave(s, &source) {
                break;
            }
            let mut call = s;
            for outer in ["expression_statement", "await_expression"] {
                if call.kind() == outer {
                    call = call.named_child(0).unwrap_or(call);
                }
            }
            match read_call(call, &names, &source) {
                Some(c) if c.options.is_some_and(|o| may_skip(o, &source)) => {}
                Some(c) if c.suite => {
                    let body = c.body.child_by_field_name("body");
                    blocks.extend(body.filter(|b| b.kind() == "statement_block"));
                }
                Some(c) => all.push(node_text(c.title, &source).to_string()),
                None => {}
            }
        }
    }
    all
}

/// Whether what is behind a statement may never run: `if (!db) return;`,
/// `db || process.exit(0);`.
fn may_leave(s: Node<'_>, source: &str) -> bool {
    static LEAVES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(?:return|exit|throw)\b").expect("a pattern"));
    let is_bare = s.kind() == "expression_statement";
    let inner = s.named_child(0).filter(|_| is_bare).unwrap_or(s);
    let kind = inner.kind().split('_').next();
    let kinds = " if try switch for while do labeled binary ternary ";
    kind.is_some_and(|k| kinds.contains(&format!(" {k} "))) && LEAVES.is_match(node_text(s, source))
}

/// What a file calls that which it takes from `node:test`, and whether that is
/// a suite.
fn names_of(root: Node<'_>, source: &str) -> HashMap<String, bool> {
    let mut names = HashMap::new();
    let mut w = root.walk();
    for s in root.named_children(&mut w) {
        if !s.kind().ends_with("_declaration") && s.kind() != "import_statement" {
            continue;
        }
        let imports = NODE_IMPORT.captures_iter(node_text(s, source));
        for c in imports.filter(|c| &c[3] == "node:test") {
            let taken = c.get(1).or(c.get(2)).map_or("", |m| m.as_str());
            for one in taken.split([',', '{', '}']) {
                let mut words = one.split([' ', ':', '\n', '\t']).filter(|w| !w.is_empty());
                let Some(first) = words.next() else { continue };
                if first.starts_with("before") || first.starts_with("after") {
                    continue;
                }
                let own = words.next_back().unwrap_or(first);
                names.insert(own.to_string(), matches!(first, "describe" | "suite"));
            }
        }
    }
    names
}

/// The call `n`, if it is one of a function of `node:test` that is given a title
/// and a function.
fn read_call<'t>(n: Node<'t>, names: &HashMap<String, bool>, source: &str) -> Option<Call<'t>> {
    let f = n.child_by_field_name("function")?;
    let suite = match f.kind() {
        "member_expression" => {
            let of = node_text(f.child_by_field_name("object")?, source);
            let of = *names.get(of.trim_end_matches(".default"))?;
            match node_text(f.child_by_field_name("property")?, source) {
                "test" | "it" => false,
                "describe" | "suite" => true,
                "only" => of,
                _ => return None,
            }
        }
        _ => *names.get(node_text(f, source))?,
    };
    let args = n.child_by_field_name("arguments")?;
    let mut w = args.walk();
    let args: Vec<Node<'t>> = { args.named_children(&mut w) }
        .filter(|a| a.kind() != "comment")
        .collect();
    let (title, options, body) = match args[..] {
        [title, body] => (title, None, body),
        [title, options, body] => (title, Some(options), body),
        _ => return None,
    };
    (body.kind() != "object").then_some(Call {
        suite,
        title,
        options,
        body,
    })
}

/// Whether options may skip a test, for all that they show.
fn may_skip(options: Node<'_>, source: &str) -> bool {
    let mut w = options.walk();
    let is_open = |pair: Node<'_>| {
        let text = |f| Some(node_text(pair.child_by_field_name(f)?, source));
        match (text("key"), text("value")) {
            (Some(key), Some(value)) => match key.trim_matches(['\'', '"']) {
                "skip" | "todo" => value != "false",
                key => key.starts_with('['),
            },
            _ => pair.kind() != "comment",
        }
    };
    options.kind() != "object" || options.named_children(&mut w).any(is_open)
}
