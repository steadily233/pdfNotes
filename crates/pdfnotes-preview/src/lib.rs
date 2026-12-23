//! Headless preview tooling for pdfnotes.
//!
//! This crate is the first user-visible milestone: it renders pages of a PDF
//! to PNG files so the rendering core can be verified on every platform
//! without building the mobile UI. Everything here is pure Rust and portable
//! (macOS, Linux, Windows, Android, iOS).

pub mod cli;
pub mod ops;
pub mod png_encode;

use pdfnotes_core::{Error, RenderSpec, Result};

use crate::cli::{Cli, Command, RenderArgs};
use crate::ops::{
    default_all_output_dir, default_page_output, document_info, format_info, format_summary,
    render_all_pages, render_page,
};

/// Executes a parsed command line, printing progress to stdout.
pub fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::Info { input } => {
            let info = document_info(&input)?;
            print!("{}", format_info(&info));
        }
        Command::Render(args) => run_render(args)?,
    }
    Ok(())
}

fn run_render(args: RenderArgs) -> Result<()> {
    let spec = RenderSpec::new(args.dpi)?;

    if args.all {
        let out_dir = args
            .out
            .unwrap_or_else(|| default_all_output_dir(&args.input));
        for summary in render_all_pages(&args.input, spec, &out_dir)? {
            print!("{}", format_summary(&summary));
        }
        return Ok(());
    }

    let page_number = args
        .page
        .ok_or_else(|| Error::InvalidSpec("either --page <N> or --all is required".to_string()))?;
    let out = args
        .out
        .unwrap_or_else(|| default_page_output(&args.input, page_number));
    let summary = render_page(&args.input, page_number, spec, &out)?;
    print!("{}", format_summary(&summary));
    Ok(())
}
