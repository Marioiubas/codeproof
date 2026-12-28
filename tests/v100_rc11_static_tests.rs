//! 1.0.0-rc.11: what the static part of the 1.0.0-rc.10 audit found (CP-78).
//!
//! Each test holds a table: the text of a test, and what the report says of
//! it. The valid ones are in the same table, for each rule those that it comes
//! closest to.

use Want::{Is, Noted, Quiet};
use serde_json::Value;
use std::fmt::Write as _;
use std::io::Write as _;
use std::process::Command;
use std::time::{Duration, Instant};

/// What the report says of a test.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    /// Neither a finding nor the note.
    Quiet,
    /// No finding; its requirement says that only stand-ins were asserted.
    Noted,
    /// This finding, and none of another kind but [`BESIDES`].
    Is(&'static str),
}

/// What is found of a test besides, where nothing of it counts.
const BESIDES: &[&str] = &["assertionless_test", "ignored_production_return"];
const HIDDEN: Want = Is("critical_behavior_hidden_behind_mocks");
const EMPTY: Want = Is("assertionless_test");
const ALWAYS: Want = Is("tautological_assertion");

struct Repo(tempfile::TempDir);

impl Repo {
    fn new(files: &[(&str, &str)]) -> Self {
        let repo = Self(tempfile::tempdir().unwrap());
        for (path, text) in files {
            repo.write(path, text);
        }
        repo
    }

    fn write(&self, path: &str, text: &str) {
        let p = self.0.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn run(&self, args: &[&str]) -> Value {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(args)
            .args(["--format", "json"])
            .current_dir(self.0.path())
            .output()
            .unwrap();
        let (out, err) = (
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr),
        );
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}\n{err}"))
    }

    fn scan(&self, path: &str) -> Value {
        self.run(&["scan", path, "--no-cache"])
    }
}

/// The findings of a report, by their file.
fn found<'r>(report: &'r Value, file: &str) -> Vec<&'r str> {
    let all = report["findings"].as_array().unwrap().iter();
    let mut all: Vec<&str> = all
        .filter(|f| f["file"] == file)
        .map(|f| f["kind"].as_str().unwrap())
        .collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// Puts each case in a file of its own beside `files` and holds the report to
