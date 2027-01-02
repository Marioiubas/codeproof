//! Tags on a line that leaves it to a function to start the subtest:
//! `integration(t, "partial", func(t *testing.T) {…})`, `runCase(c)`, or the
//! row of a table that is handed to one.
//!
//! No subtest is written there, so the tag was judged by the whole test, which
//! passes when that subtest is skipped (1.0.0-rc.15). Which subtest the
//! function starts is not followed. But when the results name one that the
//! test does not write itself and that did not run, it can be the one the tag
//! is about, and [`crate::observed_match`] does not count the test for it.

use super::inert::{callee, is_closure, named, short};
use super::subtests::{can_skip, child_around, has_word, literal, starts_subtests, table_name};
use super::{ScannedFile, node_text};
use crate::language::Language;
use crate::walk::{Visit, preorder};
use regex::Regex;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::{Arc, LazyLock};
use tree_sitter::Node;

const CALLS: &[&str] = &["call_expression", "method_invocation", "call"];

/// A call, by the last name of its function and what stands before that.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Call {
    name: String,
    of: Option<String>,
}

/// What the statement of a tag calls, before it is known what that starts.
pub(super) struct Calls {
    /// The functions, and whether each is given a test's handle and a function
    /// to run with it.
    own: Vec<(Call, bool)>,
    /// Those that are given the table which the tag is on a row of.
    of_table: Arc<Vec<(Call, bool)>>,
    /// Where they stand.
    within: Within,
    /// The strings among what they are given.
    names: Vec<String>,
    can_skip: bool,
}

/// What a tag is about that such a function starts.
#[derive(Debug, Clone)]
pub(crate) struct Handed {
    pub line: usize,
    /// The subtest may be called one of these.
    pub names: Vec<String>,
    /// The subtest may be skipped where the results do not say so.
    pub may_skip: bool,
    /// The function is one of the same file and has a subtest: one that the
    /// results do not name did not run.
    pub surely: bool,
    /// Whether the function starts one at all is not known, only that one of
    /// its name does: `h.Run(…)`, where the type of `h` is not seen.
    pub perhaps: bool,
}

/// What is read once of a file with tags on such lines.
pub(super) struct Reader<'s> {
    language: Language,
    source: &'s str,
    /// Go: the names that stand for a `*testing.T`.
    handles: HashSet<&'s str>,
    constants: OnceCell<HashMap<String, Option<String>>>,
    tables: HashMap<usize, Arc<Vec<(Call, bool)>>>,
}

impl<'s> Reader<'s> {
    pub(super) fn new(language: Language, source: &'s str) -> Self {
        static HANDLES: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(\w+)\s+\*testing\.[TBF]\b").expect("a valid pattern"));
        let handles = match language {
            Language::Go => HANDLES
                .captures_iter(source)
                .filter_map(|c| Some(c.get(1)?.as_str()))
                .collect(),
            _ => HashSet::new(),
        };
        Self {
            language,
            source,
            handles,
            constants: OnceCell::new(),
            tables: HashMap::new(),
        }
    }

    /// The calls of the statement `n`, or those that are given the table which
    /// `n` is a row of. `None` where the subtest is written there.
    pub(super) fn calls(
        &mut self,
        n: Node<'_>,
        table: Option<Node<'_>>,
        test: Node<'_>,
    ) -> Option<Calls> {
        if self.starts(n) {
            return None;
        }
        let mut names = Vec::new();
        let mut own = Vec::new();
        preorder(n, |c, _| {
            if is_closure(c, self.source) {
                return Visit::Skip;
            }
            if let Some(s) = literal(c, self.source) {
                names.push(s);
                return Visit::Skip;
            }
            if c.kind() == "identifier" {
                names.extend(self.constant(node_text(c, self.source)));
            }
            if CALLS.contains(&c.kind()) {
                own.extend(self.call(c));
            }
            Visit::Descend
        });
        let of_table = match table {
            Some(table) => match self.tables.get(&table.id()) {
                Some(known) => known.clone(),
                None => {
                    let found = Arc::new(self.given(table, test));
                    self.tables.insert(table.id(), found.clone());
                    found
                }
            },
            None => Arc::default(),
        };
        let any = !own.is_empty() || !of_table.is_empty();
        any.then(|| Calls {
            own,
            of_table,
            within: Within::of(n, self.source),
            names,
            can_skip: self.may_skip(n),
        })
    }

