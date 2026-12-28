//! 1.0.0-rc.11: values that the project's code changes, functions in the rows
//! of a table, the cost of tags on nested subtests, and smaller cases of what
//! a test checks or skips (CP-78, the findings T1 to T4 and T6 to T11 of the
//! 1.0.0-rc.10 audit).
//!
//! What a test runner printed was recorded, so none has to be there.

#[cfg(debug_assertions)]
use codeproof::verifier::{VerifyOptions, scan_only, verify_project};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The files of a small repository: path and text.
type Files = Vec<(&'static str, String)>;

fn write(root: &Path, files: &Files) {
    for (path, text) in files {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
}

/// A case: its name, its files, and what [`says`] should give for it.
type Case = (String, Files, &'static str);

/// Verifies the cases, some at a time, and reports all that differ.
fn each(cases: &[Case]) {
    let next = AtomicUsize::new(0);
    let wrong = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some((name, files, want)) =
                    cases.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    let (got, why) = verify(files);
                    if got != *want {
                        let line = format!("{name}: want {want}, got {got}: {why}");
                        wrong.lock().unwrap().push(line);
                    }
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

const TOML: &str = "[project]\nname = \"pay\"\ntest_command = \"cat saved.txt\"\n\n[[requirements]]\nid = \"PAY-02\"\ntitle = \"A refund never exceeds the payment\"\nfiles = [\"src/**\"]\n";

/// What `codeproof verify` says of these files, and its reasons.
fn verify(files: &Files) -> (String, String) {
    let repo = tempfile::tempdir().unwrap();
    write(repo.path(), &vec![("codeproof.toml", TOML.to_string())]);
    write(repo.path(), files);
    let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["verify", ".", "--no-cache", "--format", "json"])
        .current_dir(repo.path())
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&o.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&o.stderr)));
    let r = &report["requirements"][0];
    let why = format!("{} {}", r["reasons"], r["limitations"]);
    (says(&report), why)
}

/// The status of the requirement: `unchecked` where no check was found,
/// `unknown` where it passes and the report says what it could not tell. And
/// the kinds of what was found.
fn says(report: &Value) -> String {
    let r = &report["requirements"][0];
    let has = |of: &str, text: &str| {
        let all = r[of].as_array().into_iter().flatten();
        all.filter_map(Value::as_str).any(|l| l.contains(text))
    };
    let mut out = match r["status"].as_str().unwrap() {
        "verified" if has("limitations", "it is not known whether") => "unknown",
        _ if has("reasons", "no check was found") => "unchecked",
        s => s,
    }
    .to_string();
    let all = report["findings"].as_array().into_iter().flatten();
    let kinds: BTreeSet<&str> = all.filter_map(|f| f["kind"].as_str()).collect();
    for kind in kinds {
        out.push(' ');
        out.push_str(kind);
    }
    out
}

fn case(name: &str, files: Files, want: &'static str) -> Case {
    (name.to_string(), files, want)
}

const OWN: &str = "weak disconnected_assertion";
const NOTHING: &str = "failed assertionless_test";
const SKIPPED: &str = "failed skipped_test";

const GO_SHOP: &str = "package pay\n\ntype Mailer interface{ Send(to string) error }\ntype Service struct{ M Mailer }\n\nfunc NewService(m Mailer) *Service { return &Service{M: m} }\nfunc (s *Service) Refund(a, b int) error { return s.M.Send(\"a\") }\nfunc Notify(m Mailer) { _ = m.Send(\"a\") }\nfunc Fill(n []int) { n[0] = 1 }\nfunc Set(n *int) { *n = 3 }\nfunc Same(n int) int { return n }\nfunc Sum(n []int) int { return len(n) }\nfunc Put(m map[string]int) { m[\"a\"] = 1 }\nfunc Tell(f func(string) error) { _ = f(\"a\") }\n\nvar Count int\n\ntype Order struct{ Total int }\n\nfunc (o Order) String() string { return \"order\" }\nfunc Place(o Order) int { return o.Total }\nfunc Fix(o *Order) { o.Total = 3 }\nfunc Refund(a, b int) int { return a - b }\n\ntype Iter struct{ i, n int }\n\nfunc NewIter(n int) *Iter { return &Iter{n: n} }\nfunc (i *Iter) Next() bool { i.i++; return i.i <= i.n }\nfunc (i *Iter) Value() int { return i.i }\nfunc Items(n int) []int { return make([]int, n) }\nfunc Chan(n int) chan int { c := make(chan int, n); for i := 0; i < n; i++ { c <- i }; close(c); return c }\nfunc Walk(n int, f func(int)) { for i := 0; i < n; i++ { f(i) } }\n";
/// Of the project, but printing or giving nothing of its own.
const GO_PRINTS: &str = "package pay\n\nimport \"fmt\"\n\nfunc Show() { fmt.Println(2) }\nfunc Tidy() error { return nil }\n";
const GO_RAN: &str =
    "=== RUN   TestRefund\n--- PASS: TestRefund (0.00s)\nPASS\nok  \tx/src\t0.002s\n";

fn go(body: &str, want: &'static str) -> Case {
    let test = format!(
        "package pay\n\nimport (\n\t\"fmt\"\n\t\"testing\"\n)\n\nvar _ = fmt.Sprint\n\ntype fake struct{{ sent []string }}\n\nfunc (f *fake) Send(to string) error {{ f.sent = append(f.sent, to); return nil }}\n\n// @req(PAY-02)\nfunc TestRefund(t *testing.T) {{\n{body}\n}}\n"
    );
    let files = vec![
        ("go.mod", "module x\n\ngo 1.24\n".into()),
        ("src/pay.go", GO_SHOP.into()),
        ("src/pay_test.go", test),
        ("saved.txt", GO_RAN.into()),
    ];
    case(&format!("go: {body}"), files, want)
}

// A fake that is handed to the code under test, and a counter in a loop that
// the code under test drives, were called constants of the test (CP009), and
// `for it.Next()` a result that nobody uses (CP012).
// @req(CP-78)
#[test]
fn in_go_a_value_is_the_tests_own_if_only_the_test_can_change_it() {
    let sent = "if len(m.sent) != 1 { t.Fatal(m.sent) }";
    let count = "if n != 3 { t.Fatal(n) }";
    let handed = |how: &str| go(&format!("m := &fake{{}}\n{how}\n{sent}"), "verified");
    let counted = |how: &str| go(&format!("n := 0\n{how}\n{count}"), "verified");
    let own = |how: &str| go(how, OWN);
    each(&[
        handed("_ = NewService(m).Refund(5, 3)"),
        handed("s := &Service{M: m}\n_ = s.Refund(5, 3)"),
        handed("Notify(m)"),
        handed("k := m\nNotify(k)"),
        handed("done := make(chan bool)\ngo func() { Notify(m); close(done) }()\n<-done"),
        go(&format!("var m fake\nNotify(&m)\n{sent}"), "verified"),
        go(
            "n := []int{0}\nFill(n)\nif n[0] != 1 { t.Fatal(n) }",
            "verified",
        ),
        counted("Set(&n)"),
        counted("it := NewIter(3)\nfor it.Next() { n++ }"),
        counted("it := NewIter(2)\nfor it.Next() { n += it.Value() }"),
        counted("for range Items(3) { n++ }"),
        counted("for range Chan(3) { n++ }"),
        counted("items := Items(3)\nfor _, i := range items { if i == 0 { n++ } }"),
        counted("Walk(3, func(i int) { n++ })"),
        counted("it := NewIter(3)\nfor { if !it.Next() { break }; n++ }"),
        handed("Tell(m.Send)"),
        handed("send := m.Send\nTell(send)"),
        // What a call does with a value that has parts is not looked at.
        handed("_ = m.Send(\"a\")"),
        go(
            "o := Order{3}\n_ = Place(o)\nif o.Total != 3 { t.Fatal(o) }",
            "verified",
        ),
        go(
            "o := Order{3}\n_ = Same(o.Total)\nif o.Total != 3 { t.Fatal(o) }",
            "verified",
        ),
        go(
            "n := []int{0}\nk := append(n[:0], n...)\nFill(n)\nif n[0] != 1 { t.Fatal(k) }",
            "verified",
        ),
        // In a loop what comes after the assertion comes before it too.
        go(
            "n := []int{0}\nfor i := 0; i < 1; i++ {\nif n[0] != 0 { t.Fatal(n) }\nFill(n)\n}",
            "verified",
        ),
        go(
            "m := map[string]int{}\nPut(m)\nif len(m) != 1 { t.Fatal(m) }",
            "verified",
        ),
        go(
            "o := Order{}\nFix(&o)\nif o.Total != 3 { t.Fatal(o) }",
            "verified",
        ),
        // A variable of the package, and what prints itself.
        go("if Count != 0 { t.Fatal(Count) }", "verified"),
        go(
            "if got := fmt.Sprint(Order{Total: 3}); got != \"order\" { t.Fatal(got) }",
            "verified",
        ),
        // A round before may have been in the other branch.
        go(
            "last := -1\nfor i := 0; i < 9; i++ {\nif Same(i) == 8 {\nif last == -1 { last = i }\ncontinue\n} else if last != -1 { t.Fatal(last) }\n}",
            "verified",
        ),
        // Only the test itself can have changed these.
        own("n := 0\nfor i := 0; i < 3; i++ { n++ }\nif n != 3 { t.Fatal(n) }"),
        own("n := 0\nfor range []int{1, 2, 3} { n++ }\nif n != 3 { t.Fatal(n) }"),
        own("n := 5\n_ = Same(n)\nif n != 5 { t.Fatal(n) }"),
        own("m := &fake{}\nif len(m.sent) != 0 { t.Fatal(m.sent) }\nNotify(m)"),
        own("n := []int{1, 2}\n_ = Sum(n)\nif len(n) != 2 { t.Fatal(n) }"),
        own("o := Order{3}\nif o.Total != 3 { t.Fatal(o) }\n_ = Place(o)"),
        own("n := []int{1, 2}\nk := append([]int{}, n...)\nFill(k)\nif n[0] != 1 { t.Fatal(n) }"),
        own("if got := fmt.Sprint(3); got != \"3\" { t.Fatal(got) }"),
        own(
            "found := false\nfor _, i := range []int{1, 2, 3} { if i == 2 { found = true; break } }\nif !found { t.Fatal() }",
        ),
        own(
            "n := 0\nfor i := 0; i < 3; i++ { n++ }\nfor range Items(3) { }\nif n != 3 { t.Fatal(n) }",
        ),
    ]);
}

