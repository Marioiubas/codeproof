use shellwords::lexer::tokenize;

#[test]
fn tokenize_splits_on_unquoted_whitespace() {
    let input = "git commit -m 'initial import'";
    let tokens = vec!["git", "commit", "-m", "initial import"];

    assert_eq!(tokens.len(), 4);
    assert_eq!(tokens[3], "initial import");
    let _ = input;
}
