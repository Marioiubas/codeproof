//! Framework packs: assertion, skip and focus vocabularies as data.
//!
//! A pack names, for one language, the calls a test framework uses to
//! assert, exactly as a test writes them (`check.equal`, `Expect`,
//! `sinon.assert.calledWith`). A test that makes one of these calls is
//! credited with an assertion, as if it called an asserting helper.
//!
//! A pack also names what skips a test (CP002) and what focuses one
//! (CP016), read per language family:
//!
//! - `javascript`: a declaration root (`xit`, `fdescribe`) or, with a
//!   leading dot, a modifier (`.skip`, `.only`). A root ending in
//!   `describe`, `context` or `suite` declares a suite.
//! - `python`: an unconditional skip decorator (`pytest.mark.skip`).
//! - `java`, `kotlin`: an annotation, by simple or qualified name
//!   (`Disabled`, `org.junit.Ignore`).
//! - `csharp`: an attribute, with or without the `Attribute` suffix
//!   (`Ignore`, `Explicit`).
//! - `go`: a method on the test's handle (`Skip`, as in `t.Skip()`).
//! - `ruby`: an example method (`xit`, `pending`, `fit`).
//! - `rust`: an attribute (`ignore`, also inside `cfg_attr`).
//!
//! The structure around a name stays in code: a conditional skip
//! (`skipIf`, `skipif`, a `t.Skip()` under an `if`), TestNG's
//! `@Test(enabled = false)`, xUnit's `Skip = "…"`, RSpec metadata and
//! group prefixes, and Kotest's `x`/`f` prefixes.
//!
//! Packs ship built in (`packs/*.toml`) and are added per project in
//! `codeproof.toml`:
//!
//! ```toml
//! [[framework_pack]]
//! name = "house-asserts"
//! language = "python"
//! assertions = ["verify_response", "audit.expect"]
//! skips = ["quarantine"]
//!
//! [[framework_pack]]
//! name = "house-js"
//! language = "javascript"
//! skips = ["xscenario"]
//! focus = ["fscenario", ".solo"]
//! ```

use crate::language::Language;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// One framework's assertion, skip and focus vocabulary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameworkPack {
    pub name: String,
    /// `python`, `javascript` (also TypeScript), `go`, `java`, `rust`,
    /// `kotlin`, `csharp` or `ruby`.
    pub language: String,
    /// Calls that assert, exactly as written in a test.
    #[serde(default)]
    pub assertions: Vec<String>,
    /// Calls, annotations, decorators or attributes that skip a test
    /// (CP002), read as the module documentation says per language.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skips: Vec<String>,
    /// Calls or modifiers that focus a test, so the others stop running
    /// (CP016).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub focus: Vec<String>,
}

const BUILT_IN: &[&str] = &[
    include_str!("../packs/gomega.toml"),
    include_str!("../packs/pytest-check.toml"),
    include_str!("../packs/sinon.toml"),
    include_str!("../packs/hamkrest.toml"),
    include_str!("../packs/mocha-jest.toml"),
    include_str!("../packs/pytest-unittest.toml"),
    include_str!("../packs/go-testing.toml"),
    include_str!("../packs/junit.toml"),
    include_str!("../packs/junit-kotlin.toml"),
    include_str!("../packs/xunit-nunit-mstest.toml"),
    include_str!("../packs/rspec.toml"),
    include_str!("../packs/libtest.toml"),
];

/// The packs that ship with CodeProof.
pub fn built_in() -> Vec<FrameworkPack> {
    BUILT_IN
        .iter()
        .map(|t| toml::from_str(t).expect("built-in framework pack is valid TOML"))
        .collect()
}

/// The language family a pack's `language` names, or an error naming the
/// accepted values.
pub fn family(language: &str) -> Result<&'static str, String> {
    match language.trim().to_ascii_lowercase().as_str() {
        "python" | "py" => Ok("python"),
        "javascript" | "js" | "typescript" | "ts" | "tsx" => Ok("javascript"),
        "go" | "golang" => Ok("go"),
        "java" => Ok("java"),
        "rust" | "rs" => Ok("rust"),
        "kotlin" | "kt" => Ok("kotlin"),
        "csharp" | "c#" | "cs" => Ok("csharp"),
        "ruby" | "rb" => Ok("ruby"),
        other => Err(format!(
            "unknown framework pack language `{other}` (expected python, javascript, go, java, rust, kotlin, csharp or ruby)"
        )),
    }
}

/// The family of a source language.
pub fn language_family(l: Language) -> &'static str {
    match l {
        Language::Python => "python",
        Language::JavaScript | Language::TypeScript | Language::Tsx => "javascript",
        Language::Go => "go",
        Language::Java => "java",
        Language::Rust => "rust",
        Language::Kotlin => "kotlin",
        Language::CSharp => "csharp",
        Language::Ruby => "ruby",
    }
}

/// Asserting calls per language family, from the built-in packs and the
/// project's own. Blank names are ignored; whitespace inside a name is
/// removed, as callees are compared as written without it.
pub fn vocabulary(
    project: &[FrameworkPack],
) -> Result<BTreeMap<&'static str, BTreeSet<String>>, String> {
    let mut out: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
    for p in built_in().iter().chain(project) {
        let fam = family(&p.language).map_err(|e| format!("framework pack `{}`: {e}", p.name))?;
        for a in &p.assertions {
            let a: String = a.chars().filter(|c| !c.is_whitespace()).collect();
            if !a.is_empty() {
                out.entry(fam).or_default().insert(a);
            }
        }
    }
    Ok(out)
}

/// Skip and focus names for one language family.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Markers {
    pub skips: BTreeSet<String>,
    pub focus: BTreeSet<String>,
}