const RUST_SHOP: &str = "pub trait Mailer { fn send(&self, to: &str); }\npub struct Service<M: Mailer> { m: M }\nimpl<M: Mailer> Service<M> {\n    pub fn new(m: M) -> Self { Self { m } }\n    pub fn refund(&self, a: i32, b: i32) -> i32 { self.m.send(\"a\"); a - b }\n}\npub fn notify(m: &dyn Mailer) { m.send(\"a\"); }\npub fn refund(a: i32, b: i32) -> i32 { a - b }\npub fn set(n: &mut i32) { *n = 3; }\npub struct Iter { i: i32, n: i32 }\nimpl Iter {\n    pub fn new(n: i32) -> Self { Iter { i: 0, n } }\n    pub fn pop(&mut self) -> Option<i32> { self.i += 1; (self.i <= self.n).then_some(self.i) }\n}\npub fn items(n: usize) -> Vec<i32> { vec![1; n] }\npub fn walk(n: i32, mut f: impl FnMut(i32)) { for i in 0..n { f(i) } }\n";
const RUST_RAN: &str = "     Running tests/pay.rs (target/debug/deps/pay-1)\n\nrunning 1 test\ntest refund_gives_back ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";

fn rust(body: &str, want: &'static str) -> Case {
    let test = format!(
        "use p::*;\nuse std::cell::RefCell;\nuse std::thread;\n#[derive(Default)]\nstruct Fake {{ sent: RefCell<Vec<String>> }}\nimpl Mailer for Fake {{ fn send(&self, to: &str) {{ self.sent.borrow_mut().push(to.into()); }} }}\nimpl Mailer for &Fake {{ fn send(&self, to: &str) {{ self.sent.borrow_mut().push(to.into()); }} }}\n// @req(PAY-02)\n#[test]\nfn refund_gives_back() {{\n    {body}\n}}\n"
    );
    let files = vec![
        (
            "Cargo.toml",
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n".into(),
        ),
        ("src/lib.rs", RUST_SHOP.into()),
        ("tests/pay.rs", test),
        ("saved.txt", RUST_RAN.into()),
    ];
    case(&format!("rust: {body}"), files, want)
}

// The same in Rust.
// @req(CP-78)
#[test]
fn in_rust_a_value_is_the_tests_own_if_only_the_test_can_change_it() {
    let sent = "assert_eq!(m.sent.borrow().len(), 1);";
    let handed = |how: &str| {
        rust(
            &format!("let m = Fake::default(); {how} {sent}"),
            "verified",
        )
    };
    let counted = |how: &str| {
        rust(
            &format!("let mut n = 0; {how} assert_eq!(n, 3);"),
            "verified",
        )
    };
    let own = |how: &str| rust(how, OWN);
    each(&[
        handed("let s = Service::new(&m); assert_eq!(s.refund(5, 3), 2);"),
        handed("notify(&m);"),
        handed("let k = &m; notify(k);"),
        counted("set(&mut n);"),
        counted("let mut it = Iter::new(3); while let Some(_) = it.pop() { n += 1; }"),
        counted("let mut it = Iter::new(3); while it.pop().is_some() { n += 1; }"),
        counted("for _ in items(3) { n += 1; }"),
        counted("for x in items(3) { if x == 1 { n += 1; } }"),
        counted("walk(3, |_| n += 1);"),
        counted("let mut it = Iter::new(3); loop { if it.pop().is_none() { break; } n += 1; }"),
        own("let mut n = 0; for _ in 0..3 { n += 1; } assert_eq!(n, 3);"),
        own("let mut n = 0; for x in [1, 2, 3] { n += x; } assert_eq!(n, 6);"),
        own("let mut n = 0; for i in 0..5 { if i == 3 { break; } n += 1; } assert_eq!(n, 3);"),
    ]);
}

const TS_SHOP: &str = "export interface Mailer { send(to: string): void }\nexport class Service { constructor(private m: Mailer) {} refund(a: number, b: number) { this.m.send('a'); return a - b; } }\nexport class It { i = 0; constructor(public n: number) {} next() { this.i++; return this.i <= this.n; } }\nexport const items = (n: number) => Array(n).fill(1);\nexport const refund = (a: number, b: number) => a - b;\n";

fn vitest(top: &str, test: &str, want: &'static str) -> Case {
    let text = format!(
        "import {{ test, expect }} from 'vitest';\nimport {{ Service, It, items, refund }} from '../src/pay';\nclass Fake {{ sent: string[] = []; send(t: string) {{ this.sent.push(t); }} }}\n{top}{test}\n"
    );
    let files = vec![
        ("src/pay.ts", TS_SHOP.into()),
        (
            "package.json",
            "{\"devDependencies\":{\"vitest\":\"1\"}}".into(),
        ),
        ("test/pay.test.ts", text),
        (
            "saved.txt",
            " ✓ test/pay.test.ts > refund 1ms\n ✓ test/pay.test.ts > full 1ms\n ✓ test/pay.test.ts > other 1ms\n\n Test Files  1 passed (1)\n      Tests  3 passed (3)\n".into(),
        ),
    ];
    case(&format!("vitest: {top}{test}"), files, want)
}

// The same in TypeScript.
// @req(CP-78)
#[test]
fn in_typescript_a_value_is_the_tests_own_if_only_the_test_can_change_it() {
    let one = |body: &str, want| {
        vitest(
            "// @req(PAY-02)\n",
            &format!("test('refund', () => {{ {body} }});"),
            want,
        )
    };
    let valid = |body: &str| one(body, "verified");
    each(&[
        valid("const m = new Fake(); new Service(m).refund(5, 3); expect(m.sent.length).toBe(1);"),
        valid(
            "const sent: string[] = []; const s = new Service({ send: (t) => { sent.push(t); } }); s.refund(5, 3); expect(sent.length).toBe(1);",
        ),
        valid("const it = new It(3); let n = 0; while (it.next()) n++; expect(n).toBe(3);"),
        valid("let n = 0; for (const _ of items(3)) n++; expect(n).toBe(3);"),
        valid("let n = 0; items(3).forEach(() => { n++; }); expect(n).toBe(3);"),
        valid(
            "const m: string[] = []; const s = new Service({ send: m.push.bind(m) }); s.refund(5, 3); expect(m.length).toBe(1);",
        ),
        valid(
            "let n = 0; const got = refund(5, 3); try { n = 1; } finally { n = got; } expect(n).toBe(2);",
        ),
        valid("const n = [1]; items(n as any); expect(n.length).toBe(1);"),
        // What is done with a value written here is done by the code, or to
        // what the code gives.
        valid("expect([5, 6].map((x) => refund(x, 3))).toEqual([2, 3]);"),
        valid("expect([5, 3].reduce(refund)).toBe(2);"),
        valid("expect(/^2$/.test(String(refund(5, 3)))).toBe(true);"),
        valid("expect(/^2$/.exec(String(refund(5, 3)))![0]).toBe('2');"),
        valid(
            "const seen: string[] = []; try { refund(5, 3); seen.push('ok'); } catch { seen.push('no'); } expect(seen).toEqual(['ok']);",
        ),
        one("expect([1, 2].map((x) => x + 1)).toEqual([2, 3]);", OWN),
        one("expect(/^2$/.test('2')).toBe(true);", OWN),
        one("const n = 5; look(n); expect(n).toBe(5);", OWN),
        one("const s = 'ab'; look(s); expect(s.length).toBe(2);", OWN),
        // A number or a text is one after its own methods too.
        one(
            "const s = ' ab '.trim(); look(s); expect(s).toBe('ab');",
            OWN,
        ),
        one(
            "const s = (5).toFixed(2); look(s); expect(s).toBe('5.00');",
            OWN,
        ),
        one("const n = Number('5'); look(n); expect(n).toBe(5);", OWN),
        one("const s = String(5); look(s); expect(s).toBe('5');", OWN),
        one("const n = 'ab'.length; look(n); expect(n).toBe(2);", OWN),
        one("const s = `a${1}`; look(s); expect(s).toBe('a1');", OWN),
        one("const n = 1 < 2 ? 5 : 6; look(n); expect(n).toBe(5);", OWN),
        valid("const l = 'a,b'.split(','); look(l); expect(l.length).toBe(2);"),
        valid("const l = 1 < 2 ? ['a'] : []; look(l); expect(l.length).toBe(1);"),
        one(
            "const m = { sent: [] }; expect(m.sent.length).toBe(0); new Service(m as any).refund(5, 3);",
            OWN,
        ),
        one(
            "let n = 0; for (let i = 0; i < 5; i++) { if (i === 3) break; n++; } expect(n).toBe(3);",
            OWN,
        ),
        // The test itself adds it, and what a `try` does alike either way.
        one(
            "const m: string[] = []; ['a'].forEach(m.push.bind(m)); expect(m).toEqual(['a']);",
            OWN,
        ),
        one(
            "let done = false; try { refund(5, 3); } catch (e) { done = false; } finally { done = true; } expect(done).toBe(true);",
            "weak disconnected_assertion ignored_production_return",
        ),
        one(
            "let n = 0; for (let i = 0; i < 3; i++) n++; expect(n).toBe(3);",
            OWN,
        ),
        one(
            "let n = 0; for (const _ of [1, 2, 3]) n++; expect(n).toBe(3);",
            OWN,
        ),
        one(
            "const m = { sent: [] as string[] }; m.sent.push('a'); expect(m.sent.length).toBe(1);",
            OWN,
        ),
    ]);
}

