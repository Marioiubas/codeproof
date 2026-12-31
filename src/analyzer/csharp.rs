//! C#: xUnit, NUnit and MSTest test methods, and the production rules
//! (placeholders, swallowed exceptions, mocks).

use super::common::{self, Assertion, ChainMemo, FoundTest, Link};
use super::table_rows::Piece;
use super::{make_finding, node_text};
use crate::dataflow::assertion::Family;
use crate::dataflow::helpers::FileHelpers;
use crate::model::{FileAnalysis, FindingKind, Severity, TestKind};
use tree_sitter::Node;

pub fn analyze(
    root: Node<'_>,
    source: &str,
    file: &str,
    is_test_file: bool,
    package: Option<&FileHelpers>,
    out: &mut FileAnalysis,
) {
    let h = &file_helpers(root, source).with_package(package);
    let tests = analyze_with(root, source, file, is_test_file, h, out);
    crate::dataflow::analyze_csharp_tests(root, source, file, h, &tests, out);
}

/// The syntax rules over `root` with the file's helpers already built;
/// returns the tests for the data-flow pass, in source order.
pub(crate) fn analyze_with<'t>(
    root: Node<'t>,
    source: &str,
    file: &str,
    is_test_file: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) -> Vec<crate::dataflow::DfTest<'t>> {
    let mut tests = Vec::new();
    let links = &crate::walk::Links::new(root);
    for n in common::descendants(root) {
        if matches!(
            n.kind(),
            "property_declaration" | "indexer_declaration" | "constructor_declaration"
        ) {
            if !is_test_file && !in_interface(n, links) {
                let name = n
                    .child_by_field_name("name")
                    .map_or("this", |x| node_text(x, source).trim());
                body_issues(n, name, source, file, out);
            }
            continue;
        }
        if n.kind() != "method_declaration" {
            continue;
        }
        let name = method_name(n, source);
        if let Some((kind, via)) =
            test_attribute(n, source).map(|(kind, via)| match class_skip(n, links, source) {
                Some(skip) if kind != TestKind::Skipped => (TestKind::Skipped, skip),
                _ => (kind, via),
            })
        {
            let attrs = attributes(n, source);
            // MSTest `[ExpectedException(typeof(E))]` fails unless E is thrown.
            let expects_throw = attrs.iter().any(|a| {
                let name = a.split('(').next().unwrap_or("").trim();
                matches!(
                    name.rsplit('.').next().unwrap_or(name),
                    "ExpectedException" | "ExpectedExceptionAttribute"
                )
            });
            // NUnit compares what the method returns with `ExpectedResult`.
            let returns = n.child_by_field_name("returns").is_some_and(|r| {
                let r = node_text(r, source).trim();
                let last = r.rsplit('.').next().unwrap_or(r);
                !matches!(last, "void" | "Task" | "ValueTask")
            });
            // Or with `new TestCaseData(1, 2).Returns(3)`: it does not run a
            // case of a method that returns something, unless the case says
            // what.
            let expects_result = returns
                && attrs.iter().any(|a| {
                    value_of(&code_of(a).0, "ExpectedResult").is_some()
                        || attribute_name(a) == "TestCaseSource"
                });
            let t = FoundTest {
                name,
                node: n,
                body: method_body(n),
                kind,
                via,
                extra_text: attrs,
                hook_asserts: expects_throw || expects_result,
            };
            if let (Some(body), TestKind::Normal | TestKind::Parameterised | TestKind::Focused) =
                (t.body, t.kind)
            {
                tests.push(crate::dataflow::DfTest {
                    name: t.name.clone(),
                    node: n,
                    body,
                    checked_outside: t.hook_asserts,
                });
            }
            let memo = ChainMemo::default();
            common::record_test(
                t,
                source,
                file,
                Family::CSharp,
                &|x| {
                    if unawaited(x, links, source, h.records_failures) || is_hollow(x, source, h) {
                        return Assertion::No;
                    }
                    if throws_failure(x, links, source) {
                        return Assertion::Yes;
                    }
                    assertion_in(x, source, &memo)
                },
                h,
                &|x| written_callee(x, source),
                out,
            );
        } else if !is_test_file && !in_interface(n, links) {
            production_method(n, links, &name, source, file, out);
        }
    }
    // `descendants` lists nodes last-first; analyse in source order.
    tests.sort_by_key(|t| t.node.start_byte());
    tests
}

/// NUnit `[Ignore]`/`[Explicit]` on a fixture, or `[TestFixture(Ignore = "…")]`
/// for each time that it is run, MSTest `[Ignore]` on a `[TestClass]`: it skips
/// every test the class declares, as on a method. (xUnit has no class skip.)
/// Memoized in `links`.
fn class_skip<'t>(n: Node<'t>, links: &crate::walk::Links<'t>, source: &str) -> Option<String> {
    let skip = |c: Node<'_>| -> Option<String> {
        if !matches!(c.kind(), "class_declaration" | "record_declaration") {
            return None;
        }
        let all = attributes(c, source);
        let marked = all.iter().find(|a| {
            crate::packs::is_skip("csharp", attribute_name(a))
                || crate::packs::is_skip("csharp", a.split('(').next().unwrap_or(a).trim())
        });
        let mut fixtures = (all.iter())
            .filter(|a| matches!(attribute_name(a), "TestFixture" | "TestFixtureSource"));
        let first = fixtures.clone().next();
        let each = first.filter(|_| fixtures.all(|a| mark(a) == Mark::Always));
        marked.or(each).map(|a| format!("[{a}]"))
    };
    links
        .nearest(crate::walk::fact::CS_SKIPPED_CLASS, n, |c| {
            skip(c).is_some()
        })
        .and_then(skip)
}

