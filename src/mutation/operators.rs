use crate::analyzer::ScannedFile;
use crate::git_diff::DiffScope;
use crate::language::Language;
use crate::model::Mutant;
use std::collections::BTreeMap;
use std::path::Path;
use tree_sitter::Node;

/// Generated mutant candidates along with the total eligible population before capping.
#[derive(Debug, Clone)]
pub struct GeneratedMutants {
    pub eligible_candidates: usize,
    pub selected: Vec<Mutant>,
}

/// Discovers AST-guided mutation candidates across non-test source files.
/// When `diff_scope` is provided, only mutants whose line falls inside changed hunks are kept.
/// Mutants are evenly distributed across files up to `max_mutants`.
pub fn generate_mutants(
    files: &[ScannedFile],
    filter: Option<&str>,
    max_mutants: usize,
    diff_scope: Option<&DiffScope>,
) -> GeneratedMutants {
    generate_mutants_scoped(files, filter, max_mutants, diff_scope, &|_| true)
}

/// [`generate_mutants`], keeping only the candidates `keep` accepts (before
/// the cap, so the budget goes to mutants in scope).
pub fn generate_mutants_scoped(
    files: &[ScannedFile],
    filter: Option<&str>,
    max_mutants: usize,
    diff_scope: Option<&DiffScope>,
    keep: &(dyn Fn(&Mutant) -> bool + Sync),
) -> GeneratedMutants {
    crate::analyzer::with_large_stack(|| {
        generate_mutants_inner(files, filter, max_mutants, diff_scope, keep)
    })
}

fn generate_mutants_inner(
    files: &[ScannedFile],
    filter: Option<&str>,
    max_mutants: usize,
    diff_scope: Option<&DiffScope>,
    keep: &(dyn Fn(&Mutant) -> bool + Sync),
) -> GeneratedMutants {
    let mut per_file: BTreeMap<String, Vec<Mutant>> = BTreeMap::new();
    // `#[cfg(test)] mod tests;` files are test code whatever their name.
    let declared_tests = crate::analyzer::declared_test_modules(files);

    for file in files {
        if Language::is_test_file(Path::new(&file.rel_path))
            || declared_tests.contains(&file.rel_path)
        {
            continue;
        }
        if let Some(substr) = filter
            && !file.rel_path.contains(substr)
        {
            continue;
        }
        if let Some(scope) = diff_scope
            && !scope.touches_file(&file.rel_path)
        {
            continue;
        }

        // Too deeply nested: no mutants (the file is reported unanalysed).
        let Ok(tree) = crate::analyzer::parse_guarded(file.language, &file.source) else {
            continue;
        };

        let mut candidates = Vec::new();
        collect_mutants(
            tree.root_node(),
            file.language,
            &file.rel_path,
            &file.source,
            &mut candidates,
        );

        if let Some(scope) = diff_scope {
            candidates.retain(|m| scope.touches_line(&m.file, m.line));
        }
        candidates.retain(|m| keep(m));

        if !candidates.is_empty() {
            per_file.insert(file.rel_path.clone(), candidates);
        }
    }

    let eligible_candidates: usize = per_file.values().map(|v| v.len()).sum();
    if max_mutants == 0 {
        return GeneratedMutants {
            eligible_candidates,
            selected: Vec::new(),
        };
    }

    // Round-robin distribute across files so a single huge file doesn't consume the entire budget.
    let mut selected = Vec::new();
    let mut index = 0usize;
    loop {
        let mut added_in_round = false;
        for candidates in per_file.values() {
            if let Some(m) = candidates.get(index) {
                selected.push(m.clone());
                added_in_round = true;
                if selected.len() >= max_mutants {
                    return GeneratedMutants {
                        eligible_candidates,
                        selected,
                    };
                }
            }
        }
        if !added_in_round {
            break;
        }
        index += 1;
    }

    GeneratedMutants {
        eligible_candidates,
        selected,
    }
}

/// Every mutant candidate in the file under `root`, in document order.
fn collect_mutants(
    root: Node<'_>,
    lang: Language,
    file: &str,
    source: &str,
    out: &mut Vec<Mutant>,
) {
    let fam = crate::walk::Links::new(root);
    crate::walk::preorder_with(root, false, |node, in_fn_body| {
        collect_node_mutants(node, &fam, lang, file, source, *in_fn_body, out)
    });
}

