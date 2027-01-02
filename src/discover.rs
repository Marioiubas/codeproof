use crate::analyzer::analyze_repo;
use crate::config::CodeProofConfig;
use crate::language::Language;
use crate::model::{DiscoveredRequirement, TestCase};
use anyhow::Result;
use owo_colors::OwoColorize;
use std::collections::HashMap;
use std::path::Path;
use tree_sitter::Node;

/// Infers candidate `[[requirements]]` entries from production source modules,
/// their public/exported symbols, and matching test cases.
pub fn discover_requirements(
    root: &Path,
    config: &CodeProofConfig,
) -> Result<Vec<DiscoveredRequirement>> {
    crate::analyzer::with_large_stack(|| discover_requirements_inner(root, config))
}

fn discover_requirements_inner(
    root: &Path,
    config: &CodeProofConfig,
) -> Result<Vec<DiscoveredRequirement>> {
    let (files, analyses) = analyze_repo(root, config)?;
    let all_tests: Vec<TestCase> = analyses.into_iter().flat_map(|a| a.tests).collect();

    let mut id_counts: HashMap<String, usize> = HashMap::new();
    let mut discovered = Vec::new();

    for file in &files {
        if Language::is_test_file(Path::new(&file.rel_path)) {
            continue;
        }
        let stem = Path::new(&file.rel_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("module");

        if matches!(stem, "lib" | "main" | "mod" | "index" | "__init__") {
            continue;
        }

        let public_symbols = extract_public_symbols(file.language, &file.source);
        if public_symbols.is_empty() {
            continue;
        }

        let prefix = module_id_prefix(stem);
        let next_num = id_counts
            .entry(prefix.clone())
            .and_modify(|n| *n += 1)
            .or_insert(1);
        let id = format!("{prefix}-{next_num:02}");

        let matched_tests = match_tests_to_file(&file.rel_path, stem, &public_symbols, &all_tests);
        let covered = !matched_tests.is_empty();
        let title = format!("{} module behavior", humanize_stem(stem));

        discovered.push(DiscoveredRequirement {
            id,
            title,
            files: vec![file.rel_path.clone()],
            suggested_tests: matched_tests,
            public_symbols,
            covered,
        });
    }

    Ok(discovered)
}

fn module_id_prefix(stem: &str) -> String {
    let cleaned: String = stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase();
    if cleaned.is_empty() {
        "REQ".to_string()
    } else if cleaned.len() > 8 {
        cleaned[..8].to_string()
    } else {
        cleaned
    }
}

fn humanize_stem(stem: &str) -> String {
    let mut out = String::new();
    let mut cap_next = true;
    for ch in stem.chars() {
        if ch == '_' || ch == '-' {
            out.push(' ');
            cap_next = true;
        } else if cap_next {
            out.push(ch.to_ascii_uppercase());
            cap_next = false;
        } else {
            out.push(ch);
        }
    }
    out
}

fn match_tests_to_file(
    rel_path: &str,
    stem: &str,
    public_symbols: &[String],
    tests: &[TestCase],
) -> Vec<String> {
    let lower_stem = stem.to_ascii_lowercase();
    let mut matched = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let symbols: Vec<String> = public_symbols
        .iter()
        .map(|sym| sym.to_ascii_lowercase())
        .filter(|s| s.len() >= 4)
        .collect();

    for tc in tests {
        let tc_file_stem = Path::new(&tc.file)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let tc_name_lower = tc.name.to_ascii_lowercase();

        let same_file = tc.file == rel_path;
        let matching_test_filename = tc_file_stem == format!("{lower_stem}_test")
            || tc_file_stem == format!("test_{lower_stem}")
            || tc_file_stem == format!("{lower_stem}.test")
            || tc_file_stem == format!("{lower_stem}.spec")
            || tc_file_stem == format!("{lower_stem}test")
            || tc_file_stem == format!("{lower_stem}tests");
        let name_mentions_stem = tc_name_lower.contains(&lower_stem);
        let name_mentions_symbol = symbols.iter().any(|s| tc_name_lower.contains(s.as_str()));

        // `file::name`: the matcher reads it as an exact test, never as a
        // path or glob, whatever the name contains.
        let reference = crate::matcher::qualified_name(tc);
        if (same_file || matching_test_filename || name_mentions_stem || name_mentions_symbol)
            && seen.insert(reference.clone())
        {
            matched.push(reference);
        }
    }
    matched
}

fn extract_public_symbols(lang: Language, source: &str) -> Vec<String> {
    let Ok(tree) = crate::analyzer::parse_guarded(lang, source) else {
        return Vec::new();
    };
    let mut symbols = Vec::new();
    let fam = crate::walk::Links::new(tree.root_node());
    crate::walk::preorder(tree.root_node(), |node, _| {
        public_symbol_at(node, &fam, lang, source, &mut symbols)
    });
    // First occurrences, in order.
    let mut seen = std::collections::HashSet::new();
    symbols.retain(|s| seen.insert(s.clone()));
    symbols
}

/// Records the public symbol `node` defines; says whether to look inside it.
fn public_symbol_at<'t>(
    node: Node<'t>,
    fam: &crate::walk::Links<'t>,
    lang: Language,
    source: &str,
    out: &mut Vec<String>,
) -> crate::walk::Visit {
    use crate::walk::Visit;
    match lang {
        Language::Rust => {
            if node.kind() == "mod_item" {
                let is_cfg_test = {
                    let mut prev = fam.prev_sibling(node);
                    let mut found = false;
                    while let Some(p) = prev {
                        if p.kind() == "attribute_item" {
                            let txt = p.utf8_text(source.as_bytes()).unwrap_or("");
                            if crate::language::rust_cfg_is_test(txt) {
                                found = true;
                                break;
                            }
                        } else if p.kind() != "line_comment" && p.kind() != "block_comment" {
                            break;
                        }
                        prev = fam.prev_sibling(p);
                    }
                    found
                };
                if is_cfg_test {
                    return Visit::Skip;
                }
            }
            if node.kind() == "function_item" {
                let text = node.utf8_text(source.as_bytes()).unwrap_or("");
                if text.trim_start().starts_with("pub ")
                    && let Some(name) = node.child_by_field_name("name")
                {
                    push_unique(out, name.utf8_text(source.as_bytes()).unwrap_or(""));
                }
                return Visit::Skip;
            }
        }
        Language::TypeScript | Language::Tsx | Language::JavaScript => {
            if node.kind() == "function_declaration"
                && fam
                    .parent(node)
                    .is_some_and(|p| p.kind() == "export_statement")
                && let Some(name) = node.child_by_field_name("name")
            {
                push_unique(out, name.utf8_text(source.as_bytes()).unwrap_or(""));
                return Visit::Skip;
            }
        }
        Language::Python => {
            if node.kind() == "function_definition"
                && fam.parent(node).is_some_and(|p| p.kind() == "module")
                && let Some(name) = node.child_by_field_name("name")
            {
                let sym = name.utf8_text(source.as_bytes()).unwrap_or("");
                if !sym.starts_with('_') && !sym.starts_with("test_") {
                    push_unique(out, sym);
                }
                return Visit::Skip;
            }
        }
        Language::Go => {
            if (node.kind() == "function_declaration" || node.kind() == "method_declaration")
                && let Some(name) = node.child_by_field_name("name")
            {
                let sym = name.utf8_text(source.as_bytes()).unwrap_or("");
                if sym.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                    && !sym.starts_with("Test")
                {
                    push_unique(out, sym);
                }
                return Visit::Skip;
            }
        }
        Language::Kotlin => {
            if node.kind() == "function_declaration" {
                let text = node.utf8_text(source.as_bytes()).unwrap_or("");
                let head = text.split('(').next().unwrap_or("");
                if !head.contains("private ")
                    && !head.contains("internal ")
                    && !head.contains('@')
                    && let Some(name) = node.child_by_field_name("name")
                {
                    push_unique(out, name.utf8_text(source.as_bytes()).unwrap_or(""));
                }
                return Visit::Skip;
            }
        }
        Language::CSharp => {
            if node.kind() == "method_declaration" {
                let text = node.utf8_text(source.as_bytes()).unwrap_or("");
                let head = text.split('(').next().unwrap_or("");
                if head.contains("public ")
                    && !head.contains('[')
                    && let Some(name) = node.child_by_field_name("name")
                {
                    push_unique(out, name.utf8_text(source.as_bytes()).unwrap_or(""));
                }
                return Visit::Skip;
            }
        }
        Language::Ruby => {
            if node.kind() == "method"
                && let Some(name) = node.child_by_field_name("name")
            {
                let sym = name.utf8_text(source.as_bytes()).unwrap_or("");
                if !sym.starts_with('_') && !sym.starts_with("test_") && sym != "initialize" {
                    push_unique(out, sym);
                }
                return Visit::Skip;
            }
        }
        Language::Java => {
            if node.kind() == "method_declaration" {
                let text = node.utf8_text(source.as_bytes()).unwrap_or("");
                if text.contains("public ")
                    && let Some(name) = node.child_by_field_name("name")
                {
                    push_unique(out, name.utf8_text(source.as_bytes()).unwrap_or(""));
                }
                return Visit::Skip;
            }
        }
    }

    Visit::Descend
}

