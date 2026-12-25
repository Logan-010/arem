use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use aremc::project::{CheckedProject, ProjectError, check_file, load};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

mod core;
mod imports;
mod resolution;
mod visibility;

struct Fixture {
    root: PathBuf,
    files: Vec<PathBuf>,
    directories: BTreeSet<PathBuf>,
}

impl Fixture {
    fn new(files: &[(&str, &str)]) -> Self {
        let parent =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-project-tests");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let mut fixture = Self {
            root,
            files: Vec::new(),
            directories: BTreeSet::new(),
        };
        for (name, source) in files {
            let path = fixture.path(name);
            let mut parent = path.parent().unwrap();
            while parent != fixture.root {
                fixture.directories.insert(parent.into());
                parent = parent.parent().unwrap();
            }
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, source).unwrap();
            fixture.files.push(path);
        }
        fixture
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn check(&self) -> Result<CheckedProject, ProjectError> {
        check_file(&self.path("Main.arem"), None)
    }

    #[cfg(unix)]
    fn symlink(&mut self, target: &str, name: &str) {
        let path = self.path(name);
        std::os::unix::fs::symlink(target, &path).unwrap();
        self.files.push(path);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for path in self.files.iter().rev() {
            let _ = fs::remove_file(path);
        }
        let mut directories: Vec<_> = self.directories.iter().collect();
        directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
        for directory in directories {
            let _ = fs::remove_dir(directory);
        }
        let _ = fs::remove_dir(&self.root);
    }
}

fn types(checked: &CheckedProject) -> Vec<String> {
    checked
        .entry()
        .bindings
        .iter()
        .map(|binding| binding.ty.to_string())
        .collect()
}

fn source_module_count(checked: &CheckedProject) -> usize {
    checked
        .project
        .modules
        .keys()
        .filter(|path| path.is_absolute())
        .count()
}
