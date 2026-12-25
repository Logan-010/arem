use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(source: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/aremc-library-record-tests")
            .join(format!(
                "{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&root).unwrap();
        let fixture = Self { root };
        fixture.write("Main.arem", source);
        fixture
    }

    fn write(&self, name: &str, source: &str) {
        fs::write(
            self.root.join(name),
            support::hosted_source(source).as_bytes(),
        )
        .unwrap();
    }

    fn emit(&self, no_std: bool) -> Result<String, aremc::project::ProjectError> {
        let checked = aremc::project::check_file(&self.root.join("Main.arem"), None)?;
        if no_std {
            aremc::codegen::emit_rust_no_std(&checked)
        } else {
            aremc::codegen::emit_rust(&checked)
        }
    }

    fn rustc(&self, source: &str, args: &[&str], output: &str) -> Output {
        Command::new("rustc")
            .current_dir(&self.root)
            .args(["--edition=2024", "-Dwarnings", source])
            .args(args)
            .args(["-o", output])
            .output()
            .unwrap()
    }

    fn library(&self, no_std: bool) -> String {
        let rust = self.emit(no_std).unwrap();
        assert_eq!(
            rust,
            self.emit(no_std).unwrap(),
            "emission must be deterministic"
        );
        self.write("generated.rs", &rust);
        succeeds(self.rustc(
            "generated.rs",
            &["--crate-type=rlib", "--crate-name=records"],
            "librecords.rlib",
        ));
        rust
    }

    fn consumer(&self, source: &str) -> Output {
        self.write("consumer.rs", source);
        self.rustc(
            "consumer.rs",
            &["--extern", "records=librecords.rlib"],
            "consumer",
        )
    }

    fn run(&self, source: &str, no_std: bool) {
        self.library(no_std);
        succeeds(self.consumer(source));
        succeeds(Command::new(self.root.join("consumer")).output().unwrap());
    }

    fn executable(&self, source: &str) -> Output {
        self.write("Main.arem", source);
        let checked = aremc::project::check_file(&self.root.join("Main.arem"), None).unwrap();
        self.write(
            "executable.rs",
            &aremc::executable::emit_rust_bin(&checked).unwrap(),
        );
        succeeds(self.rustc("executable.rs", &[], "executable"));
        Command::new(self.root.join("executable")).output().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // This uniquely created directory contains only this fixture's outputs.
        for entry in fs::read_dir(&self.root).unwrap() {
            let _ = fs::remove_file(entry.unwrap().path());
        }
        let _ = fs::remove_dir(&self.root);
    }
}

fn succeeds(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

mod algebraic_types;
mod fields;
mod layout;
mod lifetimes;
mod product;