    /// The text that a file gives a name, where it gives it one: `nm := "a"`.
    fn constant(&self, name: &str) -> Option<String> {
        static GIVEN: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r#"(?m)(?:^|[^\w.])(\w+)(?: string)?\s*:?=\s*(?:"([^"\\\n]*)"|'([^'\\\n]*)')"#,
            )
            .expect("a valid pattern")
        });
        let known = self.constants.get_or_init(|| {
            let mut out: HashMap<String, Option<String>> = HashMap::new();
            for c in GIVEN.captures_iter(self.source) {
                let text = c.get(2).or(c.get(3)).map(|t| t.as_str().to_string());
                let of = out.entry(c[1].to_string());
                of.and_modify(|t| *t = None).or_insert(text);
            }
            out
        });
        known.get(name).cloned().flatten()
    }

    /// Whether something in `n` can skip a test: a call of `skip`, or an
    /// option of that name. Not a comment, a parameter that is called
    /// `skip_zero`, or `app.skip(3)`.
    fn may_skip(&self, n: Node<'_>) -> bool {
        // A look at the text first.
        if !can_skip(node_text(n, self.source)) {
            return false;
        }
        let text = |n: Node<'_>| node_text(n, self.source);
        let mut found = false;
        preorder(n, |c, _| {
            let kind = c.kind();
            if found || kind.contains("comment") {
                return Visit::Skip;
            }
            if kind == "pair" {
                let key = c.child_by_field_name("key").map_or("", text);
                found |= matches!(key.trim_matches(['"', '\'']), "skip" | "todo");
            }
            // `{ skip }`
            found |= kind == "shorthand_property_identifier" && text(c) == "skip";
            found |= kind == "identifier" && matches!(text(c), "SkipTest" | "importorskip");
            if CALLS.contains(&kind)
                && let Some(Call { name, of }) = called(c, self.source)
            {
                let low = name.to_ascii_lowercase();
                let of = of.as_deref().unwrap_or("");
                let last = of.rsplit('.').next().unwrap_or("");
                let of_test = of.is_empty()
                    || self.is_handle(of)
                    || matches!(
                        last,
                        "self"
                            | "cls"
                            | "pytest"
                            | "unittest"
                            | "request"
                            | "subtests"
                            | "subtest"
                            | "case"
                            | "tc"
                            | "t"
                            | "tb"
                            | "b"
                            | "T()"
                            | "T"
                            | "ctx"
                            | "context"
                            | "it"
                            | "test"
                            | "describe"
                            | "Assumptions"
                            | "Assume"
                    );
                found |= low == "skiptest"
                    || low == "importorskip"
                    || of_test
                        && (low.starts_with("skip") || low.starts_with("assum") || name == "todo");
            }
            Visit::Descend
        });
        found
    }

    /// The calls of `test` that are given `table`, or what runs over it.
    fn given(&self, table: Node<'_>, test: Node<'_>) -> Vec<(Call, bool)> {
        let source = self.source;
        let name = table_name(table, source);
        let above: Vec<Node<'_>> = std::iter::successors(table.parent(), |p| p.parent()).collect();
        let mut out = Vec::new();
        preorder(test, |c, _| {
            if c.id() == table.id() {
                return Visit::Skip;
            }
            if !CALLS.contains(&c.kind()) {
                return Visit::Descend;
            }
            // Up to the block that holds both, and down to its statement.
            let (from, to) = (c.start_byte(), c.end_byte());
            let both = above
                .iter()
                .find(|p| p.start_byte() <= from && to <= p.end_byte());
            let start = both.and_then(|p| {
                let block = p.kind().contains("block") || p.kind() == "statement_list";
                match block {
                    true => child_around(*p, (from, to)),
                    false => Some(*p),
                }
            });
            let of_table = start.is_some_and(|s| {
                let start = s.start_byte();
                start <= table.start_byte() && table.end_byte() <= from
                    || name.is_some_and(|name| {
                        let before = source.get(start..from).unwrap_or("");
                        has_word(before, name) || has_word(node_text(c, source), name)
                    })
            });
            if of_table {
                out.extend(self.call(c));
            }
            Visit::Descend
        });
        let mut seen = HashSet::new();
        out.retain(|c| seen.insert(c.clone()));
        out
    }

    fn call(&self, c: Node<'_>) -> Option<(Call, bool)> {
        let call = called(c, self.source)?;
        let args = c.child_by_field_name("arguments").map(named);
        let args = args.unwrap_or_default();
        let handle = |a: &Node<'_>| self.is_handle(short(*a, self.source).unwrap_or(""));
        let handed = args.iter().any(handle) && args.iter().any(|a| is_closure(*a, self.source));
        Some((call, handed))
    }

    /// Whether this is what a test starts its subtests with.
    fn is_handle(&self, text: &str) -> bool {
        match self.language {
            Language::Go => text.ends_with(".T()") || self.handles.contains(text),
            Language::Python => matches!(text, "self" | "subtests"),
            _ => matches!(text, "t" | "ctx" | "context"),
        }
    }

    /// Whether a subtest is started in `n` itself.
    fn starts(&self, n: Node<'_>) -> bool {
        // A look at the text, before its calls.
        if !starts_subtests(self.language, node_text(n, self.source)) {
            return false;
        }
        let mut found = false;
        let me = OnceCell::new();
        // Go: what the method that this stands in calls its receiver.
        let me = || {
            let of = || Within::of(n, self.source).me;
            me.get_or_init(of).as_deref()
        };
        preorder(n, |c, _| {
            found |= CALLS.contains(&c.kind()) && self.is_start(c, &me);
            match found {
                true => Visit::Skip,
                false => Visit::Descend,
            }
        });
        found
    }

    /// `t.Run("x", f)` and `t.test("x", f)`, but neither `cmd.Run()` nor
    /// `/^a/.test(s)`.
    fn is_start<'m>(&self, c: Node<'_>, me: &dyn Fn() -> Option<&'m str>) -> bool {
        let Some(Call { name, of }) = called(c, self.source) else {
            return false;
        };
        let of = of.as_deref().unwrap_or("");
        let args = || {
            let args = c.child_by_field_name("arguments").map(named);
            args.unwrap_or_default()
        };
        let text = |n: Node<'_>| node_text(n, self.source);
        match self.language {
            Language::Go if name == "Run" => {
                let args = args();
                let Some(run) = args.get(1).filter(|_| args.len() == 2) else {
                    return false;
                };
                // `s.Run("x", func() {…})` of a testify suite.
                let of_suite = || {
                    let given = run.child_by_field_name("parameters").map(text);
                    is_closure(*run, self.source)
                        && given.is_some_and(|g| {
                            g.contains("testing.")
                                || g == "()"
                                    && (self.source.contains("suite.Suite") || me() == Some(of))
                        })
                };
                self.is_handle(of) || of_suite()
            }
            Language::JavaScript | Language::TypeScript | Language::Tsx if name == "test" => {
                let args = args();
                let closure = args.last().is_some_and(|a| is_closure(*a, self.source));
                !of.is_empty() && (closure || args.len() > 1 && self.is_handle(of))
            }
            Language::Python => name == "subTest" || name == "test" && of.ends_with("subtests"),
            Language::Java | Language::Kotlin => name.starts_with("dynamicTest"),
            _ => false,
        }
    }
}