fn in_interface<'t>(n: Node<'t>, links: &crate::walk::Links<'t>) -> bool {
    links
        .nearest(crate::walk::fact::CS_TYPE_OR_INTERFACE, n, |p| {
            matches!(
                p.kind(),
                "interface_declaration"
                    | "class_declaration"
                    | "struct_declaration"
                    | "record_declaration"
            )
        })
        .is_some_and(|p| p.kind() == "interface_declaration")
}

fn method_name(n: Node<'_>, source: &str) -> String {
    n.child_by_field_name("name")
        .map(|x| node_text(x, source).trim().to_string())
        .unwrap_or_else(|| "<anonymous>".into())
}

/// The block body, or the expression of `=> expr;`.
fn method_body(n: Node<'_>) -> Option<Node<'_>> {
    n.child_by_field_name("body").or_else(|| {
        let mut w = n.walk();
        n.children(&mut w)
            .find(|c| c.kind() == "arrow_expression_clause")
    })
}

fn attributes(n: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut w = n.walk();
    for list in n.children(&mut w).filter(|c| c.kind() == "attribute_list") {
        let mut w2 = list.walk();
        for a in list
            .named_children(&mut w2)
            .filter(|c| c.kind() == "attribute")
        {
            out.push(node_text(a, source).trim().to_string());
        }
    }
    out
}

/// The attribute's class name: `Xunit.FactAttribute(Skip = "x")` → `Fact`.
fn attribute_name(a: &str) -> &str {
    // `ClassData<Rows>`.
    let path = a.split(['(', '<']).next().unwrap_or(a).trim();
    let last = path.rsplit('.').next().unwrap_or(path);
    last.strip_suffix("Attribute").unwrap_or(last)
}

/// What an attribute of a test, or of one of its rows, says of skipping it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    No,
    /// Under a condition, or until a day that may be over: it can run.
    Sometimes,
    Always,
}

/// The code of an attribute without its comments, with `"` for each text, and
/// the texts.
fn code_of(attribute: &str) -> (String, Vec<String>) {
    let (mut code, mut texts) = (String::new(), Vec::new());
    for piece in super::table_rows::pieces(attribute.chars()) {
        match piece {
            Piece::Code(c) if c.is_whitespace() => {}
            Piece::Code(c) => code.push(c),
            Piece::Text(text) => {
                code.push('"');
                texts.push(text);
            }
        }
    }
    (code, texts)
}

/// Where the value of a named argument begins in what [`code_of`] gives.
/// `Skip = null` and `Explicit = false` say nothing.
fn value_of(code: &str, name: &str) -> Option<usize> {
    let mut starts = ['(', ',']
        .into_iter()
        .filter_map(|c| Some(code.find(&format!("{c}{name}="))? + name.len() + 2));
    starts.find(|&at| {
        let word = code[at..].split(|c: char| !(c.is_alphanumeric() || c == '_'));
        !matches!(word.into_iter().next(), Some("null" | "false"))
    })
}

/// What `attribute` says: `TestCase(1, Ignore = "flaky")`.
pub(super) fn mark(attribute: &str) -> Mark {
    let (code, texts) = code_of(attribute);
    let value = |name: &str| value_of(&code, name);
    const SKIPS: [&str; 5] = [
        "Ignore",
        "IgnoreReason",
        "Skip",
        "IgnoreMessage",
        "Explicit",
    ];
    // NUnit: the day until which it is ignored.
    let is_over = |at: usize| {
        let day = texts.get(code[..at].matches('"').count());
        !(code[at..].starts_with('"') && day.is_some_and(|d| is_to_come(d)))
    };
    // xUnit runs what has an empty reason.
    let is_empty = |at: usize| {
        let text = texts.get(code[..at].matches('"').count());
        code[at..].trim_start_matches(['@', '$']).starts_with('"')
            && text.is_some_and(|t| t.trim_matches(['"', '@', '$']).is_empty())
    };
    let skips = |n: &&str| value(n).is_some_and(|at| *n != "Skip" || !is_empty(at));
    if !SKIPS.iter().any(skips) {
        Mark::No
    } else if value("SkipUnless").is_some()
        || value("SkipWhen").is_some()
        || value("Until").is_some_and(is_over)
    {
        Mark::Sometimes
    } else {
        Mark::Always
    }
}

/// Whether `"2030-01-31"` is still to come. A day that is written otherwise
/// may be over.
fn is_to_come(day: &str) -> bool {
    let today = jiff::Timestamp::now()
        .to_zoned(jiff::tz::TimeZone::UTC)
        .date();
    let day = day.get(1..11);
    let day = day.and_then(|d| d.parse::<jiff::civil::Date>().ok());
    day.is_some_and(|d| d > today)
}

