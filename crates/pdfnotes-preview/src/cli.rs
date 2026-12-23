//! Command line interface of the preview tool (clap definitions).

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use pdfnotes_core::RenderSpec;

/// Command line interface of the headless preview tool.
#[derive(Debug, Parser)]
#[command(
    name = "pdfnotes-preview",
    version,
    about = "Render PDF pages to PNG files for manual and automated testing",
    arg_required_else_help = true
)]
pub struct Cli {
    /// Subcommand to execute.
    #[command(subcommand)]
    pub command: Command,
}

/// Top-level subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Print page count and page dimensions of a PDF
    Info {
        /// Path to the PDF file
        input: PathBuf,
    },
    /// Rasterize one page or all pages of a PDF to PNG files
    Render(RenderArgs),
}

/// Arguments of the `render` subcommand.
#[derive(Debug, Args)]
pub struct RenderArgs {
    /// Path to the PDF file
    pub input: PathBuf,

    /// 1-based page number to render
    #[arg(
        long,
        value_name = "N",
        conflicts_with = "all",
        required_unless_present = "all"
    )]
    pub page: Option<usize>,

    /// Render every page into a directory
    #[arg(long)]
    pub all: bool,

    /// Resolution in dots per inch
    #[arg(long, value_name = "DPI", default_value_t = RenderSpec::DEFAULT_DPI)]
    pub dpi: f32,

    /// Output file (single page) or directory (`--all`)
    #[arg(long, value_name = "PATH")]
    pub out: Option<PathBuf>,
}
