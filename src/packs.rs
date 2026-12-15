//! Framework packs: assertion vocabularies as data.
//!
//! A pack names, for one language, the calls a test framework uses to
//! assert, exactly as a test writes them (`check.equal`, `Expect`,
//! `sinon.assert.calledWith`). A test that makes one of these calls is
//! credited with an assertion, as if it called an asserting helper.
//!
//! Packs ship built in (`packs/*.toml`) and are added per project in
//! `codeproof.toml`:
//!
//! ```toml
//! [[framework_pack]]
//! name = "house-asserts"
//! language = "python"
//! assertions = ["verify_response", "audit.expect"]
//! ```

use crate::language::Language;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// One framework's assertion vocabulary.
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
}

const BUILT_IN: &[&str] = &[
    include_str!("../packs/gomega.toml"),
    include_str!("../packs/pytest-check.toml"),
    include_str!("../packs/sinon.toml"),
    include_str!("../packs/hamkrest.toml"),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_packs_parse_and_name_known_languages() {
        let packs = built_in();
        assert_eq!(packs.len(), BUILT_IN.len());
        for p in &packs {
            assert!(family(&p.language).is_ok(), "{}", p.name);
            assert!(!p.assertions.is_empty(), "{}", p.name);
        }
    }

    #[test]
    fn project_packs_merge_and_bad_languages_are_named() {
        let own = FrameworkPack {
            name: "house".into(),
            language: "TypeScript".into(),
            assertions: vec![" audit . expect ".into(), "".into()],
        };
        let v = vocabulary(std::slice::from_ref(&own)).unwrap();
        assert!(v["javascript"].contains("audit.expect"));
        assert!(v["javascript"].contains("sinon.assert.calledWith"));
        assert!(!v["javascript"].contains(""));
        let bad = FrameworkPack {
            language: "cobol".into(),
            ..own
        };
        let err = vocabulary(&[bad]).unwrap_err();
        assert!(err.contains("house") && err.contains("cobol"), "{err}");
    }
}