/// The mutants at one node; returns whether its children are in a
/// function body, or `None` to skip them.
fn collect_node_mutants<'t>(
    node: Node<'t>,
    fam: &crate::walk::Links<'t>,
    lang: Language,
    file: &str,
    source: &str,
    in_fn_body: bool,
    out: &mut Vec<Mutant>,
) -> Option<bool> {
    // Skip #[cfg(test)] and #[test] items in Rust
    if lang == Language::Rust && (node.kind() == "mod_item" || node.kind() == "function_item") {
        let mut prev = fam.prev_sibling(node);
        while let Some(p) = prev {
            if p.kind() == "attribute_item" {
                let txt = p.utf8_text(source.as_bytes()).unwrap_or("");
                if crate::language::rust_cfg_is_test(txt) || txt.contains("test]") {
                    return None;
                }
            } else if p.kind() != "line_comment" && p.kind() != "block_comment" {
                break;
            }
            prev = fam.prev_sibling(p);
        }
    }

    let entering_fn_body = match lang {
        Language::Rust => {
            node.kind() == "block"
                && fam.parent(node).is_some_and(|p| {
                    p.kind() == "function_item" || p.kind() == "closure_expression"
                })
        }
        Language::TypeScript | Language::Tsx | Language::JavaScript => {
            node.kind() == "statement_block"
                && fam.parent(node).is_some_and(|p| {
                    matches!(
                        p.kind(),
                        "function_declaration"
                            | "method_definition"
                            | "arrow_function"
                            | "function_expression"
                    )
                })
        }
        Language::Python => {
            node.kind() == "block"
                && fam
                    .parent(node)
                    .is_some_and(|p| p.kind() == "function_definition")
        }
        Language::Go => {
            node.kind() == "block"
                && fam.parent(node).is_some_and(|p| {
                    matches!(
                        p.kind(),
                        "function_declaration" | "method_declaration" | "func_literal"
                    )
                })
        }
        Language::Java => {
            node.kind() == "block"
                && fam.parent(node).is_some_and(|p| {
                    matches!(
                        p.kind(),
                        "method_declaration" | "constructor_declaration" | "lambda_expression"
                    )
                })
        }
        Language::Kotlin => node.kind() == "function_body",
        Language::CSharp => {
            matches!(node.kind(), "block" | "arrow_expression_clause")
                && fam.parent(node).is_some_and(|p| {
                    matches!(
                        p.kind(),
                        "method_declaration"
                            | "constructor_declaration"
                            | "local_function_statement"
                            | "accessor_declaration"
                            | "operator_declaration"
                    )
                })
        }
        Language::Ruby => {
            node.kind() == "body_statement"
                && fam
                    .parent(node)
                    .is_some_and(|p| matches!(p.kind(), "method" | "singleton_method"))
        }
    };

    let active_body = in_fn_body || entering_fn_body;

    if active_body {
        match lang {
            Language::Rust => try_rust_mutation(node, file, source, out),
            Language::TypeScript | Language::Tsx | Language::JavaScript => {
                try_js_mutation(node, file, source, out)
            }
            Language::Python => try_python_mutation(node, file, source, out),
            Language::Go => try_go_mutation(node, file, source, out),
            Language::Java => try_java_mutation(node, file, source, out),
            Language::Kotlin => try_kotlin_mutation(node, file, source, out),
            Language::CSharp => try_csharp_mutation(node, file, source, out),
            Language::Ruby => try_ruby_mutation(node, file, source, out),
        }
    }

    Some(active_body)
}

fn c_like_binary_replacement(op: &str, allow_add: bool) -> Option<(&'static str, &'static str)> {
    match op {
        ">=" => Some((">", "boundary_rel_ge_to_gt")),
        ">" => Some((">=", "boundary_rel_gt_to_ge")),
        "<=" => Some(("<", "boundary_rel_le_to_lt")),
        "<" => Some(("<=", "boundary_rel_lt_to_le")),
        "===" => Some(("!==", "equality_strict_eq_to_ne")),
        "!==" => Some(("===", "equality_strict_ne_to_eq")),
        "==" => Some(("!=", "equality_eq_to_ne")),
        "!=" => Some(("==", "equality_ne_to_eq")),
        "&&" => Some(("||", "logical_and_to_or")),
        "||" => Some(("&&", "logical_or_to_and")),
        "+" if allow_add => Some(("-", "arith_add_to_sub")),
        "-" => Some(("+", "arith_sub_to_add")),
        "*" => Some(("/", "arith_mul_to_div")),
        "/" => Some(("*", "arith_div_to_mul")),
        _ => None,
    }
}

fn try_unary_bang_mutation(node: Node<'_>, file: &str, source: &str, out: &mut Vec<Mutant>) {
    if let Some(op_node) = node
        .child_by_field_name("operator")
        .or_else(|| node.child(0))
    {
        let txt = op_node.utf8_text(source.as_bytes()).unwrap_or("");
        if txt == "!" {
            push_mutant(out, file, op_node, "!", "", "unary_not_remove");
        }
    }
}

