//! 1.0.0-rc.12: which functions are helpers that check something (CP-79, the
//! findings T2 to T7 of the 1.0.0-rc.11 audit): Go helpers by the type of
//! what they are given, Rust helpers under `#[cfg(test)]`, C# helpers whose
//! task somebody waits for, and assertions of Rust libraries. And two cases
//! of values that only the test decides.
//!
//! Each test holds a table: a test that calls the helper, and what is found.
//! No tool of these languages is needed.

use codeproof::verifier::scan_only;
use std::collections::BTreeSet;

/// The files of a small repository: path and text.
type Files = Vec<(String, String)>;

const EMPTY: &str = "assertionless_test";
const OWN: &str = "disconnected_assertion";

/// The kinds of what is found in a repository.
fn found(files: &Files) -> String {
    let repo = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let p = repo.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    let report = scan_only(repo.path(), None).unwrap();
    assert!(!report.tests.is_empty(), "no test in {files:?}");
    let kinds: BTreeSet<String> = report
        .findings
        .iter()
        .map(|f| serde_json::to_value(f.kind).unwrap())
        .map(|k| k.as_str().unwrap().to_string())
        // It comes with the first in some, and says nothing of its own here.
        .filter(|k| k != "ignored_production_return")
        .collect();
    kinds.into_iter().collect::<Vec<_>>().join(" ")
}