/// Whether a test runs only for the rows given here, and each of them is
/// skipped.
fn every_row_skipped(attrs: &[String]) -> bool {
    let mut rows = 0;
    for a in attrs {
        match attribute_name(a) {
            // Of the last four, one mark skips all rows.
            "TestCase" | "InlineData" | "DataRow" | "MemberData" | "ClassData"
            | "TestCaseSource" | "DynamicData" => {
                if mark(a) != Mark::Always {
                    return false;
                }
                rows += 1;
            }
            // These give no rows. Any other attribute may (xUnit's
            // `DataAttribute` is made to be derived from).
            "Test" | "Fact" | "Theory" | "TestMethod" | "DataTestMethod" | "Category"
            | "TestCategory" | "Trait" | "Description" | "Author" | "Property" | "TestProperty"
            | "Order" | "Timeout" | "MaxTime" | "Retry" | "Repeat" | "Parallelizable"
            | "NonParallelizable" | "DoNotParallelize" | "DisplayName" | "TestOf" | "Obsolete"
            | "SuppressMessage" | "Platform" | "Apartment" | "Culture" | "SetCulture"
            | "Priority" | "Owner" | "WorkItem" => {}
            _ => return false,
        }
    }
    rows > 0
}

/// `if (sum != 3) throw new XunitException("…")`: the error that a framework
/// fails a test with, under a condition. In a `catch` it passes on another.
fn throws_failure<'t>(throw: Node<'t>, links: &crate::walk::Links<'t>, source: &str) -> bool {
    if !matches!(throw.kind(), "throw_statement" | "throw_expression") {
        return false;
    }
    let ty = throw
        .named_child(0)
        .and_then(|e| e.child_by_field_name("type"))
        .map_or("", |t| node_text(t, source).trim());
    if !matches!(
        ty.rsplit('.').next().unwrap_or(ty),
        "XunitException" | "AssertionException" | "AssertFailedException"
    ) {
        return false;
    }
    let mut at = links.parent(throw);
    for _ in 0..32 {
        let Some(n) = at else { return false };
        match n.kind() {
            "if_statement"
            | "switch_section"
            | "switch_expression_arm"
            | "conditional_expression" => return true,
            "catch_clause" | "lambda_expression" | "method_declaration" => return false,
            _ => at = links.parent(n),
        }
    }
    false
}

/// An assertion that returns a task, as a statement of its own: the test
/// ends before the task does. NUnit's `Assert.ThrowsAsync` waits by itself.
fn unawaited<'t>(
    call: Node<'t>,
    links: &crate::walk::Links<'t>,
    source: &str,
    nunit: bool,
) -> bool {
    if call.kind() != "invocation_expression" {
        return false;
    }
    let Some(f) = call
        .child_by_field_name("function")
        .filter(|f| f.kind() == "member_access_expression")
    else {
        return false;
    };
    let part = |field: &str| {
        f.child_by_field_name(field)
            .map(|x| node_text(x, source))
            .unwrap_or("")
    };
    let name = part("name");
    if !name
        .split('<')
        .next()
        .is_some_and(|n| n.trim().ends_with("Async"))
        || (nunit && part("expression").rsplit('.').next() == Some("Assert"))
    {
        return false;
    }
    match links.parent(call) {
        Some(p) if p.kind() == "expression_statement" => true,
        // `_ = Assert.ThrowsAsync(…);`
        Some(p) if p.kind() == "assignment_expression" => p
            .child_by_field_name("left")
            .is_some_and(|l| node_text(l, source).trim() == "_"),
        _ => false,
    }
}

/// The test kind from the method's attributes, and the attribute that
/// decides it.
fn test_attribute(n: Node<'_>, source: &str) -> Option<(TestKind, String)> {
    let attrs = attributes(n, source);
    let mut kind = None;
    let mut via = String::new();
    for a in &attrs {
        let k = match attribute_name(a) {
            "Fact" | "Test" | "TestMethod" | "SkippableFact" => TestKind::Normal,
            "Theory" | "TestCase" | "TestCaseSource" | "DataTestMethod" | "SkippableTheory"
            | "InlineData" | "DataRow" | "MemberData" | "ClassData" | "DynamicData" => {
                TestKind::Parameterised
            }
            _ => continue,
        };
        // `[Theory]` with `[InlineData]` rows is parameterised whatever
        // order the attributes come in.
        if kind.is_none() || k == TestKind::Parameterised {
            kind = Some(k);
            via = format!("[{a}]");
        }
    }
    let kind = kind?;
    if every_row_skipped(&attrs) {
        return Some((TestKind::Skipped, via));
    }
    for a in &attrs {
        let name = attribute_name(a);
        // xUnit `[Fact(Skip = "…")]`; NUnit/MSTest `[Ignore]`, NUnit
        // `[Explicit]` (runs only when named).
        let is_xunit = name.ends_with("Fact") || name.ends_with("Theory");
        let skip_arg = is_xunit && mark(a) == Mark::Always && !is_empty_constant(a, n, source);
        if skip_arg
            || crate::packs::is_skip("csharp", name)
            || crate::packs::is_skip("csharp", a.split('(').next().unwrap_or(a).trim())
        {
            return Some((TestKind::Skipped, format!("[{a}]")));
        }
    }
    Some((kind, via))
}