fn try_rust_mutation(node: Node<'_>, file: &str, source: &str, out: &mut Vec<Mutant>) {
    match node.kind() {
        "binary_expression" => {
            if let Some(op_node) = node.child_by_field_name("operator") {
                let op = op_node.utf8_text(source.as_bytes()).unwrap_or("");
                if let Some((repl, op_name)) = c_like_binary_replacement(op, true) {
                    push_mutant(out, file, op_node, op, repl, op_name);
                }
            }
        }
        "unary_expression" => try_unary_bang_mutation(node, file, source, out),
        "boolean_literal" => {
            let txt = node.utf8_text(source.as_bytes()).unwrap_or("");
            if txt == "true" {
                push_mutant(out, file, node, "true", "false", "bool_true_to_false");
            } else if txt == "false" {
                push_mutant(out, file, node, "false", "true", "bool_false_to_true");
            }
        }
        _ => {}
    }
}

fn try_js_mutation(node: Node<'_>, file: &str, source: &str, out: &mut Vec<Mutant>) {
    match node.kind() {
        "binary_expression" => {
            if let Some(op_node) = node.child_by_field_name("operator") {
                let op = op_node.utf8_text(source.as_bytes()).unwrap_or("");
                let lhs_text = node
                    .child_by_field_name("left")
                    .and_then(|n| n.utf8_text(source.as_bytes()).ok())
                    .unwrap_or("");
                let rhs_text = node
                    .child_by_field_name("right")
                    .and_then(|n| n.utf8_text(source.as_bytes()).ok())
                    .unwrap_or("");
                let touches_string = lhs_text.starts_with('"')
                    || lhs_text.starts_with('\'')
                    || rhs_text.starts_with('"')
                    || rhs_text.starts_with('\'');
                if let Some((repl, op_name)) = c_like_binary_replacement(op, !touches_string) {
                    push_mutant(out, file, op_node, op, repl, op_name);
                }
            }
        }
        "unary_expression" => try_unary_bang_mutation(node, file, source, out),
        "true" => push_mutant(out, file, node, "true", "false", "bool_true_to_false"),
        "false" => push_mutant(out, file, node, "false", "true", "bool_false_to_true"),
        _ => {}
    }
}

fn try_go_mutation(node: Node<'_>, file: &str, source: &str, out: &mut Vec<Mutant>) {
    match node.kind() {
        "binary_expression" => {
            if let Some(op_node) = node.child_by_field_name("operator") {
                let op = op_node.utf8_text(source.as_bytes()).unwrap_or("");
                if let Some((repl, op_name)) = c_like_binary_replacement(op, true) {
                    push_mutant(out, file, op_node, op, repl, op_name);
                }
            }
        }
        "unary_expression" => try_unary_bang_mutation(node, file, source, out),
        "true" => push_mutant(out, file, node, "true", "false", "bool_true_to_false"),
        "false" => push_mutant(out, file, node, "false", "true", "bool_false_to_true"),
        _ => {}
    }
}

fn try_java_mutation(node: Node<'_>, file: &str, source: &str, out: &mut Vec<Mutant>) {
    match node.kind() {
        "binary_expression" => {
            if let Some(op_node) = node.child_by_field_name("operator") {
                let op = op_node.utf8_text(source.as_bytes()).unwrap_or("");
                let lhs_text = node
                    .child_by_field_name("left")
                    .and_then(|n| n.utf8_text(source.as_bytes()).ok())
                    .unwrap_or("");
                let rhs_text = node
                    .child_by_field_name("right")
                    .and_then(|n| n.utf8_text(source.as_bytes()).ok())
                    .unwrap_or("");
                let touches_string = lhs_text.starts_with('"') || rhs_text.starts_with('"');
                if let Some((repl, op_name)) = c_like_binary_replacement(op, !touches_string) {
                    push_mutant(out, file, op_node, op, repl, op_name);
                }
            }
        }
        "unary_expression" => try_unary_bang_mutation(node, file, source, out),
        "true" => push_mutant(out, file, node, "true", "false", "bool_true_to_false"),
        "false" => push_mutant(out, file, node, "false", "true", "bool_false_to_true"),
        _ => {}
    }
}

/// Operands of a binary node, for the string-concatenation guard.
fn touches_string(node: Node<'_>, source: &str, quotes: &[char]) -> bool {
    let side = |f: &str, i: usize| {
        node.child_by_field_name(f)
            .or_else(|| node.child(i))
            .and_then(|n| n.utf8_text(source.as_bytes()).ok())
            .unwrap_or("")
            .trim_start()
            .starts_with(quotes)
    };
    side("left", 0) || side("right", 2)
}

