//! Regression tests for bugs found while integrating and reviewing 0.38.

use codeproof::analyzer::analyze_source;
use codeproof::language::Language;

fn rust_findings(test_body: &str) -> Vec<String> {
    let src = format!(
        "pub fn strip(p: &str) -> &str {{ p }}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        {test_body}\n    }}\n}}\n"
    );
    let a = analyze_source("src/lib.rs", Language::Rust, &src).unwrap();
    a.findings
        .iter()
        .map(|f| f.kind.rule_id().to_string())
        .collect()
}

// @req(CP-66)
#[test]
fn raw_strings_and_char_literals_do_not_hide_a_production_call_in_a_macro() {
    // A raw string ending in a backslash: the backslash does not escape the
    // quote, so `strip(...)` is the first argument, a production call.
    for body in [
        r#"assert_eq!(strip(r"\\?\c:\"), r"c:\");"#,
        r##"assert_eq!(strip(r#"a"\"#), r#"b\"#);"##,
        r#"assert_eq!(strip(br"x\" .len().to_string().as_str()), "1");"#,
        // A quote or comma in a char literal is not syntax.
        r#"assert_eq!(strip(&'"'.to_string()), "\"");"#,
        r#"assert_eq!(strip(&','.to_string()), ",");"#,
        r#"assert_eq!(strip(&'\''.to_string()), "'");"#,
        // The escaped forms were already right.
        r#"assert_eq!(strip("\\\\?\\c:\\"), "c:\\");"#,
    ] {
        let f = rust_findings(body);
        assert!(!f.iter().any(|r| r == "CP009"), "{body}: {f:?}");
    }
}

// @req(CP-66)
#[test]
fn constants_in_raw_strings_and_char_literals_are_still_disconnected() {
    // Positive controls: no production call, so CP009 must still fire.
    for body in [
        r#"assert_eq!(r"c:\", r"c:\");"#,
        r#"assert_eq!(',', ',');"#,
        r#"let a = 'x'; assert_eq!(a, 'x');"#,
    ] {
        let f = rust_findings(body);
        assert!(
            f.iter().any(|r| r == "CP009" || r == "CP004"),
            "{body}: {f:?}"
        );
    }
}

// @req(CP-66)
#[test]
fn a_coverage_path_in_a_sibling_directory_with_the_root_as_prefix_is_not_inside() {
    use codeproof::runtime::normalize_coverage_path;
    use std::path::Path;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("repo");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(d.path().join("repo2/src")).unwrap();
    std::fs::write(root.join("src/a.rs"), "").unwrap();
    std::fs::write(d.path().join("repo2/src/x.rs"), "").unwrap();
    let inside = normalize_coverage_path(&root, &root.join("src/a.rs").to_string_lossy());
    assert_eq!(inside, "src/a.rs");
    let sib = d.path().join("repo2/src/x.rs");
    let out = normalize_coverage_path(&root, &sib.to_string_lossy());
    assert_ne!(out, "2/src/x.rs");
    assert!(!out.starts_with('2'), "{out}");
    assert!(
        Path::new(&out).is_absolute() || out.contains("repo2"),
        "{out}"
    );
}

// @req(CP-66)
#[test]
fn an_unterminated_js_test_name_ending_in_a_multibyte_char_does_not_panic() {
    // Found by the `frontend` fuzz target: `js_name_text` sliced inside `é`.
    for (path, lang) in [
        ("src/main_test.js", Language::JavaScript),
        ("src/main.test.ts", Language::TypeScript),
    ] {
        let src = "it('é\n)\n";
        let result = std::panic::catch_unwind(|| analyze_source(path, lang, src));
        assert!(result.is_ok(), "{path}: analysis panicked");
    }
}