/// `Skip = Reason`, where the class has `const string Reason = "";`.
fn is_empty_constant(attribute: &str, test: Node<'_>, source: &str) -> bool {
    /// How many members of the class are looked at for one test.
    const MEMBERS: usize = 100;
    let (code, _) = code_of(attribute);
    let Some(at) = value_of(&code, "Skip") else {
        return false;
    };
    let name = code[at..].split([',', ')']).next().unwrap_or("");
    let Some(class) = test.parent().filter(|_| !name.contains('"')) else {
        return false;
    };
    let mut w = class.walk();
    class.named_children(&mut w).take(MEMBERS).any(|m| {
        let said: String = match m.kind() {
            "field_declaration" => node_text(m, source).split_whitespace().collect(),
            _ => return false,
        };
        let value = said.split_once(&format!("conststring{name}="));
        value.is_some_and(|(_, v)| matches!(v, "\"\";" | "@\"\";" | "null;" | "string.Empty;"))
    })
}

/// `Assert.Equal`, `Assert.That`, `x.Should().Be(…)` (FluentAssertions),
/// `x.ShouldBe(…)` (Shouldly), `mock.Verify(…)` (Moq),
/// `sub.Received().Send(…)` (NSubstitute), `Verify(result)` (snapshots).
/// Chain walks are shared through `memo` (see [`ChainMemo`]), as the
/// rules ask about every node of a body.
pub(crate) fn assertion_in(n: Node<'_>, source: &str, memo: &ChainMemo) -> Assertion {
    if n.kind() != "invocation_expression" {
        return Assertion::No;
    }
    if memo.resolve(0, n, |c| assertion_link(c, source)) {
        Assertion::Yes
    } else {
        Assertion::No
    }
}

/// One invocation of a chain: asserts, ends the chain, or hands on to the
/// invocation it is called on.
fn assertion_link<'t>(c: Node<'t>, source: &str) -> Link<'t> {
    let Some(f) = c.child_by_field_name("function") else {
        return Link::Done(false);
    };
    let (name, recv) = match f.kind() {
        "member_access_expression" => (
            f.child_by_field_name("name")
                .map(|x| node_text(x, source))
                .unwrap_or(""),
            f.child_by_field_name("expression"),
        ),
        "identifier" | "generic_name" => (node_text(f, source), None),
        _ => return Link::Done(false),
    };
    let name = name.split('<').next().unwrap_or(name).trim();
    let class = recv.map(|r| node_text(r, source).trim()).unwrap_or("");
    let class_last = class.rsplit('.').next().unwrap_or(class);
    // `Assert.Inconclusive`, `Assert.Ignore` and `Assert.Pass` end the
    // test without checking anything.
    if class_last == "Assert" && matches!(name, "Inconclusive" | "Ignore" | "Pass") {
        return Link::Done(false);
    }
    if is_assertion_class(class_last) {
        return Link::Done(true);
    }
    // Moq: `Verify(x => x.Save(), Times.AtLeast(0))` holds of any number.
    if matches!(name, "Verify" | "VerifyLog")
        && c.child_by_field_name("arguments")
            .and_then(|a| a.named_child(a.named_child_count().checked_sub(1)?))
            .is_some_and(|last| super::inert::tail(last, source).ends_with("Times.AtLeast(0)"))
    {
        return Link::Done(false);
    }
    // Playwright: `Expect(page).Not.ToHaveURLAsync(…)`.
    if is_playwright_check(name) {
        let on = recv.map(|r| match r.child_by_field_name("name") {
            Some(n) if node_text(n, source) == "Not" => {
                r.child_by_field_name("expression").unwrap_or(r)
            }
            _ => r,
        });
        return Link::Done(on.is_some_and(|r| {
            r.kind() == "invocation_expression"
                && r.child_by_field_name("function").is_some_and(|f| {
                    super::inert::tail(f, source).rsplit('.').next() == Some("Expect")
                })
        }));
    }
    // Roslyn's `new VerifyCS.Test { … }.RunAsync()`.
    if name == "RunAsync"
        && recv.is_some_and(|r| {
            r.kind() == "object_creation_expression"
                && r.child_by_field_name("type").is_some_and(|t| {
                    super::inert::short(t, source)
                        .and_then(|ty| ty.split('<').next())
                        .is_some_and(is_roslyn_test)
                })
        })
    {
        return Link::Done(true);
    }
    // Snapshooter: `Snapshot.Match(x)`.
    if class_last == "Snapshot" && name == "Match" {
        let given = c.child_by_field_name("arguments");
        let given = given.and_then(|a| a.named_child(0)?.named_child(0));
        return Link::Done(!given.is_some_and(|g| g.kind().ends_with("_literal")));
    }
    // Moq.ILogger: `log.VerifyLog(l => l.LogInformation("paid"))`.
    let on_logger = |c: Node<'_>| {
        c.child_by_field_name("arguments")
            .and_then(|a| a.named_child(0)?.named_child(0))
            .is_some_and(|g| g.kind() == "lambda_expression")
    };
    if name == "Should"
        || (name == "VerifyLog" && on_logger(c))
        || (name.starts_with("Should") && recv.is_some())
        || name == "Verify"
        || is_exact_assertion(name)
    {
        return Link::Done(true);
    }
    called_on(recv).map_or(Link::Done(false), Link::Next)
}

fn is_assertion_class(name: &str) -> bool {
    matches!(
        name,
        "Assert"
            | "ClassicAssert"
            | "CollectionAssert"
            | "StringAssert"
            | "FileAssert"
            | "DirectoryAssert"
            // Shouldly: `Should.Throw<T>(…)`, `Should.NotThrow(…)`.
            | "Should"
            // NSubstitute: `Received.InOrder(() => …)`.
            | "Received"
    )
}