const TAP: &str = "TAP version 13\n# Subtest: refunds\n    # Subtest: full\n    ok 1 - full\n    # Subtest: other\n    ok 2 - other\n    1..2\nok 1 - refunds\n1..1\n# tests 3\n# suites 0\n# pass 3\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n# duration_ms 60\n";

/// node:test: a table with a tag on its first row, and what goes through it.
fn node(rows: &str, runs: &str, want: &'static str) -> Case {
    let test = format!(
        "import test from 'node:test';\nimport assert from 'node:assert/strict';\nimport {{ refund }} from '../src/refund.js';\nfunction zero(v) {{ assert.equal(v, 0); }}\nfunction look(v) {{ return v; }}\ntest('refunds', async (t) => {{\n  const cases = [\n    // @req(PAY-02)\n    {rows},\n  ];\n  {runs}\n}});\n"
    );
    let files = vec![
        (
            "src/refund.js",
            "export function refund(a, b) { return a - b; }\n".into(),
        ),
        ("package.json", "{\"type\":\"module\"}".into()),
        ("test/refund.test.js", test),
        ("saved.txt", TAP.into()),
    ];
    case(&format!("node: {rows} | {runs}"), files, want)
}

const BAD: &str = "{ name: 'full', run: () => refund(5, 5) },\n    { name: 'other', run: () => assert.equal(refund(5, 3), 2) }";
const GOOD: &str = "{ name: 'full', run: () => assert.equal(refund(5, 5), 0) },\n    { name: 'other', run: () => assert.equal(refund(5, 3), 2) }";

// A tag on the row of a table was credited for a check that another row has:
// `() => c.run()` was taken to run the functions of all rows.
// @req(CP-78)
#[test]
fn the_function_of_a_row_is_judged_for_that_row() {
    let over = |body: &str| format!("for (const c of cases) await t.test(c.name, {body});");
    let forms = [
        over("() => c.run()"),
        over("() => { c.run(); }"),
        over("async () => { await c.run(); }"),
        over("() => { const { run } = c; run(); }"),
        over("() => { const f = c.run; f(); }"),
        over("() => c.run?.()"),
        over("() => c['run']()"),
        "for (const { name, run } of cases) await t.test(name, () => { run(); });".to_string(),
        "for (let i = 0; i < 2; i++) await t.test(cases[i].name, () => cases[i].run());"
            .to_string(),
    ];
    let mut cases = Vec::new();
    for (i, form) in forms.iter().enumerate() {
        // What takes the row apart may hand it to someone, and which row `i`
        // is, is not worked out: then the report says that it does not know.
        let want = match i {
            3 | 4 | 6 | 8 => "unknown",
            _ => "unchecked",
        };
        cases.push(node(BAD, form, want));
        cases.push(node(GOOD, form, "verified"));
    }
    let call = over("() => c.run()");
    let check = over("() => { const v = refund(5, c.b); c.check(v); }");
    let tuple = "for (const [n, f] of cases) await t.test(n, () => f());";
    let mut more = vec![
        node(
            "{ name: 'full', run() { refund(5, 5); } },\n    { name: 'other', run() { assert.equal(refund(5, 3), 2); } }",
            &call,
            "unchecked",
        ),
        node(
            "{ name: 'full', run() { assert.equal(refund(5, 5), 0); } },\n    { name: 'other', run() { refund(5, 3); } }",
            &call,
            "verified",
        ),
        node(
            "{ name: 'full', b: 5, check: look },\n    { name: 'other', b: 3, check: (v) => assert.equal(v, 2) }",
            &check,
            "unchecked",
        ),
        node(
            "{ name: 'full', b: 5, check: zero },\n    { name: 'other', b: 3, check: (v) => assert.equal(v, 2) }",
            &check,
            "verified",
        ),
        node(
            "['full', () => refund(5, 5)],\n    ['other', () => assert.equal(refund(5, 3), 2)]",
            tuple,
            "unchecked",
        ),
        node(
            "['full', () => assert.equal(refund(5, 5), 0)],\n    ['other', () => assert.equal(refund(5, 3), 2)]",
            tuple,
            "verified",
        ),
        // What the row does not say.
        node(
            "{ name: 'full', b: 5 },\n    { name: 'other', b: 3, check: (v) => assert.equal(v, 2) }",
            &over("() => { c.check?.(refund(5, c.b)); }"),
            "unknown",
        ),
        // What chooses the function, or whether it is called at all.
        node(BAD, &over("() => ({ ...c }).run()"), "unknown"),
        node(
            BAD,
            &over("() => { const d = { ...c }; d.run(); }"),
            "unknown",
        ),
        node(BAD, &over("() => cases[0].run()"), "unknown"),
        node(
            "{ name: 'full', run: process.env.ON ? () => assert.equal(refund(5, 5), 0) : () => {} }",
            &call,
            "unknown",
        ),
        node(
            "{ name: 'full', off: true, run: () => assert.equal(refund(5, 5), 0) },\n    { name: 'other', run: () => assert.equal(refund(5, 3), 2) }",
            &over("() => { if (!c.off) c.run(); }"),
            "unknown",
        ),
        // What runs too much to be read has the outcome of what cannot be.
        node(
            &format!(
                "{{ name: 'full', run: () => {{ {} }} }}, {{ name: 'other', run: () => assert.equal(refund(5, 3), 2) }}",
                "look(1); ".repeat(4100)
            ),
            &call,
            "unknown",
        ),
        // The subtest checks it itself, whatever the row has.
        node(
            "{ name: 'full', b: 5, want: 0, run: (b) => refund(5, b) },\n    { name: 'other', b: 3, want: 2, run: (b) => refund(5, b) }",
            &over("() => { assert.equal(c.run(c.b), c.want); }"),
            "verified",
        ),
    ];
    cases.append(&mut more);
    each(&cases);
}

// The same for `test.each`; and one whose rows are lists was said to have no
// assertion (CP003) although each row's function has one.
// @req(CP-78)
#[test]
fn a_row_of_test_each_is_judged_by_its_own_function() {
    let table = |rows: &str, runs: &str, want| {
        vitest(
            "",
            &format!("test.each([\n  // @req(PAY-02)\n  {rows},\n])({runs});"),
            want,
        )
    };
    let bad = "{ name: 'full', run: () => { refund(5, 5); } },\n  { name: 'other', run: () => { expect(refund(5, 3)).toBe(2); } }";
    let good = "{ name: 'full', run: () => { expect(refund(5, 5)).toBe(0); } },\n  { name: 'other', run: () => { expect(refund(5, 3)).toBe(2); } }";
    let bad_list =
        "['full', () => { refund(5, 5); }],\n  ['other', () => { expect(refund(5, 3)).toBe(2); }]";
    let good_list = "['full', () => { expect(refund(5, 5)).toBe(0); }],\n  ['other', () => { expect(refund(5, 3)).toBe(2); }]";
    let lists = "'%s', (_name, run) => { run(); }";
    each(&[
        table(bad, "'$name', ({ run }) => { run(); }", "unchecked"),
        table(good, "'$name', ({ run }) => { run(); }", "verified"),
        table(bad, "'$name', (c) => { c.run(); }", "unchecked"),
        table(good, "'$name', (c) => { c.run(); }", "verified"),
        table(bad_list, lists, "unchecked"),
        table(good_list, lists, "verified"),
        // A row of plain values is checked by the test.
        table(
            "[5, 5, 0],\n  [5, 3, 2]",
            "'%i', (a, b, want) => { expect(refund(a, b)).toBe(want); }",
            "verified",
        ),
        // Nobody calls what the rows have.
        vitest(
            "",
            &format!(
                "// @req(PAY-02)\ntest.each([\n  {good_list},\n])('%s', (_name, run) => {{ refund(1, 1); }});"
            ),
            "failed assertionless_test ignored_production_return",
        ),
    ]);
}

