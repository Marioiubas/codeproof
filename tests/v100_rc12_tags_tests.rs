//! 1.0.0-rc.12: which functions are helpers that check something (CP-79, the
//! findings T2 to T7 of the 1.0.0-rc.11 audit): Go helpers by the type of
//! what they are given, Rust helpers under `#[cfg(test)]`, C# helpers whose
//! task somebody waits for, and assertions of Rust libraries. And values that
//! only the test decides. Nothing that 1.0.0-rc.11 reported may earn credit by
//! this: most cases here are controls.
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

// A function of the code with an `assert!` of its own for what it is given is
// no helper of the tests because one imports it by name, also in its own file.
// @req(CP-79)
#[test]
fn what_the_code_asserts_of_its_input_is_no_check_of_the_test() {
    let put = "pub fn put(p: u32) { assert!(p > 0); crate::refund(p, 1); }\n";
    let used = |uses: &str, runs: &str| rust_test(uses, runs).replace("use super::*;\n    ", "");
    let own = |v: String| {
        rust(
            "pub mod v;\npub fn refund(p: u32, a: u32) -> u32 { p - a }\n",
            &[("src/v.rs", &v)],
        )
    };
    let any =
        format!("{REFUND}#[cfg(any(test, feature = \"x\"))]\npub mod support {{\n{CHECK}}}\n");
    let wrap = format!(
        "mod a;\n{REFUND}pub mod g {{ {put} }}\n#[cfg(test)]\npub mod w {{ pub fn wrap(p: u32) {{ crate::g::put(p); }} }}\n"
    );
    let both = "#[cfg(test)]\npub mod w { pub fn wrap(p: u32) { crate::g::put(p); assert_eq!(crate::refund(p, p), Some(0)); } }\n";
    let both = format!("mod a;\n{REFUND}pub mod g {{ {put} }}\n{both}");
    let wraps = rust_test("use crate::*;", "w::wrap(10);");
    let cases = [
        (
            "by name",
            rust(
                &format!("{REFUND}{put}{}", used("use crate::put;", "put(10);")),
                &[],
            ),
            EMPTY,
        ),
        (
            "renamed",
            rust(
                &format!("{REFUND}{put}{}", used("use crate::put as ok;", "ok(10);")),
                &[],
            ),
            EMPTY,
        ),
        (
            "of its own file",
            own(format!("{put}{}", used("use crate::v::put;", "put(10);"))),
            EMPTY,
        ),
        (
            "in a group",
            own(format!(
                "{put}{}",
                used("use crate::{refund, v::put};", "put(10);")
            )),
            EMPTY,
        ),
        (
            "for any(test, …)",
            rust(
                &format!(
                    "{any}{}",
                    rust_test("use crate::support::check;", "check(10, 4, 6);")
                ),
                &[],
            ),
            EMPTY,
        ),
        (
            "a helper that only calls it",
            rust(&wrap, &[("src/a.rs", &wraps)]),
            EMPTY,
        ),
        (
            "one that checks as well",
            rust(&both, &[("src/a.rs", &wraps)]),
            "",
        ),
    ];
    each(cases.map(|(n, f, w)| (n.to_string(), f, w)));
}