/// what the table says of it. `path` has the name of the case for `{}`.
fn judge(files: &[(&str, &str)], path: &str, head: &str, cases: &[(&str, Want, &str)]) {
    let repo = Repo::new(files);
    let mut config = String::from("[project]\nname = \"t\"\n");
    let at = |name: &str| path.replace("{}", name);
    for (name, _, text) in cases {
        repo.write(&at(name), &format!("{head}{text}"));
        let _ = writeln!(
            config,
            "[[requirements]]\nid = \"{name}\"\ntitle = \"t\"\ntests = [\"{}\"]",
            at(name)
        );
    }
    repo.write("codeproof.toml", &config);
    let report = repo.run(&["verify", ".", "--skip-tests", "--no-artifact", "--no-cache"]);
    let mut wrong = Vec::new();
    for (name, want, _) in cases {
        let all = report["requirements"].as_array().unwrap().iter();
        let of = all.clone().find(|r| r["id"] == *name).unwrap();
        assert_ne!(of["matched_tests"].as_array().unwrap().len(), 0, "{name}");
        let said = of["limitations"].as_array().unwrap().iter();
        let says = |what: &str| said.clone().any(|l| l.as_str().unwrap().contains(what));
        let noted = says("only what its own stand-in gives back");
        let got = found(&report, &at(name));
        let is = match want {
            Quiet => got.is_empty() && !noted,
            Noted => got.is_empty() && noted,
            Is(kind) => got.contains(kind) && got.iter().all(|k| k == kind || BESIDES.contains(k)),
        };
        if !is {
            wrong.push(format!("{name}: {want:?}, but {got:?}, noted: {noted}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

const SHOP: &[(&str, &str)] = &[
    ("shop/__init__.py", ""),
    (
        "shop/models.py",
        "from dataclasses import dataclass\n\n\n@dataclass\nclass Order:\n    id: int\n    total: int\n",
    ),
    (
        "shop/service.py",
        "class Service:\n    def __init__(self, repo):\n        self.repo = repo\n\n    def find(self, id):\n        return self.repo.get(id)\n",
    ),
];

const PY: &str = "import unittest\nfrom unittest.mock import Mock, patch\n\nimport pytest\nfrom shop import service\nfrom shop.models import Order\nfrom shop.service import Service\n\n\n";

// A test of nothing but its own stand-in went by without a word as soon as a
// fixture or a set-up made the stand-in, or the object it gives back: each
// parameter and all of `self` was taken for code of the project.
// @req(CP-78)
#[test]
fn what_a_set_up_made_is_no_code_in_python() {
    const ORDER: &str = "@pytest.fixture\ndef order():\n    return Order(1, 50)\n\n\n";
    const REPO: &str = "@pytest.fixture\ndef repo():\n    r = Mock()\n    r.get.return_value = Order(1, 50)\n    return r\n\n\n";
    const TEST: &str = "def test_x(order):\n    repo = Mock()\n    repo.get.return_value = order\n";
    const CASE: &str = "class T(unittest.TestCase):\n    def setUp(self):\n        self.order = Order(1, 50)\n        self.repo = Mock()\n        self.repo.get.return_value = self.order\n";
    let with = |parts: &[&str]| parts.concat();
    let cases = [
        // As before: all of it in the test.
        (
            "in_test",
            Noted,
            with(&[
                "def test_x():\n    order = Order(1, 50)\n    repo = Mock()\n    repo.get.return_value = order\n    assert repo.get(1) == order\n",
            ]),
        ),
        (
            "compared",
            Noted,
            with(&[ORDER, TEST, "    assert repo.get(1) == order\n"]),
        ),
        (
            "the_same",
            Noted,
            with(&[ORDER, TEST, "    assert repo.get(1) is order\n"]),
        ),
        (
            "its_member",
            Noted,
            with(&[ORDER, TEST, "    assert repo.get(1).total == order.total\n"]),
        ),
        (
            "both_given",
            Noted,
            with(&[
                REPO,
                "def test_x(repo):\n    assert repo.get(1).total == 50\n",
            ]),
        ),
        (
            "handed_over",
            Noted,
            with(&[
                &REPO.replace("return r", "yield r\n    Service(r).find(1)"),
                "def test_x(repo):\n    assert repo.get(1).total == 50\n",
            ]),
        ),
        (
            "fixture_of_a_fixture",
            Noted,
            with(&[
                ORDER,
                &REPO
                    .replace("repo()", "repo(order)")
                    .replace("Order(1, 50)", "order"),
                "def test_x(repo, order):\n    assert repo.get(1) == order\n",
            ]),
        ),
        (
            "set_up",
            Noted,
            with(&[
                CASE,
                "\n    def test_x(self):\n        self.assertEqual(self.repo.get(1), self.order)\n",
            ]),
        ),
        (
            "set_up_method",
            Noted,
            with(&[
                "class TestX:\n    def setup_method(self):\n        self.repo = Mock()\n        self.repo.get.return_value = Order(1, 50)\n\n    def test_x(self):\n        assert self.repo.get(1).total == 50\n",
            ]),
        ),
        (
            "set_up_class",
            Noted,
            with(&[
                "class T(unittest.TestCase):\n    @classmethod\n    def setUpClass(cls):\n        cls.repo = Mock()\n        cls.repo.get.return_value = Order(1, 50)\n\n    def test_x(self):\n        self.assertEqual(self.repo.get(1).total, 50)\n",
            ]),
        ),
        (
            "class_body",
            HIDDEN,
            with(&[
                "class TestX:\n    repo = Mock()\n    repo.get.return_value = Order(1, 50)\n\n    def test_x(self):\n        assert self.repo.get(1).total == 50\n",
            ]),
        ),
        (
            "set_up_above",
            Quiet,
            with(&[
                CASE,
                "\n\nclass TestSub(T):\n    def setUp(self):\n        super().setUp()\n        self.id = 1\n\n    def test_x(self):\n        repo = Mock()\n        repo.get.return_value = self.order\n        self.assertEqual(repo.get(self.id), self.order)\n",
            ]),
        ),
        // A number is known to be the test's own: as before.
        (
            "number",
            HIDDEN,
            with(&[ORDER, TEST, "    assert repo.get(1).total == 50\n"]),
        ),
        // The code ran between the stand-in and the assertion.
        (
            "service",
            Quiet,
            with(&[ORDER, TEST, "    assert Service(repo).find(1) == order\n"]),
        ),
        (
            "service_given",
            Quiet,
            with(&[
                ORDER,
                REPO,
                "@pytest.fixture\ndef svc(repo):\n    return Service(repo)\n\n\ndef test_x(svc, repo):\n    assert svc.find(1) == repo.get(1)\n",
            ]),
        ),
        (
            "service_of_set_up",
            Quiet,
            with(&[
                CASE,
                "        self.svc = Service(self.repo)\n\n    def test_x(self):\n        self.assertEqual(self.svc.find(1), self.order)\n",
            ]),
        ),
        (
            "patched",
            Quiet,
            with(&[
                ORDER,
                "def test_x(order):\n    repo = Mock()\n    with patch.object(service, \"Service\", wraps=Service) as made:\n        repo.get.return_value = order\n        assert Service(repo).find(1) == order\n        assert made\n",
            ]),
        ),
        (
            "result_given",
            Quiet,
            with(&[
                "@pytest.fixture\ndef found():\n    r = Mock()\n    r.get.return_value = Order(1, 50)\n    return Service(r).find(1)\n\n\ndef test_x(found):\n    assert found.total == 50\n",
            ]),
        ),
        (
            "fixture_ran_the_code",
            Quiet,
            with(&[
                "@pytest.fixture\ndef repo():\n    r = Mock()\n    Service(r).find(1)\n    return r\n\n\ndef test_x(repo):\n    repo.get.assert_called_once_with(1)\n",
            ]),
        ),
        (
            "set_up_ran_the_code",
            Quiet,
            with(&[
                "class T(unittest.TestCase):\n    def setUp(self):\n        self.repo = Mock()\n        Service(self.repo).find(1)\n\n    def test_x(self):\n        self.repo.get.assert_called_once_with(1)\n",
            ]),
        ),
        // Without a definition here it is not known what a parameter is.
        (
            "of_who_knows_where",
            Quiet,
            with(&[
                "def test_x(basket):\n    repo = Mock()\n    repo.get.return_value = basket\n    assert repo.get(1) == basket\n",
            ]),
        ),
    ];
    let cases: Vec<_> = cases.iter().map(|(n, w, t)| (*n, *w, t.as_str())).collect();
    judge(SHOP, "tests/test_{}.py", PY, &cases);
}

// A fixture of a `conftest.py` was not read with the tests it is for.
// @req(CP-78)
#[test]
fn a_fixture_of_a_conftest_is_what_it_says() {
    let conftest = (
        "tests/conftest.py",
        "import pytest\nfrom unittest.mock import Mock\nfrom shop.models import Order\nfrom shop.service import Service\n\n\n@pytest.fixture\ndef order():\n    return Order(1, 50)\n\n\n@pytest.fixture\ndef repo():\n    r = Mock()\n    r.get.return_value = Order(1, 50)\n    return r\n\n\n@pytest.fixture\ndef svc(repo):\n    return Service(repo)\n\n\n@pytest.fixture\ndef used(repo):\n    Service(repo).find(1)\n    return repo\n",
    );
    let files = [SHOP, &[conftest]].concat();
    judge(
        &files,
        "tests/test_{}.py",
        PY,
        &[
            (
                "order",
                Noted,
                "def test_x(order):\n    repo = Mock()\n    repo.get.return_value = order\n    assert repo.get(1) == order\n",
            ),
            (
                "repo",
                Noted,
                "def test_x(repo):\n    assert repo.get(1).total == 50\n",
            ),
            (
                "svc",
                Quiet,
                "def test_x(svc):\n    assert svc.find(1).total == 50\n",
            ),
            (
                "both",
                Quiet,
                "def test_x(repo, svc):\n    assert svc.find(1) == repo.get(1)\n",
            ),
            (
                "used",
                Quiet,
                "def test_x(used):\n    used.get.assert_called_once_with(1)\n",
            ),
            (
                "used_repo",
                Quiet,
                "def test_x(used, repo):\n    repo.get.assert_called_once_with(1)\n",
            ),
        ],
    );
}

const TS: &[(&str, &str)] = &[
    ("package.json", "{\"devDependencies\":{\"vitest\":\"1\"}}"),
    (
        "src/order.ts",
        "export class Order {\n  constructor(public id: number, public total: number) {}\n}\n",
    ),
    (
        "src/api.ts",
        "export function fetchOrder(id: number): any { throw new Error('offline'); }\n",
    ),
    (
        "src/service.ts",
        "import { fetchOrder } from './api';\nexport class Service {\n  constructor(private repo: any) {}\n  find(id: number) { return this.repo.get(id); }\n}\nexport function load(id: number) { return fetchOrder(id); }\n",
    ),
];

// The same in JavaScript, where a `beforeEach` makes both the stub and the
// object that it gives back: to call the constructor there was to run the code.
// @req(CP-78)
#[test]
fn what_a_hook_made_is_no_code_in_javascript() {
    let head = "import { it, expect, vi, beforeEach } from 'vitest';\nimport { Order } from '../src/order';\nimport * as api from '../src/api';\nimport { Service, load } from '../src/service';\n\nlet repo: any;\nlet order: any;\nlet svc: any;\n";
    const BOTH: &str = "beforeEach(() => {\n  order = new Order(1, 50);\n  repo = { get: vi.fn().mockReturnValue(order) };\n});\n";
    let of = |set_up: &str, test: &str| format!("{set_up}it('x', () => {{\n{test}}});\n");
    let cases = [
        (
            "member",
            Noted,
            of(BOTH, "  expect(repo.get(1).total).toBe(50);\n"),
        ),
        (
            "whole",
            Noted,
            of(BOTH, "  expect(repo.get(1)).toEqual(order);\n"),
        ),
        (
            "spied",
            Noted,
            of(
                "beforeEach(() => { vi.spyOn(api, 'fetchOrder').mockReturnValue(new Order(1, 50)); });\n",
                "  expect(api.fetchOrder(1).total).toBe(50);\n",
            ),
        ),
        (
            "number",
            HIDDEN,
            of(
                "beforeEach(() => { repo = { get: vi.fn().mockReturnValue(50) }; });\n",
                "  expect(repo.get(1)).toBe(50);\n",
            ),
        ),
        (
            "service",
            Quiet,
            of(BOTH, "  expect(new Service(repo).find(1)).toBe(order);\n"),
        ),
        (
            "service_of_hook",
            Quiet,
            of(
                &BOTH.replace("});\n", "  svc = new Service(repo);\n});\n"),
                "  expect(svc.find(1)).toBe(order);\n",
            ),
        ),
        (
            "loaded",
            Quiet,
            of(
                "beforeEach(() => { vi.spyOn(api, 'fetchOrder').mockReturnValue(new Order(1, 50)); });\n",
                "  expect(load(1).total).toBe(50);\n",
            ),
        ),
        (
            "hook_ran_the_code",
            Quiet,
            of(
                &BOTH.replace("});\n", "  new Service(repo).find(1);\n});\n"),
                "  expect(repo.get).toHaveBeenCalledWith(1);\n",
            ),
        ),
    ];
    let cases: Vec<_> = cases.iter().map(|(n, w, t)| (*n, *w, t.as_str())).collect();
    judge(TS, "tests/{}.test.ts", head, &cases);
}

// What a file nests was dropped one call within the other, and a thread that
// runs out of stack takes the whole run with it: this is twice what did it.
// @req(CP-78)
#[test]
fn no_nesting_ends_the_run() {
    let nests = |n: usize, open: &str, close: &str| {
        let line = format!("    x = {}x{}\n", open.repeat(14), close.repeat(14));
        format!(
            "from unittest.mock import Mock\nfrom shop.models import Box\n\n\ndef test_x():\n    m = Mock()\n    x = 1\n{}    m.get.return_value = x\n    assert m.get() == x\n",
            line.repeat(n)
        )
    };
    let repo = Repo::new(&[
        (
            "shop/models.py",
            "class Box:\n    def __init__(self, of):\n        self.of = of\n",
        ),
        ("tests/test_lists.py", &nests(10_000, "[", "]")),
        ("tests/test_tuples.py", &nests(10_000, "(", ",)")),
        ("tests/test_dicts.py", &nests(10_000, "{1: ", "}")),
        ("tests/test_objects.py", &nests(10_000, "Box(", ")")),
    ]);
    // The report is there, and says of these files what it can.
    assert_eq!(repo.scan(".")["test_cases_found"], 4);
    // Few enough are still read.
    let repo = Repo::new(&[("tests/test_few.py", &nests(1, "[", "]"))]);
    let report = repo.scan(".");
    assert_eq!(
        found(&report, "tests/test_few.py"),
        ["critical_behavior_hidden_behind_mocks"]
    );
}

// Two functions that ask each other followed `vi.fn(vi.fn(…))` down to the end
// of the stack, and what is asked again at each level took minutes. A file
// that takes too much is not analysed, and says so: it is never clean.
// @req(CP-78)
#[test]
fn a_file_that_takes_too_much_work_is_never_clean() {
    let nest =
        |n: usize, open: &str, close: &str| format!("{}x{}", open.repeat(n), close.repeat(n));
    let js = |of: &str| {
        format!(
            "import {{ vi }} from 'vitest';\ntest('x', () => {{ const m = {of}; expect(m()).toBe(1); }});\n"
        )
    };
    let py = |of: &str| {
        format!(
            "from unittest.mock import Mock\n\n\ndef test_x(x):\n    m = {of}\n    assert m.get() == 1\n"
        )
    };
    let n = 12_000;
    let files = [
        ("tests/a.test.js", js(&nest(n, "vi.fn(", ")"))),
        (
            "tests/b.test.js",
            js(&nest(n / 4, "vi.fn().mockReturnValue(", ")")),
        ),
        ("tests/c.test.js", js(&nest(3 * n, "f(", ")"))),
        ("tests/test_d.py", py(&nest(n, "Mock(get=", ")"))),
        ("tests/test_e.py", py(&nest(n, "(lambda: ", ")()"))),
        ("tests/test_f.py", py(&nest(n / 4, "(m := ", ")"))),
    ];
    for (path, text) in &files {
        let config = format!(
            "[project]\nname = \"t\"\n[[requirements]]\nid = \"R-1\"\ntitle = \"t\"\ntests = [\"{path}\"]\n"
        );
        let repo = Repo::new(&[(path, text), ("codeproof.toml", &config)]);
        let start = Instant::now();
        let report = repo.run(&["verify", ".", "--skip-tests", "--no-artifact", "--no-cache"]);
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "{path}: {:?}",
            start.elapsed()
        );
        // It is read to its end, or it is named and what it shows is open.
        let scan = repo.scan(".");
        let unread = scan["unanalyzed"].as_array().unwrap().len();
        let read = scan["test_cases_found"].as_u64().unwrap();
        assert_eq!(read + unread as u64, 1, "{path}: {scan}");
        let open =
            report["verdict"] == "inconclusive" && report.to_string().contains("too much work");
        assert_eq!(open, unread == 1, "{path}: {report}");
    }

    // Nor does one that others import: what it exports is read for them.
    let export = format!(
        "export const m = {};\n",
        nest(n / 4, "vi.fn().mockReturnValue(", ")")
    );
    let repo = Repo::new(&[
        ("tests/helper.js", &export),
        (
            "tests/x.test.js",
            "import { m } from './helper';\ntest('x', () => { expect(m()).toBe(1); });\n",
        ),
    ]);
    let start = Instant::now();
    let scan = repo.scan(".");
    assert!(start.elapsed() < Duration::from_secs(120));
    assert_eq!(scan["unanalyzed"].as_array().unwrap().len(), 1, "{scan}");

    // A deadline ends the analysis within a file, too: this one takes seconds.
    let nested = js(&nest(n / 4, "vi.fn().mockReturnValue(", ")"));
    let repo = Repo::new(&[("tests/b.test.js", &nested)]);
    let soon = Instant::now() + Duration::from_millis(200);
    let result = codeproof::deadline::scope(Some(soon), || {
        codeproof::analyzer::analyze_repo(repo.0.path(), &Default::default())
    });
    assert!(codeproof::deadline::is_exceeded(&result.unwrap_err()));
}

// `check_dataflow` of the MCP server gave no findings for such a file, and did
// not say that it had not read it; nor did what is to be done about a report.
// @req(CP-78)
#[test]
fn an_agent_is_told_of_a_file_that_is_not_analysed() {
    let deep = format!(
        "{}x{}",
        "vi.fn().mockReturnValue(".repeat(3_000),
        ")".repeat(3_000)
    );
    let repo = Repo::new(&[
        (
            "tests/a.test.js",
            &format!("test('x', () => {{ const m = {deep}; expect(m()).toBe(1); }});\n"),
        ),
        (
            "tests/b.test.js",
            "test('x', () => { expect(f(2)).toBe(1); });\n",
        ),
        ("codeproof.toml", "[project]\nname = \"t\"\n"),
    ]);
    let call = |id: usize, tool: &str, arguments: Value| serde_json::json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": tool, "arguments": arguments}});
    let path = |p: &str| repo.0.path().join(p).to_str().unwrap().to_string();
    let calls = [
        call(
            1,
            "check_dataflow",
            serde_json::json!({"path": path("tests/a.test.js")}),
        ),
        call(
            2,
            "check_dataflow",
            serde_json::json!({"path": path("tests/b.test.js")}),
        ),
        call(
            3,
            "discover_requirements",
            serde_json::json!({"path": path("")}),
        ),
        call(4, "suggest_fixes", serde_json::json!({"path": path("")})),
    ];
    let mut server = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .arg("mcp")
        .current_dir(repo.0.path())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = server.stdin.take().unwrap();
    for c in &calls {
        writeln!(input, "{c}").unwrap();
    }
    drop(input);
    let out = String::from_utf8(server.wait_with_output().unwrap().stdout).unwrap();
    let said: Vec<&str> = out.lines().collect();
    assert_eq!(said.len(), calls.len(), "{out}");
    for (i, told) in [(0, true), (1, false), (2, true), (3, true)] {
        assert_eq!(said[i].contains("too much work"), told, "{}", said[i]);
    }
}

const JS: &[(&str, &str)] = &[(
    "src/pay.js",
    "exports.pay = async (n) => { throw new Error('broken'); };\nexports.half = (n) => n / 2;\n",
)];

// `expect(async () => …).not.toThrow()` passes whatever the function does: it
// gives a promise that is rejected, and nothing waits for it.
// @req(CP-78)
#[test]
fn an_async_function_throws_nothing() {
    let head =
        "const { pay, half } = require('../src/pay');\nconst assert = require('node:assert');\n\n";
    let sync = |body: &str| format!("test('x', () => {{\n  {body}\n}});\n");
    let waits = |body: &str| format!("test('x', async () => {{\n  {body}\n}});\n");
    let cases = [
        (
            "arrow",
            ALWAYS,
            sync("expect(async () => { await pay(1); }).not.toThrow();"),
        ),
        (
            "function",
            ALWAYS,
            sync("expect(async function () { await pay(1); }).not.toThrow('broken');"),
        ),
        (
            "awaited",
            ALWAYS,
            waits("await expect(async () => pay(1)).not.toThrowError();"),
        ),
        (
            "chai",
            ALWAYS,
            sync("expect(async () => pay(1)).to.not.throw();"),
        ),
        (
            "node",
            ALWAYS,
            sync("assert.doesNotThrow(async () => pay(1));"),
        ),
        ("sync", Quiet, sync("expect(() => half(1)).not.toThrow();")),
        (
            "resolves",
            Quiet,
            waits("await expect(pay(1)).resolves.not.toThrow();"),
        ),
        (
            "rejects",
            Quiet,
            waits("await expect(async () => pay(1)).rejects.toThrow('broken');"),
        ),
        ("throws", Quiet, sync("expect(() => half()).toThrow();")),
        (
            "anything",
            Is("weak_oracle"),
            sync("expect(half(4)).toEqual(expect.anything());"),
        ),
        (
            "anything_within",
            Quiet,
            sync("expect({ id: 1, of: half(4) }).toEqual({ id: expect.anything(), of: 2 });"),
        ),
    ];
    let cases: Vec<_> = cases.iter().map(|(n, w, t)| (*n, *w, t.as_str())).collect();
    judge(JS, "tests/{}.test.js", head, &cases);

    // One of the project may wait for the promise.
    const TEST: &str =
        "test('x', () => {\n  expect(async () => { await pay(1); }).not.toThrow();\n});\n";
    let cases = [
        ("imports_bun", "import { expect, test } from 'bun:test';\n"),
        ("own", "import { expect } from './expect';\n"),
        ("fixture", "import { test, expect } from '../fixtures';\n"),
        (
            "declared",
            "const expect = (f) => ({ not: { toThrow: () => f() } });\n",
        ),
    ];
    let cases: Vec<_> = cases
        .iter()
        .map(|(n, from)| (*n, Quiet, format!("{from}{TEST}")))
        .collect();
    let mut cases: Vec<_> = cases.iter().map(|(n, w, t)| (*n, *w, t.as_str())).collect();
    let vitest = format!("import {{ expect, test }} from 'vitest';\n{TEST}");
    cases.push(("vitest", ALWAYS, &vitest));
    judge(
        JS,
        "tests/{}.test.js",
        "import { pay } from '../src/pay';\n",
        &cases,
    );
}

// Bun's `expect` waits for the promise of an `async` function, and which runs
// the tests is not said in the file.
// @req(CP-78)
#[test]
fn an_async_function_is_waited_for_by_bun() {
    const TEST: &str =
        "test('x', () => {\n  expect(async () => { await pay(1); }).not.toThrow();\n});\n";
    let cases = [
        (
            "jest",
            "package.json",
            "{\"scripts\": {\"test\": \"jest\"}}",
            1,
        ),
        (
            "bundler",
            "package.json",
            "{\"devDependencies\": {\"bundler\": \"1\"}}",
            1,
        ),
        (
            "script",
            "package.json",
            "{\"scripts\": {\"test\": \"bun test\"}}",
            0,
        ),
        ("lock", "bun.lock", "{}", 0),
        ("old_lock", "bun.lockb", "", 0),
        ("own_file", "bunfig.toml", "", 0),
        (
            "command",
            "codeproof.toml",
            "[project]\nname = \"t\"\ntest_command = \"bun test\"\n",
            0,
        ),
    ];
    for (name, path, text, wanted) in cases {
        let repo = Repo::new(&[("test/x.test.js", TEST), (path, text)]);
        let report = repo.scan(".");
        let all = found(&report, "test/x.test.js");
        let is = all.contains(&"tautological_assertion");
        assert_eq!(usize::from(is), wanted, "{name}: {all:?}");
    }
}

// A property that the test never calls was credited for its decorator; a
// function that is asserted and not called is true; a skip under another name
// was none.
// @req(CP-78)
#[test]
fn what_never_runs_and_what_is_always_true_in_python() {
    let files = [(
        "shop/pay.py",
        "class Account:\n    def paid(self):\n        return False\n\n    @property\n    def open(self):\n        return True\n\n\ndef half(n):\n    return n / 2\n",
    )];
    let head = "import pytest\nfrom unittest.mock import patch\nfrom hypothesis import given, settings, strategies as st\nfrom shop.pay import Account, half\n\nlater = pytest.mark.skip(reason=\"later\")\nold = None\nif half:\n    old = pytest.mark.skip\nslow = pytest.mark.slow\n\n\n";
    judge(
        &files,
        "tests/test_{}.py",
        head,
        &[
            (
                "inner",
                EMPTY,
                "def test_x():\n    @given(st.integers())\n    def check(n):\n        assert half(n) == n / 2\n",
            ),
            (
                "inner_settings",
                EMPTY,
                "def test_x():\n    @settings(max_examples=5)\n    @given(st.integers())\n    def check(n):\n        assert half(n) == n / 2\n",
            ),
            (
                "inner_called",
                Quiet,
                "def test_x():\n    @given(st.integers())\n    def check(n):\n        assert half(n) == n / 2\n\n    check()\n",
            ),
            (
                "outer",
                Quiet,
                "@given(st.integers())\ndef test_x(n):\n    assert half(n) == n / 2\n",
            ),
            (
                "registered",
                Quiet,
                "def test_x(app):\n    @app.route(\"/\")\n    def check():\n        assert half(4) == 2\n\n    app.get(\"/\")\n",
            ),
            // A limit: whether it is a property is not looked up.
            (
                "method",
                Quiet,
                "def test_x():\n    account = Account()\n    assert account.paid\n",
            ),
            (
                "property",
                Quiet,
                "def test_x():\n    account = Account()\n    assert account.open\n",
            ),
            (
                "function",
                ALWAYS,
                "def test_x():\n    assert (lambda: half(4) == 2)\n",
            ),
            (
                "function_called",
                Quiet,
                "def test_x():\n    assert (lambda: half(4) == 2)()\n",
            ),
            (
                "skipped",
                Is("skipped_test"),
                "@later\ndef test_x():\n    assert half(4) == 2\n",
            ),
            (
                "skipped_module",
                Is("skipped_test"),
                "pytestmark = [slow, later]\n\n\ndef test_x():\n    assert half(4) == 2\n",
            ),
            (
                "perhaps_skipped",
                Quiet,
                "@old\ndef test_x():\n    assert half(4) == 2\n",
            ),
            (
                "named_twice",
                Quiet,
                "twice = pytest.mark.skip(reason=\"x\")\n\n\ndef twice(f):\n    return f\n\n\n@twice\ndef test_x():\n    assert half(4) == 2\n",
            ),
            (
                "part_of_a_value",
                Quiet,
                "part = [pytest.mark.skip(reason=\"x\")][1:] or slow\n\n\n@part\ndef test_x():\n    assert half(4) == 2\n",
            ),
            (
                "only_slow",
                Quiet,
                "@slow\ndef test_x():\n    assert half(4) == 2\n",
            ),
        ],
    );
}

// Only `t` was the object of a tap, tape or node:test test; one that is called
// `st` checked nothing.
// @req(CP-78)
#[test]
fn the_object_of_a_test_has_any_name() {
    let of = |library: &str, name: &str, body: &str| {
        format!("{library}test('x', ({name}) => {{\n  {body}\n}});\n")
    };
    const TAPE: &str = "const test = require('tape');\n";
    const TAP: &str = "const { test } = require('tap');\n";
    const NODE: &str = "const { test } = require('node:test');\n";
    let cases = [
        (
            "tape_st",
            Quiet,
            of(TAPE, "st", "st.equal(half(4), 2); st.end();"),
        ),
        (
            "tape_is",
            Quiet,
            of(TAPE, "is", "is.equal(half(4), 2); is.end();"),
        ),
        (
            "tape_t",
            Quiet,
            of(TAPE, "t", "t.equal(half(4), 2); t.end();"),
        ),
        (
            "tape_within",
            Quiet,
            of(
                TAPE,
                "t",
                "t.test('y', (st) => { st.equal(half(4), 2); st.end(); });",
            ),
        ),
        (
            "tap_tt",
            Quiet,
            of(TAP, "tt", "tt.equal(half(4), 2); tt.end();"),
        ),
        (
            "node_ctx",
            Quiet,
            of(NODE, "tc2", "tc2.assert.equal(half(4), 2);"),
        ),
        ("tape_empty", EMPTY, of(TAPE, "st", "half(4); st.end();")),
        (
            "tape_plan",
            EMPTY,
            of(TAPE, "st", "st.plan(0); half(4); st.comment('done');"),
        ),
        (
            "tape_always",
            ALWAYS,
            of(TAPE, "st", "st.equal(1, 1); st.end();"),
        ),
        // QUnit's is called what the test calls it.
        (
            "qunit",
            Quiet,
            "QUnit.test('x', (a) => {\n  a.expect(1);\n  a.equal(half(4), 2);\n});\n".into(),
        ),
        (
            "qunit_steps",
            Quiet,
            "QUnit.test('x', (a) => {\n  a.step('one');\n  half(4);\n  a.verifySteps(['one']);\n});\n"
                .into(),
        ),
        (
            "tap_snapshot",
            Quiet,
            of(TAP, "tt", "tt.matchSnapshot(half(4), 'n');"),
        ),
        ("tap_type", Quiet, of(TAP, "tt", "tt.type(half(4), 'number');")),
        (
            "tap_props",
            Quiet,
            of(TAP, "tt", "tt.hasProp({ a: half(4) }, 'a');"),
        ),
        // Another object, of a library that gives none.
        ("no_library", EMPTY, of("", "st", "st.equal(half(4), 2);")),
    ];
    let cases: Vec<_> = cases.iter().map(|(n, w, t)| (*n, *w, t.as_str())).collect();
    judge(
        JS,
        "test/{}.js",
        "const { half } = require('../src/pay');\n",
        &cases,
    );
}

// `require('assert').equal(a, b)` was no assertion, for want of a name.
// @req(CP-78)
#[test]
fn a_module_that_is_required_on_the_spot_asserts() {
    let of = |body: &str| {
        format!("const {{ test }} = require('node:test');\ntest('x', () => {{\n  {body}\n}});\n")
    };
    let cases = [
        ("whole", Quiet, of("require('assert')(half(4) === 2);")),
        ("one", Quiet, of("require('assert').equal(half(4), 2);")),
        (
            "strict",
            Quiet,
            of("require(\"node:assert\").strict.deepEqual([half(4)], [2]);"),
        ),
        (
            "strict_module",
            Quiet,
            of("require('node:assert/strict').equal(half(4), 2);"),
        ),
        (
            "chai",
            Quiet,
            of("require('chai').expect(half(4)).to.equal(2);"),
        ),
        ("always", ALWAYS, of("require('assert').equal(1, 1);")),
        ("other", EMPTY, of("require('./assert').equal(half(4), 2);")),
        ("no_check", EMPTY, of("require('assert');\n  half(4);")),
    ];
    let cases: Vec<_> = cases.iter().map(|(n, w, t)| (*n, *w, t.as_str())).collect();
    judge(
        JS,
        "test/{}.js",
        "const { half } = require('../src/pay');\n",
        &cases,
    );
}

// A test that is declared on the module itself was not found at all.
// @req(CP-78)
#[test]
fn a_module_that_runs_tests_declares_them() {
    let kinds = [
        ("tap_t", "const t = require('tap');\n", "t.test"),
        ("tap_import", "import tap from 'tap';\n", "tap.test"),
        ("tape", "const tape = require('tape');\n", "tape"),
        ("tape_test", "const tape = require('tape');\n", "tape.test"),
        (
            "tape_only",
            "const tape = require('tape').default;\n",
            "tape",
        ),
        ("node", "const nt = require('node:test');\n", "nt.test"),
        ("node_it", "import * as nt from 'node:test';\n", "nt.it"),
        (
            "node_as",
            "const { test: check } = require('node:test');\n",
            "check",
        ),
        ("deno", "", "Deno.test"),
    ];
    let mut cases = Vec::new();
    for (name, library, declares) in kinds {
        let of = |body: &str| format!("{library}{declares}('x', (t) => {{\n  {body}\n}});\n");
        cases.push((name.to_string(), Quiet, of("assert.equal(half(4), 2);")));
        cases.push((format!("{name}_empty"), EMPTY, of("half(4);")));
    }
    let std = "import { assertEquals, assertRejects } from 'jsr:@std/assert';\n";
    cases.push((
        "deno_std".into(),
        Quiet,
        format!("{std}Deno.test('x', () => {{ assertEquals(half(4), 2); }});\n"),
    ));
    cases.push((
        "deno_rejects".into(),
        Quiet,
        format!("{std}Deno.test('x', async () => {{ await assertRejects(() => half(4)); }});\n"),
    ));
    cases.push((
        "deno_always".into(),
        ALWAYS,
        format!("{std}Deno.test('x', () => {{ const n = half(4); assertEquals(n, n); }});\n"),
    ));
    for (i, from) in [
        "@std/assert",
        "$std/assert/mod.ts",
        "https://deno.land/std@0.224.0/assert/mod.ts",
        "https://deno.land/std@0.100.0/testing/asserts.ts",
        "./deps.ts",
    ]
    .iter()
    .enumerate()
    {
        cases.push((
            format!("deno_std_{i}"),
            Quiet,
            format!("import {{ assertEquals }} from '{from}';\nDeno.test('x', () => {{ assertEquals(half(4), 2); }});\n"),
        ));
    }
    cases.extend([
        (
            "deno_object".into(),
            EMPTY,
            "Deno.test({ name: 'x', fn: () => { half(4); } });\n".to_string(),
        ),
        (
            "deno_function".into(),
            EMPTY,
            "Deno.test(function halves() { half(4); });\n".into(),
        ),
        (
            "skipped".into(),
            Is("skipped_test"),
            "const tape = require('tape');\ntape.skip('x', (t) => { t.equal(half(4), 2); });\n"
                .into(),
        ),
        (
            "ignored".into(),
            Is("skipped_test"),
            "Deno.test.ignore('x', () => { assert.equal(half(4), 2); });\n".into(),
        ),
    ]);
    let cases: Vec<_> = cases.iter().map(|(n, w, t)| (&**n, *w, &**t)).collect();
    let head = "const { half } = require('../src/pay');\nconst assert = require('node:assert');\n";
    judge(JS, "test/{}.js", head, &cases);

    // A call that is not known is no assertion, whatever it is called on or
    // given.
    const TAPE: &str = "const tape = require('tape');\n";
    let of = |name: &str, body: &str| format!("{TAPE}tape('{name}', (st) => {{\n  {body}\n}});\n");
    let cases = [
        ("method", EMPTY, of("x", "st.holds(half(4)); st.end();")),
        ("handed_on", EMPTY, of("x", "run(st, half);")),
        (
            "handed_to_a_helper",
            Quiet,
            format!("{TAPE}function check(t, n) {{ t.equal(n, 2); }}\ntape('x', (st) => {{ check(st, half(4)); st.end(); }});\n"),
        ),
        ("logs", EMPTY, of("x", "half(4); log(st.name); st.end();")),
        ("ends_with", EMPTY, of("x", "half(4, (e) => st.end(e));")),
        (
            "none_failed",
            Quiet,
            of(
                "x",
                "let ok = true; if (half(4) !== 2) { st.fail('no'); ok = false; } if (ok) { st.ok(true); } st.end();",
            ),
        ),
        (
            "always_ok",
            ALWAYS,
            of("x", "if (half(4)) { st.ok(true); } st.end();"),
        ),
        (
            "none_failed_within",
            Quiet,
            of(
                "x",
                "st.test('y', (t) => { let ok = true; if (half(4) !== 2) { t.fail('no'); ok = false; } if (ok) { t.ok(true); } t.end(); });",
            ),
        ),
        (
            "fail_of_another",
            ALWAYS,
            of(
                "x",
                "log.fail('.fail('); if (half(4)) { st.ok(true); } st.end();",
            ),
        ),
        ("only_ends", EMPTY, of("x", "half(4); st.end();")),
        (
            "spied",
            Quiet,
            "import { assertSpyCalls, spy } from 'jsr:@std/testing/mock';\nDeno.test('x', () => { const s = spy(); half(s); assertSpyCalls(s, 1); });\n"
                .to_string(),
        ),
    ];
    let cases: Vec<_> = cases.iter().map(|(n, w, t)| (*n, *w, t.as_str())).collect();
    judge(
        JS,
        "test/{}.js",
        "const { half } = require('../src/pay');\n",
        &cases,
    );

    // Those that declare none: the object of another module, one of its other
    // functions, a step of tape or tap that only prepares or clears up, and
    // what is declared within a test.
    let repo = Repo::new(&[
        (
            "test/x.js",
            "const t = require('./tools');\nconst tap = require('tap');\ntap.test('teardown', (t) => { half(4); t.end(); });\ntap.test('setup fixtures', (t) => { half(4); t.end(); });\nt.test('a', () => { half(4); });\ntap.beforeEach(() => { half(4); });\ntap.test('b', (tap) => { tap.test('c', (t) => { t.equal(half(4), 2); }); });\n",
        ),
        (
            "test/steps.js",
            "const tape = require('tape');\nconst nt = require('node:test');\ntape('setup is done', (t) => { t.equal(half(4), 2); t.end(); });\nnt.test('cleanup', () => { half(4); });\n",
        ),
    ]);
    let report = repo.scan(".");
    assert_eq!(report["test_cases_found"], 3);
    assert_eq!(found(&report, "test/x.js"), [""; 0]);
    assert_eq!(found(&report, "test/steps.js"), ["assertionless_test"]);
}

// Java's executors were known by their name alone: in `es.submit(() ->
// assertEquals(…))` what fails is kept by a `Future` that nobody asks.
// @req(CP-78)
#[test]
fn an_executor_is_one_by_its_type() {
    let head = "package s;\nimport java.util.concurrent.*;\nimport org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.*;\n";
    let of = |field: &str, body: &str| {
        format!(
            "class XTest {{\n  {field}\n  @Test void x() throws Exception {{\n    {body}\n  }}\n}}\n"
        )
    };
    const RUN: &str = "es.submit(() -> assertEquals(2, new Pay().half(4))); es.shutdown(); es.awaitTermination(1, TimeUnit.SECONDS);";
    let with = |before: &str| of("", &format!("{before} {RUN}"));
    let cases = [
        (
            "Typed",
            EMPTY,
            with("ExecutorService es = Executors.newFixedThreadPool(2);"),
        ),
        (
            "Made",
            EMPTY,
            with("var es = Executors.newCachedThreadPool();"),
        ),
        (
            "Field",
            EMPTY,
            of(
                "private final ExecutorService es = Executors.newSingleThreadExecutor();",
                RUN,
            ),
        ),
        (
            "Factory",
            EMPTY,
            with("ExecutorService es = Executors.newFixedThreadPool(2, r -> new Thread(r));"),
        ),
        (
            "Resource",
            EMPTY,
            of(
                "",
                "try (var es = Executors.newFixedThreadPool(2)) { es.submit(() -> assertEquals(2, new Pay().half(4))); }",
            ),
        ),
        (
            "Executed",
            EMPTY,
            of(
                "",
                "Executor es = new ForkJoinPool(2); es.execute(() -> assertEquals(2, new Pay().half(4)));",
            ),
        ),
        // `add` is no word to the test: it is what the assertion is given.
        (
            "Adds",
            EMPTY,
            of(
                "",
                "ExecutorService es = Executors.newFixedThreadPool(2); es.submit(() -> assertEquals(3, Sum.add(1, 2)));",
            ),
        ),
        (
            "Told",
            Quiet,
            of(
                "",
                "ExecutorService es = Executors.newFixedThreadPool(2); CountDownLatch l = new CountDownLatch(1); es.submit(() -> { assertEquals(3, Sum.add(1, 2)); l.countDown(); }); assertTrue(l.await(1, TimeUnit.SECONDS));",
            ),
        ),
        (
            "Asked",
            Quiet,
            of(
                "",
                "ExecutorService es = Executors.newFixedThreadPool(2); Future<?> f = es.submit(() -> assertEquals(2, new Pay().half(4))); f.get();",
            ),
        ),
        (
            "AskedAtOnce",
            Quiet,
            of(
                "",
                "ExecutorService es = Executors.newFixedThreadPool(2); es.submit(() -> assertEquals(2, new Pay().half(4))).get();",
            ),
        ),
        (
            "SetUp",
            EMPTY,
            of(
                "ExecutorService es;\n  @BeforeEach void up() { es = Executors.newFixedThreadPool(2); }",
                RUN,
            ),
        ),
        // By the type that is declared, whoever makes it.
        (
            "Given",
            EMPTY,
            of("private final ExecutorService es = Pools.shared();", RUN),
        ),
        (
            "Injected",
            EMPTY,
            of(
                "final ExecutorService es;\n  XTest(ExecutorService es) { this.es = es; }",
                RUN,
            ),
        ),
        (
            "Returned",
            EMPTY,
            of(
                "ExecutorService workers() { return Pools.shared(); }",
                "workers().submit(() -> assertEquals(2, new Pay().half(4)));",
            ),
        ),
        (
            "ReturnedAndNamed",
            EMPTY,
            of(
                "ExecutorService workers() { return Pools.shared(); }",
                &format!("var es = workers(); {RUN}"),
            ),
        ),
        // Unless the file itself gives it one that runs the task at once.
        (
            "OneOfTwo",
            Quiet,
            with("ExecutorService es = Executors.newFixedThreadPool(2); es = new SameThread();"),
        ),
        (
            "Guava",
            Quiet,
            with("ExecutorService es = MoreExecutors.newDirectExecutorService();"),
        ),
        (
            "SyncExecutor",
            Quiet,
            of(
                "",
                "Executor executor = new SyncExecutor(); executor.execute(() -> assertEquals(2, new Pay().half(4)));",
            ),
        ),
        (
            "Anonymous",
            Quiet,
            of(
                "",
                "Executor es = new ForkJoinPool(2) { public void execute(Runnable r) { r.run(); } }; es.execute(() -> assertEquals(2, new Pay().half(4)));",
            ),
        ),
        // It has the name of one, and runs what it is given itself.
        (
            "Named",
            Quiet,
            of(
                "",
                "Checks service = new Checks(); service.submit(() -> assertEquals(2, new Pay().half(4)));",
            ),
        ),
        (
            "Direct",
            Quiet,
            of(
                "",
                "Executor es = Runnable::run; es.execute(() -> assertEquals(2, new Pay().half(4)));",
            ),
        ),
    ];
    let cases: Vec<_> = cases.iter().map(|(n, w, t)| (*n, *w, t.as_str())).collect();
    let pay = (
        "src/main/java/s/Pay.java",
        "package s;\npublic class Pay { public int half(int n) { return n / 2; } }\n",
    );
    judge(&[pay], "src/test/java/s/{}Test.java", head, &cases);
}

// The functions that take down what a middleware does with `res` and `next`
// were counted as heavy mocking.
// @req(CP-78)
#[test]
fn a_mock_without_an_answer_is_no_set_up() {
    let auth = (
        "src/auth.js",
        "exports.auth = (req, res, next) => {\n  if (!req.user) return res.status(401).json({});\n  next();\n};\n",
    );
    let head = "const { auth } = require('../src/auth');\n\n";
    const RES: &str = "  const res = { status: jest.fn().mockReturnThis(), json: jest.fn() };\n  const next = jest.fn();\n";
    let of = |body: &str| format!("test('x', () => {{\n{RES}{body}}});\n");
    let heavy = "test('x', () => {\n  const find = jest.fn().mockReturnValue(1);\n  const load = jest.fn(() => 2);\n  expect(auth({ find, load }, {}, () => 3)).toBe(3);\n});\n";
    let cases = [
        (
            "refuses",
            Quiet,
            of(
                "  auth({}, res, next);\n  expect(res.status).toHaveBeenCalledWith(401);\n  expect(next).not.toHaveBeenCalled();\n",
            ),
        ),
        (
            "one_check",
            Quiet,
            of("  auth({ user: 1 }, res, next);\n  expect(next).toHaveBeenCalled();\n"),
        ),
        ("heavy", Is("excessive_mocking"), heavy.to_string()),
    ];
    let cases: Vec<_> = cases.iter().map(|(n, w, t)| (*n, *w, t.as_str())).collect();
    judge(&[auth], "tests/{}.test.js", head, &cases);
}

// Jasmine's `spy.and.returnValue(…)` was taken for a call of the spy, so that
// a test of a component with one was noted, though only the component calls it.
// @req(CP-78)
#[test]
fn to_tell_a_spy_what_to_give_is_no_call_of_it() {
    let list = (
        "src/list.ts",
        "export class List {\n  constructor(private api: any) {}\n  get ready() { return this.api.all().length > 0; }\n}\n",
    );
    let head = "import { List } from '../src/list';\n\n";
    const SPY: &str =
        "  const api = jasmine.createSpyObj('Api', ['all']);\n  api.all.and.returnValue([1, 2]);\n";
    let of = |body: &str| format!("it('x', () => {{\n{SPY}{body}}});\n");
    let cases = [
        (
            "given",
            Quiet,
            of(
                "  const list = new List(api);\n  expect(list.ready).toBe(true);\n  expect(api.all).toHaveBeenCalled();\n",
            ),
        ),
        (
            "read",
            Quiet,
            of("  expect(new List(api).ready).toBe(true);\n"),
        ),
        (
            "called_by_the_test",
            HIDDEN,
            of("  expect(api.all()).toEqual([1, 2]);\n"),
        ),
    ];
    let cases: Vec<_> = cases.iter().map(|(n, w, t)| (*n, *w, t.as_str())).collect();
    judge(&[list], "tests/{}.spec.ts", head, &cases);
}

// A directory of tests that is scanned by itself had its helpers judged as
// code of the product.
// @req(CP-78)
#[test]
fn a_directory_of_tests_is_one_by_itself() {
    let helpers = "def noop():\n    pass\n\n\ndef load():\n    try:\n        return 1\n    except Exception:\n        pass\n";
    let repo = Repo::new(&[
        ("pyproject.toml", "[project]\nname = \"shop\"\n"),
        ("tests/unit/helpers.py", helpers),
        ("tests/unit/checks.py", "def check(n):\n    assert n == 4\n"),
        (
            "tests/unit/test_pay.py",
            "from .checks import check\nfrom shop.pay import pay\n\n\ndef test_pay():\n    check(pay(2))\n",
        ),
        ("shop/unit/helpers.py", helpers),
        ("tests/fixtures/app/helpers.py", helpers),
        ("tests/kept/app/helpers.py", helpers),
        (
            "tests/kept/tests/test_app.py",
            "def test_x():\n    assert load() == 1\n",
        ),
    ]);
    for path in ["tests", "tests/unit"] {
        let report = repo.scan(path);
        assert_eq!(report["findings"].as_array().unwrap().len(), 0, "{path}");
    }
    // Without a project above, only the path below the directory counts.
    let app = Repo::new(&[
        ("tests/app/helpers.py", helpers),
        ("tests/app/pay.py", "def pay(n):\n    return n\n"),
    ]);
    let report = app.scan("tests/app");
    assert_eq!(report["findings"].as_array().unwrap().len(), 2);
    let app = Repo::new(&[
        ("tests/app/requirements.txt", "flask\n"),
        ("tests/app/helpers.py", helpers),
    ]);
    let report = app.scan("tests/app");
    assert_eq!(report["findings"].as_array().unwrap().len(), 2);
    // Code of the product is that where it is scanned from, too, and so is a
    // project that a test only reads, or that is kept there without a manifest.
    for path in ["shop/unit", "shop", "tests/fixtures/app", "tests/kept"] {
        let report = repo.scan(path);
        assert_eq!(report["findings"].as_array().unwrap().len(), 2, "{path}");
    }
}

/// Holds the time for four times as much to less than six times as long: linear
/// work takes four times, and what was quadratic in 1.0.0-rc.10 took seven to
/// sixteen.
fn scales(what: &str, n: usize, make: impl Fn(&Repo, usize)) {
    let repos = [n, 4 * n].map(|n| {
        let repo = Repo::new(&[]);
        make(&repo, n);
        repo
    });
    let time = |repo: &Repo| {
        let start = Instant::now();
        repo.scan(".");
        start.elapsed()
    };
    // Both are timed at once, again and again: what else the machine does makes
    // one round slow, what is quadratic makes each.
    let mut seen = Vec::new();
    for _ in 0..8 {
        let (small, large) = (time(&repos[0]), time(&repos[1]));
        if large < small * 6 || large < Duration::from_secs(1) {
            return;
        }
        seen.push((small, large));
    }
    panic!("{what}: for {n} and for four times as much: {seen:?}");
}

// `a = b = … = Mock()` was read to its end for each of its names.
// @req(CP-78)
#[test]
fn a_chain_of_names_and_many_set_ups_are_linear() {
    scales("a chain of names", 2_000, |repo, n| {
        let names: String = (0..n).fold(String::new(), |mut all, i| {
            let _ = write!(all, "a{i} = ");
            all
        });
        repo.write(
            "tests/test_x.py",
            &format!("from unittest.mock import Mock\n\n\ndef test_x():\n    m = Mock()\n    {names}m\n    assert a0.get() == 1\n"),
        );
    });
    // Each looked above itself up to the class.
    scales("tasks of an executor", 500, |repo, n| {
        let all = "    es.submit { assertEquals(3, add(1, 2)) }\n".repeat(n);
        repo.write(
            "src/test/kotlin/XTest.kt",
            &format!("import java.util.concurrent.Executors\n\nclass XTest {{\n  @Test fun x() {{\n    val es = Executors.newFixedThreadPool(2)\n{all}  }}\n}}\n"),
        );
    });
    scales("fixtures of fixtures", 300, |repo, n| {
        let mut text = String::from(
            "import pytest\nfrom unittest.mock import Mock\nfrom shop.models import Order\n\n\n@pytest.fixture\ndef f0():\n    return Order(1, 2)\n\n\n",
        );
        for i in 1..n {
            let _ = write!(
                text,
                "@pytest.fixture\ndef f{i}(f{}):\n    return Order(1, 2)\n\n\ndef test_{i}(f{i}):\n    m = Mock()\n    m.get.return_value = f{i}\n    assert m.get() == f{i}\n\n\n",
                i - 1
            );
        }
        repo.write("tests/test_x.py", &text);
    });
    // Each test with a mock of its own looked for the properties of its class
    // among all tests.
    scales("mocks of Kotlin tests", 1_000, |repo, n| {
        let mut all = String::new();
        for i in 0..n {
            let _ = write!(
                all,
                "  @Test fun x{i}() {{\n    val m{i} = mockk<Foo>(); every {{ m{i}.a() }} returns 1\n    assertEquals(1, f(1))\n  }}\n"
            );
        }
        repo.write(
            "src/test/kotlin/XTest.kt",
            &format!("package s\nimport io.mockk.*\n\nclass XTest {{\n{all}}}\n"),
        );
    });
    // Each `if` copied what is known of all variables.
    scales("variables of a Go test", 1_000, |repo, n| {
        let all: String = (0..n).fold(String::new(), |mut all, i| {
            let _ = writeln!(
                all,
                "\tv{i} := f({i})\n\tif f(v{i}) != v{i} {{ t.Fatal(v{i}) }}"
            );
            all
        });
        repo.write(
            "a_test.go",
            &format!("package a\n\nimport \"testing\"\n\nfunc TestX(t *testing.T) {{\n{all}}}\n"),
        );
    });
}
