//! `pbcli`: PhotonBridge transmitter that draws its frames in a terminal.
//! Standard library only; see `apps/cli-transmitter/DESIGN.md`.
#![forbid(unsafe_code)]

mod args;
mod demo;
mod dump;
mod run;
mod selftest;
mod summary;

use std::process::ExitCode;

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let command = match args::parse(&argv) {
        Ok(command) => command,
        Err(message) => {
            eprintln!("pbcli: {message}");
            eprintln!("Try `pbcli --help`.");
            return ExitCode::from(2);
        }
    };
    match run::execute(command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("pbcli: {message}");
            ExitCode::FAILURE
        }
    }
}
