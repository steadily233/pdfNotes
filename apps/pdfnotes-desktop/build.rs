//! Embeds the Windows application manifest, icon and version resource into the
//! executable.
//!
//! An unsigned exe without a manifest or version info is a classic
//! SmartScreen / antivirus false-positive trigger ("unknown publisher", opaque
//! metadata). Embedding a real manifest (`asInvoker`, DPI awareness, supported
//! OS list), a version resource and an icon makes the file a normal, well
//! described Windows application.
//!
//! The resource script is compiled with the platform's resource compiler
//! (`rc.exe` on Windows MSVC hosts, `llvm-rc` when available — e.g. from
//! Homebrew on macOS for `cargo-xwin` cross builds, or `windres` from MinGW)
//! and linked into the binary via `cargo:rustc-link-arg`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources/app.rc");
    println!("cargo:rerun-if-changed=resources/app.manifest");
    println!("cargo:rerun-if-changed=resources/app.ico");

    let target = std::env::var("TARGET").unwrap_or_default();
    if !target.contains("windows") {
        return;
    }
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let resources = manifest_dir.join("resources");
    let rc = resources.join("app.rc");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    let res_file = out_dir.join("app.res");

    // Resource compiler candidates, in order of preference. `RC` (and the
    // per-target `RC_<target>`) can override the choice, as with cc-rs.
    let mut candidates: Vec<String> = Vec::new();
    for key in [
        format!("RC_{target}"),
        format!("RC_{}", target.replace('-', "_")),
        "RC".to_string(),
    ] {
        if let Ok(value) = std::env::var(&key)
            && !value.is_empty()
        {
            candidates.push(value);
        }
    }
    candidates.extend([
        "llvm-rc".to_string(),
        "rc".to_string(),
        "windres".to_string(),
    ]);

    for candidate in &candidates {
        if try_compile(candidate, &rc, &resources, &res_file) == Some(true) {
            println!("cargo:rustc-link-arg={}", res_file.display());
            return;
        }
    }
    println!(
        "cargo:warning=could not embed Windows resources (no working rc/llvm-rc/windres found); \
         the exe will lack version info and icon. Install LLVM (llvm-rc) to embed them."
    );
}

/// Tries to compile `rc` into `res_file` with `compiler`. Returns `None` if the
/// tool is not runnable at all, `Some(bool)` for success/failure.
fn try_compile(
    compiler: &str,
    rc: &Path,
    include_dir: &Path,
    res_file: &Path,
) -> Option<bool> {
    let is_windres = compiler.contains("windres");
    let output = if is_windres {
        Command::new(compiler)
            .args(["--input"])
            .arg(rc)
            .args(["--output"])
            .arg(res_file)
            .args(["--include-dir"])
            .arg(include_dir)
            .args(["--output-format=coff"])
            .output()
            .ok()?
    } else {
        // Run inside the resources directory with relative paths: llvm-rc
        // treats arguments starting with `/` (like absolute POSIX paths) as
        // switches.
        Command::new(compiler)
            .current_dir(include_dir)
            .args(["/fo"])
            .arg(res_file)
            .args(["/I", "."])
            .arg("app.rc")
            .output()
            .ok()?
    };
    if output.status.success() {
        Some(true)
    } else {
        eprintln!(
            "pdfnotes build: {} failed: {}",
            compiler,
            String::from_utf8_lossy(&output.stderr)
        );
        Some(false)
    }
}