/// Records a symbol; [`extract_public_symbols`] drops repeats.
fn push_unique(out: &mut Vec<String>, sym: &str) {
    if !sym.is_empty() {
        out.push(sym.to_string());
    }
}

/// Renders discovered requirements as a complete, valid `codeproof.toml` document.
pub fn render_discovered_toml(
    project_name: &str,
    test_command: Option<&str>,
    items: &[DiscoveredRequirement],
) -> String {
    use crate::config::toml_string;
    let mut out = String::new();
    out.push_str("# This file says which tests run and what they have to show. A gate that judges\n# changes needs it under `[protect] paths` of its policy: docs/EVIDENCE_INTEGRITY.md\n");
    out.push_str(&format!(
        "[project]\nname = {}\n",
        toml_string(project_name)
    ));
    match test_command {
        Some(cmd) => out.push_str(&format!("test_command = {}\n", toml_string(cmd))),
        None => out.push_str(
            "# No test runner detected. Set the command that runs your tests, for example:\n# test_command = \"cargo test\"\n",
        ),
    }
    out.push_str(
        "# Untracked build output and dependencies are left out without being listed.\n# A pattern here also leaves out files git tracks:\n# exclude = [\"generated/**\"]\n\n",
    );
    out.push_str(
        "[thresholds]\nmax_placeholders = 0\nmax_skipped_tests = 0\nmax_weak_tests = 0\nmax_secrets = 0\nrequire_all_requirements = true\n# Uncomment to require mutation evidence (run `codeproof verify --mutate`):\n# min_mutation_score = 70.0\n\n",
    );

    if items.is_empty() {
        out.push_str(
            "# No public modules were discovered. Declare requirements by hand and tag tests\n# with `@req(ID)` in a comment, for example:\n#\n# [[requirements]]\n# id = \"AUTH-01\"\n# title = \"Expired sessions are rejected\"\n# files = [\"src/session.rs\"]\n# tests = [\"AUTH-01\"]\n# min_assertions = 1\n",
        );
    }
    for item in items {
        out.push_str("[[requirements]]\n");
        out.push_str(&format!("id = {}\n", toml_string(&item.id)));
        out.push_str(&format!("title = {}\n", toml_string(&item.title)));
        out.push_str("criticality = \"high\"\n");
        let files_list: Vec<String> = item.files.iter().map(|f| toml_string(f)).collect();
        out.push_str(&format!("files = [{}]\n", files_list.join(", ")));
        let mut patterns = vec![toml_string(&item.id)];
        for t in &item.suggested_tests {
            patterns.push(toml_string(t));
        }
        out.push_str(&format!("tests = [{}]\n", patterns.join(", ")));
        out.push_str("min_assertions = 1\n\n");
    }

    out
}