// Go's rule as before, and for `dynamicTest` in Java and Kotlin the report
// says that it does not know what the function of the row does.
// @req(CP-78)
#[test]
fn the_function_of_a_row_in_other_languages() {
    let ran = "=== RUN   TestRefund\n=== RUN   TestRefund/full\n=== RUN   TestRefund/other\n--- PASS: TestRefund (0.00s)\n    --- PASS: TestRefund/full (0.00s)\n    --- PASS: TestRefund/other (0.00s)\nPASS\nok  \tx/src\t0.002s\n";
    let table = |first: &str, want| {
        let body = format!(
            "cases := []struct {{\n\tname string\n\tcheck func(*testing.T, int)\n}}{{\n\t// @req(PAY-02)\n\t{{\"full\", {first}}},\n\t{{\"other\", func(t *testing.T, v int) {{ if v != 2 {{ t.Fatal(v) }} }}}},\n}}\nfor _, c := range cases {{\n\tt.Run(c.name, func(t *testing.T) {{ c.check(t, Refund(5, 3)) }})\n}}"
        );
        let (name, mut files, want) = go(&body, want);
        files[2].1 = files[2].1.replacen("// @req(PAY-02)\nfunc", "func", 1);
        files[3].1 = ran.into();
        (name, files, want)
    };
    let jvm = |path: &'static str, shop: (&'static str, &str), test: String, want| {
        let files = vec![
            (shop.0, shop.1.to_string()),
            (path, test.clone()),
            ("saved.txt", "[INFO] Running pay.PayTest\n[INFO] Tests run: 2, Failures: 0, Errors: 0, Skipped: 0, Time elapsed: 0.1 s -- in pay.PayTest\n[INFO] Tests run: 2, Failures: 0, Errors: 0, Skipped: 0\n[INFO] BUILD SUCCESS\n".into()),
        ];
        case(&test, files, want)
    };
    let java = |body: &str| {
        let test = format!(
            "package pay;\nimport static org.junit.jupiter.api.Assertions.*;\nimport static org.junit.jupiter.api.DynamicTest.dynamicTest;\nimport org.junit.jupiter.api.*;\nimport java.util.*;\nimport java.util.stream.*;\nclass PayTest {{\n  record C(String name, Runnable run) {{}}\n  @TestFactory\n  {body}\n}}\n"
        );
        let shop = (
            "src/main/java/pay/Pay.java",
            "package pay;\npublic class Pay { public static int refund(int a, int b) { return a - b; } }\n",
        );
        jvm("src/test/java/pay/PayTest.java", shop, test, "unknown")
    };
    let rows = "// @req(PAY-02)\n      new C(\"full\", () -> Pay.refund(5, 5)),\n      new C(\"other\", () -> assertEquals(2, Pay.refund(5, 3)))";
    let kotlin = "package pay\nimport org.junit.jupiter.api.*\nimport org.junit.jupiter.api.Assertions.assertEquals\nclass PayTest {\n  @TestFactory\n  fun refunds() = listOf(\n    // @req(PAY-02)\n    \"full\" to { refund(5, 5); Unit },\n    \"other\" to { assertEquals(2, refund(5, 3)) },\n  ).map { (n, run) -> DynamicTest.dynamicTest(n) { run() } }\n}\n";
    let kotlin_shop = (
        "src/main/kotlin/pay/Pay.kt",
        "package pay\nfun refund(a: Int, b: Int): Int = a - b\n",
    );
    let kt = |body: &str| {
        let test = format!(
            "package pay\nimport org.junit.jupiter.api.*\nimport org.junit.jupiter.api.Assertions.assertEquals\ndata class C(val name: String, val run: () -> Unit)\nclass PayTest {{\n  @TestFactory\n  {body}\n}}\n"
        );
        jvm(
            "src/test/kotlin/pay/PayTest.kt",
            kotlin_shop,
            test,
            "unknown",
        )
    };
    let new = "listOf(\n      // @req(PAY-02)\n      C(\"full\") { refund(5, 5); Unit },\n      C(\"other\", { assertEquals(2, refund(5, 3)) }),\n    )";
    let each_c = ".map { c -> DynamicTest.dynamicTest(c.name) { c.run() } }";
    each(&[
        table("func(t *testing.T, v int) { _ = v }", "unchecked"),
        table(
            "func(t *testing.T, v int) { if v != 2 { t.Fatal(v) } }",
            "verified",
        ),
        kt(&format!("fun refunds() = {new}{each_c}")),
        kt(&format!(
            "fun refunds(): List<DynamicTest> {{\n    val cs = {new}\n    return cs{each_c}\n  }}"
        )),
        kt(&format!(
            "fun refunds(): List<DynamicTest> {{\n    val cs = {new}\n    val out = mutableListOf<DynamicTest>()\n    for (c in cs) out.add(DynamicTest.dynamicTest(c.name) {{ c.run() }})\n    return out\n  }}"
        )),
        kt(&format!(
            "fun refunds(): List<DynamicTest> {{\n    val cs = {new}\n    return cs.map {{ DynamicTest.dynamicTest(displayName = it.name) {{ it.run() }} }}\n  }}"
        )),
        java(&format!(
            "Stream<DynamicTest> refunds() {{\n    return Stream.of(\n      {rows}\n    ).map(c -> dynamicTest(c.name(), () -> c.run().run()));\n  }}"
        )),
        java(&format!(
            "List<DynamicTest> refunds() {{\n    List<C> cs = List.of(\n      {rows});\n    List<DynamicTest> out = new ArrayList<>();\n    for (C c : cs) out.add(dynamicTest(c.name(), () -> c.run().run()));\n    return out;\n  }}"
        )),
        jvm(
            "src/test/kotlin/pay/PayTest.kt",
            kotlin_shop,
            kotlin.into(),
            "unknown",
        ),
    ]);
}

fn ruby(top: &str, body: &str, want: &'static str) -> Case {
    let test = format!(
        "require \"minitest/autorun\"\nrequire_relative \"../src/pay\"\n{top}class PayTest < Minitest::Test\n  WANT = 2\n  # @req(PAY-02)\n  def test_refund\n    {body}\n  end\nend\n"
    );
    let files = vec![
        (
            "src/pay.rb",
            "class Pay\n  def self.refund(a, b)\n    a - b\n  end\nend\n".into(),
        ),
        ("test/pay_test.rb", test),
        (
            "saved.txt",
            "Run options: -v --seed 1\n\n# Running:\n\nPayTest#test_refund = 0.00 s = .\n\nFinished in 0.001s\n\n1 runs, 1 assertions, 0 failures, 0 errors, 0 skips\n".into(),
        ),
    ];
    case(&format!("ruby: {top}{body}"), files, want)
}

// `assert refund(5, 3), 99` passes whatever the refund is: the second operand
// is the message.
// @req(CP-78)
#[test]
fn a_value_in_the_place_of_a_message_is_reported_in_ruby() {
    const MISPLACED: &str = "failed assertionless_test tautological_assertion";
    let bad = |body: &str| ruby("", body, MISPLACED);
    let good = |body: &str| ruby("", body, "verified");
    each(&[
        bad("assert Pay.refund(5, 3), 99"),
        bad("assert(Pay.refund(5, 3), -2)"),
        bad("assert(Pay.refund(5, 3), [2])"),
        bad("assert(Pay.refund(5, 3), { a: 2 })"),
        bad("assert Pay.refund(5, 3), true"),
        bad("assert Pay.refund(5, 3), nil"),
        bad("assert Pay.refund(5, 3), WANT"),
        bad("refute Pay.refund(5, 3), 2"),
        bad("assert_nil Pay.refund(5, 3), 2"),
        good("assert Pay.refund(5, 3), \"wrong\""),
        good("assert Pay.refund(5, 3), \"wrong: #{5}\""),
        good("assert Pay.refund(5, 3), -> { \"wrong\" }"),
        good("assert Pay.refund(5, 3), :failed_to_refund"),
        good("assert Pay.refund(5, 3), message: \"wrong\""),
        good("why = 99\n    assert Pay.refund(5, 3), why"),
        good("assert_equal 2, Pay.refund(5, 3)"),
        good("assert_nil Pay.refund(5, 3)"),
        // The project's own.
        ruby(
            "module Checks\n  def assert(got, want)\n    raise \"no\" unless got == want\n  end\nend\n",
            "assert Pay.refund(5, 3), 2",
            "verified",
        ),
    ]);
}

// The result of a scoped thread that is joined and thrown away hides its
// panic, as with a thread of its own.
// @req(CP-78)
#[test]
fn a_scoped_thread_that_is_joined_unread_checks_nothing() {
    let in_scope = |body: &str| format!("thread::scope(|s| {{ {body} }});");
    let check = "s.spawn(|| assert_eq!(refund(5, 3), 2))";
    let bad = |body: String| rust(&in_scope(&body), NOTHING);
    let good = |body: String| rust(&in_scope(&body), "verified");
    each(&[
        bad(format!("let _ = {check}.join();")),
        bad(format!("{check}.join().ok();")),
        bad(format!("let h = {check}; let _ = h.join();")),
        good(format!("{check};")),
        good(format!("{check}.join().unwrap();")),
        good(format!("let h = {check}; h.join().unwrap();")),
        // The scope waits for what a thread of it starts.
        good(format!("let _ = s.spawn(|| {{ {check}; }}).join();")),
        bad(format!(
            "let _ = s.spawn(|| {{ {check}.join().ok(); }}).join();"
        )),
    ]);
}

