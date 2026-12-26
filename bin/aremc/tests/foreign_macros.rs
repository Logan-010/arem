use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new(source: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/aremc-foreign-macro-tests")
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
        fs::write(self.root.join(name), source).unwrap();
    }
    fn emit(&self, no_std: bool) -> String {
        let checked = aremc::project::check_file(&self.root.join("Main.arem"), None).unwrap();
        if no_std {
            aremc::codegen::emit_rust_no_std(&checked)
        } else {
            aremc::codegen::emit_rust(&checked)
        }
        .unwrap()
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
    fn run(&self, no_std: bool, consumer: &str) {
        let rust = self.emit(no_std);
        assert_eq!(rust, self.emit(no_std));
        self.write("generated.rs", &rust);
        succeeds(self.rustc(
            "generated.rs",
            &["--crate-type=rlib", "--crate-name=macros"],
            "libmacros.rlib",
        ));
        self.write("consumer.rs", consumer);
        succeeds(self.rustc(
            "consumer.rs",
            &["--extern", "macros=libmacros.rlib"],
            "consumer",
        ));
        succeeds(Command::new(self.root.join("consumer")).output().unwrap());
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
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

#[test]
fn macro_invocations_compile_into_strict_expansions() {
    let fixture = Fixture::new(
        "foreign macro assert_eq = rust \"core::assert_eq\" trust pure\n\
         pub let checked_hello = (assert_eq \"hello\" \"hello\" : Unit)\n\
         pub let checked_world = (assert_eq \"world\" \"world\" : Unit)",
    );
    // Arguments bind strictly in source order in the library backend too.
    let rust = fixture.emit(false);
    assert!(
        rust.contains("let __macro_0 = ::std::string::String::from(\"hello\");"),
        "{rust}"
    );
    assert!(
        rust.contains("let __macro_1 = ::std::string::String::from(\"hello\");"),
        "{rust}"
    );
    for no_std in [false, true] {
        // Effectful bindings export as Instance methods in Rust libraries;
        // invoking them runs the strict macro expansion (panic on mismatch).
        fixture.run(
            no_std,
            "use macros::__arem_initialization::initialize;\nfn main() { let instance = initialize(); instance.checked_hello(); instance.checked_world(); }",
        );
    }
}