/// The function that is called.
fn called(c: Node<'_>, source: &str) -> Option<Call> {
    let (of, name) = match c.kind() {
        "method_invocation" => {
            let of = c
                .child_by_field_name("object")
                .map(|o| node_text(o, source));
            (of, node_text(c.child_by_field_name("name")?, source))
        }
        _ => {
            let whole = node_text(callee(c)?, source).trim_end();
            // Go: `check[int](t, 3)`.
            let whole = match whole.strip_suffix(']').and_then(|w| w.split_once('[')) {
                Some((name, _)) if !name.is_empty() => name,
                _ => whole,
            };
            match whole.rsplit_once('.') {
                Some((of, name)) => (Some(of), name),
                None => (None, whole),
            }
        }
    };
    let name = name.trim();
    let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let of = of.map(|of| of.trim().trim_end_matches('?').trim_end());
    (!name.is_empty() && name.chars().all(is_name)).then(|| Call {
        name: name.to_string(),
        // Of a chain it is enough to know that it is one.
        of: of.map(|of| if of.len() > 80 { "…" } else { of }.to_string()),
    })
}

/// The class, or Go's receiver, that code stands in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
struct Within {
    /// The class or the type.
    owner: Option<String>,
    /// Go: what the method calls its receiver.
    me: Option<String>,
    /// In another function.
    local: bool,
}

