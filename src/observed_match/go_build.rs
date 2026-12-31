//! Which Go files one run of `go test` compiled, by the rules of `go/build`:
//! the file's name, its build constraint and the flags of the command.

use super::parts;
use super::places::{read, simple_commands};
use crate::analyzer::ScannedFile;
use crate::language::Language;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

/// `KnownOS` of Go's `internal/syslist`.
const SYSTEMS: &[&str] = &[
    "aix",
    "android",
    "darwin",
    "dragonfly",
    "freebsd",
    "hurd",
    "illumos",
    "ios",
    "js",
    "linux",
    "nacl",
    "netbsd",
    "openbsd",
    "plan9",
    "solaris",
    "wasip1",
    "windows",
    "zos",
];

/// Those of [`SYSTEMS`] that the tag `unix` is not set for.
const NOT_UNIX: &[&str] = &["js", "nacl", "plan9", "wasip1", "windows", "zos"];

/// `KnownArch` of Go's `internal/syslist`.
const MACHINES: &[&str] = &[
    "386",
    "amd64",
    "amd64p32",
    "arm",
    "armbe",
    "arm64",
    "arm64be",
    "loong64",
    "mips",
    "mipsle",
    "mips64",
    "mips64le",
    "mips64p32",
    "mips64p32le",
    "ppc",
    "ppc64",
    "ppc64le",
    "riscv",
    "riscv64",
    "s390",
    "s390x",
    "sparc",
    "sparc64",
    "wasm",
];

/// Whether a Go file is built for one system or machine alone, by its name:
/// `x_windows_test.go`, `x_linux_arm64.go`.
pub fn is_for_one_platform(file: &str) -> bool {
    let name = parts(file).pop().unwrap_or_default();
    let stem = name.strip_suffix(".go").unwrap_or(name);
    let stem = stem.strip_suffix("_test").unwrap_or(stem);
    let last = stem.split('_').skip(1).last();
    last.is_some_and(|w| SYSTEMS.contains(&w) || MACHINES.contains(&w))
}

/// Every toolchain that is still in use has `go1.21` and the tags before it.
const OLDEST: u32 = 21;

/// How `go test` was called, as far as the command says.
#[derive(Default)]
pub(super) struct GoRun {
    /// `None` when the command does not tell: a script or `make` runs it.
    tags: Option<BTreeSet<String>>,
    /// The run is for this system and machine, as far as is known.
    elsewhere: bool,
    /// How often each test ran (`-count`), when the command says.
    count: Option<usize>,
}

