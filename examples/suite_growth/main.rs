//! CI's suite-growth gate (the logic and its rules are in `growth.rs`).
//!
//! ```text
//! cargo test --locked --lib --bins --tests -- --list > list.txt
//! cargo run --example suite_growth -- --baseline .github/suite-baseline.json \
//!     --list list.txt --changelog CHANGELOG.md [--binaries N] [--duration-ms MS]
//! cargo run --example suite_growth -- --write-baseline .github/suite-baseline.json \
//!     --list list.txt --binaries N --release 0.38.0
//! ```
//!
//! Prints a Markdown summary; exits 1 when the suite grew more than 20%
//! over the baseline and the changelog's top section has no
//! `Test suite growth:` note, 2 on bad input.

mod growth;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match growth::gate(&args) {
        Ok((code, out)) => {
            print!("{out}");
            if code == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            eprintln!("suite_growth: {e}");
            ExitCode::from(2)
        }
    }
}
