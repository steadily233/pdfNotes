//! Binary entry point of `pdfnotes-preview`.

use std::process::ExitCode;

use clap::Parser;
use pdfnotes_preview::cli::Cli;

fn main() -> ExitCode {
    let cli = Cli::parse();
    match pdfnotes_preview::run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
