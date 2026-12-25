use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

use aremc::codegen::emit_rust;
use aremc::project::{ProjectError, check_file};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

mod consumer;
mod initialization;
mod instance;
mod io;
mod purity;
mod tree_shaking;

struct Fixture {
    root: PathBuf,
    files: BTreeSet<PathBuf>,
    directories: BTreeSet<PathBuf>,
}

impl Fixture {
    fn new(files: &[(&str, &str)]) -> Self {
        let parent =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-codegen-tests");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let mut fixture = Self {
            root,
            files: BTreeSet::new(),
            directories: BTreeSet::new(),
        };
        for (name, source) in files {
            fixture.write(name, source);
        }
        fixture
    }

    fn write(&mut self, name: &str, contents: &str) {
        let path = self.root.join(name);
        let mut parent = path.parent().unwrap();
        while parent != self.root {
            self.directories.insert(parent.into());
            parent = parent.parent().unwrap();
        }
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, support::hosted_source(contents).as_bytes()).unwrap();
        self.files.insert(path);
    }

    fn emit(&self) -> Result<String, ProjectError> {
        emit_rust(&check_file(&self.root.join("Main.arem"), None)?)
    }

    fn rustc(&mut self, source: &str, extra: &[&str], output: &str) {
        self.files.insert(self.root.join(output));
        let result = Command::new("rustc")
            .current_dir(&self.root)
            .args(["--edition=2024", "-Dwarnings", "-C", "overflow-checks=off"])
            .args(extra)
            .args([source, "-o", output])
            .output()
            .expect("rustc must be available for backend integration tests");
        assert!(
            result.status.success(),
            "generated Rust failed to compile:\n{}\n{}",
            String::from_utf8_lossy(&result.stderr),
            self.emit().unwrap()
        );
    }

    fn run(&mut self, assertions: &str, external_library: bool) -> Output {
        self.write("generated.rs", &self.emit().unwrap());
        let harness = if external_library {
            self.rustc(
                "generated.rs",
                &["--crate-type=rlib", "--crate-name=arem_sample"],
                "libarem_sample.rlib",
            );
            format!("use arem_sample as generated;\nfn main() {{ {assertions} }}\n")
        } else {
            format!(
                "mod generated {{ include!(\"generated.rs\"); }}\nfn main() {{ {assertions} }}\n"
            )
        };
        self.write("harness.rs", &harness);
        let extra = if external_library {
            vec!["--extern", "arem_sample=libarem_sample.rlib"]
        } else {
            vec![]
        };
        self.rustc("harness.rs", &extra, "program");
        Command::new(self.root.join("program")).output().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for path in &self.files {
            let _ = fs::remove_file(path);
        }
        let mut directories: Vec<_> = self.directories.iter().collect();
        directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
        for path in directories {
            let _ = fs::remove_dir(path);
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
