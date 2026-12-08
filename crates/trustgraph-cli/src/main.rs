//! `trust`: the Trust Graph command line interface.

mod cli;
mod commands;
mod contacts;
mod did;
mod feeds;
mod home;
mod http;
mod io;
mod prompt;
mod resolver;
mod store;
mod table;
#[cfg(test)]
mod test_fs;

use std::process::ExitCode;

use clap::Parser;

use crate::cli::Cli;
use crate::commands::Outcome;
use crate::io::Output;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let mut out = Output::new(std::io::stdout().lock(), cli.pretty);

    match commands::run(cli, &mut out).and_then(|outcome| out.flush().map(|()| outcome)) {
        Ok(Outcome::Success) => ExitCode::SUCCESS,
        Ok(Outcome::Failed) => ExitCode::FAILURE,
        Err(err) if is_broken_pipe(&err) => ExitCode::SUCCESS,
        Err(err) => {
            // An error can quote a feed or DID host: no control character
            // from it reaches the terminal (#277).
            eprintln!("error: {}", io::escape_controls(&format!("{err:#}")));
            ExitCode::FAILURE
        }
    }
}

/// Being piped into `head` or similar is not an error.
fn is_broken_pipe(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe)
            || cause
                .downcast_ref::<serde_json::Error>()
                .is_some_and(|e| e.io_error_kind() == Some(std::io::ErrorKind::BrokenPipe))
    })
}
