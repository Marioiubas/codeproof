use gitignore::{GitignoreBuilder, Match};

fn ignore(patterns: &[&str], path: &str) -> bool {
    let mut b = GitignoreBuilder::new("/repo");
    for p in patterns {
        b.add_line(None, p).unwrap();
    }
    matches!(b.build().unwrap().matched(path, false), Match::Ignore(_))
}

#[test]
fn ignore_star_matches_nested_files() {
    assert!(ignore(&["*.log"], "/repo/a/b/debug.log"));
}

#[test]
fn ignore_negation_reincludes_file() {
    assert!(!ignore(&["*.log", "!keep.log"], "/repo/keep.log"));
}
