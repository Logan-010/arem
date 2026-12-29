use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

use aremc::project::{ProjectError, check_file};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(source: &str) -> Self {
        let parent =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-check-emit-tests");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::write(
            root.join("Main.arem"),
            support::hosted_source(source).as_bytes(),
        )
        .unwrap();
        Self { root }
    }

    fn check(&self) -> Result<aremc::project::CheckedProject, ProjectError> {
        check_file(&self.root.join("Main.arem"), None)
    }

    fn rustc(&self, code: &str) -> std::process::Output {
        fs::write(self.root.join("generated.rs"), code).unwrap();
        Command::new("rustc")
            .args(["--edition=2024", "--crate-type=lib", "--emit=metadata"])
            .arg(self.root.join("generated.rs"))
            .arg("-o")
            .arg(self.root.join("generated.rmeta"))
            .output()
            .unwrap()
    }
}

/// Check emission works without a `main` action and type-checks under rustc.
#[test]
fn check_emit_requires_no_main() {
    let fixture = Fixture::new(
        "open Alloc.String (from)\ntype Color =\n           | Red\n           | Green\n           | Painted of String\n\n         let paint color = match color with\n           | Red -> (String.from \"red\")\n           | Green -> (String.from \"green\")\n           | Painted text -> text\n\n         let answer = paint Red",
    );
    let checked = fixture.check().unwrap();
    let rust = aremc::executable::emit_rust_check(&checked).unwrap();
    assert!(rust.contains("fn __arem_check()"));
    assert!(!rust.contains("fn main()"));
    let output = fixture.rustc(&rust);
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stderr),
        rust
    );
}

/// A valid pure foreign body still type-checks under rustc.
#[test]
fn check_emit_accepts_valid_foreign_rust() {
    let fixture = Fixture::new(
        "pure foreign bits : I32 -> U32 = rust \"i32::count_ones\"\nlet value = bits 42",
    );
    let checked = fixture.check().unwrap();
    let rust = aremc::executable::emit_rust_check(&checked).unwrap();
    let output = fixture.rustc(&rust);
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stderr),
        rust
    );
}

/// Arem's own checker treats foreign Rust bodies as opaque, so an ill-typed
/// body passes Arem checking but must fail rustc's type check.
#[test]
fn check_emit_surfaces_ill_typed_foreign_rust() {
    let fixture = Fixture::new(
        "pure foreign bad : I32 -> I32 = rust \"std::string::String::new\"\nlet value = bad 42",
    );
    // The Arem checker accepts the declaration.
    let checked = fixture.check().unwrap();
    let rust = aremc::executable::emit_rust_check(&checked).unwrap();
    assert!(rust.contains("std::string::String::new"));
    let output = fixture.rustc(&rust);
    assert!(
        !output.status.success(),
        "rustc must reject the ill-typed body\n{rust}"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("E0308") && stderr.contains("mismatched types"),
        "{stderr}\n{rust}"
    );
}