impl Within {
    fn of(n: Node<'_>, source: &str) -> Self {
        let mut out = Self::default();
        let mut at = Some(n);
        while let Some(p) = at {
            let text = |field| p.child_by_field_name(field).map(|c| node_text(c, source));
            if let Some(receiver) = text("receiver") {
                let receiver = receiver.trim_matches(|c| matches!(c, '(' | ')'));
                let mut words = receiver.split_whitespace();
                let (first, last) = (words.next(), words.next_back());
                let of = last.or(first).unwrap_or("").trim_start_matches('*');
                out.owner = Some(of.split('[').next().unwrap_or(of).to_string());
                out.me = last.and(first).map(str::to_string);
                return out;
            }
            if is_class(p) {
                out.owner = class_name(p, source).map(str::to_string);
                return out;
            }
            out.local |= p.id() != n.id() && is_function(p);
            at = p.parent();
        }
        out
    }
}

fn is_function(n: Node<'_>) -> bool {
    n.kind().contains("function") || n.kind().contains("method_def") || n.kind() == "func_literal"
}

fn is_class(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "class_definition"
            | "class_declaration"
            | "class"
            | "interface_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "object_declaration"
    ) && n.is_named()
}

fn class_name<'s>(n: Node<'_>, source: &'s str) -> Option<&'s str> {
    let name = n.child_by_field_name("name").or_else(|| {
        let mut all = named(n).into_iter();
        all.find(|c| {
            matches!(
                c.kind(),
                "type_identifier" | "simple_identifier" | "identifier"
            )
        })
    });
    name.map(|n| node_text(n, source))
}

/// One definition of a function.
struct Defined {
    file: usize,
    within: Within,
    starts: bool,
    can_skip: bool,
    calls: BTreeSet<Call>,
}

/// What a file says of where its names are from.
#[derive(Default)]
struct Place {
    dir: String,
    /// Go's `package`, and the name of the file elsewhere.
    unit: String,
    imports: String,
    /// What is imported under another name: `ks` of `{ checkSkip as ks }`.
    renamed: HashMap<String, String>,
    /// Go: the last part of the path, by the name it is imported under.
    packages: HashMap<String, String>,
}

/// The types by file and name.
type Types = HashMap<(usize, String), Arc<Vec<String>>>;

/// The functions of one name, by where they are.
#[derive(Default)]
struct OfName {
    file: HashMap<usize, Vec<usize>>,
    owner: HashMap<String, Vec<usize>>,
    /// Those at the top of a file, and the same by directory.
    free: Vec<usize>,
    dir: HashMap<String, Vec<usize>>,
}

/// The functions of a project that start subtests.
pub(super) struct Starters {
    language: Language,
    all: Vec<Defined>,
    by_name: HashMap<String, OfName>,
    places: HashMap<usize, Place>,
    /// What a class extends, by its name.
    bases: HashMap<String, BTreeSet<String>>,
    defined: HashMap<String, bool>,
    tables: HashMap<(usize, usize), Said>,
    /// The types that a name of a file can be of.
    types: RefCell<Types>,
}

/// What some calls start.
#[derive(Debug, Clone, Copy, Default)]
struct Said {
    any: bool,
    may_skip: bool,
    surely: bool,
    perhaps: bool,
}

/// The languages whose functions can call each other.
fn family(language: Language) -> u8 {
    match language {
        Language::JavaScript | Language::TypeScript | Language::Tsx => 1,
        Language::Java | Language::Kotlin => 2,
        Language::Go => 3,
        Language::Python => 4,
        _ => 0,
    }
}

/// Whether a file that is written in one of the two languages can have what
/// one of the other calls.
pub(super) fn related(a: Language, b: Language) -> bool {
    family(a) != 0 && family(a) == family(b)
}

