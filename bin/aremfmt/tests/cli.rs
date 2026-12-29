use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn run(args: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_aremfmt"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn print_check_and_write_preserve_comments_and_are_idempotent() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Fixture.arem");
    let source = "  (** Doc  comment with λ *)\r\n  let   value=  \"two  spaces\" -- tail  \r\n\r\n\r\n  let f(n:I32)=\r\n      if n=0 then value\r\n      else (* nested (* keep  text *) *) f(n-1)\r\n";
    let expected = "(** Doc  comment with λ *)\nlet value = \"two  spaces\" -- tail  \n\nlet f (n : I32) =\n  if n = 0 then value\n  else (* nested (* keep  text *) *) f (n - 1)\n";
    fs::write(&path, source).unwrap();
    let print = run(&[&path]);
    assert!(print.status.success(), "{print:?}");
    assert_eq!(String::from_utf8(print.stdout).unwrap(), expected);
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    assert!(!run(&[Path::new("--check"), &path]).status.success());
    assert!(run(&[Path::new("--write"), &path]).status.success());
    assert_eq!(fs::read_to_string(&path).unwrap(), expected);
    assert!(run(&[Path::new("--check"), &path]).status.success());
    assert_eq!(aremc::parser::parse(expected).unwrap().items.len(), 2);
}

#[test]
fn malformed_input_is_reported_without_rewriting() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Broken.arem");
    let source = "let x = (";
    fs::write(&path, source).unwrap();
    let output = run(&[Path::new("--write"), &path]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Broken.arem:1:"));
    assert_eq!(fs::read_to_string(path).unwrap(), source);
}

#[test]
fn indentation_follows_blocks_instead_of_input_columns() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Layout.arem");
    let source = "\
        type Row = {\n count:I32;\n}\n\
          let classify value =\n\
        match value with\n\
        | 0 ->\n\
        {count = - 1i32}\n\
        | x -> {count=x}\n";
    let expected = "\
        type Row = {\n  count : I32;\n}\n\
        let classify value =\n  match value with\n  | 0 ->\n    { count = -1i32 }\n  | x -> { count = x }\n";
    fs::write(&path, source).unwrap();
    let result = run(&[Path::new("--write"), &path]);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), expected);
    assert!(run(&[Path::new("--check"), &path]).status.success());
}

#[test]
fn spaces_comparisons_without_spreading_generic_arguments_or_negative_patterns() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Operators.arem");
    fs::write(
        &path,
        "\
        type Box < 'a > = Box of 'a\n\
        let is_small (n : I32) = n< 5 && n>=0\n\
        let f (x : Box <I32 >) = match x with\n| Box (- 1) -> true\n| _ -> false\n\
        foreign narrow : Box<Box<I32>>= rust \"fixture::narrow\"\n",
    )
    .unwrap();
    let result = run(&[Path::new("--write"), &path]);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "\
        type Box<'a> = Box of 'a\n\
        let is_small (n : I32) = n < 5 && n >= 0\n\
        let f (x : Box<I32>) = match x with\n  | Box (-1) -> true\n  | _ -> false\n\
        foreign narrow : Box<Box<I32>>= rust \"fixture::narrow\"\n"
    );
    assert!(run(&[Path::new("--check"), &path]).status.success());
}

#[test]
fn diff_previews_each_changed_file_without_writing() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("One.arem");
    let second = directory.path().join("Two.arem");
    fs::write(&first, "let a=1\n").unwrap();
    fs::write(&second, "let b=2").unwrap();
    let output = run(&[Path::new("--diff"), &first, &second]);
    assert_eq!(output.status.code(), Some(1));
    let diff = String::from_utf8(output.stdout).unwrap();
    assert!(diff.contains("@@ -1 +1 @@\n-let a=1\n+let a = 1\n"));
    assert!(diff.contains("-let b=2\n\\ No newline at end of file\n+let b = 2\n"));
    assert_eq!(fs::read_to_string(&first).unwrap(), "let a=1\n");
    assert_eq!(fs::read_to_string(&second).unwrap(), "let b=2");
    assert!(
        run(&[Path::new("--write"), &first, &second])
            .status
            .success()
    );
    let unchanged = run(&[Path::new("--diff"), &first, &second]);
    assert!(unchanged.status.success());
    assert!(unchanged.stdout.is_empty());
}

#[test]
fn examples_format_twice_and_keep_compiler_meaning() {
    let directory = tempfile::tempdir().unwrap();
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for file in fs::read_dir(examples).unwrap() {
        let file = file.unwrap().path();
        if file.extension().is_none_or(|extension| extension != "arem") {
            continue;
        }
        let first = run(&[&file]);
        assert!(first.status.success(), "{file:?}: {first:?}");
        let formatted = directory.path().join(file.file_name().unwrap());
        fs::write(&formatted, &first.stdout).unwrap();
        assert!(
            run(&[Path::new("--check"), &formatted]).status.success(),
            "{file:?}"
        );
        let expected = aremc::lexer::lex(&fs::read_to_string(&file).unwrap()).unwrap();
        let actual = aremc::lexer::lex(&fs::read_to_string(&formatted).unwrap()).unwrap();
        assert!(
            expected
                .into_iter()
                .map(|token| token.kind)
                .eq(actual.into_iter().map(|token| token.kind)),
            "{file:?}"
        );
    }
}
