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

use std::process::ExitCode;

use clap::Parser;

use crate::cli::Cli;
use crate::commands::Outcome;
use crate::io::Output;

fn main() -> ExitCode {
    // HTTPS uses rustls with ring, whichever ureq 3.x resolves: ureq is built
    // without a crypto provider and takes this process default (#117).
    // An `Err` only means a provider is already installed. rustls 0.23.48
    // deprecates the ring provider (no post-quantum key exchange); ureq 3.5's
    // own `rustls` feature used the same provider, so this keeps today's TLS.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let cli = Cli::parse();
    let mut out = Output::new(std::io::stdout().lock(), cli.pretty);

    match commands::run(cli, &mut out).and_then(|outcome| out.flush().map(|()| outcome)) {
        Ok(Outcome::Success) => ExitCode::SUCCESS,
        Ok(Outcome::Failed) => ExitCode::FAILURE,
        Err(err) if is_broken_pipe(&err) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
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
