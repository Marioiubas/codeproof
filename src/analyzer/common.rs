//! The parts the Kotlin, C# and Ruby analyzers share: recording a test
//! with its skip/focus/assertion findings, and counting the assertions in
//! a test body against a per-language predicate.

use super::{extract_requirement_ids, make_finding, node_text};
use crate::dataflow::assertion::{Family, is_tautological};
use crate::dataflow::helpers::FileHelpers;
use crate::model::{FileAnalysis, FindingKind, Severity, TestCase, TestKind};
use tree_sitter::Node;

/// A test found by a language analyzer.
pub(crate) struct FoundTest<'t> {
    pub name: String,
    /// The node the findings point at (the method or the `it` call).
    pub node: Node<'t>,
    /// The code that runs as the test; `None` for a pending test with no body.
    pub body: Option<Node<'t>>,
    pub kind: TestKind,
    /// How the test is declared (`@Disabled`, `xit`, `Skip = "…"`), for messages.
    pub via: String,
    /// Attribute text to read requirement IDs from; its comments are read
    /// for every language in `tags`.
    pub extra_text: Vec<String>,
    /// A hook that runs around the test asserts for it (RSpec
    /// `before { expect(x).to receive(:y) }`).
    pub hook_asserts: bool,
}

/// What a language tells the counter about one node.
pub(crate) enum Assertion {
    /// Not an assertion: look inside it.
    No,
    /// An assertion; its text is judged for tautology.
    Yes,
}

