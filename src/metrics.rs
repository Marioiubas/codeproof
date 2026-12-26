use crate::analyzer::ScannedFile;
use crate::language::Language;
use crate::model::{FunctionComplexity, QualityMetrics, TestCase};
use crate::walk::{Visit, preorder};
use std::path::Path;
use tree_sitter::Node;

/// Computes cyclomatic complexity hotspots and test assertion density across the repository.
pub fn compute_quality_metrics(
    files: &[ScannedFile],
    tests: &[TestCase],
    complexity_threshold: usize,
) -> QualityMetrics {
    crate::analyzer::with_large_stack(|| {
        compute_quality_metrics_inner(files, tests, complexity_threshold)
    })
}

fn compute_quality_metrics_inner(
    files: &[ScannedFile],
    tests: &[TestCase],
    complexity_threshold: usize,
) -> QualityMetrics {
    let active_tests: Vec<&TestCase> = tests.iter().filter(|t| !t.skipped).collect();
    let avg_assertions_per_test = if active_tests.is_empty() {
        0.0
    } else {
        let total: usize = active_tests.iter().map(|t| t.assertions).sum();
        ((total as f64 / active_tests.len() as f64) * 100.0).round() / 100.0
    };

    let mut all_functions = Vec::new();
    let declared_tests = crate::analyzer::declared_test_modules(files);
    for file in files {
        if Language::is_test_file(Path::new(&file.rel_path))
            || declared_tests.contains(&file.rel_path)
        {
            continue;
        }
        let Ok(tree) = crate::analyzer::parse_guarded(file.language, &file.source) else {
            continue;
        };
        collect_function_complexities(
            tree.root_node(),
            file.language,
            &file.rel_path,
            &file.source,
            &mut all_functions,
        );
    }

    let max_function_complexity = all_functions
        .iter()
        .map(|f| f.complexity)
        .max()
        .unwrap_or(0);
    let avg_function_complexity = if all_functions.is_empty() {
        0.0
    } else {
        let sum: usize = all_functions.iter().map(|f| f.complexity).sum();
        ((sum as f64 / all_functions.len() as f64) * 100.0).round() / 100.0
    };

    let mut high_complexity_functions: Vec<FunctionComplexity> = all_functions
        .into_iter()
        .filter(|f| f.complexity >= complexity_threshold)
        .collect();
    high_complexity_functions.sort_by(|a, b| {
        b.complexity
            .cmp(&a.complexity)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });
    high_complexity_functions.truncate(10);

    QualityMetrics {
        avg_assertions_per_test,
        max_function_complexity,
        avg_function_complexity,
        high_complexity_functions,
    }
}

fn collect_function_complexities(
    root: Node<'_>,
    lang: Language,
    file: &str,
    source: &str,
    out: &mut Vec<FunctionComplexity>,
) {
    let fam = crate::walk::Links::new(root);
    preorder(root, |node, _| {
        function_complexity_at(node, &fam, lang, file, source, out)
    });
}

/// Records the complexity of a function at `node`; says whether to look
/// inside it (functions are not searched for nested ones).
fn function_complexity_at<'t>(
    node: Node<'t>,
    fam: &crate::walk::Links<'t>,
    lang: Language,
    file: &str,
    source: &str,
    out: &mut Vec<FunctionComplexity>,
) -> Visit {
    // Skip #[cfg(test)] modules and #[test] functions in Rust
    if lang == Language::Rust && (node.kind() == "mod_item" || node.kind() == "function_item") {
        let mut prev = fam.prev_sibling(node);
        while let Some(p) = prev {
            if p.kind() == "attribute_item" {
                let txt = p.utf8_text(source.as_bytes()).unwrap_or("");
                if crate::language::rust_cfg_is_test(txt) || txt.contains("test]") {
                    return Visit::Skip;
                }
            } else if p.kind() != "line_comment" && p.kind() != "block_comment" {
                break;
            }
            prev = fam.prev_sibling(p);
        }
    }

    let is_fn = matches!(
        (lang, node.kind()),
        (Language::Rust, "function_item")
            | (
                Language::TypeScript | Language::Tsx | Language::JavaScript,
                "function_declaration" | "method_definition"
            )
            | (Language::Python, "function_definition")
            | (Language::Go, "function_declaration" | "method_declaration")
            | (
                Language::Java,
                "method_declaration" | "constructor_declaration"
            )
    );

    if is_fn {
        let name = node
            .child_by_field_name("name")
            .and_then(|n| n.utf8_text(source.as_bytes()).ok())
            .unwrap_or("<anonymous>")
            .to_string();
        if let Some(body) = node.child_by_field_name("body") {
            let complexity = 1 + count_decision_points(body, source);
            out.push(FunctionComplexity {
                file: file.to_string(),
                name,
                line: node.start_position().row + 1,
                complexity,
            });
        }
        return Visit::Skip;
    }
    Visit::Descend
}