/// Renders discovered requirements for terminal display.
pub fn render_discovered_terminal(items: &[DiscoveredRequirement]) -> String {
    if items.is_empty() {
        return "No public module requirements discovered.\n".to_string();
    }
    let mut out = format!(
        "{} ({} module(s))\n\n",
        "Discovered Requirement Candidates".bold(),
        items.len()
    );
    for item in items {
        let badge = if item.covered {
            "MAPPED".green().bold().to_string()
        } else {
            "NO TESTS".yellow().bold().to_string()
        };
        out.push_str(&format!(
            "  {:<10} [{}]  {}  ({})\n",
            item.id.bold(),
            badge,
            crate::term::sanitize(&item.title),
            crate::term::sanitize(&item.files.join(", ")).dimmed()
        ));
        if !item.public_symbols.is_empty() {
            out.push_str(&format!(
                "             symbols: {}\n",
                crate::term::sanitize(&item.public_symbols.join(", ")).dimmed()
            ));
        }
        if !item.suggested_tests.is_empty() {
            out.push_str(&format!(
                "             tests  : {}\n",
                crate::term::sanitize(&item.suggested_tests.join(", "))
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn discovered_toml_roundtrips_into_valid_config() {
        let demo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/demo-auth");
        let (cfg, _) = CodeProofConfig::load(&demo, None).unwrap();
        let items = discover_requirements(&demo, &cfg).unwrap();
        assert_eq!(items.len(), 5);
        let toml_text = render_discovered_toml("demo-auth", Some("cargo test"), &items);
        let reparsed: CodeProofConfig = toml::from_str(&toml_text).expect("valid TOML");
        assert_eq!(reparsed.requirements.len(), 5);
    }

    // @req(CP-66)
    #[test]
    fn public_symbols_after_a_50k_deep_item_are_found_on_an_8mb_stack() {
        let src = |n: usize| {
            format!(
                "pub const X: i32 = {}1{};\npub fn after() {{}}\nfn private() {{}}\n",
                "(".repeat(n),
                ")".repeat(n)
            )
        };
        assert_eq!(extract_public_symbols(Language::Rust, &src(1)), ["after"]);
        let deep = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn(move || extract_public_symbols(Language::Rust, &src(60_000)))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(deep, ["after"]);
    }
}
