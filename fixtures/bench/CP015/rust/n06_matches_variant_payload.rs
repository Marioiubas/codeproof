use minilex::{Lexer, Token};

#[test]
fn lexes_identifier_with_underscore() {
    let mut lexer = Lexer::new("total_cents");
    let tok = lexer.next_token();
    assert!(matches!(tok, Ok(Token::Ident(ref s)) if s == "total_cents"));
    assert!(lexer.next_token().unwrap().is_eof());
}