/// The names of libraries' assertions that are methods of what they check.
/// `Verify` is not one: many projects have their own.
fn is_exact_assertion(name: &str) -> bool {
    matches!(
            name,
            "VerifyAll"
                | "VerifyNoOtherCalls"
                | "Received"
                | "DidNotReceive"
                | "ReceivedWithAnyArgs"
                | "DidNotReceiveWithAnyArgs"
                // Moq property and event verification.
                | "VerifySet"
                | "VerifyGet"
                | "VerifyAdd"
                | "VerifyRemove"
                // HttpClient: throws unless the status is 2xx.
                | "EnsureSuccessStatusCode"
                // bUnit: throws unless the markup is the expected one.
                | "MarkupMatches"
                // The same when it does not come to be so.
                | "WaitForState"
                | "WaitForElement"
                | "WaitForElements"
                // FsCheck: `Prop.ForAll<int>(…).QuickCheckThrowOnFailure()`.
                | "QuickCheckThrowOnFailure"
                | "VerboseCheckThrowOnFailure"
                | "QuickThrowOnFailure"
                | "VerboseThrowOnFailure"
                // Snapshooter: `x.MatchSnapshot()`.
                | "MatchSnapshot"
                // Roslyn's analyzer tests.
                | "VerifyAnalyzerAsync"
                | "VerifyCodeFixAsync"
                | "VerifyRefactoringAsync"
        )
        // FakeItEasy: `A.CallTo(…).MustHaveHappenedOnceExactly()`.
        || name.starts_with("MustHaveHappened")
        || name.starts_with("MustNotHaveHappened")
}