// A file is for the tests where every build that has it is one of them.
// @req(CP-79)
#[test]
fn a_module_that_the_code_has_too_is_no_helper() {
    let store = "pub fn put(p: u32) { assert!(p > 0); }\n";
    let test = rust_test("use crate::store::put;", "put(10);");
    let main = "#[cfg(test)]\nmod store;\nfn main() { println!(\"a\"); }\n";
    let block = format!("/* c */\n#![cfg(test)]\n{CHECK}");
    let by_name = rust_test("use crate::support::check;", "check(10, 4, 6);");
    let cases = [
        (
            "in the library too",
            rust(
                &format!("pub mod store;\n{REFUND}{test}"),
                &[("src/main.rs", main), ("src/store.rs", store)],
            ),
            EMPTY,
        ),
        (
            "for tests in both",
            rust(
                &format!("#[cfg(test)]\nmod store;\n{REFUND}{test}"),
                &[("src/main.rs", main), ("src/store.rs", store)],
            ),
            "",
        ),
        (
            "after a comment",
            rust(
                &format!("mod support;\n{REFUND}{by_name}"),
                &[("src/support.rs", &block)],
            ),
            "",
        ),
    ];
    each(cases.map(|(n, f, w)| (n.to_string(), f, w)));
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
    // It is given on to what does not say how it went.
    for body in [
        "{ PayTests h = this; h?.@; }",
        "{ await Task.WhenAny(@, Task.Delay(9)); }",
        "{ @.ContinueWith(t => { }); }",
    ] {
        let returns = if body.contains("await") {
            "async Task"
        } else {
            "void"
        };
        add(returns, &body.replace('@', c), HELPER, EMPTY);
    }
    add(
        "async Task",
        &format!("{{ await await Task.WhenAny({c}); }}"),
        HELPER,
        "",
    );
    add(
        "void",
        &format!("{{ {c}.ContinueWith(t => t.Wait()).Wait(); }}"),
        HELPER,
        "",
    );
    let throws = "Assert.ThrowsAsync<Exception>(() => Pay.RefundAsync(1, 2));";
    add("void", &format!("=> {throws}"), "", EMPTY);
    add("Task", &format!("=> {throws}"), "", "");
    // A name that reads like one of a library is the project's own.
    for name in ["ShouldBePaid", "VerifyPaidAsync", "Verify"] {
        let own = HELPER.replace("Check", name);
        add(
            "void",
            &format!("{{ var h = this; h.{name}(10, 4, 6); }}"),
            &own,
            EMPTY,
        );
    }
    // One that is not `async` asserts where it is called.
    let done = "private Task Check(int w) { Assert.Equal(w, Pay.RefundAsync(10, 4).Result); return Task.CompletedTask; }";
    add("void", "{ Check(6); }", done, "");
    add("void", "{ _ = Check(6); }", done, "");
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
        // What it is given may come from the code.
        (
            "",
            "let v = evens(4); itertools::assert_equal(v, vec![0, 2]);",
            "",
        ),
        (
            "",
            "let mut v = vec![0]; v.extend(evens(4)); itertools::assert_equal(v, vec![0, 2]);",
            "",
        ),
        (
            "",
            "let mut v = vec![0]; fill(&mut v); itertools::assert_equal(v, vec![0, 2]);",
            "",
        ),
        (
            "",
            "for n in evens(4) { itertools::assert_equal(Some(n), Some(0)); }",
            "",
        ),
        // It is given nothing, or only what the test wrote.
        (
            "",
            "evens(4); itertools::assert_equal(vec![0, 2], vec![0, 2]);",
            EMPTY,
        ),
        (
            "",
            "evens(4); let a = vec![0]; let b = vec![0]; itertools::assert_equal(a, b);",
            EMPTY,
        ),
        (
            "",
            "evens(4); let a = [0, 2]; for n in a.iter() { itertools::assert_equal(Some(n), Some(&0)); }",
            EMPTY,
        ),
        (
            "",
            "let a = evens(4); serde_test::assert_tokens(&a, &a);",
            EMPTY,
        ),
        ("", "evens(4); serde_test::assert_send::<u32>();", EMPTY),
        (
            "use serde_test::assert_send;",
            "evens(4); assert_send::<u32>();",
            EMPTY,
        ),
        (
            "use serde_test::assert_send;",
            "evens(4); assert_send(&1);",
            EMPTY,
        ),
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

// A dependency with a path is code of the project, whatever it is called: its
// `assert_paid` is what stands in it, and that may be nothing.
// @req(CP-79)
#[test]
fn an_assertion_of_a_path_dependency_is_what_it_does() {
    let hollow = "pub fn assert_paid(p: Option<u32>) { let _ = p; }\n";
    let real = "pub fn assert_paid(p: Option<u32>) { assert!(p.is_some()); }\n";
    let kit = "[package]\nname = \"assert_x\"\nversion = \"0.1.0\"\n";
    let shared = "[workspace]\nmembers = [\"assert_x\"]\n[workspace.dependencies]\n";
    let path = "path = \"assert_x\"";
    let cases = [
        (
            "assert_x",
            format!("[dev-dependencies]\nassert_x = {{ {path} }}\n"),
            hollow,
            EMPTY,
        ),
        (
            "ax",
            format!("[dev-dependencies]\nax = {{ {path}, package = \"assert_x\" }}\n"),
            hollow,
            EMPTY,
        ),
        (
            "ax",
            format!(
                "[dev-dependencies]\nax = {{ workspace = true }}\n{shared}ax = {{ {path}, package = \"assert_x\" }}\n"
            ),
            hollow,
            EMPTY,
        ),
        (
            "ax",
            format!(
                "[dev-dependencies]\nax = {{ version = \"1\", package = \"assert_x\" }}\n[patch.crates-io]\nassert_x = {{ {path} }}\n"
            ),
            hollow,
            EMPTY,
        ),
        // What it does is not looked up over there: no credit, as before.
        (
            "assert_x",
            format!("[dev-dependencies]\nassert_x = {{ {path} }}\n"),
            real,
            EMPTY,
        ),
        // Control: one of the registry, by the workspace.
        (
            "st",
            format!(
                "[dev-dependencies]\nst = {{ workspace = true }}\n{shared}st = {{ version = \"1\", package = \"serde_test\" }}\n"
            ),
            hollow,
            "",
        ),
    ];
    each(cases.into_iter().flat_map(|(name, manifest, of, want)| {
        [
            (String::new(), format!("{name}::assert_paid(refund(1, 1));")),
            (
                format!("use {name}::assert_paid;"),
                "assert_paid(refund(1, 1));".to_string(),
            ),
        ]
        .map(|(uses, runs)| {
            let lib = format!("{REFUND}{}", rust_test(&uses, &runs));
            let files = files([
                ("Cargo.toml", format!("{CARGO}{manifest}").as_str()),
                ("src/lib.rs", &lib),
                ("assert_x/Cargo.toml", kit),
                ("assert_x/src/lib.rs", of),
            ]);
            (format!("{manifest} {uses} {runs}"), files, want)
        })
    }));
}

// What a helper asserts in a closure that it gives back is checked where that
// is called, not where the closure is made and dropped.
// @req(CP-79)
#[test]
fn a_closure_that_a_helper_gives_back_checks_where_it_is_called() {
    let checks = "if got := NewMem().Get(\"a\"); got != want { t.Fatal(got) }";
    let pays = format!(
        "func pays(want string) func(*testing.T) {{\n\treturn func(t *testing.T) {{ {checks} }}\n}}\n"
    );
    let named = format!(
        "func pays(want string) func(*testing.T) {{\n\tf := func(t *testing.T) {{ {checks} }}\n\treturn f\n}}\n"
    );
    let before = "func pays(want string) func() {\n\tcheck(want)\n\treturn func() { NewMem() }\n}\nfunc check(want string) { if NewMem().Get(\"a\") != want { panic(want) } }\n";
    let mut cases = Vec::new();
    for (body, want) in [
        ("t.Run(\"a\", pays(\"\"))", ""),
        ("pays(\"\")(t)", ""),
        ("f := pays(\"\"); f(t)", ""),
        ("f := pays(\"\"); t.Run(\"a\", f)", ""),
        ("_ = pays(\"\")", EMPTY),
        ("pays(\"\")", EMPTY),
        ("f := pays(\"\"); _ = f", EMPTY),
        (
            "fs := []func(*testing.T){pays(\"\")}; for _, f := range fs { f(t) }",
            "",
        ),
        ("fs := []func(*testing.T){pays(\"\")}; _ = fs", EMPTY),
        ("t.Run(\"a\", outer())", ""),
        ("_ = outer()", EMPTY),
    ] {
        let outer = "func outer() func(*testing.T) { return pays(\"\") }\n";
        let test = format!("{outer}func TestIt(t *testing.T) {{ {body} }}\n");
        for helper in [&pays, &named] {
            cases.push((
                format!("{body} {helper}"),
                go(&(test.clone() + helper), ""),
                want,
            ));
        }
    }
    // It checks before it gives one back.
    let test = "func TestIt(t *testing.T) { _ = pays(\"\") }\n".to_string();
    cases.push(("before".into(), go(&(test + before), ""), ""));
    let is = "assert_eq!(crate::refund(4, 1), Some(w))";
    for (gives, body) in [
        ("impl Fn()", format!("move || {is}")),
        ("Box<dyn Fn()>", format!("Box::new(move || {is})")),
        (
            "Box<dyn Fn()>",
            format!("let f = move || {is}; return Box::new(f);"),
        ),
    ] {
        let helper =
            format!("#[cfg(test)]\npub mod s {{ pub fn mk(w: u32) -> {gives} {{ {body} }} }}\n");
        for (runs, want) in [
            ("mk(3)();", ""),
            ("let f = mk(3); f();", ""),
            ("run(mk(3));", ""),
            ("let _ = mk(3);", EMPTY),
            ("mk(3);", EMPTY),
            ("let _f = mk(3);", EMPTY),
            ("drop(mk(3));", EMPTY),
            ("let _fs = [mk(3)];", EMPTY),
            ("let _ = Some(mk(3));", EMPTY),
        ] {
            let lib = format!("{REFUND}{helper}{}", rust_test("use crate::s::mk;", runs));
            cases.push((format!("{runs} {body}"), rust(&lib, &[]), want));
        }
    }
    each(cases);
}

// A name is a handle of the test only while it is that: what is given another
// value, or stands in a loop for something else, fails nothing.
// @req(CP-79)
#[test]
fn a_go_handle_is_one_only_while_it_is_that() {
    let rows = "type row struct{}\nfunc (row) Errorf(f string, a ...any) {}\n";
    let cases = [
        (
            "st *testing.T",
            "st = new(testing.T); if s.Get(\"a\") != \"\" { st.Errorf(\"a\") }",
            EMPTY,
        ),
        (
            "r *testing.T",
            "for _, r := range []row{{}} { if s.Get(\"a\") != \"\" { r.Errorf(\"a\") } }",
            EMPTY,
        ),
        (
            "x *testing.T",
            "x := &row{}; if s.Get(\"a\") != \"\" { x.Errorf(\"a\") }",
            EMPTY,
        ),
        (
            "st *testing.T",
            "st := st; if s.Get(\"a\") != \"\" { st.Errorf(\"a\") }",
            "",
        ),
        (
            "st *testing.T",
            "for _, k := range []string{\"a\"} { if s.Get(k) != \"\" { st.Errorf(\"a\") } }",
            "",
        ),
    ];
    let mut cases: Vec<_> = cases
        .map(|(takes, body, want)| {
            let test = format!("{rows}func check({takes}, s *Mem) {{ {body} }}\nfunc TestIt(t *testing.T) {{ check(t, NewMem()) }}\n");
            (format!("{takes} {body}"), go(&test, ""), want)
        })
        .into();
    // A benchmark's handle, whatever it is called, fails no test.
    for b in ["b", "t", "x"] {
        let test = format!(
            "func bench({b} *testing.B) {{ if NewMem().Get(\"a\") != \"\" {{ {b}.Fatal(1) }} }}\nfunc TestIt(t *testing.T) {{ testing.Benchmark(bench) }}\n"
        );
        cases.push((format!("*testing.B {b}"), go(&test, ""), EMPTY));
    }
    each(cases);
}

// A function or method of the code that is called `Test…` is no test of that
// name, and one that is needs the handle of a test.
// @req(CP-79)
#[test]
fn a_go_function_named_test_is_not_the_test_of_that_name() {
    let code = "package x\n\nimport \"errors\"\n\ntype C struct{ up bool }\n\nfunc New() *C { return &C{} }\nfunc (c *C) TestConnection() error {\n\tif !c.up {\n\t\treturn errors.New(\"down\")\n\t}\n\treturn nil\n}\nfunc TestRule(p int) error {\n\tif p < 1 {\n\t\treturn errors.New(\"p\")\n\t}\n\treturn nil\n}\n";
    let conn =
        "func TestConnection(t *testing.T) { if New().TestConnection() == nil { t.Fatal(1) } }\n";
    let rule = "func TestRule(t *testing.T) { if x.TestRule(0) == nil { t.Fatal(1) } }\n";
    let calls = |package: &str, import: &str, body: &str, other: &str| {
        let test = format!(
            "package {package}\n\nimport (\n\t\"testing\"\n{import})\n\nfunc TestPing(t *testing.T) {{ {body} }}\n{other}"
        );
        files([("go.mod", GO_MOD), ("c.go", code), ("c_test.go", &test)])
    };
    let import = "\n\t\"x\"\n";
    let takes =
        "func TestStore(t *testing.T, w error) { if New().TestConnection() == w { t.Fatal(1) } }\n";
    let cases = [
        (
            "a method",
            calls("x", "", "New().TestConnection()", conn),
            EMPTY,
        ),
        (
            "a method of a variable",
            calls("x", "", "c := New(); c.TestConnection()", conn),
            EMPTY,
        ),
        (
            "a function of the package",
            calls("x_test", import, "x.TestRule(1)", rule),
            EMPTY,
        ),
        (
            "without a handle",
            calls("x", "", "TestStore(nil, nil)", takes),
            EMPTY,
        ),
        ("with one", calls("x", "", "TestStore(t, nil)", takes), ""),
        (
            "another test",
            calls("x", "", "TestConnection(t)", conn),
            "",
        ),
    ];
    each(cases.map(|(n, f, w)| (n.to_string(), f, w)));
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
    // A value that writes to something else keeps what that makes of it.
    let cell = "pub struct Cell(Order);\nimpl std::ops::Deref for Cell { type Target = Order; fn deref(&self) -> &Order { &self.0 } }\nimpl std::ops::DerefMut for Cell { fn deref_mut(&mut self) -> &mut Order { &mut self.0 } }\nimpl Cell { pub fn new() -> Cell { Cell(Order { total: 0, paid: false }) } }\npub fn lock() -> Cell { Cell::new() }\n";
    each(["Cell::new()", "lock()"].map(|made| {
        let runs =
            format!("let mut o = {made};\n        o.total = 5;\n        assert_eq!(o.total, 5);");
        let lib = format!("{lib}{cell}{}", rust_test("", &runs));
        (made.to_string(), rust(&lib, &[]), "")
    }));
}

// A key or an index that a loop gives says nothing of where the element is
// from: a test that compares two tables of its own is reported as before.
// @req(CP-79)
#[test]
fn an_element_of_the_tests_own_tables_is_its_own() {
    let go = |body: &str| {
        let test = format!("func TestIt(t *testing.T) {{\n\tNewMem()\n{body}\n}}\n");
        go(&test, "")
    };
    let py = |body: &str| {
        files([
            ("app.py", "def files():\n    return [\"a\"]\n"),
            (
                "tests/test_app.py",
                &format!("from app import files\n\ndef test_it():\n    files()\n{body}"),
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
                    "import {{ files }} from '../src/app';\n\ntest('it', () => {{\n  files();\n{body}}});\n"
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
                    "import org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.*;\nclass ATest {{\n  @Test void it() {{\n    A.ids();\n{body}  }}\n}}\n"
                ),
            ),
        ])
    };
    let two = "got := []int{6, 3}\nwant := []int{6, 3}\n";
    each([
        ("go, by index", go(&format!("{two}for i := range want {{ if got[i] != want[i] {{ t.Error(i) }} }}")), OWN),
        ("go, counted", go(&format!("{two}for i := 0; i < 2; i++ {{ if got[i] != want[i] {{ t.Error(i) }} }}")), OWN),
        ("go, a map", go("want := map[string]bool{\"a\": true}\nif !want[\"a\"] { t.Error(\"a\") }"), OWN),
        ("python", py("    got = [6]\n    want = [6]\n    for i in range(1):\n        assert got[i] == want[i]\n"), OWN),
        ("python, keys", py("    want = {\"a\": True}\n    for k in want:\n        assert want[k]\n"), OWN),
        ("js", js("  const want = { a: true };\n  for (const k in want) expect(want[k]).toBe(true);\n"), OWN),
        ("java", java("    boolean[] want = {true};\n    for (int i = 0; i < 1; i++) { assertTrue(want[i]); }\n"), OWN),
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
    // Both the tests and what stands before them.
    let header = |n: usize| {
        let lines = many(n, &|i| format!("// line {i}\n"));
        let tests = many(n, &|i| {
            format!("func TestA{i}(t *testing.T) {{ t.Error({i}) }}\n")
        });
        files([
            ("go.mod", GO_MOD),
            (
                "a_test.go",
                &format!("package x\n\n{lines}\nimport \"testing\"\n\n{tests}"),
            ),
        ])
    };
    let dropped = |n: usize| {
        let helpers = many(n, &|i| {
            format!(
                "func f{i}(w string) func(*testing.T) {{ return func(t *testing.T) {{ t.Error(w) }} }}\n"
            )
        });
        let calls = many(n, &|i| format!("\tg{i} := f{i}(\"\")\n\t_ = g{i}\n"));
        go(
            &format!("{helpers}func TestIt(t *testing.T) {{\n{calls}}}\n"),
            "",
        )
    };
    let own = |n: usize| {
        let lines = many(n, &|i| {
            format!("let a{i} = vec![{i}];\nserde_test::assert_tokens(&a{i}, &a0);\n")
        });
        let lib = format!("{REFUND}{}", rust_test("", &lines));
        let manifest = format!("{CARGO}[dev-dependencies]\nserde_test = \"1\"\n");
        files([("Cargo.toml", &manifest), ("src/lib.rs", &lib)])
    };
    type Make<'a> = &'a dyn Fn(usize) -> Files;
    let kinds: [(&str, Make, usize); 7] = [
        ("a long header", &header, 200),
        ("dropped closures", &dropped, 50),
        ("assertions of its own", &own, 50),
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