/// Records a test: CP002 for a skipped or pending test, CP016 for a
/// focused one, CP003 when it runs and asserts nothing, CP004 for each
/// assertion that cannot fail.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record_test(
    t: FoundTest<'_>,
    source: &str,
    file: &str,
    family: Family,
    is_assertion: &dyn Fn(Node<'_>) -> Assertion,
    h: &FileHelpers,
    call_name: &dyn Fn(Node<'_>) -> Option<String>,
    out: &mut FileAnalysis,
) {
    let name = t.name.clone();
    let mut req_ids = extract_requirement_ids(&name);
    let push_ids = |text: &str, ids: &mut Vec<String>| {
        for id in extract_requirement_ids(text) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    };
    for text in &t.extra_text {
        push_ids(text, &mut req_ids);
    }
    let skipped = matches!(t.kind, TestKind::Skipped | TestKind::Todo);
    match t.kind {
        TestKind::Skipped => out.findings.push(make_finding(
            FindingKind::SkippedTest,
            Severity::High,
            file,
            t.node,
            &name,
            format!("Test `{name}` is skipped via `{}`", t.via),
            source,
        )),
        TestKind::Todo => out.findings.push(make_finding(
            FindingKind::SkippedTest,
            Severity::High,
            file,
            t.node,
            &name,
            format!("Test `{name}` is pending ({}) and never runs", t.via),
            source,
        )),
        TestKind::Focused => out.findings.push(make_finding(
            FindingKind::FocusedTest,
            Severity::High,
            file,
            t.node,
            &name,
            format!(
                "Test `{name}` is focused via `{}`: the other tests do not run",
                t.via
            ),
            source,
        )),
        TestKind::Normal | TestKind::Parameterised => {}
    }
    let counted = match t.body {
        Some(b) => count_assertions(
            b,
            source,
            file,
            &name,
            family,
            is_assertion,
            h,
            call_name,
            out,
        ),
        None => 0,
    };
    let assertions = if t.hook_asserts {
        counted.max(1)
    } else {
        counted
    };
    if !skipped && assertions == 0 {
        out.findings.push(make_finding(
            FindingKind::AssertionlessTest,
            Severity::High,
            file,
            t.node,
            &name,
            format!(
                "Test `{name}` has no non-tautological assertions{}",
                (t.body.filter(|_| family == Family::CSharp))
                    .and_then(|b| super::cs_tasks::advice(b, source, &h.coroutines))
                    .unwrap_or_default()
            ),
            source,
        ));
    }
    out.tests.push(TestCase {
        only_stand_ins: false,
        reported_as: Vec::new(),
        scope: Vec::new(),
        titles: Vec::new(),
        name,
        file: file.to_string(),
        line: t.node.start_position().row + 1,
        end_line: t.node.end_position().row + 1,
        assertions,
        skipped,
        requirement_ids: req_ids,
        kind: t.kind,
    });
}

/// Counts assertions under `node`, outermost first: an assertion is not
/// searched for nested ones, so a fluent chain counts once. A call to a
/// helper that asserts (from this file or its package) counts too.
#[allow(clippy::too_many_arguments)]
pub(crate) fn count_assertions(
    node: Node<'_>,
    source: &str,
    file: &str,
    test_name: &str,
    family: Family,
    is_assertion: &dyn Fn(Node<'_>) -> Assertion,
    h: &FileHelpers,
    call_name: &dyn Fn(Node<'_>) -> Option<String>,
    out: &mut FileAnalysis,
) -> usize {
    let mut count = 0;
    let inert = super::inert::Inert::of(node, source, family, h);
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        match is_assertion(n) {
            Assertion::Yes => {
                let text = node_text(n, source);
                let called = call_name(n).unwrap_or_default();
                if let Some((subject, value)) =
                    super::hollow::misplaced(n, &called, source, family, h)
                {
                    out.findings.push(make_finding(
                        FindingKind::TautologicalAssertion,
                        Severity::High,
                        file,
                        n,
                        test_name,
                        format!(
                            "`{}` in `{test_name}` only looks at `{subject}`: `{value}` is its message, not the value to compare with; use `assert_equal`",
                            super::clip_chars(text.trim(), 120)
                        ),
                        source,
                    ));
                } else if is_tautological(family, text) {
                    out.findings.push(make_finding(
                        FindingKind::TautologicalAssertion,
                        Severity::High,
                        file,
                        n,
                        test_name,
                        format!("Tautological assertion `{}` in `{test_name}`", text.trim()),
                        source,
                    ));
                } else {
                    count += inert.credit(n, 1);
                }
                continue;
            }
            Assertion::No => {}
        }
        if h.runs_check(n) {
            count += inert.credit(n, 1);
            continue;
        }
        if let Some(callee) = call_name(n)
            && h.asserts_at(&callee, n)
        {
            count += inert.credit(n, 1);
            continue;
        }
        let mut w = n.walk();
        let children: Vec<Node<'_>> = n.children(&mut w).collect();
        stack.extend(children.into_iter().rev());
    }
    inert.note(node, count, out);
    count
}

/// One step along a chain of nodes (a call's receiver chain, an
/// operator's left operands): the chain's answer, or the next node.
pub(crate) enum Link<'t> {
    Done(bool),
    Next(Node<'t>),
}

/// The answers of chain walks, by the kind of walk (a caller's own tag)
/// and the node each started from.
///
/// Every node of a chain (`a().b().c()`, `1 + 1 + … + 1`) shares the
/// answer found further down, so a rule asked about each node in turn
/// walks each link once, not once per node above it: linear rather than
/// quadratic in the chain's length.
#[derive(Default)]
pub(crate) struct ChainMemo(std::cell::RefCell<std::collections::HashMap<(u8, usize), bool>>);

impl ChainMemo {
    /// Follows `step` from `start` until it decides or reaches a node
    /// already answered; every node passed shares that answer.
    pub(crate) fn resolve<'t>(
        &self,
        walk: u8,
        start: Node<'t>,
        step: impl Fn(Node<'t>) -> Link<'t>,
    ) -> bool {
        let mut path = Vec::new();
        let mut cur = start;
        let answer = loop {
            if let Some(&known) = self.0.borrow().get(&(walk, cur.id())) {
                break known;
            }
            path.push((walk, cur.id()));
            match step(cur) {
                Link::Done(answer) => break answer,
                Link::Next(next) => cur = next,
            }
        };
        let mut memo = self.0.borrow_mut();
        for key in path {
            memo.insert(key, answer);
        }
        answer
    }
}

/// What a function's body calls and whether it asserts, for the helper
/// tables (see [`crate::walk::fold_subtrees`]).
#[derive(Default)]
pub(crate) struct CallSummary {
    pub asserts: bool,
    /// It throws an assertion's error when a condition on what it was given
    /// says so: see [`super::guards`].
    pub throws_failure: bool,
    pub callees: std::collections::BTreeSet<String>,
    pub sites: std::collections::BTreeSet<String>,
    /// How it might fail a test: see `FileHelpers::fails_by`.
    pub ways: std::collections::BTreeSet<String>,
    /// The sites, with how many arguments each is given.
    pub calls: std::collections::BTreeSet<(String, u8)>,
    /// The sites that are assertions, going by their name.
    pub named: std::collections::BTreeSet<String>,
    /// It asserts by something other than a call.
    pub asserts_itself: bool,
    /// The functions it names without calling them.
    pub gives: std::collections::BTreeSet<crate::dataflow::defs::Given>,
}

impl CallSummary {
    /// It can fail the test by itself.
    pub fn fails(&mut self) {
        self.ways
            .insert(crate::dataflow::helpers::BY_ITSELF.to_string());
    }

    /// It calls `callee`, which is an assertion when `asserts`.
    pub fn may_fail(&mut self, callee: &str, asserts: bool) {
        if asserts {
            self.named.insert(callee.to_string());
        }
        match crate::dataflow::helpers::way_to_fail(callee) {
            Some(way) => {
                self.ways.insert(way);
            }
            None if asserts => self.fails(),
            None => {}
        }
    }

    /// What it does, for [`crate::dataflow::defs`]. It has a `body`, may
    /// leave its caller something to check (`leaves`), and `imports` says
    /// which names come from another file.
    pub fn judged(
        &self,
        body: Node<'_>,
        source: &str,
        leaves: bool,
        imports: impl Fn(&str) -> bool,
    ) -> crate::dataflow::defs::Judged {
        let stub = super::guards::is_stub(body, source);
        let mut ways = self.ways.clone();
        ways.extend(self.sites.iter().filter(|s| imports(s)).cloned());
        if leaves {
            ways.insert(crate::dataflow::helpers::BY_ITSELF.to_string());
        }
        crate::dataflow::defs::Judged {
            asserts: self.throws_failure || (self.asserts_itself && !stub),
            named: if stub {
                Default::default()
            } else {
                self.named.clone()
            },
            ways: Some(ways),
            calls: self.calls.clone(),
            gives: self.gives.clone(),
            ..Default::default()
        }
    }

    /// The call `c` is given functions by name.
    pub fn hands_over(&mut self, c: Node<'_>, source: &str, family: Family) {
        let given = crate::dataflow::references::given(c, source, family);
        (self.gives).extend(given.into_iter().map(|r| (r.name, r.to, r.nth)));
    }

    /// It holds `statement`, a `throw` whose exception reaches the test.
    pub fn throws<'t>(
        &mut self,
        statement: Node<'t>,
        guards: &super::guards::Guards<'t, '_>,
        source: &str,
    ) {
        self.fails();
        self.throws_failure |=
            crate::dataflow::helpers::throws_assertion_error(node_text(statement, source))
                && guards.checks(statement);
    }

    /// Whether the function whose body this is asserts something.
    pub fn is_check(&self, body: Node<'_>, source: &str) -> bool {
        (self.asserts && !super::guards::is_stub(body, source)) || self.throws_failure
    }

    /// Adds what a body nested in this one calls.
    pub fn merge(&mut self, inner: &Self) {
        self.asserts |= inner.asserts;
        self.throws_failure |= inner.throws_failure;
        self.callees.extend(inner.callees.iter().cloned());
        self.sites.extend(inner.sites.iter().cloned());
        self.ways.extend(inner.ways.iter().cloned());
        self.calls.extend(inner.calls.iter().cloned());
        self.named.extend(inner.named.iter().cloned());
        self.asserts_itself |= inner.asserts_itself;
        self.gives.extend(inner.gives.iter().cloned());
    }
}

/// For each of `targets`, the nodes of its subtree that `keep` accepts, in
/// the order [`descendants`] lists them, worked out in one walk of `root`
/// (see [`crate::walk::fold_subtrees`]): a rule that reads every function
/// body reads a body nested a thousand deep once, not a thousand times.
pub(crate) type SubtreeHits<'t> = std::collections::HashMap<usize, Vec<Node<'t>>>;

pub(crate) fn subtree_hits<'t>(
    root: Node<'t>,
    targets: impl Fn(Node<'t>) -> Option<Node<'t>>,
    keep: impl Fn(Node<'t>) -> bool,
) -> SubtreeHits<'t> {
    let order = descendants(root);
    let targets: std::collections::HashSet<usize> = order
        .iter()
        .filter_map(|n| targets(*n))
        .map(|t| t.id())
        .collect();
    let mut hits = crate::walk::fold_subtrees(
        root,
        &targets,
        |n, acc: &mut Vec<Node<'t>>| {
            if keep(n) {
                acc.push(n);
            }
        },
        |outer, inner| outer.extend(inner.iter().copied()),
    );
    if hits.values().any(|h| h.len() > 1) {
        let at: std::collections::HashMap<usize, usize> =
            order.iter().enumerate().map(|(i, n)| (n.id(), i)).collect();
        for h in hits.values_mut() {
            h.sort_by_key(|n| at[&n.id()]);
        }
    }
    hits
}