impl GoRun {
    /// Reads the flags of the one `go test` in `command`: those of a
    /// `go vet` before it are not its own.
    pub fn new(command: Option<&str>) -> Self {
        static TAGS: LazyLock<Regex> =
            LazyLock::new(|| regex(r#"(?:^|\s)--?tags[= ]\s*(?:"([^"]*)"|'([^']*)'|(\S+))"#));
        static COUNT: LazyLock<Regex> =
            LazyLock::new(|| regex(r#"(?:^|\s)--?(?:test\.)?count[= ]\s*["']?(\d+)"#));
        let kept = kept_settings();
        let is_kept = |v: &str| kept.lines().any(|l| l.starts_with(v));
        let elsewhere = ["GOOS", "GOARCH"].iter().any(|v| {
            std::env::var_os(v).is_some_and(|v| !v.is_empty())
                || command.is_some_and(|c| c.contains(v))
                || is_kept(v)
        });
        let unknown = Self {
            elsewhere,
            ..Self::default()
        };
        let Some(command) = command else {
            return unknown;
        };
        let runs = |c: &str| c.matches("go test").count() + c.matches("gotestsum").count();
        let commands = simple_commands(command);
        let mut tested = commands.iter().filter(|c| runs(c) > 0);
        let (Some(run), None) = (tested.next(), tested.next()) else {
            return unknown;
        };
        // What comes after `-args` is for the tests.
        let end = ["-args", "--args"]
            .iter()
            .filter_map(|a| run.find(&format!(" {a} ")))
            .min();
        let run = &run[..end.unwrap_or(run.len())];
        // `$(go list ./...)` gives packages; another variable may be a flag.
        static PACKAGES: LazyLock<Regex> =
            LazyLock::new(|| regex(r"\$\(\s*go list\b[^()]*\)|`\s*go list\b[^`]*`"));
        let run = PACKAGES.replace_all(run, " ");
        let set = std::env::var("GOFLAGS").unwrap_or_default();
        let other = elsewhere || command.contains("GOFLAGS");
        let tagged = set.contains("tags") || is_kept("GOFLAGS") && kept.contains("tags");
        if runs(&run) != 1 || other || run.contains(['$', '`']) || tagged {
            return unknown;
        }
        let tags = TAGS
            .captures_iter(&run)
            .filter_map(|c| c.get(1).or(c.get(2)).or(c.get(3)))
            .flat_map(|m| m.as_str().split([',', ' ']))
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .collect();
        let count = COUNT
            .captures_iter(&run)
            .last()
            .map_or(Some(1), |c| c[1].parse().ok());
        Self {
            tags: Some(tags),
            elsewhere,
            count,
        }
    }

    /// How often one test runs, at least.
    pub fn times(&self) -> usize {
        self.count.unwrap_or(1).max(1)
    }

    /// Whether a build tag is set, when that can be told. `floor` is the
    /// minor version of Go that the module asks for.
    fn is_set(&self, tag: &str, floor: u32) -> Option<bool> {
        // A tag of the command's own may have any name.
        if self.tags.as_ref().is_some_and(|t| t.contains(tag)) {
            return Some(true);
        }
        let host = match std::env::consts::OS {
            "macos" => "darwin",
            other => other,
        };
        let on = |os: &str| match tag {
            "unix" => !NOT_UNIX.contains(&os),
            // go/build: these systems have the tag of the one they are like.
            "linux" => matches!(os, "linux" | "android"),
            "solaris" => matches!(os, "solaris" | "illumos"),
            "darwin" => matches!(os, "darwin" | "ios"),
            _ => tag == os,
        };
        if tag == "unix" || SYSTEMS.contains(&tag) {
            // A container runs Linux, whatever the host is.
            return (!self.elsewhere && on(host) == on("linux")).then(|| on(host));
        }
        if MACHINES.contains(&tag) {
            let machine = match std::env::consts::ARCH {
                "x86_64" => "amd64",
                "aarch64" => "arm64",
                "x86" => "386",
                "powerpc64" => "ppc64",
                "loongarch64" => "loong64",
                other => other,
            };
            return (!self.elsewhere).then_some(tag == machine);
        }
        // Whether the toolchain has a release is known for the old ones, and
        // for those that the module needs.
        if let Some(minor) = tag.strip_prefix("go1.") {
            return match minor.parse::<u32>() {
                Ok(n) if minor == n.to_string() => {
                    (n > 0 && n <= floor.max(OLDEST)).then_some(true)
                }
                _ => self.tags.as_ref().map(|_| false),
            };
        }
        match tag {
            "gc" => Some(true),
            "gccgo" => Some(false),
            // Set by a flag or the toolchain, as `amd64.v3` by GOAMD64.
            "cgo" | "race" | "msan" | "asan" | "boringcrypto" => None,
            _ if tag.starts_with("goexperiment.") || tag.contains(".v") => None,
            _ => self.tags.as_ref().map(|_| false),
        }
    }

    /// Whether the build has `file`, and the package it says it is.
    pub fn builds(&self, root: &Path, file: &str) -> (Option<bool>, String) {
        let floor = go_version(root, file);
        let Some(text) = read(root, file) else {
            return (None, String::new());
        };
        let header = Header::of(&text);
        let name = parts(file).pop().unwrap_or_default();
        let built = and(self.has_name(name, floor), self.has_header(&header, floor));
        (built, header.package.to_string())
    }

    /// `goodOSArchFile`, and the names that `go` ignores.
    fn has_name(&self, name: &str, floor: u32) -> Option<bool> {
        if name.starts_with(['_', '.']) {
            return Some(false);
        }
        let stem = name.split('.').next().unwrap_or(name);
        // What comes before the first `_` is no tag: `linux.go` is for all.
        let mut words: Vec<&str> = stem.split('_').skip(1).collect();
        if words.last() == Some(&"test") {
            words.pop();
        }
        match words[..] {
            [.., os, arch] if SYSTEMS.contains(&os) && MACHINES.contains(&arch) => {
                and(self.is_set(arch, floor), self.is_set(os, floor))
            }
            [.., last] if SYSTEMS.contains(&last) || MACHINES.contains(&last) => {
                self.is_set(last, floor)
            }
            _ => Some(true),
        }
    }

    fn has_header(&self, header: &Header<'_>, floor: u32) -> Option<bool> {
        match header.go_build[..] {
            [] => all(header.plus_build.iter().map(|line| self.plus(line, floor))),
            [expr] => self.holds(expr, floor),
            // An error: the file is in no build.
            _ => Some(false),
        }
    }

    /// `// +build a,!b c`: one of the words, each of which is all its parts.
    fn plus(&self, line: &str, floor: u32) -> Option<bool> {
        let part = |tag: &str| match tag.strip_prefix('!') {
            Some(tag) => self.is_set(tag, floor).map(|v| !v),
            None => self.is_set(tag, floor),
        };
        // One holds unless each of them does not.
        let none = all(line
            .split_whitespace()
            .map(|word| all(word.split(',').map(part)).map(|v| !v)));
        none.map(|v| !v)
    }

    /// The value of a `//go:build` expression.
    fn holds(&self, expr: &str, floor: u32) -> Option<bool> {
        let expr = expr.split("//").next().unwrap_or(expr);
        let spaced = ["(", ")", "!", "&&", "||"]
            .iter()
            .fold(expr.to_string(), |s, op| s.replace(op, &format!(" {op} ")));
        let words: Vec<&str> = spaced.split_whitespace().collect();
        // Each open parenthesis has an `or` of an `and`, and its negation.
        let start = (Some(false), Some(true), false);
        let mut open = vec![start];
        let mut not = false;
        for w in words {
            let value = match w {
                "!" => {
                    not = !not;
                    continue;
                }
                "(" => {
                    open.push((Some(false), Some(true), not));
                    not = false;
                    continue;
                }
                "&&" => continue,
                "||" => {
                    let top = open.last_mut()?;
                    top.0 = or(top.0, top.1);
                    top.1 = Some(true);
                    continue;
                }
                ")" => {
                    let (any, all, negated) = open.pop()?;
                    let v = or(any, all);
                    if negated { v.map(|v| !v) } else { v }
                }
                tag => {
                    let v = self.is_set(tag, floor);
                    let v = if not { v.map(|v| !v) } else { v };
                    not = false;
                    v
                }
            };
            let top = open.last_mut()?;
            top.1 = and(top.1, value);
        }
        let (any, all, _) = open.pop()?;
        or(any, all)
    }
}

/// The settings that `go env -w` keeps in a file, a line for each.
fn kept_settings() -> String {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let home = || std::env::home_dir().unwrap_or_default();
    let apart = || home().join("Library/Application Support");
    let config = var("XDG_CONFIG_HOME").or_else(|| var("APPDATA"));
    let config = config.unwrap_or_else(|| home().join(".config"));
    let all = [config, apart()].map(|d| d.join("go/env"));
    let mut all = var("GOENV").into_iter().chain(all);
    let text = all.find_map(|p| crate::earlier::read_text(&p, 1 << 16));
    text.unwrap_or_default()
}

/// Of the Go files of a project, those that are built under a condition of
/// which it is certain what it comes to in the run that `command` starts.
pub(crate) fn conditions(files: &[ScannedFile], command: Option<&str>) -> BTreeMap<String, bool> {
    let run = GoRun::new(command);
    let certain = |f: &ScannedFile| {
        let name = parts(&f.rel_path).pop()?;
        let header = Header::of(&f.source);
        let ignored = name.starts_with(['_', '.']);
        let asks = !header.go_build.is_empty() || !header.plus_build.is_empty();
        if !(ignored || asks || is_for_one_platform(name)) {
            return None;
        }
        let root = f.abs_path.ancestors().nth(parts(&f.rel_path).len())?;
        let floor = go_version(root, &f.rel_path);
        let built = and(run.has_name(name, floor), run.has_header(&header, floor))?;
        Some((f.rel_path.clone(), built))
    };
    let go = files.iter().filter(|f| f.language == Language::Go);
    go.filter_map(certain).collect()
}

/// The minor version of Go that the module of `file` asks for: a toolchain
/// that is older does not build it. 0 when nothing says.
fn go_version(root: &Path, file: &str) -> u32 {
    let mut dir = parts(file);
    while dir.pop().is_some() {
        let path = [&dir[..], &["go.mod"]].concat().join("/");
        let Some(text) = read(root, &path) else {
            continue;
        };
        return text
            .lines()
            .filter_map(|l| {
                let l = l.split("//").next().unwrap_or(l).trim();
                let v = l.strip_prefix("go ").or(l.strip_prefix("toolchain go"))?;
                let minor = v.trim().strip_prefix("1.")?;
                let end = minor.find(|c: char| !c.is_ascii_digit());
                minor[..end.unwrap_or(minor.len())].parse().ok()
            })
            .max()
            .unwrap_or(0);
    }
    0
}

/// What a Go file says before its declarations.
#[derive(Default)]
struct Header<'t> {
    /// The expressions of its `//go:build` lines.
    go_build: Vec<&'t str>,
    /// What its `// +build` lines ask for, where they count.
    plus_build: Vec<&'t str>,
    package: &'t str,
}

impl<'t> Header<'t> {
    /// `parseFileHeader` of `go/build`: a constraint is a line comment of
    /// its own before the package clause, not text within `/* … */`.
    fn of(text: &'t str) -> Self {
        let after = |line: &'t str, word: &str| {
            line.strip_prefix(word)
                .filter(|r| r.is_empty() || r.starts_with(char::is_whitespace))
                .map(str::trim)
        };
        let mut out = Self::default();
        let mut plus: Vec<&str> = Vec::new();
        let mut inside = false;
        // After something else than line comments, no `+build` counts.
        let mut ended = false;
        for line in text.trim_start_matches('\u{feff}').lines() {
            let mut line = line.trim();
            if line.is_empty() && !ended {
                // It counts with a blank line after it.
                out.plus_build.append(&mut plus);
                continue;
            }
            ended |= !line.starts_with("//");
            if !inside && let Some(comment) = line.strip_prefix("//") {
                if let Some(expr) = after(line, "//go:build") {
                    out.go_build.push(expr);
                } else if let Some(tags) = after(comment.trim(), "+build").filter(|_| !ended) {
                    plus.push(tags);
                }
                continue;
            }
            // Comments on the line, and what follows them.
            loop {
                if inside {
                    let Some((_, rest)) = line.split_once("*/") else {
                        break;
                    };
                    inside = false;
                    line = rest.trim_start();
                } else if let Some(rest) = line.strip_prefix("/*") {
                    inside = true;
                    line = rest;
                } else {
                    break;
                }
            }
            if inside || line.is_empty() || line.starts_with("//") {
                continue;
            }
            let clause = line.strip_prefix("package").unwrap_or_default();
            let word = |c: char| c.is_alphanumeric() || c == '_';
            out.package = clause.trim().split(|c| !word(c)).next().unwrap_or_default();
            return out;
        }
        out
    }
}

/// Whether all hold: not when one does not, whatever the others are.
fn all(values: impl Iterator<Item = Option<bool>>) -> Option<bool> {
    let mut out = Some(true);
    for v in values {
        out = and(out, v);
    }
    out
}

fn and(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

fn or(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    and(a.map(|v| !v), b.map(|v| !v)).map(|v| !v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_constraint_is_worked_out() {
        let run = |c: &str| GoRun::new(Some(c));
        let plain = run("go test ./...");
        for (expr, expected) in [
            ("integration", Some(false)),
            ("!integration", Some(true)),
            ("integration || !slow", Some(true)),
            ("(integration || slow) && gc", Some(false)),
            ("!(integration || slow)", Some(true)),
            ("cgo", None),
            ("cgo && integration", Some(false)),
            ("go1.21", Some(true)),
        ] {
            assert_eq!(plain.holds(expr, 0), expected, "{expr}");
        }
        assert_eq!(
            run("go test -tags=a,integration .").holds("integration", 0),
            Some(true)
        );
        assert_eq!(
            run("go test -tags 'a integration' .").holds("integration", 0),
            Some(true)
        );
        assert_eq!(run("make test").holds("integration", 0), None);
        assert_eq!(run("go test . && go test -tags x .").holds("x", 0), None);
        // Only the flags of `go test` itself count.
        for (command, expected) in [
            ("go vet -tags=x ./... && go test ./...", Some(false)),
            (
                "go vet ./... ; go test -run 'A|B' -tags x ./...",
                Some(true),
            ),
            ("go test \\\n  -tags x \\\n  ./...", Some(true)),
            ("go test ./... | tee -tags x", Some(false)),
            ("go test ./... -args -tags x", Some(false)),
            ("gotestsum --junitfile r.xml -- -tags=x ./...", Some(true)),
            ("go test $(go list ./... | grep -v /gen/)", None),
            ("go test $(go list ./...)", Some(false)),
            ("go test $FLAGS ./...", None),
            ("go test -tags \"$TAGS\" ./...", None),
        ] {
            assert_eq!(run(command).holds("x", 0), expected, "{command}");
        }
        assert_eq!(GoRun::new(None).holds("integration", 0), None);
    }

    #[test]
    fn a_header_is_read_as_go_does() {
        let run = GoRun::new(Some("go test ./..."));
        let built = |text: &str| run.has_header(&Header::of(text), 0);
        for (text, expected) in [
            ("package a", Some(true)),
            ("//go:build x\npackage a", Some(false)),
            ("//go:build\tx\n\npackage a", Some(false)),
            ("//go:buildx\n\npackage a", Some(true)),
            ("// //go:build x\n\npackage a", Some(true)),
            ("/*\n//go:build x\n*/\npackage a", Some(true)),
            (
                "/*\npackage b\n*/\n\n//go:build x\n\npackage a",
                Some(false),
            ),
            ("package a\n\n//go:build x\n", Some(true)),
            ("// +build x\n\npackage a", Some(false)),
            ("//+build x\n\npackage a", Some(false)),
            ("//\t+build\tx\n\npackage a", Some(false)),
            // Without a blank line after it, it is a comment on the package.
            ("// +build x\npackage a", Some(true)),
            ("/* a */\n// +build x\n\npackage a", Some(true)),
            ("// +build x gc\n\npackage a", Some(true)),
            ("// +build x,gc\n\npackage a", Some(false)),
            ("// +build gc\n// +build x\n\npackage a", Some(false)),
            ("// +build !x\n\npackage a", Some(true)),
            ("//go:build !x\n// +build x\n\npackage a", Some(true)),
            ("//go:build go1.20\n\npackage a", Some(true)),
            ("//go:build go1.99\n\npackage a", None),
            ("//go:build !go1.99\n\npackage a", None),
        ] {
            assert_eq!(built(text), expected, "{text}");
            let package = Header::of(text).package;
            assert_eq!(package, "a", "{text}");
        }
    }

    #[test]
    fn a_name_says_which_system_a_file_is_for() {
        let run = GoRun::new(Some("go test ./..."));
        for (name, expected) in [
            ("a_test.go", Some(true)),
            ("_a_test.go", Some(false)),
            (".a_test.go", Some(false)),
            ("a_sparc64_test.go", Some(false)),
            ("a_riscv_test.go", Some(false)),
            ("a_plan9_mips64p32le_test.go", Some(false)),
            // Not at the end, or without a name before it.
            ("a_sparc64_b_test.go", Some(true)),
            ("sparc64_test.go", Some(true)),
        ] {
            assert_eq!(run.has_name(name, 0), expected, "{name}");
        }
        assert_eq!(GoRun::new(Some("go test -count=3 .")).times(), 3);
    }
}
