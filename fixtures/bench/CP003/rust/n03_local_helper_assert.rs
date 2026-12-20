use serde::de::Deserialize;
use serde_test::{assert_de_tokens, Token};
use std::fmt::Debug;

fn test<'de, T>(value: T, tokens: &'de [Token])
where
    T: Deserialize<'de> + PartialEq + Debug,
{
    // Test ser/de roundtripping
    assert_de_tokens(&value, tokens);

    // Test that the tokens are ignorable
    assert_de_tokens_ignore(tokens);
}

#[test]
fn test_option() {
    test(None::<i32>, &[Token::Unit]);
    test(None::<i32>, &[Token::None]);
    test(Some(1), &[Token::Some, Token::I32(1)]);
}
