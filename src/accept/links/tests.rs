//! Small trees with links and patterns, made at random but the same each
//! time, against every name that someone can open written out.

use super::*;

/// The files and links of a tree, a link with its target.
type Tree = BTreeMap<String, Option<String>>;

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }

    fn of<'a>(&mut self, all: &'a [impl AsRef<str>]) -> &'a str {
        all[self.below(all.len())].as_ref()
    }
}

fn join(dir: &str, name: &str) -> String {
    match dir {
        "" => name.to_string(),
        dir => format!("{dir}/{name}"),
    }
}

fn tree(random: &mut Random) -> Tree {
    const NAMES: &[&str] = &["a", "b", "c", "ab"];
    let mut dirs = vec![String::new()];
    let mut tree = Tree::new();
    for _ in 0..1 + random.below(3) {
        let dir = join(random.of(&dirs), random.of(NAMES));
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    for i in 0..4 + random.below(5) {
        let dir = random.of(&dirs).to_string();
        let path = join(&dir, random.of(NAMES));
        if dirs.contains(&path) || tree.contains_key(&path) {
            continue;
        }
        let up = "../".repeat(dir.split('/').filter(|n| !n.is_empty()).count());
        let all: Vec<&String> = dirs.iter().chain(tree.keys()).collect();
        let target = match random.below(10) {
            0 => random.of(&["..", ".", "gone", "../../.."]).to_string(),
            _ => format!("{up}./{}", random.of(&all)),
        };
        tree.insert(path, (i % 2 == 1).then_some(target));
    }
    tree
}

fn pattern(random: &mut Random) -> String {
    const PARTS: &[&str] = &[
        "a", "b", "c", "ab", "*", "**", "**", "?", "a*", "*b", "?b", "[ab]", "[!a]", "{a,b}",
        "{a,c}b",
    ];
    let mut parts: Vec<&str> = Vec::new();
    for _ in 0..1 + random.below(4) {
        let part = random.of(PARTS);
        if part != "**" || parts.last() != Some(&"**") {
            parts.push(part);
        }
    }
    parts.join("/")
}

/// Every name of a tree up to a depth, opened one after the other.
struct Names<'a> {
    tree: &'a Tree,
    dirs: BTreeSet<&'a str>,
    glob: globset::GlobMatcher,
    hits: BTreeSet<String>,
    deep: usize,
}

impl<'a> Names<'a> {
    fn new(tree: &'a Tree, pattern: &str, deep: usize) -> Self {
        let above = |p: &'a String| upwards(p).skip(1);
        Self {
            tree,
            dirs: tree.keys().flat_map(above).chain([""]).collect(),
            glob: globset::Glob::new(pattern).unwrap().compile_matcher(),
            hits: BTreeSet::new(),
            deep,
        }
    }

    /// The links passed on the way of `path`, and what is there if something is.
    fn open(&self, path: &str) -> (Vec<String>, Option<String>) {
        let (mut at, mut passed) = (String::new(), Vec::new());
        let mut todo: Vec<&str> = path.rsplit('/').collect();
        while let Some(name) = todo.pop() {
            if name.is_empty() || name == "." {
                continue;
            }
            if !self.dirs.contains(&*at) {
                return (passed, None);
            }
            if name == ".." {
                if at.is_empty() {
                    return (passed, None);
                }
                at.truncate(at.rfind('/').unwrap_or(0));
                continue;
            }
            let next = join(&at, name);
            if let Some(Some(target)) = self.tree.get(&next) {
                passed.push(next);
                if passed.len() > MAX_LINKS {
                    return (passed, None);
                }
                todo.extend(target.rsplit('/'));
            } else {
                at = next;
            }
        }
        let is_there = self.dirs.contains(&*at) || self.tree.contains_key(&at);
        (passed, is_there.then_some(at))
    }

