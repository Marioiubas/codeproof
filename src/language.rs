use serde::{Deserialize, Serialize};
use std::path::Path;

/// Source languages supported by CodeProof's AST analyzers and mutation engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Rust,
    TypeScript,
    Tsx,
    JavaScript,
    Python,
    Go,
    Java,
}

impl Language {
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
            _ => None,
        }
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

        if normalized.contains("/tests/")
            || normalized.starts_with("tests/")
            || normalized.contains("/__tests__/")
            || normalized.starts_with("__tests__/")
            || normalized.contains("/src/test/")
            || normalized.starts_with("src/test/")
        {
            return true;
        }

        file_name.ends_with("_test.rs")
            || file_name.ends_with("_test.py")
            || file_name.ends_with("_test.go")
            || file_name.starts_with("test_") && file_name.ends_with(".py")
            || file_name.contains(".test.")
            || file_name.contains(".spec.")
            || (is_java_test_class_file(path) && !normalized.contains("src/main/"))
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
        }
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

/// True when a Rust attribute restricts the item to test builds:
/// `#[cfg(test)]`, `#[cfg(all(test, ...))]` or `#[cfg(any(test, test))]`.
/// `#[cfg(not(test))]`, `#[cfg(feature = "latest")]` and `#[cfg_attr(...)]` are not.
pub fn rust_cfg_is_test(attr: &str) -> bool {
    let compact: String = attr.chars().filter(|c| !c.is_whitespace()).collect();
    let Some(inner) = compact
        .strip_prefix("#[cfg(")
        .and_then(|r| r.strip_suffix(")]"))
    else {
        return false;
    };
    let tokens = cfg_tokens(inner);
    let mut pos = 0;
    match parse_cfg(&tokens, &mut pos) {
        Some(pred) if pos == tokens.len() => pred.requires_test(),
        _ => false,
    }
}

enum CfgPred {
    Test,
    Other,
    All(Vec<CfgPred>),
    Any(Vec<CfgPred>),
    Not,
}

impl CfgPred {
    fn requires_test(&self) -> bool {
        match self {
            CfgPred::Test => true,
            CfgPred::Other | CfgPred::Not => false,
            CfgPred::All(v) => v.iter().any(CfgPred::requires_test),
            CfgPred::Any(v) => !v.is_empty() && v.iter().all(CfgPred::requires_test),
        }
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

fn parse_cfg(t: &[String], pos: &mut usize) -> Option<CfgPred> {
    let name = t.get(*pos)?.clone();
    *pos += 1;
    match t.get(*pos).map(String::as_str) {
        Some("(") => {
            *pos += 1;
            let mut args = Vec::new();
            while t.get(*pos).map(String::as_str) != Some(")") {
                args.push(parse_cfg(t, pos)?);
                if t.get(*pos).map(String::as_str) == Some(",") {
                    *pos += 1;
                }
            }
            *pos += 1;
            Some(match name.as_str() {
                "all" => CfgPred::All(args),
                "any" => CfgPred::Any(args),
                "not" => CfgPred::Not,
                _ => CfgPred::Other,
            })
        }
        Some("=") => {
            *pos += 2;
            Some(CfgPred::Other)
        }
        _ => Some(if name == "test" {
            CfgPred::Test
        } else {
            CfgPred::Other
        }),
    }
}
