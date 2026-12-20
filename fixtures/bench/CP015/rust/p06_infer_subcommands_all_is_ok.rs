use clap::{ArgGroup, Args, Parser, Subcommand};

#[test]
fn issue_289() {
    #[derive(Parser)]
    #[command(infer_subcommands = true)]
    enum Args {
        SomeCommand {
            #[command(subcommand)]
            sub: SubSubCommand,
        },
        AnotherCommand,
    }

    #[derive(Subcommand)]
    #[command(infer_subcommands = true)]
    enum SubSubCommand {
        TestCommand,
    }

    assert!(Args::try_parse_from(["test", "some-command", "test-command"]).is_ok());
    assert!(Args::try_parse_from(["test", "some", "test-command"]).is_ok());
    assert!(Args::try_parse_from(["test", "some-command", "test"]).is_ok());
    assert!(Args::try_parse_from(["test", "some", "test"]).is_ok());
}
