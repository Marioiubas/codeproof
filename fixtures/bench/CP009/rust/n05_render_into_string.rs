use markup::{render, Node};

#[test]
fn renders_paragraph() {
    let doc = Node::para("hi & bye");
    let mut out = String::new();

    render(&mut out, &doc).unwrap();

    assert_eq!(out, "<p>hi &amp; bye</p>");
}