/// Down the chain: `x.Should().Be(y)`, `sub.Received().Send(m)`.
fn called_on(recv: Option<Node<'_>>) -> Option<Node<'_>> {
    let recv = recv?;
    match recv.kind() {
        "member_access_expression" => recv.child_by_field_name("expression"),
        _ => Some(recv),
    }
    .filter(|r| r.kind() == "invocation_expression")
}

/// Whether a call is an assertion of a library and none of the project's, by
/// what it is called on or by its exact name: `Assert.Equal(…)`,
/// `x.ShouldBe(…)`, `x.Should().Be(…)`, `mock.VerifyAll()`. Not one that only
/// looks like it (`order.ShouldBePaid()`), and none that gives a task, which
/// says so in its name: `Assert.ThrowsAsync(…)`.
pub(super) fn is_of_library(n: Node<'_>, source: &str, memo: &ChainMemo) -> bool {
    fn parts<'t, 's>(c: Node<'t>, source: &'s str) -> Option<(&'s str, Option<Node<'t>>)> {
        let f = c.child_by_field_name("function")?;
        let name = node_text(f.child_by_field_name("name")?, source);
        let name = name.split('<').next().unwrap_or(name).trim();
        Some((name, f.child_by_field_name("expression")))
    }
    let Some((name, on)) = parts(n, source) else {
        return false;
    };
    // `sub.Received().SendAsync(m)` of NSubstitute checks at once.
    let received = || {
        let on = called_on(on).and_then(|c| parts(c, source));
        on.is_some_and(|(name, _)| name.contains("Receive"))
    };
    matches!(assertion_in(n, source, memo), Assertion::Yes)
        && (!name.ends_with("Async") || received())
        && memo.resolve(1, n, |c| {
            let Some((name, on)) = parts(c, source) else {
                return Link::Done(false);
            };
            let class = on.map_or("", |o| node_text(o, source).trim());
            // Moq's own takes `x => …` or nothing.
            let moq = || {
                let given = c.child_by_field_name("arguments");
                let given = given.and_then(|a| a.named_child(0)?.named_child(0));
                given.is_none_or(|a| {
                    let of = a.child_by_field_name("parameters");
                    of.is_some_and(|p| node_text(p, source) != "()")
                })
            };
            if is_assertion_class(class.rsplit('.').next().unwrap_or(class))
                || name == "Should"
                || is_exact_assertion(name)
                || is_shouldly(name)
                || name == "Verify" && moq()
            {
                return Link::Done(class != "this");
            }
            called_on(on).map_or(Link::Done(false), Link::Next)
        })
}

/// The checks of Shouldly. Another `x.ShouldBePaid()` is the project's own.
fn is_shouldly(name: &str) -> bool {
    let Some(check) = name.strip_prefix("Should") else {
        return false;
    };
    let check = check.strip_prefix("Not").unwrap_or(check);
    matches!(
        check,
        "AllBe"
            | "Be"
            | "BeAssignableTo"
            | "BeEmpty"
            | "BeEquivalentTo"
            | "BeFalse"
            | "BeGreaterThan"
            | "BeGreaterThanOrEqualTo"
            | "BeInOrder"
            | "BeInRange"
            | "BeLessThan"
            | "BeLessThanOrEqualTo"
            | "BeNegative"
            | "BeNull"
            | "BeNullOrEmpty"
            | "BeNullOrWhiteSpace"
            | "BeOfType"
            | "BeOneOf"
            | "BePositive"
            | "BeSameAs"
            | "BeSubsetOf"
            | "BeTrue"
            | "BeUnique"
            | "Contain"
            | "ContainKey"
            | "ContainKeyAndValue"
            | "EndWith"
            | "HaveFlag"
            | "HaveSingleItem"
            | "Match"
            | "SatisfyAllConditions"
            | "StartWith"
            | "Throw"
    )
}

/// The checks of Playwright's `Expect(…)`, which fail the test. Another
/// library's `Expect(x).ToSettleAsync()` is not one.
fn is_playwright_check(name: &str) -> bool {
    let Some(check) = name.strip_suffix("Async") else {
        return false;
    };
    matches!(
        check,
        "ToBeAttached"
            | "ToBeChecked"
            | "ToBeDisabled"
            | "ToBeEditable"
            | "ToBeEmpty"
            | "ToBeEnabled"
            | "ToBeFocused"
            | "ToBeHidden"
            | "ToBeInViewport"
            | "ToBeOK"
            | "ToBeVisible"
            | "ToContainClass"
            | "ToContainText"
            | "ToHaveAccessibleDescription"
            | "ToHaveAccessibleErrorMessage"
            | "ToHaveAccessibleName"
            | "ToHaveAttribute"
            | "ToHaveClass"
            | "ToHaveCount"
            | "ToHaveCSS"
            | "ToHaveId"
            | "ToHaveJSProperty"
            | "ToHaveRole"
            | "ToHaveText"
            | "ToHaveTitle"
            | "ToHaveURL"
            | "ToHaveValue"
            | "ToHaveValues"
            | "ToMatchAriaSnapshot"
    )
}

/// Whether a type is one of Roslyn's test classes by its name:
/// `CSharpAnalyzerTest`, or the `Test` of a verifier (`VerifyCS.Test`). A
/// `LoadTest` runs something else.
fn is_roslyn_test(ty: &str) -> bool {
    let (on, last) = ty.trim().rsplit_once('.').unwrap_or(("", ty.trim()));
    let kinds = ["Analyzer", "CodeFix", "CodeRefactoring", "SourceGenerator"];
    match last.strip_suffix("Test") {
        Some("") => on.contains("Verif"),
        Some(kind) => kinds.iter().any(|k| kind.ends_with(k)),
        None => false,
    }
}

pub(crate) fn written_callee(n: Node<'_>, source: &str) -> Option<String> {
    if n.kind() != "invocation_expression" {
        return None;
    }
    let f = n.child_by_field_name("function")?;
    let text = node_text(f, source);
    // A chain too long to be written out at each of its links.
    if text.len() > crate::dataflow::owners::LONGEST {
        let name = node_text(f.child_by_field_name("name")?, source);
        return Some(format!("….{}", name.split('<').next().unwrap_or(name)));
    }
    let text = text.split('<').next().unwrap_or(text);
    Some(crate::dataflow::helpers::as_written(text))
}

/// Whether `n` calls a method of the project that checks nothing.
pub(crate) fn is_hollow(n: Node<'_>, source: &str, h: &FileHelpers) -> bool {
    let Some(c) = written_callee(n, source) else {
        return false;
    };
    is_own(&c, h)
        || (!h.hollow.is_empty() || h.verdict(n).is_some())
            && (h.hollow_at(&c, n) || h.starts_own_chain(&c))
}

/// Whether a check that is known by its library's name alone is a method of
/// the project, which nothing shows to assert.
fn is_own(callee: &str, h: &FileHelpers) -> bool {
    let name = callee.rsplit('.').next().unwrap_or(callee);
    match name {
        "Match" => callee == "Snapshot.Match" && h.production.contains("Snapshot"),
        "MatchSnapshot"
        | "VerifyLog"
        | "VerifyAnalyzerAsync"
        | "VerifyCodeFixAsync"
        | "VerifyRefactoringAsync" => {
            (h.no_return.contains(name) || h.returns_value.contains(name))
                && !h.asserting.contains(name)
        }
        _ => false,
    }
}

fn has_modifier(n: Node<'_>, source: &str, word: &str) -> bool {
    let mut w = n.walk();
    n.children(&mut w)
        .any(|c| c.kind() == "modifier" && node_text(c, source).trim() == word)
}

/// C# marks no interface implementation: an explicit implementation
/// (`void IDisposable.Dispose() { }`), any method of a type with a base
/// list (`class C : IObserver<int>`), or a hook in an abstract class may be
/// empty on purpose.
fn implements_or_hooks<'t>(m: Node<'t>, links: &crate::walk::Links<'t>, source: &str) -> bool {
    let mut w = m.walk();
    if m.children(&mut w)
        .any(|c| c.kind() == "explicit_interface_specifier")
    {
        return true;
    }
    links
        .nearest(crate::walk::fact::CS_TYPE, m, |n| {
            matches!(
                n.kind(),
                "class_declaration" | "struct_declaration" | "record_declaration"
            )
        })
        .is_some_and(|n| {
            let mut w = n.walk();
            n.children(&mut w).any(|c| c.kind() == "base_list")
                || has_modifier(n, source, "abstract")
        })
}