impl Starters {
    /// Reads the functions of the files that have subtests, and of `own`.
    pub(super) fn read(files: &[ScannedFile], language: Language, own: &BTreeSet<usize>) -> Self {
        let mut out = Self {
            language,
            all: Vec::new(),
            by_name: HashMap::new(),
            places: HashMap::new(),
            bases: HashMap::new(),
            defined: HashMap::new(),
            tables: HashMap::new(),
            types: RefCell::default(),
        };
        for (i, f) in files.iter().enumerate() {
            let with = starts_subtests(f.language, &f.source) || own.contains(&i);
            if !related(f.language, language) || !with {
                continue;
            }
            let Ok(tree) = super::parse_guarded(f.language, &f.source) else {
                continue;
            };
            let source = f.source.as_str();
            let reader = Reader::new(f.language, source);
            out.places.insert(i, place(f, tree.root_node()));
            preorder(tree.root_node(), |n, _| {
                // Go: `type Pays struct { Base }`.
                if n.kind() == "type_spec"
                    && let Some(name) = n.child_by_field_name("name")
                {
                    let of = out.bases.entry(node_text(name, source).to_string());
                    let of = of.or_default();
                    let fields = n.child_by_field_name("type").into_iter().flat_map(named);
                    for f in fields.flat_map(named) {
                        if f.kind() == "field_declaration"
                            && f.child_by_field_name("name").is_none()
                            && let Some(base) = f.child_by_field_name("type")
                        {
                            let base = node_text(base, source).trim_start_matches('*');
                            of.insert(base.rsplit('.').next().unwrap_or(base).to_string());
                        }
                    }
                }
                if is_class(n)
                    && let Some(name) = class_name(n, source)
                    && let Some(body) = n.child_by_field_name("body").or_else(|| named(n).pop())
                {
                    // `Base` of `class Pays(Base)`, `class Pays extends Base`.
                    let said = source.get(n.start_byte()..body.start_byte()).unwrap_or("");
                    let words = said.split(|c: char| !c.is_alphanumeric() && c != '_');
                    let words = words.filter(|w| !w.is_empty() && *w != name);
                    let bases = out.bases.entry(name.to_string()).or_default();
                    bases.extend(words.take(50).map(str::to_string));
                }
                if let Some((name, body)) = defines(n, source) {
                    let mut calls = BTreeSet::new();
                    preorder(body, |c, _| {
                        if CALLS.contains(&c.kind()) {
                            calls.extend(called(c, source));
                        }
                        Visit::Descend
                    });
                    let (at, within) = (out.all.len(), Within::of(n, source));
                    let of_name = out.by_name.entry(name.to_string()).or_default();
                    of_name.file.entry(i).or_default().push(at);
                    match &within.owner {
                        Some(owner) => of_name.owner.entry(owner.clone()).or_default().push(at),
                        None if !within.local => {
                            let dir = out.places[&i].dir.clone();
                            of_name.free.push(at);
                            of_name.dir.entry(dir).or_default().push(at);
                        }
                        None => {}
                    }
                    out.all.push(Defined {
                        file: i,
                        within,
                        starts: reader.starts(body),
                        can_skip: reader.may_skip(body),
                        calls,
                    });
                }
                Visit::Descend
            });
        }
        out.spread(files);
        out
    }

    /// One that calls another which starts subtests starts them, too.
    fn spread(&mut self, files: &[ScannedFile]) {
        let mut callers: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut known: HashMap<(usize, &Within, &Call), Vec<usize>> = HashMap::new();
        for (i, d) in self.all.iter().enumerate() {
            for call in &d.calls {
                let of = known
                    .entry((d.file, &d.within, call))
                    .or_insert_with(|| self.meant(files, d.file, &d.within, call));
                for to in of.iter() {
                    callers.entry(*to).or_default().push(i);
                }
            }
        }
        let starting = self.all.iter().enumerate().filter(|(_, d)| d.starts);
        let mut todo: VecDeque<usize> = starting.map(|(i, _)| i).collect();
        while let Some(i) = todo.pop_front() {
            let skips = self.all[i].can_skip;
            for &by in callers.get(&i).into_iter().flatten() {
                let d = &mut self.all[by];
                if !d.starts || skips && !d.can_skip {
                    d.starts = true;
                    d.can_skip |= skips;
                    todo.push_back(by);
                }
            }
        }
    }