/// A skip or focus name as compared: whitespace removed, and an
/// annotation's `@` or an attribute's brackets dropped.
fn marker_name(raw: &str) -> String {
    let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    compact
        .trim_start_matches('@')
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string()
}

fn markers_of<'p>(
    packs: impl Iterator<Item = &'p FrameworkPack>,
) -> Result<BTreeMap<&'static str, Markers>, String> {
    let mut out: BTreeMap<&'static str, Markers> = BTreeMap::new();
    for p in packs {
        let fam = family(&p.language).map_err(|e| format!("framework pack `{}`: {e}", p.name))?;
        let m = out.entry(fam).or_default();
        for (names, into) in [(&p.skips, &mut m.skips), (&p.focus, &mut m.focus)] {
            for n in names {
                let n = marker_name(n);
                if !n.is_empty() && n != "." {
                    into.insert(n);
                }
            }
        }
    }
    Ok(out)
}

/// The skip and focus names of the built-in packs.
pub fn built_in_markers() -> &'static BTreeMap<&'static str, Markers> {
    static BUILT: OnceLock<BTreeMap<&'static str, Markers>> = OnceLock::new();
    BUILT.get_or_init(|| {
        markers_of(built_in().iter()).expect("built-in framework packs name known languages")
    })
}

/// The skip and focus names of the project's own packs, per family.
pub fn project_markers(
    project: &[FrameworkPack],
) -> Result<BTreeMap<&'static str, Markers>, String> {
    markers_of(project.iter())
}

thread_local! {
    /// The project's skip and focus names for the file this thread is
    /// analysing (see [`ProjectMarkers::enter`]).
    static PROJECT: RefCell<Option<(&'static str, Markers)>> = const { RefCell::new(None) };
}

/// While alive, the project's skip and focus names for one language family
/// are consulted on this thread, on top of the built-in packs.
#[must_use = "the names apply only while the guard is alive"]
pub struct ProjectMarkers {
    previous: Option<(&'static str, Markers)>,
}

impl ProjectMarkers {
    /// Applies `markers` (for `family`) until the guard is dropped.
    pub fn enter(family: &'static str, markers: Markers) -> Self {
        let previous = PROJECT.with(|p| p.borrow_mut().replace((family, markers)));
        Self { previous }
    }
}

impl Drop for ProjectMarkers {
    fn drop(&mut self) {
        let previous = self.previous.take();
        PROJECT.with(|p| *p.borrow_mut() = previous);
    }
}

fn has_marker(family: &str, name: &str, pick: fn(&Markers) -> &BTreeSet<String>) -> bool {
    let name = marker_name(name);
    if name.is_empty() {
        return false;
    }
    built_in_markers()
        .get(family)
        .is_some_and(|m| pick(m).contains(&name))
        || PROJECT.with(|p| {
            p.borrow()
                .as_ref()
                .is_some_and(|(f, m)| *f == family && pick(m).contains(&name))
        })
}

/// True when a pack names `name` as skipping a test in `family`.
pub fn is_skip(family: &str, name: &str) -> bool {
    has_marker(family, name, |m| &m.skips)
}

/// True when a pack names `name` as focusing a test in `family`.
pub fn is_focus(family: &str, name: &str) -> bool {
    has_marker(family, name, |m| &m.focus)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_packs_parse_and_name_known_languages() {
        let packs = built_in();
        assert_eq!(packs.len(), BUILT_IN.len());
        for p in &packs {
            assert!(family(&p.language).is_ok(), "{}", p.name);
            let empty = p.assertions.is_empty() && p.skips.is_empty() && p.focus.is_empty();
            // Gomega's assertions are read in code: no name of its own
            // checks anything. Any other pack without names is a mistake.
            assert_eq!(empty, p.name == "gomega", "{}", p.name);
        }
        assert!(is_skip("javascript", "xit"));
        assert!(is_skip("javascript", ".skip"));
        assert!(is_focus("javascript", ".only"));
        assert!(is_skip("java", "@Disabled"));
        assert!(is_skip("csharp", "[Ignore]"));
        assert!(!is_skip("javascript", "it"));
        assert!(!is_focus("python", ".only"));
    }

    #[test]
    fn project_packs_merge_and_bad_languages_are_named() {
        let own = FrameworkPack {
            name: "house".into(),
            language: "TypeScript".into(),
            assertions: vec![" audit . expect ".into(), "".into()],
            skips: vec!["xscenario".into()],
            focus: vec![".solo".into()],
        };
        let v = vocabulary(std::slice::from_ref(&own)).unwrap();
        assert!(v["javascript"].contains("audit.expect"));
        assert!(v["javascript"].contains("sinon.assert.calledWith"));
        assert!(!v["javascript"].contains(""));
        let bad = FrameworkPack {
            language: "cobol".into(),
            ..own
        };
        let err = vocabulary(std::slice::from_ref(&bad)).unwrap_err();
        assert!(err.contains("house") && err.contains("cobol"), "{err}");
        assert!(project_markers(std::slice::from_ref(&bad)).is_err());
    }

    #[test]
    fn project_markers_apply_only_while_entered() {
        let own = FrameworkPack {
            name: "house".into(),
            language: "js".into(),
            assertions: Vec::new(),
            skips: vec!["xscenario".into()],
            focus: vec![".solo".into()],
        };
        let m = project_markers(&[own])
            .unwrap()
            .remove("javascript")
            .unwrap();
        assert!(!is_skip("javascript", "xscenario"));
        {
            let _g = ProjectMarkers::enter("javascript", m);
            assert!(is_skip("javascript", "xscenario"));
            assert!(is_focus("javascript", ".solo"));
            assert!(!is_skip("python", "xscenario"));
        }
        assert!(!is_skip("javascript", "xscenario"));
    }
}