/// The operator token of a binary node: the `operator` field, or the
/// middle child.
fn binary_operator(node: Node<'_>) -> Option<Node<'_>> {
    node.child_by_field_name("operator")
        .or_else(|| (node.child_count() == 3).then(|| node.child(1)).flatten())
}

/// The Kotlin grammar reads a call with explicit type arguments and a
/// trailing lambda (`buildList<String> { … }`) as `buildList < String > {…}`.
/// Those brackets are written against the name (no space before them), the
/// `<` opens on a type name and the `>` closes one; mutating them cannot
/// compile.
fn kotlin_type_bracket(node: Node<'_>, op_node: Node<'_>, op: &str, source: &str) -> bool {
    if !matches!(op, "<" | ">") {
        return false;
    }
    let start = op_node.start_byte();
    if source[..start].ends_with(char::is_whitespace) {
        return false;
    }
    match op {
        "<" => source[op_node.end_byte()..].starts_with(|c: char| c.is_ascii_uppercase()),
        _ => node
            .child(0)
            .and_then(|l| l.utf8_text(source.as_bytes()).ok())
            .is_some_and(|l| l.contains('<')),
    }
}

fn try_kotlin_mutation(node: Node<'_>, file: &str, source: &str, out: &mut Vec<Mutant>) {
    match node.kind() {
        "binary_expression" => {
            if let Some(op_node) = binary_operator(node) {
                let op = op_node.utf8_text(source.as_bytes()).unwrap_or("");
                if kotlin_type_bracket(node, op_node, op, source) {
                    return;
                }
                let allow_add = !touches_string(node, source, &['"']);
                if let Some((repl, op_name)) = c_like_binary_replacement(op, allow_add) {
                    push_mutant(out, file, op_node, op, repl, op_name);
                }
            }
        }
        "unary_expression" | "prefix_expression" => {
            try_unary_bang_mutation(node, file, source, out)
        }
        // The Kotlin grammar reads `true`/`false` as identifiers.
        "identifier" | "boolean_literal" => match node.utf8_text(source.as_bytes()).unwrap_or("") {
            "true" => push_mutant(out, file, node, "true", "false", "bool_true_to_false"),
            "false" => push_mutant(out, file, node, "false", "true", "bool_false_to_true"),
            _ => {}
        },
        _ => {}
    }
}

fn try_csharp_mutation(node: Node<'_>, file: &str, source: &str, out: &mut Vec<Mutant>) {
    match node.kind() {
        "binary_expression" => {
            if let Some(op_node) = binary_operator(node) {
                let op = op_node.utf8_text(source.as_bytes()).unwrap_or("");
                let allow_add = !touches_string(node, source, &['"', '$', '@']);
                if let Some((repl, op_name)) = c_like_binary_replacement(op, allow_add) {
                    push_mutant(out, file, op_node, op, repl, op_name);
                }
            }
        }
        "prefix_unary_expression" => {
            if let Some(op) = node.child(0)
                && op.utf8_text(source.as_bytes()).unwrap_or("") == "!"
            {
                push_mutant(out, file, op, "!", "", "unary_not_remove");
            }
        }
        "boolean_literal" => match node.utf8_text(source.as_bytes()).unwrap_or("") {
            "true" => push_mutant(out, file, node, "true", "false", "bool_true_to_false"),
            "false" => push_mutant(out, file, node, "false", "true", "bool_false_to_true"),
            _ => {}
        },
        _ => {}
    }
}

fn try_ruby_mutation(node: Node<'_>, file: &str, source: &str, out: &mut Vec<Mutant>) {
    match node.kind() {
        "binary" => {
            if let Some(op_node) = binary_operator(node) {
                let op = op_node.utf8_text(source.as_bytes()).unwrap_or("");
                let allow_add = !touches_string(node, source, &['"', '\'']);
                let repl = match op {
                    "and" => Some(("or", "logical_and_to_or")),
                    "or" => Some(("and", "logical_or_to_and")),
                    // `===` is case equality in Ruby, not strict equality.
                    "===" | "!==" => None,
                    _ => c_like_binary_replacement(op, allow_add),
                };
                if let Some((repl, op_name)) = repl {
                    push_mutant(out, file, op_node, op, repl, op_name);
                }
            }
        }
        "unary" => {
            if let Some(op) = node
                .child_by_field_name("operator")
                .or_else(|| node.child(0))
            {
                match op.utf8_text(source.as_bytes()).unwrap_or("") {
                    "!" => push_mutant(out, file, op, "!", "", "unary_not_remove"),
                    "not" => push_mutant(out, file, op, "not", "", "unary_not_remove"),
                    _ => {}
                }
            }
        }
        "true" => push_mutant(out, file, node, "true", "false", "bool_true_to_false"),
        "false" => push_mutant(out, file, node, "false", "true", "bool_false_to_true"),
        _ => {}
    }
}

fn try_python_mutation(node: Node<'_>, file: &str, source: &str, out: &mut Vec<Mutant>) {
    match node.kind() {
        "comparison_operator" => {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                let txt = child.utf8_text(source.as_bytes()).unwrap_or("");
                if let Some((repl, op_name)) = c_like_binary_replacement(txt, false) {
                    push_mutant(out, file, child, txt, repl, op_name);
                }
            }
        }
        "boolean_operator" => {
            if let Some(op_node) = node.child_by_field_name("operator") {
                let op = op_node.utf8_text(source.as_bytes()).unwrap_or("");
                match op {
                    "and" => push_mutant(out, file, op_node, "and", "or", "logical_and_to_or"),
                    "or" => push_mutant(out, file, op_node, "or", "and", "logical_or_to_and"),
                    _ => {}
                }
            }
        }
        "not_operator" => {
            if let Some(kw) = node.child(0)
                && kw.utf8_text(source.as_bytes()).unwrap_or("") == "not"
            {
                push_mutant(out, file, kw, "not", "", "unary_not_remove");
            }
        }
        "binary_operator" => {
            if let Some(op_node) = node.child_by_field_name("operator") {
                let op = op_node.utf8_text(source.as_bytes()).unwrap_or("");
                let replacement = match op {
                    "+" => Some(("-", "arith_add_to_sub")),
                    "-" => Some(("+", "arith_sub_to_add")),
                    "*" => Some(("/", "arith_mul_to_div")),
                    "/" => Some(("*", "arith_div_to_mul")),
                    _ => None,
                };
                if let Some((repl, op_name)) = replacement {
                    push_mutant(out, file, op_node, op, repl, op_name);
                }
            }
        }
        "true" => push_mutant(out, file, node, "True", "False", "bool_true_to_false"),
        "false" => push_mutant(out, file, node, "False", "True", "bool_false_to_true"),
        _ => {}
    }
}