    /// The functions that a call in `file` means. One that is not found so is
    /// left out: the tag is then judged by its test, as before.
    fn meant(
        &self,
        files: &[ScannedFile],
        file: usize,
        within: &Within,
        call: &Call,
    ) -> Vec<usize> {
        let Some(here) = self.places.get(&file) else {
            return Vec::new();
        };
        let name = here.renamed.get(&call.name).unwrap_or(&call.name);
        let Some(of_name) = self.by_name.get(name) else {
            return Vec::new();
        };
        let imports = |name: &str| !name.is_empty() && has_word(&here.imports, name);
        let place = |i: usize| &self.places[&self.all[i].file];
        let of = call.of.as_deref();
        // The nearest class that has it.
        let nearest = |owner: &str| {
            let line = self.above(owner);
            let mut all = line.iter().filter_map(|o| of_name.owner.get(*o));
            all.next().cloned().unwrap_or_default()
        };
        let in_file = |of: &dyn Fn(&Within) -> bool| -> Vec<usize> {
            let all = of_name.file.get(&file).into_iter().flatten().copied();
            all.filter(|i| of(&self.all[*i].within)).collect()
        };
        let own = matches!(of, Some("self" | "cls" | "this" | "super" | "super()"))
            || of.is_some() && of == within.me.as_deref();
        let owner = within.owner.as_deref();
        if own {
            let mut found = owner.map(nearest).unwrap_or_default();
            found.retain(|i| !self.all[*i].within.local);
            return found;
        }
        let family = family(self.language);
        let Some(of) = of else {
            return match family {
                // Java and Kotlin.
                2 => {
                    let line = owner.map(nearest).unwrap_or_default();
                    match line.is_empty() {
                        true => in_file(&|_| true),
                        false => line,
                    }
                }
                3 => {
                    let mut found = in_file(&|w| w.local);
                    if found.is_empty() {
                        found = of_name.dir.get(&here.dir).cloned().unwrap_or_default();
                    }
                    // `import . "ex.com/kit"`
                    if let Some(dot) = here.packages.get(".").filter(|_| found.is_empty()) {
                        let of = |i: &usize| {
                            let p = place(*i);
                            p.unit == *dot || p.dir.rsplit('/').next() == Some(dot.as_str())
                        };
                        found.extend(of_name.free.iter().copied().filter(of));
                    }
                    found
                }
                _ => {
                    let found = in_file(&|w| w.local || w.owner.is_none());
                    let whole = self.language == Language::Python && imports("import *");
                    let named = imports(name);
                    if !found.is_empty() || !named && !whole {
                        return found;
                    }
                    let free = of_name.free.iter().copied();
                    let near = |i: &usize| imports(&place(*i).unit);
                    let all: Vec<usize> = free.clone().filter(near).collect();
                    match all.is_empty() && named {
                        // By way of an `index.js` or an `__init__.py`.
                        true => free.collect(),
                        false => all,
                    }
                }
            };
        };
        let last = of.rsplit('.').next().unwrap_or(of);
        let module: Vec<usize> = match family {
            3 => match here.packages.get(of) {
                Some(package) => {
                    let of = |i: &usize| {
                        let p = place(*i);
                        p.unit == *package || p.dir.rsplit('/').next() == Some(package.as_str())
                    };
                    of_name.free.iter().copied().filter(of).collect()
                }
                None => Vec::new(),
            },
            1 if imports(of) => {
                let free = of_name.free.iter().copied();
                let near = |i: &usize| imports(&place(*i).unit);
                let all: Vec<usize> = free.clone().filter(near).collect();
                match all.is_empty() {
                    true => free.filter(|i| self.all[*i].file != file).collect(),
                    false => all,
                }
            }
            _ => Vec::new(),
        };
        if !module.is_empty() {
            return module;
        }
        // `Pays.check(…)`, or `h.check(…)` where `h` is seen to be one.
        let types = self.types_of(files, file, last, of);
        let found = types.iter().map(|t| nearest(t)).find(|f| !f.is_empty());
        found.unwrap_or_default()
    }

