use serde::{Deserialize, Serialize};
use std::path::Path;

/// Source languages supported by CodeProof's AST analyzers and mutation engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Rust,
    TypeScript,
    Tsx,
    JavaScript,
    Python,
    Go,
    Java,
    Kotlin,
    #[serde(rename = "csharp")]
    CSharp,
    Ruby,
}

impl Language {
    pub(crate) const ALL: &'static [Self] = &[
        Self::Rust,
        Self::TypeScript,
        Self::Tsx,
        Self::JavaScript,
        Self::Python,
        Self::Go,
        Self::Java,
        Self::Kotlin,
        Self::CSharp,
        Self::Ruby,
    ];

    /// Detects the supported language from a file extension.
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "rs" => Some(Self::Rust),
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" => Some(Self::Tsx),
            "js" | "jsx" | "mjs" | "cjs" => Some(Self::JavaScript),
            "py" => Some(Self::Python),
            "go" => Some(Self::Go),
            "java" => Some(Self::Java),
            "kt" | "kts" => Some(Self::Kotlin),
            "cs" => Some(Self::CSharp),
            "rb" => Some(Self::Ruby),
            _ => None,
        }
        .filter(|l| l.is_compiled_in())
    }

    /// Returns false for a language whose grammar was left out of this build by its
    /// cargo feature (`lang-kotlin`, `lang-csharp`, `lang-ruby`). Such files are treated
    /// like an unsupported extension.
    pub fn is_compiled_in(&self) -> bool {
        !(matches!(self, Self::Kotlin) && !cfg!(feature = "lang-kotlin")
            || matches!(self, Self::CSharp) && !cfg!(feature = "lang-csharp")
            || matches!(self, Self::Ruby) && !cfg!(feature = "lang-ruby"))
    }

    /// Returns the tree-sitter grammar for this language.
    pub fn ts_language(&self) -> tree_sitter::Language {
        match self {
            Self::Rust => tree_sitter_rust::LANGUAGE.into(),
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Self::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Self::Python => tree_sitter_python::LANGUAGE.into(),
            Self::Go => tree_sitter_go::LANGUAGE.into(),
            Self::Java => tree_sitter_java::LANGUAGE.into(),
            #[cfg(feature = "lang-kotlin")]
            Self::Kotlin => tree_sitter_kotlin_ng::LANGUAGE.into(),
            #[cfg(feature = "lang-csharp")]
            Self::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
            #[cfg(feature = "lang-ruby")]
            Self::Ruby => tree_sitter_ruby::LANGUAGE.into(),
            #[allow(unreachable_patterns)]
            other => panic!(
                "{} support was not compiled into this build (cargo feature off)",
                other.display_name()
            ),
        }
    }

    /// Returns true if the file path follows standard test file conventions.
    pub fn is_test_file(path: &Path) -> bool {
        let normalized = path
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        // `src/api/tests/route.ts` answers `/api/tests`.
        if is_route_file(&normalized) {
            return false;
        }

        if normalized.contains("/tests/")
            || normalized.starts_with("tests/")
            || normalized.contains("/__tests__/")
            || normalized.starts_with("__tests__/")
            || normalized.contains("/src/test/")
            || normalized.starts_with("src/test/")
        {
            return true;
        }
        // Mocha's and node:test's default directory, `test/`, beside a
        // package's code; below a directory of shipped code it may be shipped
        // too (`src/test/utils` is matched above, `src/django/test` is a
        // product's own module, `pages/test/` is a route).
        let script = [".js", ".jsx", ".mjs", ".cjs", ".ts", ".tsx", ".mts", ".cts"]
            .iter()
            .any(|e| file_name.ends_with(e));
        let test_dir = if normalized.starts_with("test/") {
            Some(0)
        } else {
            normalized.find("/test/")
        };
        let shipped = |dir: &str| {
            matches!(
                dir,
                "src" | "app" | "pages" | "lib" | "components" | "routes" | "views"
            )
        };
        if script && test_dir.is_some_and(|i| !normalized[..i].split('/').any(shipped)) {
            return true;
        }

        file_name.ends_with("_test.rs")
            || file_name.ends_with("_test.py")
            || file_name.ends_with("_test.go")
            || file_name.starts_with("test_") && file_name.ends_with(".py")
            // pytest's fixture and hook module: test support, never shipped.
            || file_name == "conftest.py"
            || file_name.contains(".test.")
            || file_name.contains(".spec.")
            || (is_java_test_class_file(path) && !normalized.contains("src/main/"))
            || is_kotlin_test_file(path, &normalized)
            || is_csharp_test_file(path, &normalized)
            || is_ruby_test_file(&normalized, &file_name)
    }

    /// [`Self::is_test_file`], for a file whose text is at hand: `src/lab_test.py`
    /// is a test by its name alone, and only if there is a test in it.
    pub fn is_test_source(path: &Path, source: &str) -> bool {
        if !Self::is_test_file(path) {
            return false;
        }
        let by_name_alone = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().ends_with("_test.py"))
            && !Self::is_test_file(&path.with_file_name("module.py"));
        !by_name_alone
            || ["def test", "class Test", "pytest", "unittest", "TestCase"]
                .iter()
                .any(|w| source.contains(w))
    }

    /// Human-readable display name.
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::TypeScript => "TypeScript",
            Self::Tsx => "TSX",
            Self::JavaScript => "JavaScript",
            Self::Python => "Python",
            Self::Go => "Go",
            Self::Java => "Java",
            Self::Kotlin => "Kotlin",
            Self::CSharp => "C#",
            Self::Ruby => "Ruby",
        }
    }
}