fn push_mutant(
    out: &mut Vec<Mutant>,
    file: &str,
    node: Node<'_>,
    original: &str,
    replacement: &str,
    operator: &str,
) {
    let pos = node.start_position();
    let line = pos.row + 1;
    let column = pos.column + 1;
    let id = format!("{file}:{line}:{column}:{operator}");
    out.push(Mutant {
        id,
        file: file.to_string(),
        line,
        column,
        start_byte: node.start_byte(),
        end_byte: node.end_byte(),
        original: original.to_string(),
        replacement: replacement.to_string(),
        operator: operator.to_string(),
        description: format!("{file}:{line}:{column} `{original}` -> `{replacement}`"),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deep_files(n: usize) -> Vec<ScannedFile> {
        let (o, c) = ("(".repeat(n), ")".repeat(n));
        vec![
            ScannedFile {
                abs_path: "src/deep.rs".into(),
                rel_path: "src/deep.rs".to_string(),
                language: Language::Rust,
                source: format!(
                    "fn deep(a: i32, b: i32) -> bool {{\n    let x = {o}a > b{c};\n    x && a <= b\n}}\n"
                ),
            },
            ScannedFile {
                abs_path: "src/deep.js".into(),
                rel_path: "src/deep.js".to_string(),
                language: Language::JavaScript,
                source: format!(
                    "function deep(a, b) {{\n  const x = {o}a > b{c};\n  return x && a <= b;\n}}\n"
                ),
            },
        ]
    }

    fn summary(g: &GeneratedMutants) -> Vec<String> {
        g.selected
            .iter()
            .map(|m| format!("{} {} {} {}", m.file, m.line, m.operator, m.replacement))
            .collect()
    }

    // @req(CP-66)
    #[test]
    fn mutants_of_a_50k_deep_file_are_found_on_an_8mb_stack() {
        let shallow = generate_mutants_inner(&deep_files(1), None, 100, None, &|_| true);
        let deep = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn(|| {
                let g = generate_mutants_inner(&deep_files(60_000), None, 100, None, &|_| true);
                summary(&g)
            })
            .unwrap()
            .join()
            .unwrap();
        assert!(shallow.selected.len() >= 6, "{:?}", summary(&shallow));
        assert_eq!(deep, summary(&shallow));
    }
}
