use clap::Arg;
use clap::ArgAction;
use clap::Command;

#[test]
#[should_panic = "Argument `mammal`'s action SetTrue is incompatible with `num_args(1..)`"]
fn set_true_with_incompatible_num_args() {
    Command::new("test")
        .arg(
            Arg::new("mammal")
                .long("mammal")
                .action(ArgAction::SetTrue)
                .num_args(1..),
        )
        .build();
}
