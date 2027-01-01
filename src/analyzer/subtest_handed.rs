//! Tags on a line that leaves it to a function to start the subtest:
//! `integration(t, "partial", func(t *testing.T) {…})`, `runCase(c)`, or the
//! row of a table that is handed to one.
//!
//! No subtest is written there, so the tag was judged by the whole test, which
//! passes when that subtest is skipped (1.0.0-rc.15). Which subtest the
//! function starts is not followed. But when the results name one that the
//! test does not write itself and that did not run, it can be the one the tag
//! is about, and [`crate::observed_match`] does not count the test for it.

use super::inert::{callee, is_closure, named, tail};
use super::subtests::{can_skip, has_word, literal, starts_subtests, statement_around, table_name};
use super::{ScannedFile, node_text};
use crate::language::Language;
use crate::walk::{Visit, preorder};
use std::collections::{BTreeSet, HashMap};
use tree_sitter::Node;

/// What the statement of a tag calls, before it is known what that starts.
pub(super) struct Calls {
    /// The functions, by their last names, and whether each is given a test's
    /// handle and a function to run with it.
    of: Vec<(String, bool)>,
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

/// The calls of the statement `n`, or those that are given the table which
/// `n` is a row of. `None` where the subtest is written there.
pub(super) fn calls(
    language: Language,
    n: Node<'_>,
    table: Option<Node<'_>>,
    test: Node<'_>,
    source: &str,
) -> Option<Calls> {
    let text = node_text(n, source);
    if starts_subtests(language, text) {
        return None;
    }
    let mut out = Calls {
        of: Vec::new(),
        names: Vec::new(),
        can_skip: can_skip(text),
    };
    out.read(language, n, source);
    if let Some(table) = table {
        let v = table_name(table, source);
        preorder(test, |c, _| {
            let is_call = matches!(c.kind(), "call_expression" | "method_invocation" | "call");
            let of_table = is_call
                && statement_around(n, (c.start_byte(), c.end_byte()), source).is_some_and(|s| {
                    s.0 <= table.start_byte() && table.end_byte() <= s.1
                        || v.is_some_and(|v| {
                            has_word(&source[s.0..s.1], v) || has_word(node_text(c, source), v)
                        })
                });
            if of_table {
                out.call(language, c, source);
            }
            Visit::Descend
        });
    }
    (!out.of.is_empty()).then_some(out)
}

impl Calls {
    fn read(&mut self, language: Language, n: Node<'_>, source: &str) {
        preorder(n, |c, _| {
            if is_closure(c, source) {
                return Visit::Skip;
            }
            if let Some(s) = literal(c, source) {
                self.names.push(s);
                return Visit::Skip;
            }
            if matches!(c.kind(), "call_expression" | "method_invocation" | "call") {
                self.call(language, c, source);
            }
            Visit::Descend
        });
    }

    fn call(&mut self, language: Language, c: Node<'_>, source: &str) {
        let Some(name) = called(c, source) else {
            return;
        };
        let args = c.child_by_field_name("arguments").map(named);
        let args = args.unwrap_or_default();
        let handle = |a: &Node<'_>| {
            let text = super::inert::short(*a, source).unwrap_or("");
            match language {
                Language::Go => {
                    text.ends_with(".T()")
                        || a.kind() == "identifier"
                            && ["T", "B", "F"]
                                .iter()
                                .any(|of| source.contains(&format!("{text} *testing.{of}")))
                }
                Language::Python => matches!(text, "self" | "subtests"),
                _ => matches!(text, "t" | "ctx" | "context"),
            }
        };
        let handed = args.iter().any(handle) && args.iter().any(|a| is_closure(*a, source));
        self.of.push((name.to_string(), handed));
    }
}

/// The last name of the function that is called.
fn called<'s>(c: Node<'_>, source: &'s str) -> Option<&'s str> {
    let name = match c.kind() {
        "method_invocation" => node_text(c.child_by_field_name("name")?, source),
        _ => tail(callee(c)?, source),
    };
    let name = name.rsplit(['.', ' ', '\n']).next()?;
    let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    (!name.is_empty() && name.chars().all(is_name)).then_some(name)
}

/// One definition of a function.
struct Defined {
    file: usize,
    starts: bool,
    can_skip: bool,
    calls: BTreeSet<String>,
}

/// The functions of a project that start subtests, by their names.
pub(super) struct Starters {
    of: HashMap<String, Vec<Defined>>,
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
        let mut of: HashMap<String, Vec<Defined>> = HashMap::new();
        for (i, f) in files.iter().enumerate() {
            let with = starts_subtests(f.language, &f.source) || own.contains(&i);
            if !related(f.language, language) || !with {
                continue;
            }
            let Ok(tree) = super::parse_guarded(f.language, &f.source) else {
                continue;
            };
            preorder(tree.root_node(), |n, _| {
                if let Some((name, body)) = defines(n, &f.source) {
                    let text = node_text(body, &f.source);
                    let mut calls = BTreeSet::new();
                    preorder(body, |c, _| {
                        if matches!(c.kind(), "call_expression" | "method_invocation" | "call") {
                            calls.extend(called(c, &f.source).map(str::to_string));
                        }
                        Visit::Descend
                    });
                    of.entry(name.to_string()).or_default().push(Defined {
                        file: i,
                        starts: starts_subtests(f.language, text),
                        can_skip: can_skip(text),
                        calls,
                    });
                }
                Visit::Descend
            });
        }
        let mut all = Self { of };
        all.spread();
        all
    }

    /// One that calls another which starts subtests starts them, too.
    fn spread(&mut self) {
        loop {
            let starts: HashMap<&str, bool> = self
                .of
                .iter()
                .filter(|(_, all)| all.iter().any(|d| d.starts))
                .map(|(name, all)| (name.as_str(), all.iter().any(|d| d.starts && d.can_skip)))
                .collect();
            let mut more: Vec<(String, usize, bool)> = Vec::new();
            for (name, all) in &self.of {
                for (i, d) in all.iter().enumerate() {
                    let by: Vec<bool> = d
                        .calls
                        .iter()
                        .filter_map(|c| starts.get(c.as_str()).copied())
                        .collect();
                    let skips = by.contains(&true);
                    if !by.is_empty() && (!d.starts || skips && !d.can_skip) {
                        more.push((name.clone(), i, skips));
                    }
                }
            }
            if more.is_empty() {
                return;
            }
            for (name, i, skips) in more {
                if let Some(d) = self.of.get_mut(&name).and_then(|all| all.get_mut(i)) {
                    d.starts = true;
                    d.can_skip |= skips;
                }
            }
        }
    }

    /// What a tag in `file` is about whose statement has these calls, if one
    /// of them can start a subtest.
    pub(super) fn handed(
        &self,
        files: &[ScannedFile],
        file: usize,
        line: usize,
        calls: &Calls,
    ) -> Option<Handed> {
        let mut any = false;
        let mut may_skip = calls.can_skip;
        let mut surely = false;
        for (name, handed) in &calls.of {
            let of = self.of.get(name).map_or(&[][..], Vec::as_slice);
            let starting = || of.iter().filter(|d| d.starts);
            if starting().next().is_some() {
                any = true;
                may_skip |= starting().any(|d| d.can_skip);
                let mut here = of.iter().filter(|d| d.file == file);
                surely |= here.next().is_some_and(|d| d.starts) && here.next().is_none();
            } else if *handed && of.is_empty() && !is_defined(files, files[file].language, name) {
                // Of a library, or not found.
                any = true;
            }
        }
        any.then(|| Handed {
            line,
            names: calls.names.clone(),
            may_skip,
            surely,
        })
    }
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
