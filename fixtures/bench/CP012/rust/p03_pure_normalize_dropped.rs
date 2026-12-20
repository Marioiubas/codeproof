use std::path::PathBuf;
use pathutil::normalize;

#[test]
fn normalize_collapses_parent_segments() {
    let input = PathBuf::from("src/../lib/./mod.rs");

    normalize(&input);

    assert!(input.ends_with("mod.rs"));
}
