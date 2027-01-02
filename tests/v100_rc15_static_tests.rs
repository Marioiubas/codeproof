//! 1.0.0-rc.15: what the static part of the planted-defects test found besides
//! (CP-82).
//!
//! Each test holds a table: the text of a test, and what the report says of it.
//! Every test of a table was run with pytest 9 on Python 3.13 , with
//! the code as it is and with broken code: those that are `Quiet` fail on the
//! broken code, the others pass all the same.

use Want::{Is, Quiet};
use serde_json::Value;
use std::fmt::Write as _;
use std::process::Command;

/// What the report says of a test.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    /// Neither a finding nor a note.
    Quiet,
    /// This finding, and none of another kind but [`BESIDES`].
    Is(&'static str),
}

/// What is found of a test besides, where nothing of it counts.
const BESIDES: &[&str] = &[
    "assertionless_test",
    "disconnected_assertion",
    "ignored_production_return",
];
const EMPTY: Want = Is("assertionless_test");

type Files<'a> = &'a [(&'a str, &'a str)];
type Case<'a> = (&'a str, Want, &'a str);

const PYTHON: Files<'_> = &[
    ("shop/__init__.py", ""),
    ("shop/calc.py", "def refund(a, b):\n    return a - b\n"),
];

struct Repo(tempfile::TempDir);