/// Every node under `root`, without recursion.
pub(crate) fn descendants(root: Node<'_>) -> Vec<Node<'_>> {
    let mut all = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        all.push(n);
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    all
}

/// True when the block holds nothing but its braces and comments.
pub(crate) fn is_empty_block(block: Node<'_>) -> bool {
    let mut w = block.walk();
    block
        .children(&mut w)
        .all(|c| matches!(c.kind(), "{" | "}") || c.kind().contains("comment"))
}

/// A catch variable named to say the exception is dropped on purpose.
pub(crate) fn is_ignored_name(name: &str) -> bool {
    matches!(
        name.trim(),
        "ignored" | "ignore" | "expected" | "unused" | "_" | "_e" | "_ex" | "_ignored"
    )
}

/// The contents of the string literals in `text` (`"…"`, `'…'`, `` `…` ``,
/// with C# `$"…"`/`@"…"` reading as `"…"`).
fn string_literals(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let q = bytes[i];
        if matches!(q, b'"' | b'\'' | b'`') {
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() && bytes[j] != q {
                j += if bytes[j] == b'\\' { 2 } else { 1 };
            }
            let end = j.min(bytes.len());
            out.push(&text[start..end]);
            i = end + 1;
        } else {
            i += 1;
        }
    }
    out
}

