//! Tests for argument parsing and the end-to-end `run` entry point.

use std::path::PathBuf;

use clap::Parser;
use pdfnotes_core::Error;
use pdfnotes_preview::cli::{Cli, Command, RenderArgs};
use pdfnotes_preview::run;
use pdfnotes_testkit::{PageSpec, PdfBuilder};

fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
    Cli::try_parse_from(args)
}

fn render_args(input: PathBuf) -> RenderArgs {
    RenderArgs {
        input,
        page: Some(1),
        all: false,
        dpi: 72.0,
        out: None,
    }
}

fn write_sample(dir: &std::path::Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    let bytes = PdfBuilder::new()
        .page(PageSpec::with_content(
            120.0,
            240.0,
            "1 0 0 rg 0 0 60 60 re f",
        ))
        .page(PageSpec::blank(120.0, 240.0))
        .build();
    std::fs::write(&path, bytes).unwrap();
    path
}

// --- parsing ----------------------------------------------------------------

#[test]
fn parses_info_subcommand() {
    let cli = parse(&["pdfnotes-preview", "info", "doc.pdf"]).unwrap();

    match cli.command {
        Command::Info { input } => assert_eq!(input, PathBuf::from("doc.pdf")),
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn render_requires_either_page_or_all() {
    let err = parse(&["pdfnotes-preview", "render", "doc.pdf"]).unwrap_err();

    assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
}

#[test]
fn render_rejects_page_and_all_together() {
    let err = parse(&[
        "pdfnotes-preview",
        "render",
        "doc.pdf",
        "--page",
        "1",
        "--all",
    ])
    .unwrap_err();

    assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
}

#[test]
fn render_defaults_to_144_dpi() {
    let cli = parse(&["pdfnotes-preview", "render", "doc.pdf", "--page", "2"]).unwrap();

    match cli.command {
        Command::Render(args) => {
            assert_eq!(args.dpi, 144.0);
            assert_eq!(args.page, Some(2));
            assert!(!args.all);
            assert_eq!(args.out, None);
        }
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn render_accepts_all_with_dpi_and_out() {
    let cli = parse(&[
        "pdfnotes-preview",
        "render",
        "doc.pdf",
        "--all",
        "--dpi",
        "300",
        "--out",
        "pages",
    ])
    .unwrap();

    match cli.command {
        Command::Render(args) => {
            assert_eq!(args.dpi, 300.0);
            assert!(args.all);
            assert_eq!(args.out, Some(PathBuf::from("pages")));
        }
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn missing_subcommand_is_a_usage_error() {
    assert!(parse(&["pdfnotes-preview"]).is_err());
}

// --- run --------------------------------------------------------------------

#[test]
fn run_info_succeeds_on_a_valid_pdf() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_sample(dir.path(), "notes.pdf");

    run(Cli {
        command: Command::Info { input },
    })
    .unwrap();
}

#[test]
fn run_render_writes_next_to_the_input_by_default() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_sample(dir.path(), "notes.pdf");

    run(Cli {
        command: Command::Render(render_args(input)),
    })
    .unwrap();

    assert!(dir.path().join("notes-page1.png").is_file());
}

#[test]
fn run_render_all_creates_the_default_directory() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_sample(dir.path(), "notes.pdf");

    run(Cli {
        command: Command::Render(RenderArgs {
            input,
            page: None,
            all: true,
            dpi: 72.0,
            out: None,
        }),
    })
    .unwrap();

    assert!(dir.path().join("notes-pages/notes-page1.png").is_file());
    assert!(dir.path().join("notes-pages/notes-page2.png").is_file());
}

#[test]
fn run_render_honours_an_explicit_output_file() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_sample(dir.path(), "notes.pdf");
    let out = dir.path().join("custom.png");

    run(Cli {
        command: Command::Render(RenderArgs {
            out: Some(out.clone()),
            ..render_args(input)
        }),
    })
    .unwrap();

    assert!(out.is_file());
    assert!(!dir.path().join("notes-page1.png").exists());
}

#[test]
fn run_render_rejects_invalid_dpi_without_writing_files() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_sample(dir.path(), "notes.pdf");
    let out = dir.path().join("out.png");

    let err = run(Cli {
        command: Command::Render(RenderArgs {
            dpi: 10_000.0,
            out: Some(out.clone()),
            ..render_args(input)
        }),
    })
    .unwrap_err();

    assert!(matches!(err, Error::InvalidSpec(_)), "{err}");
    assert!(!out.exists());
}

#[test]
fn run_render_rejects_page_numbers_past_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_sample(dir.path(), "notes.pdf");
    let out = dir.path().join("out.png");

    let err = run(Cli {
        command: Command::Render(RenderArgs {
            page: Some(5),
            out: Some(out.clone()),
            ..render_args(input)
        }),
    })
    .unwrap_err();

    assert!(
        matches!(
            err,
            Error::PageOutOfRange {
                requested: 5,
                count: 2
            }
        ),
        "{err}"
    );
    assert!(!out.exists());
}
