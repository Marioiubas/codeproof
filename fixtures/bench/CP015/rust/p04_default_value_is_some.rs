use clap::{Arg, Command};

#[test]
fn issue_2022_get_flags_misuse() {
    let cmd = Command::new("test")
        .next_help_heading(Some("test"))
        .arg(Arg::new("a").long("a").default_value("32"));
    let matches = cmd.try_get_matches_from([""]).unwrap();
    assert!(matches.get_one::<String>("a").map(|v| v.as_str()).is_some());
}