/// A file a web framework serves by its place in the tree, in a directory
/// that happens to be called `tests`: Next.js's `app/tests/page.tsx` and
/// `pages/tests/[id].tsx`, SvelteKit's `routes/tests/+page.server.ts`.
/// `normalized` is the path in lower case.
fn is_route_file(normalized: &str) -> bool {
    let Some((above, rest)) = normalized.split_once("/tests/") else {
        return false;
    };
    // An app inside a test tree is a fixture.
    if above
        .split('/')
        .any(|d| matches!(d, "test" | "tests" | "__tests__" | "e2e" | "fixtures"))
    {
        return false;
    }
    let file = rest.rsplit('/').next().unwrap_or(rest);
    let Some((stem, "js" | "jsx" | "ts" | "tsx" | "mjs" | "mts")) = file.rsplit_once('.') else {
        return false;
    };
    let under = |dirs: &[&str]| above.split('/').any(|d| dirs.contains(&d));
    match stem {
        "route" => under(&["app", "api", "routes"]),
        "page" | "layout" => under(&["app"]),
        "index" => under(&["pages"]),
        _ if stem.starts_with('[') && stem.ends_with(']') => under(&["pages", "api"]),
        _ => stem.starts_with('+') && under(&["routes"]),
    }
}

/// JUnit naming convention, matched case-sensitively on the class name so that
/// `Credit.java`, `Audit.java` or `Latest.java` stay production files.
fn is_java_test_class_file(path: &Path) -> bool {
    let Some(stem) = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".java"))
    else {
        return false;
    };
    stem.ends_with("Test")
        || stem.ends_with("Tests")
        || stem.ends_with("IT")
        || stem.ends_with("TestCase")
        || (stem.starts_with("Test") && stem[4..].starts_with(|c: char| c.is_ascii_uppercase()))
}

/// Kotlin: JUnit naming (`FooTest.kt`, `FooTests.kt`) or Kotest naming
/// (`FooSpec.kt`), or any Gradle test source set (`src/test/`,
/// `src/jvmTest/`, `src/commonTest/`).
fn is_kotlin_test_file(path: &Path, normalized: &str) -> bool {
    let Some(stem) = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".kt").or_else(|| n.strip_suffix(".kts")))
    else {
        return false;
    };
    if normalized.contains("src/main/") || normalized.contains("main/kotlin/") {
        return false;
    }
    // `src/jvmTest/`, `src/commonTest/`, `src/androidUnitTest/`: a Gradle
    // test source set, named in camel case (so `src/latest/` is not one).
    let original = path.to_string_lossy().replace('\\', "/");
    let segs: Vec<&str> = original.split('/').collect();
    let in_test_set = segs.windows(2).any(|w| {
        w[0] == "src"
            && w[1].len() > 4
            && w[1].ends_with("Test")
            && w[1].starts_with(|c: char| c.is_ascii_lowercase())
    });
    in_test_set
        || stem.ends_with("Test")
        || stem.ends_with("Tests")
        || stem.ends_with("Spec")
        || stem.ends_with("IT")
}