    /// The types that `name` can be of by what the file says: `h := harness{t}`,
    /// `h *harness`, `h = new Harness(t)`, `h: Harness`, `Harness h`.
    fn types_of(
        &self,
        files: &[ScannedFile],
        file: usize,
        name: &str,
        of: &str,
    ) -> Arc<Vec<String>> {
        let key = (file, of.to_string());
        if let Some(known) = self.types.borrow().get(&key) {
            return known.clone();
        }
        let mut out = Vec::new();
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
        // `harness{t}.Run(…)`, `Harness(t).run(…)`, and a class itself.
        let made = |text: &str, out: &mut Vec<String>| {
            let end = text.find(['(', '{']).unwrap_or(text.len());
            let head = text[..end].trim_end();
            let last = head.rsplit(|c| !word(c)).next().unwrap_or("");
            let bare = ["new", "New", "make", "Make", "create", "with"]
                .iter()
                .find_map(|p| last.strip_prefix(p))
                .map(|l| l.trim_start_matches('_'));
            for t in [Some(last), bare].into_iter().flatten() {
                let mut letters = t.chars();
                let Some(first) = letters.next() else {
                    continue;
                };
                let rest = letters.as_str();
                out.push(t.to_string());
                out.push(format!("{}{rest}", first.to_lowercase()));
                out.push(format!("{}{rest}", first.to_uppercase()));
            }
        };
        let plain = !name.is_empty() && name.chars().all(word);
        if !plain || of.contains(['(', '{']) {
            made(of.trim_start_matches(['(', '&']), &mut out);
        } else {
            out.push(of.to_string());
            let source = files[file].source.as_str();
            for (at, _) in source.match_indices(name).take(2000) {
                let (before, after) = (&source[..at], &source[at + name.len()..]);
                if before.ends_with(word) || after.starts_with(word) {
                    continue;
                }
                let line = after.split(['\n', ';']).next().unwrap_or("").trim_start();
                let given = line.strip_prefix(':').unwrap_or(line).trim_start();
                let given = match given.strip_prefix('=') {
                    Some(given) if !given.starts_with(['=', '>']) => {
                        made(given.trim(), &mut out);
                        continue;
                    }
                    // `h *harness`, `h: Harness = …`
                    _ if line.starts_with(':') || after.starts_with(' ') => given,
                    _ => "",
                };
                let given = given.trim_start_matches(['*', '&', ' ', '"']);
                let end = given
                    .find(|c: char| !word(c) && c != '.')
                    .unwrap_or(given.len());
                out.extend(given[..end].rsplit('.').next().map(str::to_string));
                // `Harness h`
                let of = before.trim_end_matches(' ');
                if of.len() < before.len() {
                    out.extend(of.rsplit(|c| !word(c)).next().map(str::to_string));
                }
            }
        }
        out.retain(|t| !t.is_empty());
        let mut seen = HashSet::new();
        out.retain(|t| seen.insert(t.clone()));
        let out = Arc::new(out);
        self.types.borrow_mut().insert(key, out.clone());
        out
    }

    /// A class and those it extends, the nearest first.
    fn above<'a>(&'a self, owner: &'a str) -> Vec<&'a str> {
        let mut out: Vec<&str> = vec![owner];
        let mut i = 0;
        while let Some(of) = out.get(i).filter(|_| i < 50) {
            for base in self.bases.get(*of).into_iter().flatten() {
                if self.bases.contains_key(base) && !out.contains(&base.as_str()) {
                    out.push(base);
                }
            }
            i += 1;
        }
        out
    }

    /// What a tag in `file` is about whose statement has these calls, if one
    /// of them can start a subtest.
    pub(super) fn handed(
        &mut self,
        files: &[ScannedFile],
        file: usize,
        line: usize,
        calls: &Calls,
    ) -> Option<Handed> {
        let own = self.said(files, file, &calls.within, &calls.own);
        let key = (file, Arc::as_ptr(&calls.of_table) as usize);
        let of_table = match self.tables.get(&key) {
            _ if calls.of_table.is_empty() => Said::default(),
            Some(known) => *known,
            None => {
                let said = self.said(files, file, &calls.within, &calls.of_table);
                self.tables.insert(key, said);
                said
            }
        };
        (own.any || of_table.any).then(|| Handed {
            line,
            names: calls.names.clone(),
            may_skip: calls.can_skip || own.may_skip || of_table.may_skip,
            surely: own.surely || of_table.surely,
            perhaps: own.perhaps && of_table.perhaps
                || own.perhaps && !of_table.any
                || of_table.perhaps && !own.any,
        })
    }