/// True when a thrown or raised error's message says the code is
/// unfinished. Ordinary messages that merely mention a domain word
/// (`"Todo 5 not found"`, `"stub resolver offline"`) are not placeholders:
/// - `TODO`, `FIXME`, `TBD` or `XXX` written in capitals as a word;
/// - a message that is only `todo`, `stub`, `placeholder` or `fixme`, or
///   starts with one followed by `:` (`"todo: wire up"`);
/// - "not implemented", "not yet implemented", "unimplemented",
///   "implement me", "to be implemented" (unless `generic` is false, for
///   messages built by interpolation in abstract dispatch).
pub(crate) fn is_placeholder_message(text: &str, generic: bool) -> bool {
    string_literals(text).into_iter().any(|lit| {
        let words = lit.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        if words
            .clone()
            .any(|w| matches!(w, "TODO" | "FIXME" | "TBD" | "XXX"))
        {
            return true;
        }
        let lower = lit.trim().to_ascii_lowercase();
        let bare = lower.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        for marker in ["todo", "fixme", "stub", "placeholder", "tbd"] {
            if bare == marker || lower.starts_with(&format!("{marker}:")) {
                return true;
            }
        }
        generic
            && [
                "not implemented",
                "not yet implemented",
                "unimplemented",
                "to be implemented",
            ]
            .iter()
            .any(|p| lower.contains(p))
            || generic && super::says_implement_me(&lower)
    })
}

/// A name that says it is a mock, fake or stub: the prefix must end a word
/// (`mockUser`, `FakeClock`, `stub_api`, `Stub`), so `stubborn_retry` and
/// `faker` are not.
pub(crate) fn is_mock_name(name: &str) -> bool {
    let boundary = |rest: &str| {
        rest.chars()
            .next()
            .is_none_or(|c| c == '_' || c.is_ascii_uppercase() || c.is_ascii_digit())
    };
    ["mock", "fake", "stub"].iter().any(|p| {
        if name.len() < p.len()
            || !name.is_char_boundary(p.len())
            || !name[..p.len()].eq_ignore_ascii_case(p)
        {
            return false;
        }
        let rest = &name[p.len()..];
        // `mockedPayment`, `fakesRepo`, `stubbedClock`: an inflection still
        // names a double; `mockery` or `faker` does not end a word.
        boundary(rest)
            || ["ed", "s", "ing", "bed"]
                .iter()
                .any(|sfx| rest.starts_with(sfx) && boundary(&rest[sfx.len()..]))
    })
}