/// Scans the cases, each with its name and the kinds that are to be found,
/// and reports all that differ.
fn each(cases: impl IntoIterator<Item = (String, Files, &'static str)>) {
    let mut wrong = Vec::new();
    for (name, files, want) in cases {
        let got = found(&files);
        if got != want {
            wrong.push(format!("{name}: want {want:?}, got {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn files<const N: usize>(of: [(&str, &str); N]) -> Files {
    of.map(|(p, t)| (p.to_string(), t.to_string())).into()
}

const GO_MOD: &str = "module x\n\ngo 1.25\n";
const STORE: &str = "package x\n\ntype Mem struct{ m map[string]string }\n\nfunc NewMem() *Mem { return &Mem{m: map[string]string{}} }\nfunc (m *Mem) Get(k string) string { return m.m[k] }\nfunc (m *Mem) Put(k, v string) { m.m[k] = v }\n";

/// A Go test file of the package, and one of the package `storetest`.
fn go(test: &str, storetest: &str) -> Files {
    let mut all = files([("go.mod", GO_MOD), ("store.go", STORE)]);
    let import = match storetest {
        "" => "",
        _ => "import \"x/storetest\"\n",
    };
    all.push((
        "store_test.go".into(),
        format!("package x\n\nimport \"testing\"\n{import}\n{test}"),
    ));
    if !storetest.is_empty() {
        let text = format!(
            "package storetest\n\ntype Store interface {{\n\tGet(k string) string\n\tPut(k, v string)\n}}\n\n{storetest}"
        );
        all.push((
            "storetest/suite.go".into(),
            text.replacen("\n\n", "\n\nimport tst \"testing\"\n\n", 1),
        ));
    }
    all
}

// A function `TestStore(t *testing.T, s Store)` was taken for a test, which
// nothing can run, and not for the helper that it is; and a helper's checks
// counted only where its handle was called `t`, `tb` or the like.
// @req(CP-79)
#[test]
fn a_go_helper_is_told_by_its_parameters() {
    let checks = |of: &str| {
        format!(
            "{{\n\ts.Put(\"a\", \"1\")\n\tif got := s.Get(\"a\"); got != \"1\" {{\n\t\t{of}.Fatalf(\"got %q\", got)\n\t}}\n}}\n"
        )
    };
    let calls = |f: &str| format!("func TestMem(t *testing.T) {{ {f}(t, NewMem()) }}\n");
    let mut cases = Vec::new();
    for name in ["TestStore", "testStore", "RunStore"] {
        let helper = format!("func {name}(t *testing.T, s *Mem) {}", checks("t"));
        cases.push((name.to_string(), go(&(helper + &calls(name)), ""), ""));
        let helper = format!("func {name}(t *tst.T, s Store) {}", checks("t"));
        let exported = name.replace("testS", "CheckS");
        let helper = helper.replace(name, &exported);
        let call = calls(&format!("storetest.{exported}"));
        cases.push((format!("storetest.{exported}"), go(&call, &helper), ""));
    }
    for handle in ["st", "te", "test", "r", "c", "x"] {
        for ty in ["*testing.T", "testing.TB"] {
            let helper = format!("func check({handle} {ty}, s *Mem) {}", checks(handle));
            let files = go(&(helper + &calls("check")), "");
            cases.push((format!("{handle} {ty}"), files, ""));
        }
    }
    let nested = "func TestMem(t *testing.T) {\n\tt.Run(\"mem\", func(t *testing.T) { storetest.TestStore(t, NewMem()) })\n}\n";
    let suite = format!("func TestStore(x tst.TB, s Store) {}", checks("x"));
    cases.push(("in a subtest".into(), go(nested, &suite), ""));
    // A test that another one calls.
    let own = format!(
        "func TestA(t *testing.T) {{ s := NewMem(); func() {}() }}\n",
        checks("t")
    );
    let both = own + "func TestB(t *testing.T) { TestA(t) }\n";
    cases.push(("calls a test".into(), go(&both, ""), ""));
    // Controls: helpers that check nothing.
    let empty = "{ s.Put(\"a\", \"1\") }\n";
    let own = format!(
        "func TestStore(t *testing.T, s *Mem) {empty}{}",
        calls("TestStore")
    );
    cases.push(("empty".into(), go(&own, ""), EMPTY));
    let suite = format!("func TestStore(t *tst.T, s Store) {empty}");
    cases.push((
        "empty suite".into(),
        go(&calls("storetest.TestStore"), &suite),
        EMPTY,
    ));
    let asks = "func TestThing(s *Mem) bool { return s.Get(\"a\") == \"\" }\nfunc TestMem(t *testing.T) { TestThing(NewMem()) }\n";
    cases.push(("only asks".into(), go(asks, ""), EMPTY));
    // `go test` passes over the name: a test that never runs is reported.
    let small = "func Testmem(t *testing.T) { NewMem() }\n";
    cases.push(("a small letter".into(), go(small, ""), EMPTY));
    // What fails in a benchmark fails no test.
    let bench = "func TestMem(t *testing.T) {\n\ttesting.Benchmark(func(b *testing.B) { NewMem(); b.Fatal(\"x\") })\n}\n";
    cases.push(("a benchmark".into(), go(bench, ""), EMPTY));
    // Its handle is no handle of a test.
    let other = format!(
        "type T struct{{}}\nfunc (*T) Fatalf(f string, a ...any) {{}}\nfunc check(x *T, s *Mem) {}func TestMem(t *testing.T) {{ check(&T{{}}, NewMem()) }}\n",
        checks("x")
    );
    cases.push(("another T".into(), go(&other, ""), EMPTY));
    each(cases);
}

const CARGO: &str = "[package]\nname = \"tiny\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const REFUND: &str =
    "pub fn refund(paid: u32, amount: u32) -> Option<u32> { paid.checked_sub(amount) }\n";
const CHECK: &str =
    "pub fn check(p: u32, a: u32, w: u32) { assert_eq!(crate::refund(p, a), Some(w)); }\n";
const NO_CHECK: &str =
    "pub fn check(p: u32, a: u32, w: u32) { let _ = (crate::refund(p, a), w); }\n";

/// A module with a test, `uses` in it and `runs` in the test.
fn rust_test(uses: &str, runs: &str) -> String {
    format!(
        "#[cfg(test)]\nmod tests {{\n    use super::*;\n    {uses}\n    #[test]\n    fn rest() {{\n        {runs}\n    }}\n}}\n"
    )
}

fn rust(lib: &str, others: &[(&str, &str)]) -> Files {
    let mut all = files([("Cargo.toml", CARGO), ("src/lib.rs", lib)]);
    all.extend(others.iter().map(|(p, t)| (p.to_string(), t.to_string())));
    all
}

// A helper under `#[cfg(test)]` counted as one only in a file whose name says
// that it is for tests: one in a module of another file, or in `support.rs`
// declared with `#[cfg(test)] mod support;`, checked nothing.
// @req(CP-79)
#[test]
fn a_rust_helper_under_cfg_test_is_one_of_the_tests() {
    let run = "check(10, 4, 6);";
    let by_name = rust_test("use crate::support::check;", run);
    let by_path = rust_test("use crate::support;", "support::check(10, 4, 6);");
    let module = |attr: &str, check: &str| format!("{attr}\npub mod support {{\n{check}}}\n");
    let test = "#[cfg(test)]";
    let here = |attr: &str, check: &str, test: &str| {
        rust(&format!("{REFUND}{}{test}", module(attr, check)), &[])
    };
    let there = |attr: &str, check: &str, test: &str| {
        let lib = format!("mod a;\n{REFUND}{}", module(attr, check));
        rust(&lib, &[("src/a.rs", test)])
    };
    let file = |attr: &str, name: &str, check: &str| {
        let test = by_path.replace("support", name);
        let lib = format!("{attr}\nmod {name};\n{REFUND}{test}");
        rust(&lib, &[(&format!("src/{name}.rs"), check)])
    };
    let item = |attr: &str| {
        let lib = format!("mod a;\n{REFUND}{attr}\n{CHECK}");
        rust(&lib, &[("src/a.rs", &rust_test("use crate::check;", run))])
    };
    let full = rust_test("", "crate::support::check(10, 4, 6);");
    let mut cases = vec![
        ("same file, by name", here(test, CHECK, &by_name), ""),
        ("same file, by path", here(test, CHECK, &by_path), ""),
        ("same file, whole path", here(test, CHECK, &full), ""),
        ("other file, by name", there(test, CHECK, &by_name), ""),
        ("other file, by path", there(test, CHECK, &by_path), ""),
        ("other file, whole path", there(test, CHECK, &full), ""),
        (
            "all(test, …)",
            file("#[cfg(all(test, unix))]", "support", CHECK),
            "",
        ),
        ("a function", item(test), ""),
        // Controls: it checks nothing.
        ("same file, empty", here(test, NO_CHECK, &by_name), EMPTY),
        ("other file, empty", there(test, NO_CHECK, &by_name), EMPTY),
        ("own file, empty", file(test, "support", NO_CHECK), EMPTY),
        // Controls: it is part of what is delivered.
        ("not for tests", there("", CHECK, &by_name), EMPTY),
        ("not for tests, a function", item(""), EMPTY),
        (
            "not(test)",
            there("#[cfg(not(test))]", CHECK, &by_name),
            EMPTY,
        ),
    ];
    for name in ["support", "helpers", "fixtures", "testing"] {
        cases.push((name, file(test, name, CHECK), ""));
    }
    // What is delivered from the same file is judged as before.
    let lib = format!("mod a;\n{REFUND}pub fn later() -> u32 {{ todo!() }}\n{test}\n{CHECK}");
    let stub = rust(&lib, &[("src/a.rs", &rust_test("use crate::check;", run))]);
    cases.push(("a stub beside it", stub, "placeholder_impl"));
    // One of the same name that is for tests says nothing of this one.
    let v = "pub fn check(p: u32) { assert!(p > 0); }\n#[cfg(test)]\nmod t { pub fn check(p: u32) { assert!(p > 1); } }\n";
    let test = rust_test("use crate::v::check;", "check(10);");
    let two = rust(
        &format!("mod a;\nmod v;\n{REFUND}"),
        &[("src/v.rs", v), ("src/a.rs", &test)],
    );
    cases.push(("two of the name", two, EMPTY));
    each(cases.into_iter().map(|(n, f, w)| (n.to_string(), f, w)));
}

const PAY: &str = "using System.Threading.Tasks;\nnamespace Shop;\npublic static class Pay {\n  public static async Task<int> RefundAsync(int p, int a) { await Task.Yield(); return p - a; }\n}\n";
const HELPER: &str = "private async Task Check(int p, int a, int w) { Assert.Equal(w, await Pay.RefundAsync(p, a)); }";

fn csharp(returns: &str, body: &str, helper: &str) -> Files {
    let test = format!(
        "using System.Threading.Tasks;\nusing Xunit;\nnamespace Shop;\npublic class PayTests {{\n  [Fact]\n  public {returns} Rest() {body}\n  {helper}\n}}\n"
    );
    files([("Pay.cs", PAY), ("PayTests.cs", &test)])
}

// What fails in a C# method that returns a task is kept in the task: a call
// that nobody waits for passed for a check.
// @req(CP-79)
#[test]
fn a_csharp_helper_counts_where_its_task_is_waited_for() {
    let c = "Check(10, 4, 6)";
    let mut cases = Vec::new();
    let mut add = |returns: &str, body: &str, helper: &str, want| {
        let name = format!("{returns} {body}");
        cases.push((name, csharp(returns, body, helper), want));
    };
    for body in [
        "{ await @; }",
        "{ await this.@; }",
        "{ await @.ConfigureAwait(false); }",
        "{ var c = @; await c; }",
        "{ Task c; c = @; await c; }",
        "{ await Task.WhenAll(@, Check(5, 4, 1)); }",
        "{ var a = @; var b = Check(5, 4, 1); await Task.WhenAll(a, b); }",
        "{ var all = Task.WhenAll(@); await all; }",
        "{ await Task.WhenAll(new[] { @, Check(5, 4, 1) }); }",
        "{ var l = new List<Task>(); l.Add(@); await Task.WhenAll(l); }",
        "{ await Task.WhenAll(new[] { 1, 2 }.Select(i => Check(i, 0, i))); }",
        "{ var l = new[] { @ }; foreach (var one in l) await one; }",
        "{ await (Pay.X ? @ : Check(5, 4, 1)); }",
        "{ await Within(@); }",
        "{ await Task.Run(() => @); }",
        "{ Func<Task> f = () => @; await f(); }",
        "{ if (Pay.X) { await @; } }",
    ] {
        add("async Task", &body.replace('@', c), HELPER, "");
    }
    for body in [
        "{ @.Wait(); }",
        "{ @.GetAwaiter().GetResult(); }",
        "{ @.ConfigureAwait(false).GetAwaiter().GetResult(); }",
        "{ Task.WaitAll(@); }",
        "{ var c = @; c.Wait(); }",
        "{ _running = @; }",
    ] {
        add("void", &body.replace('@', c), HELPER, "");
    }
    add("Task", &format!("{{ return {c}; }}"), HELPER, "");
    add("Task", &format!("=> {c};"), HELPER, "");
    let gives = HELPER
        .replace("Task", "Task<bool>")
        .replace("; }", "; return true; }");
    add("void", &format!("{{ var ok = {c}.Result; }}"), &gives, "");
    // Nobody waits for these.
    for body in [
        "{ @; await Task.CompletedTask; }",
        "{ this.@; }",
        "{ _ = @; }",
        "{ var c = @; }",
        "{ Task.WhenAll(@); }",
        "{ var a = @; var all = Task.WhenAll(a); }",
        "{ @.ConfigureAwait(false); }",
        "{ var l = new List<Task>(); l.Add(@); }",
        "{ if (Pay.X) { @; } }",
        "{ new List<int> { 1 }.ForEach(i => Check(i, 0, i)); }",
        "=> @;",
    ] {
        let returns = if body.contains("await") {
            "async Task"
        } else {
            "void"
        };
        add(returns, &body.replace('@', c), HELPER, EMPTY);
    }
    let value = HELPER.replace("async Task", "async ValueTask");
    add("async Task", &format!("{{ await {c}; }}"), &value, "");
    add(
        "async Task",
        &format!("{{ await {c}.AsTask(); }}"),
        &value,
        "",
    );
    add("void", &format!("{{ {c}; }}"), &value, EMPTY);
    // There is nothing to wait for.
    let void = HELPER.replace("async Task", "async void");
    add("void", &format!("{{ {c}; }}"), &void, EMPTY);
    let plain = "private Task Check(int p, int a, int w) { return Pay.RefundAsync(p, a).ContinueWith(t => Assert.Equal(w, t.Result)); }";
    add("void", &format!("{{ {c}; }}"), plain, EMPTY);
    // A helper that calls the helper.
    for (outer, want) in [
        ("private void Outer() { Check(1, 1, 0); }", EMPTY),
        ("private void Outer() { Check(1, 1, 0).Wait(); }", ""),
    ] {
        add(
            "void",
            "{ Outer(); }",
            &format!("{outer}\n  {HELPER}"),
            want,
        );
    }
    for (outer, want) in [
        ("private Task Outer() => Check(1, 1, 0);", ""),
        (
            "private async Task Outer() { Check(1, 1, 0); await Task.Yield(); }",
            EMPTY,
        ),
    ] {
        add(
            "async Task",
            "{ await Outer(); }",
            &format!("{outer}\n  {HELPER}"),
            want,
        );
    }
    // Controls: one that returns nothing, also beside one that does.
    let sync = "private void Check(int w) { Assert.Equal(w, Pay.RefundAsync(10, 4).Result); }";
    add("void", "{ Check(6); }", sync, "");
    add("void", "{ Check(6); }", &format!("{sync}\n  {HELPER}"), "");
    // Moq's `Verify`, which gives nothing, beside one of the project.
    let verify =
        "private async Task Verify(int w) { Assert.Equal(w, await Pay.RefundAsync(10, 4)); }";
    add(
        "void",
        "{ Pay.Send(mock.Object); mock.Verify(m => m.SendAsync(6)); }",
        verify,
        "",
    );
    add("void", "{ this.Verify(6); }", verify, EMPTY);
    // A function of the test's own, by a name or in a variable.
    let own = "Assert.Equal(6, await Pay.RefundAsync(10, 4));";
    for (body, want) in [
        ("async Task L() { @ } await L();", ""),
        ("await L(); async Task L() { @ }", ""),
        ("async Task L() { @ } var t = L(); await t;", ""),
        ("async Task L() { @ } await Task.Run(L);", ""),
        ("async Task L() { @ } _running = L();", ""),
        ("async Task L() { @ } var t = L(); _running = t;", ""),
        ("Func<Task> f = async () => { @ }; await f();", ""),
        ("Func<Task> f = async () => { @ }; await Within(f);", ""),
        ("EventHandler h = async (s, e) => { @ }; pay.Done += h;", ""),
        ("async Task L() { @ } L();", EMPTY),
        ("L(); async Task L() { @ }", EMPTY),
        ("async Task L() { @ } var t = L();", EMPTY),
        ("async void L() { @ } L();", EMPTY),
        ("Func<Task> f = async () => { @ }; f();", EMPTY),
        ("Action f = async () => { @ }; f();", EMPTY),
    ] {
        let body = format!("{{ {} }}", body.replace('@', own));
        add("async Task", &body, "", want);
    }
    // In another file.
    for (body, want) in [
        ("{ await Checks.Rest(6); }", ""),
        ("{ Checks.Rest(6); }", EMPTY),
    ] {
        let mut files = csharp("async Task", body, "");
        files.push(("Checks.cs".into(), "using System.Threading.Tasks;\nusing Xunit;\nnamespace Shop;\npublic static class Checks { public static async Task Rest(int w) { Assert.Equal(w, await Pay.RefundAsync(10, 4)); } }\n".into()));
        cases.push((format!("other file {body}"), files, want));
    }
    each(cases);
}

// The finding says what to do where the test has a check that nobody waits for.
// @req(CP-79)
#[test]
fn a_check_that_nobody_waits_for_comes_with_advice() {
    let advice = |files: Files| {
        let repo = tempfile::tempdir().unwrap();
        for (path, text) in &files {
            std::fs::write(repo.path().join(path), text).unwrap();
        }
        let report = scan_only(repo.path(), None).unwrap();
        let of = |f: &codeproof::model::Finding| f.message.clone();
        report.findings.iter().map(of).collect::<String>()
    };
    let void = HELPER.replace("async Task", "async void");
    let task = advice(csharp("void", "{ this.Check(1, 1, 0); }", HELPER));
    assert!(task.contains("nothing waits for `this.Check(…)`"), "{task}");
    assert!(task.contains("seen: `await` it"), "{task}");
    let void = advice(csharp("void", "{ Check(1, 1, 0); }", &void));
    assert!(void.contains("let it return a `Task`"), "{void}");
    let none = advice(csharp("void", "{ }", HELPER));
    assert!(!none.contains("waits"), "{none}");
    let test = "import \"sync\"\n\nfunc TestIt(t *testing.T) {\n\tvar wg sync.WaitGroup\n\twg.Go(func() { t.Error(1) })\n}\n";
    let go = advice(go(test, ""));
    assert!(go.contains("wg.Wait()"), "{go}");
}

// An assertion that is a function of a library (`serde_test::assert_tokens`)
// earned nothing, unlike one that is a macro.
// @req(CP-79)
#[test]
fn an_assertion_of_a_crate_that_the_package_depends_on_counts() {
    let manifest = format!(
        "{CARGO}[dev-dependencies]\nserde_test = \"1\"\nitertools = \"0.12\"\ntokio-test = {{ version = \"0.4\" }}\nst2 = {{ package = \"serde_test\", version = \"1\" }}\n[target.\"cfg(unix)\".dev-dependencies]\nunixy = \"1\"\n"
    );
    let evens = "pub fn evens(n: u32) -> Vec<u32> { (0..n).filter(|x| x % 2 == 0).collect() }\n";
    let cases = [
        (
            "use serde_test::{assert_tokens, Token};",
            "assert_tokens(&evens(4), &[Token::U32(0)]);",
            "",
        ),
        ("", "serde_test::assert_tokens(&evens(4), &[]);", ""),
        ("", "::serde_test::assert_tokens(&evens(4), &[]);", ""),
        (
            "",
            "serde_test::assert_tokens::<Vec<u32>>(&evens(4), &[]);",
            "",
        ),
        (
            "use serde_test as st;",
            "st::assert_tokens(&evens(4), &[]);",
            "",
        ),
        ("", "st2::assert_tokens(&evens(4), &[]);", ""),
        ("", "itertools::assert_equal(evens(4), vec![0, 2]);", ""),
        (
            "use itertools::assert_equal;",
            "assert_equal(evens(4), vec![0, 2]);",
            "",
        ),
        (
            "use itertools::assert_equal as same;",
            "same(evens(4), vec![0, 2]);",
            "",
        ),
        ("", "tokio_test::io::assert_done(&evens(4));", ""),
        ("use tokio_test::io;", "io::assert_done(&evens(4));", ""),
        ("", "unixy::assert_ok(evens(4));", ""),
        // Not known to be of a library, or not known to assert.
        ("", "other::assert_tokens(&evens(4), &[]);", EMPTY),
        (
            "use other::assert_tokens;",
            "assert_tokens(&evens(4), &[]);",
            EMPTY,
        ),
        ("", "assert_somehow(&evens(4));", EMPTY),
        ("", "std::mem::assert_x(&evens(4));", EMPTY),
        ("", "serde_test::tokens_of(&evens(4));", EMPTY),
        (
            "use serde_test::Token;",
            "let v = evens(4); v.assert_tokens(3);",
            EMPTY,
        ),
        // A module of the project that is called as the crate is.
        (
            "mod itertools { pub fn assert_equal(_: Vec<u32>) {} }",
            "itertools::assert_equal(evens(4));",
            EMPTY,
        ),
    ];
    each(cases.map(|(uses, runs, want)| {
        let lib = format!("{evens}{}", rust_test(uses, runs));
        let files = files([("Cargo.toml", &manifest), ("src/lib.rs", &lib)]);
        (format!("{uses} {runs}"), files, want)
    }));
}

// `wg.Go(func() { … })` starts a goroutine as `go func() { … }()` does, and
// counted as a check without a `wg.Wait()`.
// @req(CP-79)
#[test]
fn what_a_wait_group_starts_counts_where_it_is_waited_for() {
    let check = "func() { if NewMem().Get(\"a\") != \"\" { t.Error(\"a\") } }";
    let cases = [
        ("var wg sync.WaitGroup; wg.Go(@)", EMPTY),
        ("wg := &sync.WaitGroup{}; wg.Go(@)", EMPTY),
        ("check := @; var wg sync.WaitGroup; wg.Go(check)", EMPTY),
        ("var wg sync.WaitGroup; wg.Add(1); go @()", EMPTY),
        ("var wg sync.WaitGroup; wg.Go(@); wg.Wait()", ""),
        ("wg := new(sync.WaitGroup); wg.Go(@); wg.Wait()", ""),
        ("var wg sync.WaitGroup; defer wg.Wait(); wg.Go(@)", ""),
        (
            "check := @; var wg sync.WaitGroup; wg.Go(check); wg.Wait()",
            "",
        ),
        ("var wg sync.WaitGroup; wg.Go(@); done(&wg)", ""),
        // Something else that has a `Go`.
        ("r := NewRunner(); r.Go(@)", ""),
    ];
    each(cases.map(|(body, want)| {
        let body = body.replace('@', check).replace("; ", "\n\t");
        let test = format!("import \"sync\"\n\nfunc TestIt(t *testing.T) {{\n\t{body}\n}}\n");
        (body, go(&test, ""), want)
    }));
}

// A Rust field that the test itself had set was no constant any more.
// @req(CP-79)
#[test]
fn a_rust_field_that_the_test_has_just_set_is_its_own() {
    let lib = "pub struct Order { pub total: u32, pub paid: bool }\npub fn settle(o: &mut Order) -> bool { o.paid = o.total > 0; o.paid }\nimpl Order { pub fn settle(&mut self) { self.paid = true; } pub fn is_big(&self) -> bool { self.total > 4 } }\n";
    let cases = [
        ("o.paid = true; assert!(o.paid);", OWN),
        ("o.total = 5; assert_eq!(o.total, 5);", OWN),
        (
            "o.total = 5; o.paid = true; assert_eq!(o.total, 5); assert!(o.paid);",
            OWN,
        ),
        ("o.total = 5; settle(&mut o); assert!(o.paid);", ""),
        ("o.paid = false; settle(&mut o); assert!(o.paid);", ""),
        ("o.paid = false; o.settle(); assert!(o.paid);", ""),
        (
            "o.paid = false; assert!(settle(&mut o)); assert!(o.paid);",
            "",
        ),
        (
            "o.paid = false; if o.total > 0 { settle(&mut o); } assert!(o.paid);",
            "",
        ),
        (
            "let r = &mut o; r.paid = false; settle(r); assert!(o.paid);",
            "",
        ),
        ("o.total = 5; assert!(o.paid);", ""),
        ("o.total = 5; assert!(o.is_big());", ""),
        ("o.total = total(); assert_eq!(o.total, 5);", ""),
    ];
    each(cases.map(|(runs, want)| {
        let runs = format!("let mut o = Order {{ total: 1, paid: false }}; {runs}");
        let lib = format!("{lib}{}", rust_test("", &runs.replace("; ", ";\n        ")));
        (runs, rust(&lib, &[]), want)
    }));
}

// `want[name]` was taken for a constant of the test, whatever gave `name`.
// @req(CP-79)
#[test]
fn an_element_is_no_constant_where_the_code_gives_its_key() {
    let go = |body: &str| {
        let test = format!("func TestIt(t *testing.T) {{\n{body}\n}}\n");
        let mut all = go(&test, "");
        all.push((
            "files.go".into(),
            "package x\n\nfunc Files() []string { return nil }\n".into(),
        ));
        all
    };
    let py = |body: &str| {
        files([
            ("app.py", "def files():\n    return [\"a\"]\n"),
            (
                "tests/test_app.py",
                &format!("from app import files\n\ndef test_it():\n{body}"),
            ),
        ])
    };
    let js = |body: &str| {
        files([
            ("package.json", "{\"devDependencies\": {\"jest\": \"29\"}}"),
            ("src/app.js", "export const files = () => ['a'];\n"),
            (
                "tests/app.test.js",
                &format!(
                    "import {{ files }} from '../src/app';\n\ntest('it', () => {{\n{body}}});\n"
                ),
            ),
        ])
    };
    let java = |body: &str| {
        files([
            (
                "src/main/java/A.java",
                "class A { static java.util.List<Integer> ids() { return java.util.List.of(0); } }\n",
            ),
            (
                "src/test/java/ATest.java",
                &format!(
                    "import org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.*;\nclass ATest {{\n  @Test void it() {{\n{body}  }}\n}}\n"
                ),
            ),
        ])
    };
    each([
        ("go", go("want := map[string]bool{\"a\": true}\nfor _, f := range Files() { if !want[f] { t.Error(f) } }"), ""),
        ("go, of its own", go("_ = Files()\nwant := map[string]bool{\"a\": true}\nif !want[\"a\"] { t.Error(\"a\") }"), OWN),
        ("python", py("    want = {\"a\": True}\n    for f in files():\n        assert want[f]\n"), ""),
        ("python, of its own", py("    files()\n    want = {\"a\": True}\n    assert want[\"a\"]\n"), OWN),
        ("js", js("  const want = { a: true };\n  for (const f of files()) expect(want[f]).toBe(true);\n"), ""),
        ("js, of its own", js("  files();\n  const want = { a: true };\n  expect(want['a']).toBe(true);\n"), OWN),
        ("java", java("    boolean[] want = {true};\n    for (int i : A.ids()) { assertTrue(want[i]); }\n"), ""),
        ("java, of its own", java("    A.ids();\n    boolean[] want = {true};\n    assertTrue(want[0]);\n"), OWN),
    ].map(|(n, f, w)| (n.to_string(), f, w)));
}

// The new passes read each part of a test once: four times the calls, tasks
// and variables take about four times the steps, not sixteen.
// @req(CP-79)
#[cfg(debug_assertions)]
#[test]
fn what_waits_for_a_task_is_read_once() {
    let steps = |files: &Files| {
        let before = codeproof::walk::work();
        found(files);
        codeproof::walk::work() - before
    };
    let many = |n: usize, line: &dyn Fn(usize) -> String| (0..n).map(line).collect::<String>();
    let chain = |n: usize| {
        let lines = many(n, &|i| {
            format!("var c{i} = Task.WhenAll(c{});\n", i.max(1) - 1)
        });
        csharp(
            "async Task",
            &format!("{{ var c = Check(1, 1, 0);\n{lines} await c; }}"),
            HELPER,
        )
    };
    let nested = |n: usize| {
        let body = format!(
            "{{ await {}Check(1, 1, 0){}; }}",
            "Task.WhenAll(".repeat(n),
            ")".repeat(n)
        );
        csharp("async Task", &body, HELPER)
    };
    let groups = |n: usize| {
        let lines = many(n, &|i| {
            format!(
                "\tvar wg{i} sync.WaitGroup\n\twg{i}.Go(func() {{ t.Error({i}) }})\n\twg{i}.Wait()\n"
            )
        });
        go(
            &format!("import \"sync\"\n\nfunc TestIt(t *testing.T) {{\n{lines}}}\n"),
            "",
        )
    };
    let fields = |n: usize| {
        let lines = many(n, &|i| format!("o.a{i} = {i};\nassert_eq!(o.a{i}, {i});\n"));
        rust(
            &format!(
                "{REFUND}{}",
                rust_test("", &format!("let mut o = made();\n{lines}"))
            ),
            &[],
        )
    };
    type Make<'a> = &'a dyn Fn(usize) -> Files;
    let kinds: [(&str, Make, usize); 4] = [
        ("a chain of tasks", &chain, 100),
        ("nested tasks", &nested, 25),
        ("wait groups", &groups, 50),
        ("fields", &fields, 50),
    ];
    for (what, make, n) in kinds {
        let (small, large) = (steps(&make(n)), steps(&make(4 * n)));
        assert!(small > n as u64, "{what}: not counted: {small}");
        assert!(large < 6 * small, "{what}: {small} steps, then {large}");
    }
}
