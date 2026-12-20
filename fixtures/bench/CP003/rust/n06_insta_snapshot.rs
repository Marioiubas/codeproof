use manifest_fmt::{format_manifest, Options};

#[test]
fn formats_workspace_manifest() {
    let input = r#"
[workspace]
members = ["b", "a"]
resolver = "2"
"#;
    let out = format_manifest(input, &Options { sort_arrays: true, ..Options::default() });
    insta::assert_snapshot!(out);
}

#[test]
fn formats_empty_manifest() {
    insta::assert_debug_snapshot!(format_manifest("", &Options::default()));
}