fn production_method<'t>(
    m: Node<'t>,
    links: &crate::walk::Links<'t>,
    name: &str,
    source: &str,
    file: &str,
    out: &mut FileAnalysis,
) {
    let is_override = has_modifier(m, source, "override");
    if common::is_mock_name(name) {
        out.findings.push(make_finding(
            FindingKind::MockedProduction,
            Severity::High,
            file,
            m,
            name,
            format!("Production C# method `{name}` appears to be a mock or stub"),
            source,
        ));
    }
    let Some(body) = method_body(m) else { return };
    if body.kind() == "block"
        && common::is_empty_block(body)
        && !is_override
        && !has_modifier(m, source, "virtual")
        && !has_modifier(m, source, "partial")
        && !implements_or_hooks(m, links, source)
        && !super::has_explanatory_comment(body, source)
    {
        out.findings.push(make_finding(
            FindingKind::PlaceholderImpl,
            Severity::Critical,
            file,
            m,
            name,
            format!("C# method `{name}` has an empty body"),
            source,
        ));
        return;
    }
    body_issues(body, name, source, file, out);
}

/// Reports the placeholder throws and the swallowed exceptions in a member.
fn body_issues(body: Node<'_>, name: &str, source: &str, file: &str, out: &mut FileAnalysis) {
    for n in common::descendants(body) {
        match n.kind() {
            "throw_statement" | "throw_expression" => {
                let txt = node_text(n, source);
                // `NotImplementedException` is the generated stub;
                // `NotSupportedException` a deliberate refusal unless its
                // message says otherwise.
                if txt.contains("NotImplementedException")
                    || common::is_placeholder_message(n, source, true)
                {
                    out.findings.push(make_finding(
                        FindingKind::PlaceholderImpl,
                        Severity::Critical,
                        file,
                        n,
                        name,
                        format!("Placeholder throw in `{name}`"),
                        source,
                    ));
                }
            }
            "catch_clause" => {
                let var = {
                    let mut w = n.walk();
                    n.named_children(&mut w)
                        .find(|c| c.kind() == "catch_declaration")
                        .and_then(|d| d.child_by_field_name("name"))
                        .map(|x| node_text(x, source).to_string())
                        .unwrap_or_default()
                };
                let filtered = {
                    let mut w = n.walk();
                    n.named_children(&mut w)
                        .any(|c| c.kind() == "catch_filter_clause")
                };
                if let Some(b) = n.child_by_field_name("body")
                    && common::is_empty_block(b)
                    && !filtered
                    && !common::is_ignored_name(&var)
                    && !super::has_explanatory_comment(b, source)
                {
                    out.findings.push(make_finding(
                        FindingKind::SwallowedError,
                        Severity::Medium,
                        file,
                        n,
                        name,
                        format!("Empty catch block in `{name}` silently swallows exceptions"),
                        source,
                    ));
                }
            }
            _ => {}
        }
    }
}

/// What a method or a local function is declared to return.
fn returned<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    n.child_by_field_name("returns")
        .or_else(|| {
            n.child_by_field_name("type")
                .filter(|_| n.kind() == "local_function_statement")
        })
        .map_or("", |r| node_text(r, source).trim())
}

/// Whether a method that is not `async` asserts while it is called, not in the
/// task it gives: `Assert.Equal(6, n); return Task.CompletedTask;`.
fn asserts_at_once(method: Node<'_>, source: &str, memo: &ChainMemo) -> bool {
    let Some(body) = method_body(method) else {
        return false;
    };
    let mut found = false;
    crate::walk::preorder(body, |n, _| {
        let later = matches!(
            n.kind(),
            "lambda_expression" | "anonymous_method_expression" | "local_function_statement"
        );
        // `return Assert.ThrowsAsync<…>(…);` gives its own task.
        let name = written_callee(n, source).unwrap_or_default();
        let name = name.split(['<', '(']).next().unwrap_or("").trim_end();
        found |= !later
            && matches!(assertion_in(n, source, memo), Assertion::Yes)
            && !name.ends_with("Async")
            && crate::dataflow::helpers::checks_something(n, source, Family::CSharp);
        match (found, later) {
            (true, _) => crate::walk::Visit::Stop,
            (_, true) => crate::walk::Visit::Skip,
            _ => crate::walk::Visit::Descend,
        }
    });
    found
}

/// The names of which each method of the file gives a task, and, after
/// [`super::cs_tasks::VOID`], those of which each is `async void`.
fn tasks_of<'t>(
    methods: impl Iterator<Item = &'t Node<'t>>,
    source: &str,
    memo: &ChainMemo,
) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    let mut plain = std::collections::BTreeSet::new();
    for n in methods {
        let (name, returns) = (method_name(*n, source), returned(*n, source));
        let is_async = || {
            let mut w = n.walk();
            n.children(&mut w)
                .any(|c| c.kind() == "modifier" && node_text(c, source) == "async")
        };
        if super::cs_tasks::is_task(returns) && (is_async() || !asserts_at_once(*n, source, memo)) {
            out.insert(name);
        } else if returns == "void" && is_async() {
            out.insert(format!("{}{name}", super::cs_tasks::VOID));
        } else {
            plain.insert(name);
        }
    }
    out.retain(|n| !plain.contains(n.trim_start_matches(super::cs_tasks::VOID)));
    out
}