fn count_decision_points(body: Node<'_>, source: &str) -> usize {
    let mut count = 0;
    preorder(body, |node, _| {
        count += decision_points_at(node, source);
        Visit::Descend
    });
    count
}

/// The decision points `node` itself adds.
fn decision_points_at(node: Node<'_>, source: &str) -> usize {
    match node.kind() {
        "if_expression"
        | "if_statement"
        | "elif_clause"
        | "match_arm"
        | "switch_case"
        | "expression_case"
        | "communication_case"
        | "for_expression"
        | "for_statement"
        | "enhanced_for_statement"
        | "for_in_statement"
        | "while_expression"
        | "while_statement"
        | "loop_expression"
        | "do_statement"
        | "conditional_expression"
        | "ternary_expression"
        | "catch_clause"
        | "except_clause" => 1,
        "binary_expression" | "boolean_operator" => node
            .child_by_field_name("operator")
            .and_then(|op| op.utf8_text(source.as_bytes()).ok())
            .map(|txt| usize::from(matches!(txt, "&&" | "||" | "and" | "or")))
            .unwrap_or(0),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_cyclomatic_complexity_and_assertion_density() {
        let files = vec![
            ScannedFile {
                abs_path: "src/logic.rs".into(),
                rel_path: "src/logic.rs".to_string(),
                language: Language::Rust,
                source: r#"
pub fn classify(x: i32, flag: bool) -> &'static str {
    if x > 10 && flag {
        "high"
    } else if x > 0 || !flag {
        "mid"
    } else {
        "low"
    }
}
"#
                .to_string(),
            },
            ScannedFile {
                abs_path: "src/py_logic.py".into(),
                rel_path: "src/py_logic.py".to_string(),
                language: Language::Python,
                source: "def decide(a, b):\n    if a and b:\n        return 1\n    return 0\n"
                    .to_string(),
            },
        ];
        let tests = vec![
            TestCase {
                only_stand_ins: false,
                reported_as: Vec::new(),
                scope: Vec::new(),
                titles: Vec::new(),
                name: "t1".into(),
                file: "src/logic.rs".into(),
                line: 1,
                end_line: 1,
                assertions: 3,
                skipped: false,
                requirement_ids: vec![],
                kind: Default::default(),
            },
            TestCase {
                only_stand_ins: false,
                reported_as: Vec::new(),
                scope: Vec::new(),
                titles: Vec::new(),
                name: "t2".into(),
                file: "src/logic.rs".into(),
                line: 2,
                end_line: 2,
                assertions: 1,
                skipped: false,
                requirement_ids: vec![],
                kind: Default::default(),
            },
        ];

        let metrics = compute_quality_metrics(&files, &tests, 3);
        assert_eq!(metrics.avg_assertions_per_test, 2.0);
        // classify: 1 + if + && + else if + || = 5
        assert_eq!(metrics.max_function_complexity, 5);
        assert_eq!(metrics.high_complexity_functions.len(), 2);
        assert_eq!(metrics.high_complexity_functions[0].name, "classify");
    }

    fn deep_files(n: usize) -> Vec<ScannedFile> {
        let (o, c) = ("(".repeat(n), ")".repeat(n));
        vec![
            ScannedFile {
                abs_path: "src/deep.rs".into(),
                rel_path: "src/deep.rs".to_string(),
                language: Language::Rust,
                source: format!(
                    "fn deep(a: bool, b: bool) -> bool {{\n    let x = {o}a{c};\n    if x && b {{ true }} else {{ false }}\n}}\n"
                ),
            },
            ScannedFile {
                abs_path: "src/deep.py".into(),
                rel_path: "src/deep.py".to_string(),
                language: Language::Python,
                source: format!(
                    "x = {o}1{c}\ndef deep(a, b):\n    y = {o}a{c}\n    if y or b:\n        return 1\n    return 0\n"
                ),
            },
        ]
    }

    // @req(CP-66)
    #[test]
    fn complexity_of_a_50k_deep_file_is_counted_on_an_8mb_stack() {
        let shallow = compute_quality_metrics_inner(&deep_files(1), &[], 1);
        let deep = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn(|| compute_quality_metrics_inner(&deep_files(60_000), &[], 1))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(shallow.max_function_complexity, 3);
        assert_eq!(deep, shallow);
    }
}