    /// All that is behind a link that is protected.
    fn behind(&mut self, link: &str) {
        let (mut todo, mut seen) = (vec![link.to_string()], BTreeSet::new());
        while let Some(link) = todo.pop() {
            let (passed, at) = self.open(&link);
            self.hits.extend(passed);
            let Some(at) = at.filter(|at| !within(&link, at) && seen.insert(link)) else {
                continue;
            };
            for (path, target) in self.tree.iter().filter(|(p, _)| within(p, &at)) {
                self.hits.insert(path.clone());
                todo.extend(target.is_some().then(|| path.clone()));
            }
        }
    }

    /// The names below the directory `dir`, which is opened as `name` through
    /// the links `passed`.
    fn walk(&mut self, name: &str, dir: &str, passed: &[String], depth: usize) {
        let tree = self.tree;
        let files = tree.keys().map(String::as_str);
        let below: BTreeSet<&str> = files
            .filter(|p| within(p, dir))
            .map(|p| p[dir.len()..].trim_start_matches('/'))
            .map(|p| p.split('/').next().unwrap_or_default())
            .collect();
        for entry in below {
            let (name, path) = (join(name, entry), join(dir, entry));
            let covered = self.glob.is_match(&name);
            let Some(target) = tree.get(&path) else {
                if depth < self.deep {
                    self.walk(&name, &path, passed, depth + 1);
                }
                continue;
            };
            if covered {
                self.hits.insert(path.clone());
                self.hits.extend(passed.iter().cloned());
            }
            if target.is_none() {
                continue;
            }
            if covered {
                self.behind(&path);
                continue;
            }
            let (more, at) = self.open(&path);
            let Some(at) = at.filter(|at| self.dirs.contains(&**at)) else {
                continue;
            };
            let again = |at: &str| join(&name, path[at.len()..].trim_start_matches('/'));
            let all = within(&path, &at) && self.glob.is_match(again(&at));
            if !all && depth < self.deep {
                self.walk(&name, &at, &[passed, &more].concat(), depth + 1);
            }
        }
    }
}

#[test]
fn every_name_that_can_be_opened_counts() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let (mut cases, mut behind) = (0, 0);
    while cases < 1500 {
        let tree = tree(&mut random);
        let mut patterns: Vec<String> = (0..1 + cases % 2).map(|_| pattern(&mut random)).collect();
        // As a policy has them: a plain path stands for all below it, too.
        let plain = patterns
            .iter()
            .filter(|p| !p.contains(['*', '?', '[', '{']));
        let below: Vec<String> = plain.map(|p| format!("{p}/**")).collect();
        patterns.extend(below);
        let mut side = Side::default();
        for (path, target) in &tree {
            let kind = match target {
                Some(target) => Kind::Link(Some(target.clone())),
                None => Kind::File,
            };
            let (path, state) = (path.clone(), String::new());
            side.put(Entry { path, kind, state });
        }
        let mut links = Links {
            now: vec![side],
            ..Links::default()
        };
        let protected = ProtectedSet::new(&patterns, None).unwrap();
        links.reach(None, &[], &protected).unwrap();
        let paths = tree.keys().filter(|path| {
            let itself = protected.covers(path, false);
            let leads = !itself && links.leading_to(path).is_some();
            behind += usize::from(leads);
            itself || leads
        });
        let counts: BTreeSet<String> = paths.cloned().collect();
        // More patterns never protect less: each adds what it does alone.
        let names = |deep: usize| -> BTreeSet<String> {
            let each = patterns.iter().flat_map(|pattern| {
                let mut names = Names::new(&tree, pattern, deep);
                names.walk("", "", &[], 1);
                names.hits
            });
            each.collect()
        };
        // Links can lead round, and a few names that match are long.
        let mut want = names(5);
        if want != counts {
            want = names(12);
        }
        assert_eq!(counts, want, "{patterns:?} in {tree:?}");
        cases += 1;
    }
    assert!(behind > 500, "{behind}");
}