/// C#: a test project directory (`Foo.Tests/`, `Foo.UnitTests/`,
/// `Foo.Specs/`) or a test class file (`FooTests.cs`, `FooTest.cs`).
fn is_csharp_test_file(path: &Path, normalized: &str) -> bool {
    let Some(stem) = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".cs"))
    else {
        return false;
    };
    let in_test_project = normalized.split('/').any(|seg| {
        seg.ends_with(".tests")
            || seg.ends_with(".test")
            || seg.ends_with(".unittests")
            || seg.ends_with(".integrationtests")
            || seg.ends_with(".specs")
            || seg == "test"
    });
    in_test_project || stem.ends_with("Tests") || stem.ends_with("Test")
}

/// Ruby: RSpec (`spec/`, `*_spec.rb`) and Minitest (`test/`, `*_test.rb`,
/// `test_*.rb`). Support files under `spec/support/` are test code too.
fn is_ruby_test_file(normalized: &str, file_name: &str) -> bool {
    if !file_name.ends_with(".rb") {
        return false;
    }
    normalized.starts_with("spec/")
        || normalized.contains("/spec/")
        || normalized.starts_with("test/")
        || normalized.contains("/test/")
        || file_name.ends_with("_spec.rb")
        || file_name.ends_with("_test.rb")
        || file_name.starts_with("test_")
}

/// True when a Rust attribute restricts the item to test builds:
/// `#[cfg(test)]`, `#[cfg(all(test, ...))]` or `#[cfg(any(test, test))]`.
/// `#[cfg(not(test))]`, `#[cfg(feature = "latest")]` and `#[cfg_attr(...)]` are not.
pub fn rust_cfg_is_test(attr: &str) -> bool {
    cfg_of(attr).is_some_and(|c| c.requires_test())
}

/// Whether a build has something: always for what no condition is set for.
#[derive(
    Debug,
    Default,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub(crate) enum Has {
    #[default]
    Yes,
    Perhaps,
    No,
}

/// Rust: the same for a crate as others use it, and for the build of its own
/// tests, which alone has `test`.
pub(crate) type Builds = [Has; 2];

/// Which builds of a crate have what these attributes are written on. What
/// the system is like is settled only where the tests are known to be built
/// for the one this runs on ([`crate::analyzer::setup::FileSetup::host`]);
/// features and names of the project's own are not looked up.
pub(crate) fn rust_builds<S: AsRef<str>>(attrs: &[S]) -> Builds {
    builds(attrs, crate::analyzer::setup::current().host)
}

fn builds<S: AsRef<str>>(attrs: &[S], host: &str) -> Builds {
    let mut out = Builds::default();
    for a in attrs {
        // `#![cfg(test)]` at the top of a file.
        let compact: String = (a.as_ref().chars())
            .filter(|c| !c.is_whitespace() && *c != '!')
            .collect();
        if compact.starts_with("#[cfg(") {
            let of = cfg_of(&compact);
            for (test, has) in [false, true].into_iter().zip(&mut out) {
                *has = (*has).max(match of.as_ref().and_then(|c| c.holds(test, host)) {
                    Some(true) => Has::Yes,
                    Some(false) => Has::No,
                    None => Has::Perhaps,
                });
            }
        }
    }
    out
}

/// Whether a build has the statement that `#[cfg(…)]` is written on, where all
/// say the same. One for another system is there on that: a test that checks
/// something only on Windows is no empty one.
pub(crate) fn rust_cfg_holds(attr: &str) -> Option<bool> {
    match builds(&[attr], "") {
        [Has::Yes, Has::Yes] => Some(true),
        [Has::No, Has::No] => Some(false),
        _ => None,
    }
}

fn cfg_of(attr: &str) -> Option<CfgPred> {
    let compact: String = attr.chars().filter(|c| !c.is_whitespace()).collect();
    let inner = compact.strip_prefix("#[cfg(")?.strip_suffix(")]")?;
    let tokens = cfg_tokens(inner);
    let mut pos = 0;
    parse_cfg(&tokens, &mut pos, 0).filter(|_| pos == tokens.len())
}

