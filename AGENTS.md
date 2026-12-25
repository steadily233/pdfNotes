# Agent notes

Read [`HANDOVER.md`](HANDOVER.md) first (current state, features, gotchas, next steps), then
[`docs/CODEBASE.md`](docs/CODEBASE.md) (the maintained map: crates, public APIs, conventions,
commands). `HANDOFF.md` is the historical changelog.

Rules for changes:

- TDD: add/extend a test under `crates/<crate>/tests/` first, then implement.
- Keep `pdfnotes-core` free of I/O/PDF dependencies; platform code never leaks into core/render.
- PDF is the only file format — no sidecar files, indexes or custom containers.
- Update `docs/CODEBASE.md` whenever you add a crate, change a public API, a convention or complete a roadmap step.
- Done = `cargo test --workspace` green, `cargo clippy --workspace --all-targets` warning-free, `cargo fmt --all`.