impl Repo {
    fn new(files: Files<'_>) -> Self {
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

    /// The report on a requirement for each file of `paths`.
    fn verify(&self, paths: &[String]) -> Value {
        let mut config = String::from("[project]\nname = \"t\"\n");
        if self.0.path().join("pom.xml").exists() {
            config.push_str("test_command = \"mvn -q test\"\n");
        }
        for path in paths {
            let _ = writeln!(
                config,
                "[[requirements]]\nid = \"{path}\"\ntitle = \"t\"\ntests = [\"{path}\"]"
            );
        }
        self.write("codeproof.toml", &config);
        self.run(&["verify", ".", "--skip-tests", "--no-artifact", "--no-cache"])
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

/// Puts each case in a file of its own beside `files`, `CASE` in it being its
/// name, and holds the report to what the table says of it. `path` has the
/// name of the case for `{}`.
fn judge(files: Files<'_>, path: &str, head: &str, cases: &[Case<'_>]) {
    let repo = Repo::new(files);
    let at = |name: &str| path.replace("{}", name);
    for (name, _, text) in cases {
        repo.write(&at(name), &format!("{head}{text}").replace("CASE", name));
    }
    let paths: Vec<String> = cases.iter().map(|(name, ..)| at(name)).collect();
    let report = repo.verify(&paths);
    let mut wrong = Vec::new();
    for (name, want, _) in cases {
        let path = at(name);
        let mut all = report["requirements"].as_array().unwrap().iter();
        let of = all.find(|r| r["id"] == path.as_str()).unwrap();
        let got = found(&report, &path);
        let only = |kind: &str| {
            got.contains(&kind) && got.iter().all(|k| *k == kind || BESIDES.contains(k))
        };
        let is = match want {
            Quiet => got.is_empty(),
            Is(kind) => only(kind),
        };
        if !is || of["matched_tests"].as_array().unwrap().is_empty() {
            wrong.push(format!("{name}: {want:?}, but {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The head of the tests of [`what_a_task_keeps_counts_only_where_it_is_asked`].
const ASYNC_HEAD: &str = r"import asyncio
from asyncio import gather
from concurrent.futures import ThreadPoolExecutor, as_completed
from shop.calc import refund


def check_now(n):
    assert refund(n, 1) == n - 1


async def check(n, m):
    assert refund(n, m) == n - m


async def check_one(n):
    assert refund(n, 1) == n - 1


";

// `gather(…, return_exceptions=True)` and `asyncio.wait(…)` keep what fails in the
// tasks they are given, and `await` does not raise it. A test that read none of it
// passed whatever its checks said, and had full credit. So did one whose tasks
// nobody awaits, in the forms that rc.4 and rc.8 listed as open.
// @req(CP-82)
#[test]
fn what_a_task_keeps_counts_only_where_it_is_asked() {
    judge(
        PYTHON,
        "tests/test_{}.py",
        ASYNC_HEAD,
        &[
            (
                "gather_keeps",
                EMPTY,
                r#"def test_x():
    async def main():
        await asyncio.gather(check(3, 1), check(4, 1), return_exceptions=True)

    asyncio.run(main())"#,
            ),
            (
                "gather_keeps_in_a_name",
                EMPTY,
                r#"def test_x():
    async def main():
        results = await asyncio.gather(check(3, 1), return_exceptions=True)

    asyncio.run(main())"#,
            ),
            (
                "gather_keeps_a_list",
                EMPTY,
                r#"def test_x():
    async def main():
        await asyncio.gather(*[check(n, 1) for n in range(3)], return_exceptions=True)

    asyncio.run(main())"#,
            ),
            (
                "gather_keeps_a_generator",
                EMPTY,
                r#"def test_x():
    async def main():
        await asyncio.gather(*(check(n, 1) for n in range(3)), return_exceptions=True)

    asyncio.run(main())"#,
            ),
            (
                "gather_keeps_a_named_list",
                EMPTY,
                r#"def test_x():
    async def main():
        work = [check(n, 1) for n in range(3)]
        await asyncio.gather(*work, return_exceptions=True)

    asyncio.run(main())"#,
            ),
            (
                "gather_keeps_tasks",
                EMPTY,
                r#"def test_x():
    async def main():
        tasks = []
        for n in range(3):
            tasks.append(asyncio.create_task(check(n, 1)))
        await asyncio.gather(*tasks, return_exceptions=True)

    asyncio.run(main())"#,
            ),
            (
                "gather_keeps_a_local_check",
                EMPTY,
                r#"def test_x():
    async def one(n):
        assert refund(n, 1) == n - 1

    async def main():
        await asyncio.gather(one(3), one(4), return_exceptions=True)

    asyncio.run(main())"#,
            ),
            (
                "gather_keeps_with_a_limit",
                EMPTY,
                r#"def test_x():
    async def main():
        await asyncio.wait_for(asyncio.gather(check(3, 1), return_exceptions=True), 5)

    asyncio.run(main())"#,
            ),
            (
                "gather_keeps_below_a_loop",
                EMPTY,
                r#"def test_x():
    loop = asyncio.new_event_loop()
    both = asyncio.gather
    loop.run_until_complete(asyncio.wait([loop.create_task(check(3, 1))]))
    loop.close()"#,
            ),
            (
                "gather_imported",
                EMPTY,
                r#"def test_x():
    async def main():
        await gather(check(3, 1), return_exceptions=True)

    asyncio.run(main())"#,
            ),
            (
                "gather_keeps_a_map",
                EMPTY,
                r#"def test_x():
    async def main():
        await asyncio.gather(*map(check_one, range(3)), return_exceptions=True)

    asyncio.run(main())"#,
            ),
            (
                "gather_keeps_a_thread",
                EMPTY,
                r#"def test_x():
    async def main():
        await asyncio.gather(asyncio.to_thread(check_now, 3), return_exceptions=True)

    asyncio.run(main())"#,
            ),
            (
                "gather_keeps_in_a_method",
                EMPTY,
                r#"class TestX:
    async def check(self, n):
        assert refund(n, 1) == n - 1

    def test_x(self):
        async def main():
            await asyncio.gather(self.check(3), self.check(4), return_exceptions=True)

        asyncio.run(main())"#,
            ),
            (
                "wait_keeps",
                EMPTY,
                r#"def test_x():
    async def main():
        await asyncio.wait([asyncio.create_task(check(3, 1))])

    asyncio.run(main())"#,
            ),
            (
                "wait_keeps_named_tasks",
                EMPTY,
                r#"def test_x():
    async def main():
        tasks = [asyncio.create_task(check(n, 1)) for n in range(3)]
        await asyncio.wait(tasks)

    asyncio.run(main())"#,
            ),
            (
                "wait_gives_what_nobody_asks",
                EMPTY,
                r#"def test_x():
    async def main():
        tasks = [asyncio.create_task(check(n, 1)) for n in range(3)]
        done, pending = await asyncio.wait(tasks)

    asyncio.run(main())"#,
            ),
            (
                "wait_for_threads",
                EMPTY,
                r#"def test_x():
    async def main():
        await asyncio.wait([asyncio.create_task(asyncio.to_thread(check_now, 3))])

    asyncio.run(main())"#,
            ),
            (
                "a_task_in_a_name",
                EMPTY,
                r#"def test_x():
    async def main():
        task = asyncio.create_task(check(3, 1))
        await asyncio.sleep(0.01)

    asyncio.run(main())"#,
            ),
            (
                "a_task_of_a_local_check",
                EMPTY,
                r#"def test_x():
    async def one():
        assert refund(3, 1) == 2

    async def main():
        asyncio.create_task(one())
        await asyncio.sleep(0.01)

    asyncio.run(main())"#,
            ),
            (
                "a_gather_nobody_awaits",
                EMPTY,
                r#"def test_x():
    async def main():
        asyncio.gather(check(3, 1), check(4, 1))
        await asyncio.sleep(0.01)

    asyncio.run(main())"#,
            ),
            (
                "futures_a_loop_does_not_ask",
                EMPTY,
                r#"def test_x():
    def one(n):
        assert refund(n, 1) == n - 1

    with ThreadPoolExecutor() as pool:
        futures = [pool.submit(one, n) for n in range(3)]
        for future in as_completed(futures):
            print("done")"#,
            ),
            (
                "futures_under_two_names",
                EMPTY,
                r#"def test_x():
    with ThreadPoolExecutor() as pool:
        futures = [pool.submit(check_now, n) for n in range(3)]
        same = futures"#,
            ),
            (
                "a_helper_that_keeps",
                EMPTY,
                r#"async def run_all():
    await asyncio.gather(check(3, 1), check(4, 1), return_exceptions=True)


def test_x():
    asyncio.run(run_all())"#,
            ),
            (
                "gather_raises",
                Quiet,
                r#"def test_x():
    async def main():
        await asyncio.gather(check(3, 1), check(4, 1))

    asyncio.run(main())"#,
            ),
            (
                "gather_told_to_raise",
                Quiet,
                r#"def test_x():
    async def main():
        await asyncio.gather(check(3, 1), return_exceptions=False)

    asyncio.run(main())"#,
            ),
            (
                "gather_kept_and_asked",
                Quiet,
                r#"def test_x():
    async def main():
        results = await asyncio.gather(check(3, 1), return_exceptions=True)
        for result in results:
            if isinstance(result, BaseException):
                raise result

    asyncio.run(main())"#,
            ),
            (
                "gather_kept_and_compared",
                Quiet,
                r#"def test_x():
    async def main():
        results = await asyncio.gather(check(3, 1), return_exceptions=True)
        assert results == [None]

    asyncio.run(main())"#,
            ),
            (
                "gather_kept_but_the_tasks_are_asked",
                Quiet,
                r#"def test_x():
    async def main():
        tasks = [asyncio.create_task(check(n, 1)) for n in range(3)]
        await asyncio.gather(*tasks, return_exceptions=True)
        for task in tasks:
            task.result()

    asyncio.run(main())"#,
            ),
            (
                "gather_kept_beside_an_assertion",
                Quiet,
                r#"def test_x():
    async def ask(n):
        return refund(n, 1)

    async def main():
        a, b = await asyncio.gather(ask(3), ask(4), return_exceptions=True)
        assert (a, b) == (2, 3)

    asyncio.run(main())"#,
            ),
            (
                "gather_of_work_then_an_assertion",
                Quiet,
                r#"def test_x():
    seen = []

    async def work(n):
        seen.append(refund(n, 1))

    async def main():
        await asyncio.gather(work(3), work(4), return_exceptions=True)
        assert seen == [2, 3]

    asyncio.run(main())"#,
            ),
            (
                "wait_and_ask",
                Quiet,
                r#"def test_x():
    async def main():
        tasks = [asyncio.create_task(check(n, 1)) for n in range(3)]
        done, _ = await asyncio.wait(tasks)
        for task in done:
            task.result()

    asyncio.run(main())"#,
            ),
            (
                "wait_for_a_thread_and_ask",
                Quiet,
                r#"def test_x():
    async def main():
        done, _ = await asyncio.wait([asyncio.create_task(asyncio.to_thread(check_now, 3))])
        for task in done:
            task.result()

    asyncio.run(main())"#,
            ),
            (
                "wait_and_ask_by_a_name",
                Quiet,
                r#"def test_x():
    async def main():
        task = asyncio.create_task(check(3, 1))
        await asyncio.wait([task])
        await task

    asyncio.run(main())"#,
            ),
            (
                "a_task_awaited",
                Quiet,
                r#"def test_x():
    async def main():
        task = asyncio.create_task(check(3, 1))
        await task

    asyncio.run(main())"#,
            ),
            (
                "tasks_awaited_in_a_loop",
                Quiet,
                r#"def test_x():
    async def main():
        tasks = [asyncio.create_task(check(n, 1)) for n in range(3)]
        for task in tasks:
            await task

    asyncio.run(main())"#,
            ),
            (
                "tasks_as_completed",
                Quiet,
                r#"def test_x():
    async def main():
        for task in asyncio.as_completed([check(3, 1), check(4, 1)]):
            await task

    asyncio.run(main())"#,
            ),
            (
                "a_group_raises",
                Quiet,
                r#"def test_x():
    async def main():
        async with asyncio.TaskGroup() as group:
            group.create_task(check(3, 1))

    asyncio.run(main())"#,
            ),
            (
                "a_background_task_beside_an_assertion",
                Quiet,
                r#"def test_x():
    seen = []

    async def work():
        seen.append(refund(3, 1))

    async def main():
        asyncio.create_task(work())
        await asyncio.sleep(0.01)
        assert seen == [2]

    asyncio.run(main())"#,
            ),
            (
                "a_loop_takes_a_map",
                Quiet,
                r#"def test_x():
    def one(n):
        assert refund(n, 1) == n - 1

    with ThreadPoolExecutor() as pool:
        for _ in pool.map(one, range(3)):
            pass"#,
            ),
            (
                "a_loop_takes_a_named_map",
                Quiet,
                r#"def test_x():
    def one(n):
        assert refund(n, 1) == n - 1

    with ThreadPoolExecutor() as pool:
        results = pool.map(one, range(3))
        for _ in results:
            pass"#,
            ),
            (
                "futures_a_loop_asks",
                Quiet,
                r#"def test_x():
    def one(n):
        assert refund(n, 1) == n - 1

    with ThreadPoolExecutor() as pool:
        futures = [pool.submit(one, n) for n in range(3)]
        for future in as_completed(futures):
            future.result()"#,
            ),
            (
                "a_wait_of_the_projects_own",
                Quiet,
                r#"async def wait(work):
    return await work


def test_x():
    async def main():
        await wait(check(3, 1))

    asyncio.run(main())"#,
            ),
            (
                "a_pool_of_methods",
                EMPTY,
                r#"class Checks:
    def one(self, n):
        assert refund(n, 1) == n - 1


def test_x():
    checks = Checks()
    with ThreadPoolExecutor() as pool:
        pool.submit(checks.one, 3)"#,
            ),
            (
                "work_in_a_pool_beside_an_assertion",
                Quiet,
                r#"def test_x():
    seen = []

    def work(n):
        seen.append(refund(n, 1))

    with ThreadPoolExecutor() as pool:
        pool.submit(work, 3)
    assert seen == [2]"#,
            ),
            (
                "work_of_the_code_in_a_pool_beside_an_assertion",
                Quiet,
                r#"def test_x():
    with ThreadPoolExecutor() as pool:
        work = pool.submit(refund, 3, 1)
        pool.submit(refund, 4, 1)
    assert work.result() == 2"#,
            ),
            (
                "a_helper_that_raises",
                Quiet,
                r#"async def run_all():
    await asyncio.gather(check(3, 1), check(4, 1))


def test_x():
    asyncio.run(run_all())"#,
            ),
        ],
    );
}
