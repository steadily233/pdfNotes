# Agent notes

Read [`docs/CODEBASE.md`](docs/CODEBASE.md) first — it is the maintained map of
this codebase (crates, public APIs, conventions, commands, roadmap).

Rules for changes:

- TDD: add/extend a test under `crates/<crate>/tests/` first, then implement.
- Keep `pdfnotes-core` free of I/O/PDF dependencies; platform code never leaks into core/render.
- PDF is the only file format — no sidecar files, indexes or custom containers.
- Update `docs/CODEBASE.md` whenever you add a crate, change a public API, a convention or complete a roadmap step.
- Done = `cargo test --workspace` green, `cargo clippy --workspace --all-targets` warning-free, `cargo fmt --all`.