enum CfgPred {
    Test,
    /// `unix`, `feature="x"`
    Other(String),
    All(Vec<CfgPred>),
    Any(Vec<CfgPred>),
    Not(Vec<CfgPred>),
}

impl CfgPred {
    fn requires_test(&self) -> bool {
        match self {
            CfgPred::Test => true,
            CfgPred::Other(_) | CfgPred::Not(_) => false,
            CfgPred::All(v) => v.iter().any(CfgPred::requires_test),
            CfgPred::Any(v) => !v.is_empty() && v.iter().all(CfgPred::requires_test),
        }
    }

    fn holds(&self, test: bool, host: &str) -> Option<bool> {
        // Decided by one that is `value`, or by all that are not.
        let one = |v: &[CfgPred], value: bool| {
            let all: Vec<_> = v.iter().map(|c| c.holds(test, host)).collect();
            match all.contains(&Some(value)) {
                true => Some(value),
                false => all.iter().all(Option::is_some).then_some(!value),
            }
        };
        match self {
            CfgPred::Test => Some(test),
            CfgPred::Other(is) => settled(is, host),
            CfgPred::All(v) => one(v, false),
            CfgPred::Any(v) => one(v, true),
            CfgPred::Not(v) => v.first()?.holds(test, host).map(|h| !h),
        }
    }
}

/// What one option of a build for `os` is, where that is known.
fn settled(option: &str, os: &str) -> Option<bool> {
    let family = if cfg!(windows) { "windows" } else { "unix" };
    match option.split_once('=') {
        None if matches!(option, "true" | "false") => Some(option == "true"),
        // Miri takes a command of its own.
        None if option == "miri" => Some(crate::analyzer::setup::current().miri),
        None if !os.is_empty() && matches!(option, "unix" | "windows") => Some(option == family),
        Some(("target_os", is)) if !os.is_empty() => Some(is.trim_matches('"') == os),
        Some(("target_family", is)) if !os.is_empty() => Some(is.trim_matches('"') == family),
        _ => None,
    }
}

fn cfg_tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if matches!(c, '(' | ')' | ',' | '=') {
            out.push(c.to_string());
            i += 1;
        } else if c == '"' {
            let start = i;
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                i += if chars[i] == '\\' { 2 } else { 1 };
            }
            i += 1;
            out.push(chars[start..i.min(chars.len())].iter().collect());
        } else {
            let start = i;
            while i < chars.len() && !matches!(chars[i], '(' | ')' | ',' | '=' | '"') {
                i += 1;
            }
            out.push(chars[start..i].iter().collect());
        }
    }
    out
}

/// Deepest `all`/`any`/`not` nesting read. Real predicates nest a few
/// levels; a deeper one is not understood, so the item is not counted as
/// test-only (parsing, `requires_test` and dropping the predicate all
/// recurse, so the bound keeps hostile attributes off the stack).
const MAX_CFG_NESTING: usize = 64;

fn parse_cfg(t: &[String], pos: &mut usize, depth: usize) -> Option<CfgPred> {
    if depth > MAX_CFG_NESTING {
        return None;
    }
    let name = t.get(*pos)?.clone();
    *pos += 1;
    match t.get(*pos).map(String::as_str) {
        Some("(") => {
            *pos += 1;
            let mut args = Vec::new();
            while t.get(*pos).map(String::as_str) != Some(")") {
                args.push(parse_cfg(t, pos, depth + 1)?);
                if t.get(*pos).map(String::as_str) == Some(",") {
                    *pos += 1;
                }
            }
            *pos += 1;
            Some(match name.as_str() {
                "all" => CfgPred::All(args),
                "any" => CfgPred::Any(args),
                "not" => CfgPred::Not(args),
                _ => CfgPred::Other(name),
            })
        }
        Some("=") => {
            let value = t.get(*pos + 1).map_or("", String::as_str);
            *pos += 2;
            Some(CfgPred::Other(format!("{name}={value}")))
        }
        _ => Some(if name == "test" {
            CfgPred::Test
        } else {
            CfgPred::Other(name)
        }),
    }
}