// A fuzz target with a seed, and an example with its output, run with
// `go test`: they were no tests, so what they are about was not tested.
// @req(CP-78)
#[test]
fn go_fuzz_targets_and_examples_are_tests() {
    let file = |name: &str, ran: &str, body: &str, want| {
        let (_, mut files, want) = go("", want);
        files[2].1 = format!(
            "package pay\n\nimport (\n\t\"fmt\"\n\t\"io\"\n\t\"math/big\"\n\t\"os\"\n\t\"strings\"\n\t\"testing\"\n)\n\nvar out io.Writer = os.Stdout\n\n// @req(PAY-02)\nfunc {name} {{\n{body}\n}}\n"
        );
        files[2].1.push_str("\nfunc own() int { return 2 }\nfunc runOut(f *testing.F) { f.Helper(); f.SkipNow() }\nfunc seed(f *testing.F) { f.Add(5, 3) }\n");
        files.push(("src/show.go", GO_PRINTS.into()));
        let of = name.split('(').next().unwrap();
        files[3].1 = match ran {
            "quiet" => "ok  \tx/src\t0.002s\n".to_string(),
            "no input" => {
                format!("=== RUN   {of}\n--- PASS: {of} (0.00s)\nPASS\nok  \tx/src\t0.002s\n")
            }
            _ => format!(
                "=== RUN   {of}\n=== RUN   {of}/{ran}\n--- PASS: {of} (0.00s)\n    --- PASS: {of}/{ran} (0.00s)\nPASS\nok  \tx/src\t0.002s\n"
            ),
        };
        case(&format!("{name} {ran} {body}"), files, want)
    };
    let fuzz = |ran: &str, body: &str, want| file("FuzzRefund(f *testing.F)", ran, body, want);
    let example = |body: &str, want| file("ExampleRefund()", "no input", body, want);
    const NONE: &str = "not_tested";
    const CHECK: &str =
        "f.Fuzz(func(t *testing.T, a, b int) { if Refund(a, b)+b != a { t.Fatal(a, b) } })";
    let seeded = format!("f.Add(5, 3)\n{CHECK}");
    let perhaps = format!("for _, n := range Items(0) {{ f.Add(n, 3) }}\n{CHECK}");
    each(&[
        fuzz("seed#0", &seeded, "verified"),
        fuzz("seed#0", &perhaps, "verified"),
        // Of a file in `testdata/fuzz`.
        fuzz("a1b2", CHECK, "verified"),
        fuzz(
            "seed#0",
            "f.Add(5, 3)\nf.Fuzz(func(t *testing.T, a, b int) { Refund(a, b) })",
            NONE,
        ),
        // `go test` passes one that had no input.
        fuzz("no input", CHECK, NONE),
        fuzz("no input", &perhaps, NONE),
        fuzz("no input", &format!("{CHECK}\nf.Add(5, 3)"), NONE),
        // Results that name no test name no input either.
        fuzz("quiet", &seeded, "verified"),
        fuzz("quiet", &perhaps, "inconclusive"),
        fuzz("quiet", CHECK, "inconclusive"),
        fuzz("quiet", &format!("seed(f)\n{seeded}"), "verified"),
        // The helper always skips: as for a test.
        fuzz("quiet", &format!("runOut(f)\n{seeded}"), SKIPPED),
        fuzz("no input", &format!("runOut(f)\n{seeded}"), SKIPPED),
        example("fmt.Println(Refund(5, 3))\n// Output: 2", "verified"),
        example(
            "fmt.Println(Refund(5, 3))\n// Unordered output: 2",
            "verified",
        ),
        example(
            "fmt.Fprintln(os.Stdout, Refund(5, 3))\n// Output: 2",
            "verified",
        ),
        example("fmt.Println(Refund(5, 3))", NONE),
        example("fmt.Println(Refund(5, 3))\n// Output:", NONE),
        example("Refund(5, 3)\nfmt.Println(2)\n// Output: 2", NONE),
        example("_ = Refund(5, 3)\nfmt.Println(2)\n// Output: 2", NONE),
        example(
            "fmt.Fprintln(os.Stderr, Refund(5, 3))\nfmt.Println(2)\n// Output: 2",
            NONE,
        ),
        // Only what leads to the project's code outside its tests counts.
        example("fmt.Println(own())\n// Output: 2", NONE),
        example("fmt.Println(strings.Repeat(\"a\", 2))\n// Output: aa", NONE),
        example("fmt.Println(big.NewInt(2))\n// Output: 2", NONE),
        example(
            "if err := Tidy(); err == nil { fmt.Println(\"ok\") }\n// Output: ok",
            "unknown",
        ),
        // It may print by itself.
        example("Show()\n// Output: 2", "unknown"),
        example("fmt.Fprintln(out, Refund(5, 3))\n// Output: 2", "unknown"),
        file("Fuzzy(f *testing.F)", "seed#0", &seeded, NONE),
    ]);
}

/// A Go file with `tests`, and what `go test` printed.
fn go_file(tests: &str, ran: &str) -> Files {
    let test = format!(
        "package pay\n\nimport (\n\t\"fmt\"\n\t\"path/filepath\"\n\t\"testing\"\n)\n\nvar _ = fmt.Sprint\nvar _ = filepath.Join\n{tests}"
    );
    vec![
        ("go.mod", "module x\n\ngo 1.24\n".into()),
        ("src/pay.go", GO_SHOP.into()),
        ("src/pay_test.go", test),
        ("saved.txt", ran.into()),
    ]
}