/// Helpers this file defines: non-test methods whose body asserts, and
/// what the others call.
pub fn file_helpers(root: Node<'_>, source: &str) -> FileHelpers {
    let mut usings = common::descendants(root);
    // An alias brings in no attribute.
    usings.retain(|n| n.kind() == "using_directive" && !node_text(*n, source).contains('='));
    let uses = |library: &str| (usings.iter()).any(|n| node_text(*n, source).contains(library));
    let has = |all: &[&str]| all.iter().any(|a| source.contains(a));
    let facts = has(&[
        "[Fact]", "[Fact(", "[Fact,", ", Fact]", "[Theory]", "[Theory(",
    ]);
    let tests = has(&["[Test]", "[Test,", "[Test("])
        || has(&["[TestCase]", "[TestCase(", "[TestCaseSource"]);
    let mut h = FileHelpers {
        // The `using` may be global, in another file; `[Test]` and
        // `[TestCase]` without one are NUnit's or TUnit's, whichever the file
        // speaks of.
        records_failures: (uses("NUnit.Framework;")
            || source.contains("[NUnit.Framework.")
            || tests && !facts && !source.contains("TUnit"))
            && !uses("Xunit")
            && !uses("Microsoft.VisualStudio.TestTools"),
        ..FileHelpers::default()
    };
    let memo = ChainMemo::default();
    let methods: Vec<Node<'_>> = common::descendants(root)
        .into_iter()
        .filter(|n| n.kind() == "method_declaration" && test_attribute(*n, source).is_none())
        .collect();
    let locals: Vec<Node<'_>> = common::descendants(root)
        .into_iter()
        .filter(|n| n.kind() == "local_function_statement")
        .collect();
    h.coroutines = tasks_of(methods.iter().chain(&locals), source, &memo);
    let settings = FileHelpers {
        records_failures: h.records_failures,
        coroutines: h.coroutines.clone(),
        constants: super::inert::constants(root, source),
        ..FileHelpers::default()
    };
    let reach = super::inert::Reach::new(
        (methods.iter().chain(&locals))
            .filter_map(|n| method_body(*n))
            .collect(),
        source,
        Family::CSharp,
        &settings,
    );
    let guards = super::guards::Guards::new(root, source);
    let (owners, within) = crate::dataflow::owners::Owners::read(root, source, |n| {
        n.kind() == "method_declaration" && test_attribute(n, source).is_some()
    });
    h.owners = owners;
    let mut judged = std::collections::BTreeMap::new();
    // Known to the scopes alone: no other method can call one.
    let local = |n: &Node<'_>| n.kind() == "local_function_statement";
    let methods: Vec<Node<'_>> = methods.into_iter().chain(locals).collect();
    for n in methods {
        let name = method_name(n, source);
        let returns = returned(n, source);
        if local(&n) {
        } else if matches!(returns, "void" | "Task" | "ValueTask") {
            h.no_return.insert(name.clone());
        } else {
            h.returns_value.insert(name.clone());
        }
        let Some(body) = method_body(n) else { continue };
        let mut asserts = false;
        let stub = super::guards::is_stub(body, source);
        let mut callees = std::collections::BTreeSet::new();
        let mut s = common::CallSummary::default();
        for c in common::descendants(body) {
            let raises = matches!(c.kind(), "throw_statement" | "throw_expression");
            if raises && reach.counts(c) {
                s.fails();
            }
            let throws = raises
                && crate::dataflow::helpers::throws_assertion_error(node_text(c, source))
                && guards.checks(c);
            if c.kind() != "invocation_expression" && !throws || !reach.counts(c) {
                continue;
            }
            // Only tautological assertions (`Assert.Equal(v, v)`) assert
            // nothing.
            let checks = matches!(assertion_in(c, source, &memo), Assertion::Yes)
                && crate::dataflow::helpers::checks_something(c, source, Family::CSharp);
            asserts |= throws || (!stub && checks);
            s.throws_failure |= throws;
            if let Some(w) = written_callee(c, source) {
                // A tautology is no way to fail.
                if checks || crate::dataflow::helpers::checks_something(c, source, Family::CSharp) {
                    s.may_fail(&w, checks);
                }
                callees.insert(w.rsplit('.').next().unwrap_or(&w).to_string());
                let args = c.child_by_field_name("arguments");
                let args = crate::dataflow::defs::count_args(args, false);
                s.calls.insert((w.clone(), args));
                s.hands_over(c, source, Family::CSharp);
                s.sites.insert(w);
            }
        }
        let owner = within.get(&n.id());
        // One that calls its parameter runs what the test passed.
        let params = n
            .child_by_field_name("parameters")
            .map_or("", |p| node_text(p, source));
        let given = params
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|w| callees.contains(w));
        let returns_this = owner.is_some_and(|o| o == returns);
        let leaves = given
            || !matches!(returns, "void" | "Task" | "ValueTask" | "bool")
                && crate::dataflow::helpers::leaves_something(&s, returns_this);
        judged.insert(
            body.start_byte(),
            s.judged(body, source, leaves, |c| h.owners.imports(c)),
        );
        if local(&n) {
            continue;
        }
        h.note_calls(owner, &name, &s);
        if given {
            h.note_ways(&name, [crate::dataflow::helpers::BY_ITSELF.to_string()]);
        } else if !matches!(returns, "void" | "Task" | "ValueTask" | "bool") {
            h.note_returned(&name, &s, returns_this);
        }
        if asserts {
            h.asserting.insert(name);
        } else {
            h.record_call_sites(&name, s.sites);
            h.record_calls(&name, callees);
        }
    }
    crate::dataflow::helpers::note_receivers(&mut h, root, source);
    h.library_values = crate::dataflow::library_types::values(root, source, Family::CSharp);
    h.defs = crate::dataflow::defs::Defs::read(Family::CSharp, root, source, judged);
    h
}
