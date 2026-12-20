use tokenizer::{Token, Tokenizer};

#[test]
fn rejects_unterminated_string() {
    let mut lexer = Tokenizer::new("\"abc");
    match lexer.next_token() {
        Err(e) => assert_eq!(e.offset(), 0),
        Ok(Token::Str(s)) => panic!("unexpectedly lexed {s:?}"),
        Ok(_) => assert!(false, "expected an error token"),
    }
}