    fn said(
        &mut self,
        files: &[ScannedFile],
        file: usize,
        within: &Within,
        calls: &[(Call, bool)],
    ) -> Said {
        let mut out = Said::default();
        let (mut certain, mut perhaps) = (false, false);
        for (call, handed) in calls {
            let meant = self.meant(files, file, within, call);
            let starting = || meant.iter().map(|i| &self.all[*i]).filter(|d| d.starts);
            if starting().next().is_some() {
                certain = true;
                out.may_skip |= starting().any(|d| d.can_skip);
                out.surely |= meant.len() == 1 && starting().all(|d| d.file == file);
            } else if meant.is_empty() {
                // Of a library, or not found.
                let named = self.by_name.get(&call.name);
                let all = || named.into_iter().flat_map(|n| n.file.values().flatten());
                if *handed {
                    let known = self.defined.entry(call.name.clone());
                    let mut is_defined = || is_defined(files, self.language, &call.name);
                    certain |= all().any(|i| self.all[*i].starts)
                        || named.is_none() && !*known.or_insert_with(&mut is_defined);
                } else if call.of.is_some() {
                    perhaps |= all().take(2000).any(|i| self.all[*i].starts);
                }
            }
        }
        out.any = certain || perhaps;
        out.perhaps = !certain && perhaps;
        out
    }
}

/// Where a file is, and what it imports.
fn place(f: &ScannedFile, root: Node<'_>) -> Place {
    let path = f.rel_path.replace('\\', "/");
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", &path));
    let name = match name.split('.').next().unwrap_or("") {
        "index" | "__init__" => dir.rsplit('/').next().unwrap_or(""),
        name => name,
    };
    let mut out = Place {
        dir: dir.to_string(),
        unit: name.to_string(),
        ..Place::default()
    };
    for n in named(root) {
        let text = node_text(n, &f.source);
        match n.kind() {
            "package_clause" => {
                let name = text.split_whitespace().nth(1).unwrap_or("");
                // `pay_test` is beside `pay`.
                out.unit = name.to_string();
            }
            k if k.contains("import") => {
                out.imports.push_str(text);
                out.imports.push('\n');
            }
            "lexical_declaration" | "variable_declaration" if text.contains("require(") => {
                out.imports.push_str(text);
                out.imports.push('\n');
            }
            _ => {}
        }
    }
    static RENAMED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(\w+)(?:\s+as\s+|\s*:\s*)(\w+)").expect("a valid pattern"));
    static PACKAGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?m)(?:([\w.]+)\s+)?"([^"\n]+)""#).expect("a valid pattern")
    });
    if f.language == Language::Go {
        for c in PACKAGE.captures_iter(&out.imports) {
            let path = c[2].trim_end_matches('/');
            let last = path.rsplit('/').next().unwrap_or(path).to_string();
            let name = c.get(1).map(|m| m.as_str()).filter(|n| *n != "import");
            out.packages.insert(name.unwrap_or(&last).to_string(), last);
        }
    } else {
        for c in RENAMED.captures_iter(&out.imports) {
            out.renamed.insert(c[2].to_string(), c[1].to_string());
        }
    }
    out
}

/// Whether some file defines a function of this name: one without a subtest,
/// as those that have some were read.
fn is_defined(files: &[ScannedFile], language: Language, name: &str) -> bool {
    let forms = [
        format!("func {name}("),
        format!(") {name}("),
        format!("function {name}("),
        format!("{name} = ("),
        format!("{name} := func("),
        format!("def {name}("),
        format!("fun {name}("),
    ];
    files
        .iter()
        .filter(|f| related(f.language, language))
        .any(|f| forms.iter().any(|w| f.source.contains(w)))
}

/// The name and the whole of the function that `n` defines.
fn defines<'t, 's>(n: Node<'t>, source: &'s str) -> Option<(&'s str, Node<'t>)> {
    let part = |field| n.child_by_field_name(field);
    let first = || named(n).into_iter().next();
    let name = match n.kind() {
        "function_declaration"
        | "method_declaration"
        | "function_definition"
        | "method_definition" => part("name").or_else(|| {
            named(n)
                .into_iter()
                .find(|c| matches!(c.kind(), "simple_identifier" | "identifier"))
        })?,
        // `runCase := func(c Case) {…}`, `const runCase = (t, c) => …`
        "short_var_declaration" | "variable_declarator" | "assignment" | "var_spec" => {
            let value = part("right").or_else(|| part("value"))?;
            let value = match value.kind() {
                "expression_list" => value.named_child(0)?,
                _ => value,
            };
            if !is_closure(value, source) {
                return None;
            }
            part("left").or_else(|| part("name")).or_else(first)?
        }
        _ => return None,
    };
    let name = node_text(name, source).trim();
    (!name.is_empty() && name.len() <= 200).then_some((name, n))
}
