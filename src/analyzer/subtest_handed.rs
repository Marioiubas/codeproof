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
use super::subtests::{child_around, has_word, literal, starts_subtests, table_name};
use super::{ScannedFile, node_text};
use crate::language::Language;
use crate::walk::{Visit, preorder};
use regex::Regex;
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
}

/// What is read once of a file with tags on such lines.
pub(super) struct Reader<'s> {
    language: Language,
    source: &'s str,
    /// Go: the names that stand for a `*testing.T`.
    handles: HashSet<&'s str>,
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
            can_skip: may_skip(node_text(n, self.source)),
        })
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
        preorder(n, |c, _| {
            found |= CALLS.contains(&c.kind()) && self.is_start(c);
            match found {
                true => Visit::Skip,
                false => Visit::Descend,
            }
        });
        found
    }

    /// `t.Run("x", f)` and `t.test("x", f)`, but neither `cmd.Run()` nor
    /// `/^a/.test(s)`.
    fn is_start(&self, c: Node<'_>) -> bool {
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
                                || g == "()" && self.source.contains("suite.Suite")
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

/// Whether a subtest may be skipped by this text: not by a parameter that is
/// called `skip_zero`.
fn may_skip(text: &str) -> bool {
    static SKIPS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\bskip\w*\s*\(|\.skip|\bskip\s*:|\bassum(e|ing)\w*\(|\bimportorskip\b|\btodo\b",
        )
        .expect("a valid pattern")
    });
    SKIPS.is_match(text)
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
            let whole = node_text(callee(c)?, source);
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
}

/// The functions of a project that start subtests.
pub(super) struct Starters {
    language: Language,
    all: Vec<Defined>,
    by_name: HashMap<String, Vec<usize>>,
    places: HashMap<usize, Place>,
    /// What a class extends, by its name.
    bases: HashMap<String, BTreeSet<String>>,
    defined: HashMap<String, bool>,
    tables: HashMap<(usize, usize), Said>,
}

/// What some calls start.
#[derive(Debug, Clone, Copy, Default)]
struct Said {
    any: bool,
    may_skip: bool,
    surely: bool,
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
                    let text = node_text(body, source);
                    let mut calls = BTreeSet::new();
                    preorder(body, |c, _| {
                        if CALLS.contains(&c.kind()) {
                            calls.extend(called(c, source));
                        }
                        Visit::Descend
                    });
                    let of_name = out.by_name.entry(name.to_string()).or_default();
                    of_name.push(out.all.len());
                    out.all.push(Defined {
                        file: i,
                        within: Within::of(n, source),
                        starts: reader.starts(body),
                        can_skip: may_skip(text),
                        calls,
                    });
                }
                Visit::Descend
            });
        }
        out.spread();
        out
    }

    /// One that calls another which starts subtests starts them, too.
    fn spread(&mut self) {
        let mut callers: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut known: HashMap<(usize, &Within, &Call), Vec<usize>> = HashMap::new();
        for (i, d) in self.all.iter().enumerate() {
            for call in &d.calls {
                let of = known
                    .entry((d.file, &d.within, call))
                    .or_insert_with(|| self.meant(d.file, &d.within, call));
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

    /// The functions that a call in `file` can mean. One that is not found so
    /// is left out: the tag is then judged by its test, as before.
    fn meant(&self, file: usize, within: &Within, call: &Call) -> Vec<usize> {
        let Some(of_name) = self.by_name.get(&call.name) else {
            return Vec::new();
        };
        let Some(here) = self.places.get(&file) else {
            return Vec::new();
        };
        let imports = |name: &str| !name.is_empty() && has_word(&here.imports, name);
        let of = call.of.as_deref();
        let own = matches!(of, Some("self" | "cls" | "this" | "super" | "super()"))
            || of.is_some() && of == within.me.as_deref();
        let line = match own || of.is_none() && family(self.language) == 2 {
            true => self.above(within.owner.as_deref()),
            false => Vec::new(),
        };
        let fits = |d: &Defined| {
            let there = self.places.get(&d.file);
            let there = |f: fn(&Place) -> &str| there.map_or("", f);
            let (near, unit) = (there(|p| &p.dir) == here.dir, there(|p| &p.unit));
            let same = d.file == file;
            let owner = d.within.owner.as_deref();
            if own {
                return !d.within.local && owner.is_some_and(|o| line.contains(&o));
            }
            match (family(self.language), of) {
                // Java and Kotlin.
                (2, None) => same || owner.is_some_and(|o| line.contains(&o)),
                (2, Some(of)) => owner == Some(of) || near && owner.is_some(),
                (3, None) => match d.within.local {
                    true => same,
                    false => owner.is_none() && near,
                },
                (3, Some(of)) if imports(of) => owner.is_none() && !near && unit == of,
                (3, Some(_)) => owner.is_some() && (near || imports(unit)),
                (_, None) if same => d.within.local || owner.is_none(),
                (_, None) => {
                    let whole = self.language == Language::Python && imports("import *");
                    let named = imports(&call.name) || whole && imports(unit);
                    !d.within.local && owner.is_none() && named
                }
                (_, Some(of)) if imports(of) => !same && !d.within.local && imports(unit),
                (_, Some(_)) => same || owner.is_some_and(imports),
            }
        };
        let of_name = of_name.iter().copied();
        let mut found: Vec<usize> = of_name.filter(|i| fits(&self.all[*i])).collect();
        // The nearest class that has it.
        if !line.is_empty()
            && let Some(first) = line.iter().find(|o| {
                let owner = |i: &usize| self.all[*i].within.owner.as_deref();
                found.iter().any(|i| owner(i) == Some(**o))
            })
        {
            found.retain(|i| self.all[*i].within.owner.as_deref() == Some(*first));
        }
        found
    }

    /// A class and those it extends, the nearest first.
    fn above<'a>(&'a self, owner: Option<&'a str>) -> Vec<&'a str> {
        let mut out: Vec<&str> = owner.into_iter().collect();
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
        for (call, handed) in calls {
            let meant = self.meant(file, within, call);
            let starting = || meant.iter().map(|i| &self.all[*i]).filter(|d| d.starts);
            if starting().next().is_some() {
                out.any = true;
                out.may_skip |= starting().any(|d| d.can_skip);
                out.surely |= meant.len() == 1 && starting().all(|d| d.file == file);
            } else if *handed && meant.is_empty() {
                // Of a library, or not found.
                let named = self.by_name.get(&call.name).into_iter().flatten();
                let can = named.clone().any(|i| self.all[*i].starts);
                let known = self.defined.entry(call.name.clone());
                out.any |= can
                    || named.count() == 0
                        && !*known.or_insert_with(|| is_defined(files, self.language, &call.name));
            }
        }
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
        imports: String::new(),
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