/// How each differs from a status, and from whether a limitation has `told`.
fn each_told(cases: Vec<(String, Files, &str, &str)>) {
    let mut wrong = Vec::new();
    for (name, files, want, told) in cases {
        let (got, why) = verify(&files);
        let is_told = why.contains(if told.is_empty() {
            "Only the other mapped"
        } else {
            told
        });
        if got != want || is_told == told.is_empty() {
            wrong.push(format!("{name}: want {want} {told:?}, got {got}: {why}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

const TEST_ADD: &str = "\n// @req(PAY-02)\nfunc TestAdd(t *testing.T) {\n\tif Refund(5, 3) != 2 {\n\t\tt.Fatal()\n\t}\n}\n";
const FUZZ_CHECK: &str =
    "\tf.Fuzz(func(t *testing.T, a, b int) { if Refund(a, b)+b != a { t.Fatal(a, b) } })\n";

fn fuzz_add(seeds: &str) -> String {
    format!("\n// @req(PAY-02)\nfunc FuzzAdd(f *testing.F) {{\n{seeds}\n{FUZZ_CHECK}}}\n")
}

// A fuzz target whose seeds come from a loop or from `testdata/fuzz` was said
// to have perhaps no input, and that took the requirement from the test beside
// it as well.
// @req(CP-78)
#[test]
fn the_seeds_of_a_fuzz_target_are_known_where_they_are_written_out() {
    const QUIET: &str = "ok  \tx/src\t0.002s\n";
    let add = "{ f.Add(s, s) }";
    let corpus = |dir: &str| {
        let mut files = go_file(&fuzz_add(""), QUIET);
        let dir: &'static str = dir.to_string().leak();
        files.push((dir, "go test fuzz v1\nint(1)\nint(2)\n".into()));
        files
    };
    let mut cases = vec![
        (
            "a corpus".to_string(),
            corpus("src/testdata/fuzz/FuzzAdd/abc"),
            "verified",
            "",
        ),
        (
            "of another target".into(),
            corpus("src/testdata/fuzz/FuzzAll/abc"),
            "inconclusive",
            "",
        ),
        (
            "elsewhere".into(),
            corpus("testdata/fuzz/FuzzAdd/abc"),
            "inconclusive",
            "",
        ),
        (
            "in a directory of it".into(),
            corpus("src/testdata/fuzz/FuzzAdd/more/abc"),
            "inconclusive",
            "",
        ),
    ];
    let known = [
        format!("\tfor _, s := range []int{{1, 2}} {add}"),
        format!("\tfor _, s := range [...]int{{1}} {add}"),
        format!("\tseeds := []int{{1, 2}}\n\tfor _, s := range seeds {add}"),
        format!("\tvar seeds = []int{{1, 2}}\n\tfor _, s := range seeds {add}"),
        format!("\tfor _, s := range written {add}"),
        "\tfor _, s := range written {\n\t\tn := s + 1\n\t\tf.Add(s, n)\n\t\tif n > 5 {\n\t\t\tbreak\n\t\t}\n\t}".into(),
    ];
    let unknown = [
        format!("\tfor _, s := range []int{{}} {add}"),
        format!("\tseeds := []int{{}}\n\tfor _, s := range seeds {add}"),
        format!("\tseeds := []int{{1}}\n\tseeds = seeds[:0]\n\tfor _, s := range seeds {add}"),
        format!("\twritten := Items(0)\n\tfor _, s := range written {add}"),
        format!("\tfor _, s := range changed {add}"),
        format!("\tfor _, s := range Items(0) {add}"),
        "\tfiles, _ := filepath.Glob(\"*.txt\")\n\tfor i := range files { f.Add(i, i) }".into(),
        "\tfor _, s := range written {\n\t\tif s > 0 {\n\t\t\tcontinue\n\t\t}\n\t\tf.Add(s, s)\n\t}".into(),
        "\tfor _, s := range written {\n\t\tif s > 9 {\n\t\t\tf.Add(s, s)\n\t\t}\n\t}".into(),
        "\taddAll(f)".into(),
    ];
    let rest = "\nvar written = []int{1, 2}\nvar changed = []int{1}\n\nfunc init() { changed = nil }\nfunc addAll(f *testing.F) { f.Add(1, 2) }\n";
    for seeds in known {
        let target = format!("{}{rest}", fuzz_add(&seeds));
        cases.push((seeds, go_file(&target, QUIET), "verified", ""));
    }
    for seeds in unknown {
        let target = format!("{}{rest}", fuzz_add(&seeds));
        let beside = format!("{TEST_ADD}{target}");
        cases.push((seeds.clone(), go_file(&target, QUIET), "inconclusive", ""));
        let told = "Only the other mapped test(s) are evidence, not FuzzAdd";
        cases.push((seeds, go_file(&beside, QUIET), "verified", told));
    }
    each_told(cases);
}

// `go test -run ^Test` leaves fuzz targets and examples out: the requirement
// was not tested then, though its test passed.
// @req(CP-78)
#[test]
fn a_fuzz_target_that_was_left_out_takes_nothing_from_the_test_beside_it() {
    let ran = |names: &[&str]| {
        let of = |n: &&str| format!("=== RUN   {n}\n--- PASS: {n} (0.00s)\n");
        let all: String = names.iter().map(of).collect();
        format!("{all}PASS\nok  \tx/src\t0.002s\n")
    };
    let fuzz = fuzz_add("\tf.Add(5, 3)");
    let example = "\n// @req(PAY-02)\nfunc ExampleRefund() {\n\tfmt.Println(Refund(5, 3))\n\t// Output: 2\n}\n";
    let second = TEST_ADD.replace("TestAdd", "TestMore");
    let other = TEST_ADD
        .replace("PAY-02", "PAY-09")
        .replace("TestAdd", "TestOther");
    let patterns = |mut files: Files| {
        for (_, text) in &mut files {
            *text = text.replace("// @req(PAY-02)\n", "");
        }
        let config = format!("{TOML}tests = [\"src/pay_test.go\"]\n");
        files.push(("codeproof.toml", config));
        files
    };
    let left = "`-run ^Test` leaves them out";
    let alone = "`-run ^Test` leaves FuzzAdd out";
    let both = format!("{TEST_ADD}{fuzz}{example}");
    let failed = "=== RUN   TestAdd\n--- PASS: TestAdd (0.00s)\n=== RUN   FuzzAdd\n--- FAIL: FuzzAdd (0.00s)\nFAIL\nFAIL\tx/src\t0.002s\n";
    let case = |name: &str, tests: &str, ran: &str, want, told| {
        (name.to_string(), go_file(tests, ran), want, told)
    };
    let add = ran(&["TestAdd"]);
    each_told(vec![
        case(
            "a target",
            &format!("{TEST_ADD}{fuzz}"),
            &add,
            "verified",
            left,
        ),
        case(
            "an example",
            &format!("{TEST_ADD}{example}"),
            &add,
            "verified",
            left,
        ),
        (
            "by a pattern".into(),
            patterns(go_file(&both, &add)),
            "verified",
            left,
        ),
        case(
            "all ran",
            &both,
            &ran(&["TestAdd", "FuzzAdd/seed#0", "FuzzAdd", "ExampleRefund"]),
            "verified",
            "",
        ),
        // Without the test, or with one for something else, it is as before.
        case(
            "alone",
            &format!("{other}{fuzz}"),
            &ran(&["TestOther"]),
            "not_tested",
            alone,
        ),
        case(
            "the test is left out",
            &both,
            &ran(&["TestOther"]),
            "not_tested",
            alone,
        ),
        // Another test that was left out is no such thing.
        case(
            "two tests",
            &format!("{TEST_ADD}{second}"),
            &add,
            "not_tested",
            "",
        ),
        case(
            "two tests and a target",
            &format!("{TEST_ADD}{second}{fuzz}"),
            &add,
            "not_tested",
            "",
        ),
        case(
            "one that failed",
            &format!("{TEST_ADD}{fuzz}"),
            failed,
            "failed",
            "",
        ),
    ]);
}

// How much is read for one tagged subtest depended on those before it, and
// the reason did not say what had run out.
// @req(CP-78)
#[test]
fn what_is_read_for_a_tagged_subtest_does_not_depend_on_the_others() {
    let long = format!(
        "  // @req(PAY-02)\n  await t.test('full', () => {{ {} }});\n",
        "look(1); ".repeat(1500)
    );
    let of = |others: usize, first: bool| {
        let others: String = (0..others)
            .map(|i| {
                format!(
                    "  // @req(PAY-03)\n  await t.test('o{i}', () => {{ look(1); look(2); }});\n"
                )
            })
            .collect();
        let (one, two) = if first {
            (&long, &others)
        } else {
            (&others, &long)
        };
        let (_, mut files, _) = node("", "", "");
        files.retain(|(path, _)| !path.starts_with("test/"));
        files.push((
            "test/refund.test.js",
            format!(
                "import test from 'node:test';\nimport {{ refund }} from '../src/refund.js';\nimport assert from 'node:assert/strict';\nfunction look(v) {{ return v; }}\ntest('refunds', async (t) => {{\n{one}{two}  await t.test('last', () => {{ assert.equal(refund(5, 3), 2); }});\n}});\n"
            ),
        ));
        files.push((
            "codeproof.toml",
            format!("{TOML}\n[[requirements]]\nid = \"PAY-03\"\ntitle = \"Others\"\nfiles = [\"src/**\"]\n"),
        ));
        verify(&files).1
    };
    let ran_out = "its share of the 500000 that are followed for all tagged subtests of a file";
    for first in [true, false] {
        let few = of(3, first);
        assert!(few.contains("no check was found"), "{first}: {few}");
        let many = of(499, first);
        assert!(
            many.contains("runs more than 1000 calls"),
            "{first}: {many}"
        );
        assert!(many.contains(ran_out), "{first}: {many}");
    }
}

fn csharp(using: &str, class: &str, method: &str, body: &str, want: &'static str) -> Case {
    let test = format!(
        "using {using};\nusing System.Collections.Generic;\nnamespace Pay.Tests;\n{class}public class PayTests {{\n  // @req(PAY-02)\n{method}  public void Refunds() {{ {body} }}\n}}\n"
    );
    let files = vec![
        (
            "src/Pay.cs",
            "namespace Pay; public static class P { public static int Refund(int a, int b) => a - b; }\n".into(),
        ),
        ("tests/PayTests.cs", test),
        (
            "saved.txt",
            "  Passed Pay.Tests.PayTests.Refunds [3 ms]\n\nTest Run Successful.\nTotal tests: 1\n     Passed: 1\n".into(),
        ),
    ];
    case(&format!("c#: {class}{method}{body}"), files, want)
}

// NUnit's `[TestFixture(Ignore = "…")]` and `[SkippableFact(Skip = "…")]` skip,
// and an empty `Skip` does not.
// @req(CP-78)
#[test]
fn what_skips_a_csharp_test() {
    let nunit = |class: &str, want| {
        let check = "Assert.That(P.Refund(5, 3), Is.EqualTo(2));";
        csharp("NUnit.Framework", class, "  [Test]\n", check, want)
    };
    let xunit = |method: &str, want| {
        let check = "Assert.Equal(2, P.Refund(5, 3));";
        csharp("Xunit", "", method, check, want)
    };
    let constant = |value: &str, want| {
        let body = format!(
            "Assert.Equal(2, P.Refund(5, 3)); }}\n  private const string Why = {value};\n  private void Rest() {{"
        );
        csharp("Xunit", "", "  [Fact(Skip = Why)]\n", &body, want)
    };
    each(&[
        nunit("[TestFixture]\n", "verified"),
        nunit("[TestFixture(Ignore = \"later\")]\n", SKIPPED),
        nunit("[TestFixture(IgnoreReason = \"later\")]\n", SKIPPED),
        nunit("[TestFixture(Explicit = true)]\n", SKIPPED),
        // One of the two runs.
        nunit(
            "[TestFixture(1, Ignore = \"later\")]\n[TestFixture(2)]\n",
            "verified",
        ),
        xunit("  [SkippableFact(Skip = \"later\")]\n", SKIPPED),
        xunit("  [SkippableFact]\n", "verified"),
        xunit("  [Fact(Skip = \"later\")]\n", SKIPPED),
        xunit("  [Fact(Skip = \"\")]\n", "verified"),
        xunit("  [Fact(Skip = @\"\")]\n", "verified"),
        constant("\"\"", "verified"),
        constant("null", "verified"),
        constant("\"later\"", SKIPPED),
    ]);
}

/// A C# test under `attributes`, whose JUnit report has these cases; `!`
/// before one of them says that it was skipped.
fn table_in_csharp(attributes: &str, ran: &[&str]) -> Files {
    let test = format!(
        "using NUnit.Framework;\nnamespace Pay.Tests;\npublic class PayTests {{\n{attributes}  public void Refunds(int a, int b, int w) {{ Assert.That(P.Refund(a, b), Is.EqualTo(w)); }}\n}}\n"
    );
    let of = |name: &&str| match name.strip_prefix('!') {
        Some(name) => format!(
            "<testcase name=\"{name}\" classname=\"Pay.Tests.PayTests\"><skipped/></testcase>"
        ),
        None => format!("<testcase name=\"{name}\" classname=\"Pay.Tests.PayTests\"/>"),
    };
    let skipped = ran.iter().filter(|n| n.starts_with('!')).count();
    let xml = format!(
        "<?xml version=\"1.0\"?><testsuite name=\"Pay.Tests.PayTests\" tests=\"{}\" failures=\"0\" errors=\"0\" skipped=\"{skipped}\">{}</testsuite>\n",
        ran.len(),
        ran.iter().map(of).collect::<String>()
    );
    let config = TOML.replace(
        "\"cat saved.txt\"",
        "\"cp saved.xml report.xml\"\nresults = [\"report.xml\"]",
    );
    vec![
        (
            "src/Pay.cs",
            "namespace Pay; public static class P { public static int Refund(int a, int b) => a - b; }\n".into(),
        ),
        ("tests/PayTests.cs", test),
        ("saved.xml", xml),
        ("codeproof.toml", config),
    ]
}

/// A Rust test under `attributes`, and the lines of its results.
fn table_in_rust(attributes: &str, ran: &[&str]) -> Files {
    let test = format!(
        "use pay::refund;\nuse rstest::rstest;\nuse test_case::test_case;\n\n{attributes}fn refunds(a: i32, b: i32, w: i32) {{\n    assert_eq!(refund(a, b), w);\n}}\n"
    );
    let ok = ran.iter().filter(|l| l.ends_with("ok")).count();
    let lines: String = ran.iter().map(|l| format!("test {l}\n")).collect();
    let saved = format!(
        "     Running tests/pay.rs (target/debug/deps/pay-1)\n\nrunning {} tests\n{lines}\ntest result: ok. {ok} passed; 0 failed; {} ignored; 0 measured; 0 filtered out; finished in 0.00s\n",
        ran.len(),
        ran.len() - ok
    );
    vec![
        (
            "Cargo.toml",
            "[package]\nname = \"pay\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dev-dependencies]\ntest-case = \"3\"\nrstest = \"0.23\"\n".into(),
        ),
        (
            "src/lib.rs",
            "pub fn refund(a: i32, b: i32) -> i32 { a - b }\n".into(),
        ),
        ("tests/pay.rs", test),
        ("saved.txt", saved),
    ]
}

/// The status of each, and whether the report says where the tag has to stand
/// for the whole test.
fn each_first_row(cases: Vec<(&str, Files, &str, bool)>) {
    let mut wrong = Vec::new();
    for (name, files, want, told) in cases {
        let (got, why) = verify(&files);
        let got = got.split(' ').next().unwrap().to_string();
        let says = why.contains("if it is about the whole test, put it")
            || why.contains("when any row is enough");
        if got != want || says != told || want == "verified" && !told && why.contains("the row on")
        {
            wrong.push(format!(
                "{name}: want {want} {told}, got {got} {says}: {why}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// A tag above the first `[TestCase]` was about the whole test alone: it gave
// credit, without a remark, when that row did not run or is ignored.
// @req(CP-78)
#[test]
fn a_tag_above_the_first_row_asks_for_the_test_and_the_row() {
    let tag = "  // @req(PAY-02)\n";
    let rows = "  [TestCase(5, 5, 0)]\n  [TestCase(5, 3, 2)]\n  [TestCase(9, 3, 6)]\n";
    let ignored = rows.replace("5, 0)", "5, 0, Ignore = \"later\")");
    let first = format!("{tag}{rows}");
    let all = ["Refunds(5,5,0)", "Refunds(5,3,2)", "Refunds(9,3,6)"];
    let skipped = ["!Refunds(5,5,0)", all[1], all[2]];
    let no_first = &all[1..];
    let cs = table_in_csharp;
    // First, below `[Test]`, and with the tag below the rows.
    let forms = |row: &str, test: &str| {
        let rows = rows.replace("TestCase", row);
        [
            format!("{tag}{rows}  [{test}]\n"),
            format!("{tag}  [{test}]\n{rows}"),
            format!("{rows}{tag}  [{test}]\n"),
        ]
    };
    let labels = ["Refunds(a: 5, b: 3, w: 2)", "Refunds(a: 9, b: 3, w: 6)"];
    let mut cases = vec![
        ("all ran", cs(&first, &all), "verified", false),
        ("missing", cs(&first, no_first), "not_tested", true),
        ("skipped", cs(&first, &skipped), "not_tested", true),
        (
            "ignored",
            cs(&format!("{tag}{ignored}"), &skipped),
            "inconclusive",
            true,
        ),
        (
            "ignored, and left out",
            cs(&format!("{tag}{ignored}"), no_first),
            "inconclusive",
            true,
        ),
        // Another row is none of its business.
        (
            "second skipped",
            cs(&first, &[all[0], "!Refunds(5,3,2)", all[2]]),
            "verified",
            false,
        ),
        (
            "second missing",
            cs(&first, &[all[0], all[2]]),
            "verified",
            false,
        ),
        // Results that do not name the rows.
        ("one result", cs(&first, &["Refunds"]), "verified", false),
        // Which was skipped is not known: a remark.
        (
            "numbers",
            cs(
                &first,
                &[
                    "Refunds(Int32)[1]",
                    "!Refunds(Int32)[2]",
                    "Refunds(Int32)[3]",
                ],
            ),
            "verified",
            true,
        ),
        // Where the tag stands for the whole test alone.
        (
            "above the method",
            cs(&format!("{rows}{tag}"), no_first),
            "verified",
            false,
        ),
        (
            "above another attribute",
            cs(&format!("{tag}  [Category(\"a\")]\n{rows}"), no_first),
            "verified",
            false,
        ),
        (
            "above `[Test, TestCase(…)]`",
            cs(&first.replacen("[TestCase", "[Test, TestCase", 1), no_first),
            "verified",
            false,
        ),
        // A row on which it stands for sure.
        (
            "behind the first row",
            cs(&rows.replacen("]\n", "] // @req(PAY-02)\n", 1), no_first),
            "not_tested",
            false,
        ),
        (
            "on the first two",
            cs(
                &first.replacen("  [TestCase(5, 3", &format!("{tag}  [TestCase(5, 3"), 1),
                &[all[0], all[2]],
            ),
            "not_tested",
            false,
        ),
    ];
    for (row, test, ran) in [
        ("InlineData", "Theory", &labels[..]),
        ("DataRow", "TestMethod", no_first),
        ("TestCase", "Test", no_first),
    ] {
        let [first, below, behind] = forms(row, test);
        cases.push((row, cs(&first, ran), "not_tested", true));
        cases.push((row, cs(&below, ran), "verified", false));
        cases.push((row, cs(&behind, ran), "verified", false));
    }
    each_first_row(cases);
}

// The same of `#[test_case]`, where a `#[test]` above the rows does not
// compile. A tag above `#[rstest]` or `@ParameterizedTest` is about the test,
// and so is one above `@CsvSource`, which gives all rows.
// @req(CP-78)
#[test]
fn a_tag_above_the_first_row_in_rust_and_java() {
    let tag = "// @req(PAY-02)\n";
    let named = "#[test_case(5, 5, 0; \"full\")]\n#[test_case(5, 3, 2; \"part\")]\n#[test_case(5, 1, 4; \"most\")]\n";
    let plain = "#[test_case(5, 5, 0)]\n#[test_case(5, 3, 2)]\n";
    let ignore = "#[test_case(5, 5 => ignore 0; \"full\")]\n#[test_case(5, 3 => 2; \"part\")]\n";
    let rstest = "#[rstest]\n#[case(5, 5, 0)]\n#[case(5, 3, 2)]\n";
    let rs = table_in_rust;
    let on = |rows: &str| format!("{tag}{rows}");
    let full = "refunds::full ... ok";
    let part = "refunds::part ... ok";
    let most = "refunds::most ... ok";
    let numbered = "refunds::test_case_2_5_3_2_expects ... ok";
    let skipped = "refunds::full ... ignored";
    let java = |first: &str, second: &str| {
        let test = format!(
            "package pay;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nimport org.junit.jupiter.params.*;\nimport org.junit.jupiter.params.provider.*;\nclass PayTest {{\n  // @req(PAY-02)\n  {first}\n  {second}\n  void refunds(int a, int b, int w) {{ assertEquals(w, Pay.refund(a, b)); }}\n}}\n"
        );
        let xml = "<?xml version=\"1.0\"?><testsuite name=\"pay.PayTest\" tests=\"1\" failures=\"0\" errors=\"0\" skipped=\"0\"><testcase name=\"refunds(int, int, int)[2] 5, 3, 2\" classname=\"pay.PayTest\"/></testsuite>\n";
        let config = TOML.replace(
            "\"cat saved.txt\"",
            "\"cp saved.xml report.xml\"\nresults = [\"report.xml\"]",
        );
        let main =
            "package pay;\nclass Pay { static int refund(int a, int b) { return a - b; } }\n";
        vec![
            ("src/main/java/pay/Pay.java", main.into()),
            ("src/test/java/pay/PayTest.java", test),
            ("saved.xml", xml.into()),
            ("codeproof.toml", config),
        ]
    };
    let csv = "@CsvSource({\n    \"5, 5, 0\",\n    \"5, 3, 2\",\n  })";
    each_first_row(vec![
        (
            "all ran",
            rs(&on(named), &[full, part, most]),
            "verified",
            false,
        ),
        ("missing", rs(&on(named), &[part, most]), "not_tested", true),
        (
            "skipped",
            rs(&on(named), &[skipped, part, most]),
            "not_tested",
            true,
        ),
        (
            "second missing",
            rs(&on(named), &[full, most]),
            "verified",
            false,
        ),
        ("by number", rs(&on(plain), &[numbered]), "not_tested", true),
        (
            "ignored",
            rs(&on(ignore), &[skipped, part]),
            "inconclusive",
            true,
        ),
        (
            "`#[test]` below",
            rs(&format!("{tag}{named}#[test]\n"), &[part, most]),
            "not_tested",
            true,
        ),
        // About the whole test.
        (
            "above the function",
            rs(&format!("{named}{tag}"), &[part, most]),
            "verified",
            false,
        ),
        (
            "above `#[rstest]`",
            rs(&on(rstest), &["refunds::case_2 ... ok"]),
            "verified",
            false,
        ),
        (
            "above `@CsvSource`",
            java(csv, "@ParameterizedTest"),
            "verified",
            false,
        ),
        (
            "above `@ParameterizedTest`",
            java("@ParameterizedTest", csv),
            "verified",
            false,
        ),
    ]);
}

// A table that is empty and frozen, or empty but for a comment, is empty.
// @req(CP-78)
#[test]
fn a_loop_over_an_empty_table_checks_nothing_however_that_is_written() {
    let over = |table: &str, want| {
        let top = format!("CASES = {table}\n");
        let body = "CASES.each { |a, b, want| assert_equal want, Pay.refund(a, b) }";
        ruby(&top, body, want)
    };
    let fixed = |table: &str, want| {
        let class = "";
        let method = format!("  static readonly {table};\n  // @req(PAY-02)\n  [Fact]\n");
        let body = "foreach (var c in Cases) { Assert.Equal(c, P.Refund(5, 3)); }";
        csharp("Xunit", class, &method, body, want)
    };
    each(&[
        over("[]", NOTHING),
        over("[].freeze", NOTHING),
        over("[\n  # none yet\n].freeze", NOTHING),
        over("[[5, 3, 2]].freeze", "verified"),
        fixed("int[] Cases = {}", NOTHING),
        fixed("int[] Cases = new int[] { }", NOTHING),
        fixed("List<int> Cases = new()", NOTHING),
        fixed("int[] Cases = { 2 }", "verified"),
    ]);
}

// The text of CP004 said that two calls compared with each other are reported.
// @req(CP-78)
#[test]
fn only_a_value_that_calls_nothing_is_compared_with_itself() {
    let one = |body: &str, want| {
        vitest(
            "// @req(PAY-02)\n",
            &format!("test('refund', () => {{ {body} }});"),
            want,
        )
    };
    each(&[
        one("expect(refund(5, 3)).toBe(refund(5, 3));", "verified"),
        one(
            "const x = refund(5, 3); expect(x).toBe(x);",
            "failed assertionless_test tautological_assertion",
        ),
    ]);
    let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["rules", "CP004"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&o.stdout);
    assert!(!text.contains("even when the expression has side effects"));
}

/// What is read of the files that `make` writes for `n` and for `4n`, counted
/// in steps and not in time: at most `most` times as much.
#[cfg(debug_assertions)]
fn grows(what: &str, n: usize, most: u64, tagged: bool, make: impl Fn(usize) -> Files) {
    static COUNTING: Mutex<()> = Mutex::new(());
    let _alone = COUNTING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let [small, large] = [n, 4 * n].map(|n| {
        let repo = tempfile::tempdir().unwrap();
        write(repo.path(), &make(n));
        let before = codeproof::walk::work();
        let tests = if tagged {
            write(repo.path(), &vec![("codeproof.toml", TOML.to_string())]);
            let mut options = VerifyOptions::for_path(repo.path().into());
            options.run_tests = false;
            options.use_cache = false;
            options.write_artifact = false;
            verify_project(&options).unwrap().test_cases_found
        } else {
            scan_only(repo.path(), None).unwrap().tests.len()
        };
        assert!(tests > 0, "{what}");
        codeproof::walk::work() - before
    });
    eprintln!("{what}: {small} steps for {n}, {large} for {}", 4 * n);
    assert!(small > n as u64, "{what}: not counted: {small}");
    assert!(
        large < small * most,
        "{what}: {small} steps for {n}, but {large} for {}",
        4 * n
    );
}

#[cfg(debug_assertions)]
fn all(n: usize, line: impl Fn(usize) -> String) -> String {
    (0..n).map(line).collect()
}

// Each tag on a nested subtest had all that is in it judged again, and each
// check in it asked for all that is around it: tags times depth squared.
// @req(CP-78)
#[cfg(debug_assertions)]
#[test]
fn tags_on_nested_subtests_cost_what_is_in_them() {
    let nested = |depth: usize, check: &str, tag: &dyn Fn(usize) -> bool| -> Files {
        let open = all(depth, |i| {
            let tag = if tag(i) { "// @req(PAY-02)\n" } else { "" };
            format!("{tag}await t.test('s{i}', async (t) => {{\n")
        });
        let test = format!(
            "import test from 'node:test';\nimport assert from 'node:assert/strict';\nimport {{ refund }} from '../src/pay.js';\ntest('refunds', async (t) => {{\n{open}{check};\n{}}});\n",
            "});\n".repeat(depth)
        );
        vec![
            (
                "src/pay.js",
                "export function refund(a, b) { return a - b; }\n".into(),
            ),
            ("test/pay.test.js", test),
        ]
    };
    let check = "assert.equal(refund(5, 3), 2)";
    grows("depth under one tag", 25, 6, true, |n| {
        nested(n, check, &|i| i == 0)
    });
    grows("tags at one depth", 25, 6, true, |n| {
        nested(100, check, &|i| i < n)
    });
    // Each tag asks which branches are around the call.
    grows("branches around a row's function", 25, 6, true, |n| {
        let rows = all(n, |i| {
            format!(
                "// @req(PAY-02)\n{{ name: 'r{i}', run: () => assert.equal(refund(5, 3), 2) }},\n"
            )
        });
        let ifs = all(n, |i| format!("if (c.x{i}) look({i}); "));
        node(
            &rows,
            &format!("for (const c of cases) await t.test(c.name, () => {{ {ifs} c.run(); }});"),
            "",
        )
        .1
    });
    grows("tags without a check", 25, 6, true, |n| {
        nested(100, "refund(5, 3)", &|i| i < n)
    });
}

// What is changed by whom is read once for a test, not for each value.
// @req(CP-78)
#[cfg(debug_assertions)]
#[test]
fn who_changes_a_value_is_read_once() {
    let one = |(_, files, _): Case| files;
    grows("Go counters", 100, 6, false, |n| {
        let body = all(n, |i| {
            format!("n{i} := 0\nfor range Items(3) {{ n{i}++ }}\nif n{i} != 3 {{ t.Fatal() }}\n")
        });
        one(go(&body, ""))
    });
    grows("Go lists that are handed over", 100, 6, false, |n| {
        let body = all(n, |i| {
            format!("a{i} := []int{{0}}\nFill(a{i})\nif a{i}[0] != 1 {{ t.Fatal() }}\n")
        });
        one(go(&body, ""))
    });
    grows("Go branches after many locals", 100, 6, false, |n| {
        let body = all(n, |i| {
            format!("a{i} := {i}\nif Refund({i}, 1) == 3 {{ a{i} = 1 }} else {{ a{i} = 2 }}\n")
        });
        one(go(&format!("{body}if a0 != 2 {{ t.Fatal() }}"), ""))
    });
    grows("Rust counters", 100, 6, false, |n| {
        let body = all(n, |i| {
            format!("let mut n{i} = 0; for _ in items(3) {{ n{i} += 1; }} assert_eq!(n{i}, 3);\n")
        });
        one(rust(&body, ""))
    });
    grows("a chain of calls", 100, 6, false, |n| {
        let chain = ".trim()".repeat(n);
        let maps = ".map((x) => x)".repeat(n);
        let body = format!(
            "expect(' 2 '{chain}).toBe('2'); expect([1]{maps}).toEqual([1]); expect(items(3){maps}.length).toBe(3);"
        );
        one(vitest("", &format!("test('r', () => {{ {body} }});"), ""))
    });
    grows("TypeScript counters", 100, 6, false, |n| {
        let body = all(n, |i| {
            format!("let n{i} = 0; for (const _ of items(3)) n{i}++; expect(n{i}).toBe(3);\n")
        });
        one(vitest("", &format!("test('r', () => {{ {body} }});"), ""))
    });
}
