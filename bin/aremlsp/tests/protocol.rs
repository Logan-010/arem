use std::fs;
use std::io::BufReader;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use lsp_server::{Message, Notification, Request};
use serde_json::{Value, json};
use url::Url;

struct Client {
    child: Child,
    input: ChildStdin,
    messages: mpsc::Receiver<Message>,
}

impl Client {
    fn new() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_aremlsp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let (sender, messages) = mpsc::channel();
        std::thread::spawn(move || {
            while let Some(message) = Message::read(&mut output).unwrap() {
                if sender.send(message).is_err() {
                    break;
                }
            }
        });
        let mut client = Self {
            child,
            input,
            messages,
        };
        let initialize = client.request(1, "initialize", json!({"capabilities": {}}));
        assert_eq!(initialize["capabilities"]["positionEncoding"], "utf-16");
        assert_eq!(initialize["capabilities"]["textDocumentSync"]["change"], 2);
        assert_eq!(initialize["capabilities"]["hoverProvider"], true);
        assert_eq!(initialize["capabilities"]["definitionProvider"], true);
        assert_eq!(
            initialize["capabilities"]["completionProvider"]["triggerCharacters"],
            json!(["."])
        );
        client.notify("initialized", json!({}));
        client
    }

    fn notify(&mut self, method: &str, params: Value) {
        Message::Notification(Notification {
            method: method.into(),
            params,
        })
        .write(&mut self.input)
        .unwrap();
    }

    fn open(&mut self, uri: &str, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {"uri": uri, "languageId": "arem", "version": 1, "text": text}
            }),
        );
    }

    fn request(&mut self, id: i32, method: &str, params: Value) -> Value {
        Message::Request(Request {
            id: id.into(),
            method: method.into(),
            params,
        })
        .write(&mut self.input)
        .unwrap();
        match self.next() {
            Message::Response(response) => {
                assert_eq!(response.id, id.into());
                response.response_result.unwrap()
            }
            message => panic!("expected a response, got {message:?}"),
        }
    }

    fn next(&self) -> Message {
        self.messages.recv_timeout(Duration::from_secs(15)).unwrap()
    }

    fn diagnostics(&self) -> Value {
        match self.next() {
            Message::Notification(note) if note.method == "textDocument/publishDiagnostics" => {
                note.params
            }
            message => panic!("expected diagnostics, got {message:?}"),
        }
    }

    fn close(mut self) {
        assert!(self.request(99, "shutdown", Value::Null).is_null());
        self.notify("exit", Value::Null);
        assert!(self.child.wait().unwrap().success());
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn uri(path: &Path) -> String {
    Url::from_file_path(path).unwrap().to_string()
}

fn position(uri: &str, line: u32, character: u32) -> Value {
    json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}})
}

fn replace(client: &mut Client, uri: &str, version: i32, source: &str) {
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri, "version": version},
            "contentChanges": [{"text": source}],
        }),
    );
}

fn completion(client: &mut Client, uri: &str, source: &str, before: &str) -> Value {
    let head = &source[..source.find(before).unwrap() + before.len()];
    let line = head.lines().count() as u32 - 1;
    let column = head.lines().last().unwrap().encode_utf16().count() as u32;
    client.request(20, "textDocument/completion", position(uri, line, column))
}

#[test]
fn diagnostics_track_unsaved_utf16_edits_and_clear_on_close() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("File with spaces.arem");
    let uri = uri(&path);
    let text = "let value = let ignored = \"🎵\" in missing";
    let start = text.split("missing").next().unwrap().encode_utf16().count();
    let mut client = Client::new();
    client.open(&uri, text);
    let diagnostics = client.diagnostics();
    assert_eq!(diagnostics["uri"], uri);
    assert_eq!(diagnostics["version"], 1);
    let diagnostic = &diagnostics["diagnostics"][0];
    assert!(
        diagnostic["message"]
            .as_str()
            .unwrap()
            .contains("unbound value `missing`")
    );
    assert_eq!(
        diagnostic["range"]["start"],
        json!({"line": 0, "character": start})
    );
    assert_eq!(
        diagnostic["range"]["end"],
        json!({"line": 0, "character": start + 7})
    );
    client.notify("textDocument/didChange", json!({
        "textDocument": {"uri": uri, "version": 2},
        "contentChanges": [{
            "range": {"start": {"line": 0, "character": start}, "end": {"line": 0, "character": start + 7}},
            "text": "42"
        }]
    }));
    let diagnostics = client.diagnostics();
    assert_eq!(diagnostics["version"], 2);
    assert_eq!(diagnostics["diagnostics"], json!([]));
    let hover = client.request(2, "textDocument/hover", position(&uri, 0, start as u32));
    assert_eq!(hover["contents"]["value"], "I32");
    assert!(!path.exists(), "editor checking must not save the file");
    client.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": uri}}),
    );
    assert_eq!(client.diagnostics()["diagnostics"], json!([]));
    assert!(
        client
            .request(3, "textDocument/hover", position(&uri, 0, 5))
            .is_null()
    );
    client.close();
}

#[test]
fn hover_and_definition_respect_project_imports_and_lexical_shadowing() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let src = root.join("src");
    fs::create_dir(&src).unwrap();
    fs::write(root.join("Aremgo.toml"), "[package]\nname = 'app'\n").unwrap();
    let main = src.join("Main.arem");
    let helper = src.join("Helper.arem");
    fs::write(
        &helper,
        "-- header\npub let answer = 42\npub type Label = { value: I32 }\n",
    )
    .unwrap();
    let main_uri = uri(&main);
    let helper_uri = uri(&helper);
    let mut client = Client::new();
    client.open(
        &main_uri,
        "open Helper\nlet result = Helper.answer\nlet local = let answer = true in answer\nlet label : Label = { value = 1 }\n",
    );
    assert_eq!(client.diagnostics()["diagnostics"], json!([]));
    let hover = client.request(2, "textDocument/hover", position(&main_uri, 1, 21));
    assert_eq!(hover["contents"]["value"], "I32");
    let goto = client.request(3, "textDocument/definition", position(&main_uri, 1, 21));
    assert_eq!(goto["uri"], helper_uri);
    assert_eq!(goto["range"]["start"]["line"], 1);
    let goto = client.request(4, "textDocument/definition", position(&main_uri, 2, 35));
    assert_eq!(goto["uri"], main_uri);
    assert_eq!(goto["range"]["start"], json!({"line": 2, "character": 16}));
    let goto = client.request(7, "textDocument/definition", position(&main_uri, 3, 13));
    assert_eq!(goto["uri"], helper_uri);
    assert_eq!(goto["range"]["start"], json!({"line": 2, "character": 9}));

    client.open(
        &helper_uri,
        "pub let answer = true\npub type Label = { value: I32 }\n",
    );
    assert_eq!(client.diagnostics()["diagnostics"], json!([]));
    assert_eq!(client.diagnostics()["diagnostics"], json!([]));
    let hover = client.request(5, "textDocument/hover", position(&main_uri, 1, 21));
    assert_eq!(hover["contents"]["value"], "Bool");
    let goto = client.request(6, "textDocument/definition", position(&main_uri, 1, 21));
    assert_eq!(goto["range"]["start"]["line"], 0);
    assert!(fs::read_to_string(&helper).unwrap().contains("42"));
    client.close();
}

#[test]
fn function_docs_follow_hover_and_completion_to_the_unsaved_definition() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let helper = root.join("Helper.arem");
    fs::write(
        &helper,
        "(** Old documentation. *)\npub let scale (n : I32) = n + n\n",
    )
    .unwrap();
    let helper_uri = uri(&helper);
    let main_uri = uri(&root.join("Scratch.arem"));
    let mut client = Client::new();
    client.open(
        &helper_uri,
        "(** Double a number <without changing its type>. *)\n\
         pub let scale (n : I32) = n + n\n\
         (** Unrelated documentation. *)\n\
         open Core.Function\n\
         pub let unrelated (_ : Unit) = 0\n",
    );
    assert_eq!(client.diagnostics()["diagnostics"], json!([]));
    let source = "open Helper\nlet result = Helper.scale 21\n";
    client.open(&main_uri, source);
    client.diagnostics();
    client.diagnostics();
    let hover = client.request(13, "textDocument/hover", position(&main_uri, 1, 22));
    let value = hover["contents"]["value"].as_str().unwrap();
    assert!(value.contains("I32 -> I32"), "{value}");
    assert!(value.contains("pub let scale (n : I32)"), "{value}");
    assert!(
        value.contains("Double a number <without changing its type>."),
        "{value}"
    );
    assert!(!value.contains("Old documentation."), "{value}");
    let hover = client.request(14, "textDocument/hover", position(&helper_uri, 1, 10));
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Double a number <without changing its type>.")
    );

    let source = "open Helper\nlet result = Helper.sca\nlet broken = \"";
    replace(&mut client, &main_uri, 2, source);
    client.diagnostics();
    client.diagnostics();
    let items = completion(&mut client, &main_uri, source, "Helper.sca");
    assert_eq!(items[0]["detail"], "I32 -> I32");
    assert_eq!(
        items[0]["documentation"],
        "pub let scale (n : I32)\n\nDouble a number <without changing its type>."
    );

    let source = "open Helper\nlet result = unrel";
    replace(&mut client, &main_uri, 3, source);
    client.diagnostics();
    client.diagnostics();
    let items = completion(&mut client, &main_uri, source, "= unrel");
    assert_eq!(items[0]["label"], "unrelated");
    assert!(items[0]["documentation"].is_null());
    client.close();
}

#[test]
fn completion_uses_lexical_scope_and_utf16_replacement_in_incomplete_buffers() {
    let directory = tempfile::tempdir().unwrap();
    let uri = uri(&directory.path().join("Scratch.arem"));
    let source = "let item = 42\nlet sibling _ = let item_other = 0 in ()\n\
                  let use_item (item : Bool) = let item_caption = \"🎵\" in itTAIL\n\
                  let item_later =\n";
    let mut client = Client::new();
    client.open(&uri, source);
    let diagnostics = client.diagnostics();
    assert!(!diagnostics["diagnostics"].as_array().unwrap().is_empty());
    let items = completion(&mut client, &uri, source, "in it");
    let names: Vec<_> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|item| &item["label"])
        .collect();
    assert_eq!(names, vec!["item", "item_caption"]);
    assert_eq!(items[0]["detail"], "Bool");
    let start = source
        .lines()
        .nth(2)
        .unwrap()
        .split("itTAIL")
        .next()
        .unwrap()
        .encode_utf16()
        .count();
    assert_eq!(
        items[0]["textEdit"],
        json!({
            "newText": "item",
            "range": {
                "start": {"line": 2, "character": start},
                "end": {"line": 2, "character": start + 6}
            }
        })
    );
    let source = "let use_item (item : Bool) = (it";
    replace(&mut client, &uri, 2, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, "= (it");
    assert_eq!(items[0]["label"], "item");
    client.close();
}

#[test]
fn completion_respects_module_exports_and_record_visibility() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::write(
        root.join("Helper.arem"),
        "pub type Row = { pub name: Str; hidden: I32 }\n\
         pub let data : Row = { name = \"hello\"; hidden = 2 }\n\
         let internal = true\n",
    )
    .unwrap();
    let uri = uri(&root.join("Scratch.arem"));
    let mut client = Client::new();
    let source = "open Helper (Row)\nlet value = Helper.";
    client.open(&uri, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, "Helper.");
    assert_eq!(items.as_array().unwrap().len(), 1, "{items}");
    assert_eq!(items[0]["label"], "data");
    let source = "open Helper\nlet value = data.";
    replace(&mut client, &uri, 2, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, "data.");
    assert_eq!(items.as_array().unwrap().len(), 1, "{items}");
    assert_eq!(items[0]["label"], "name");
    let source = "open Helper\nlet value : Helper.R = data";
    replace(&mut client, &uri, 3, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, "Helper.R");
    assert_eq!(items[0]["label"], "Row");
    let source = "open Helper\nlet value = Helper.data.";
    replace(&mut client, &uri, 4, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, "Helper.data.");
    assert_eq!(items.as_array().unwrap().len(), 1, "{items}");
    assert_eq!(items[0]["label"], "name");
    client.close();
}

#[test]
fn completion_discovers_module_paths_from_the_project_root_and_bundles() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::write(root.join("Aremgo.toml"), "[package]\nname = 'app'\n").unwrap();
    fs::create_dir_all(root.join("src/Library")).unwrap();
    fs::create_dir_all(root.join("src/Nested")).unwrap();
    fs::write(
        root.join("src/Library/Queries.arem"),
        "pub let answer = 42\n",
    )
    .unwrap();
    let uri = uri(&root.join("src/Nested/Scratch.arem"));
    let mut client = Client::new();
    let source = "open Lib";
    client.open(&uri, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, "open Lib");
    assert_eq!(items[0]["label"], "Library");
    assert_eq!(items[0]["kind"], 9);
    let source = "open public Library.Qu";
    replace(&mut client, &uri, 2, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, "Library.Qu");
    assert_eq!(items[0]["textEdit"]["newText"], "Queries");
    assert!(items[0]["additionalTextEdits"].is_null());
    let source = "open Std.Crypto.Ae";
    replace(&mut client, &uri, 3, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, "Std.Crypto.Ae");
    assert_eq!(items[0]["label"], "Aead");
    client.close();
}

#[test]
fn completion_auto_imports_functions_and_values_from_unsaved_modules() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let main_uri = uri(&root.join("Scratch.arem"));
    let helper = root.join("Helper.arem");
    fs::write(&helper, "pub let zz_disk = 9\n").unwrap();
    let helper_uri = uri(&helper);
    let mut client = Client::new();
    client.open(
        &helper_uri,
        "pub let zz_value = 42\npub let zz_func (x : I32) = x\n\
                              pub let zz_hidden = 0\nlet zz_hidden = 1\n",
    );
    client.diagnostics();
    let source = "unopen Core.Prelude\r\n(** Kept with the declaration. *)\r\nlet result = zz";
    client.open(&main_uri, source);
    client.diagnostics();
    client.diagnostics();
    let items = completion(&mut client, &main_uri, source, "= zz");
    let items = items.as_array().unwrap();
    assert_eq!(
        items.iter().map(|item| &item["label"]).collect::<Vec<_>>(),
        vec!["zz_func", "zz_value"]
    );
    assert_eq!(items[0]["kind"], 3);
    assert_eq!(items[1]["kind"], 6);
    assert_eq!(items[1]["textEdit"]["newText"], "zz_value");
    assert_eq!(
        items[1]["additionalTextEdits"],
        json!([{
            "newText": "open Helper (zz_value)\r\n",
            "range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 0}}
        }])
    );
    let source = "unopen Core.Prelude\r\nopen Helper (zz_value)\r\n\
                  (** Kept with the declaration. *)\r\nlet result = zz_value";
    replace(&mut client, &main_uri, 2, source);
    assert_eq!(client.diagnostics()["diagnostics"], json!([]));
    assert_eq!(client.diagnostics()["diagnostics"], json!([]));
    let source = "open Helper (zz_value)\nlet result = zz_f";
    replace(&mut client, &main_uri, 3, source);
    client.diagnostics();
    client.diagnostics();
    let items = completion(&mut client, &main_uri, source, "= zz_f");
    assert_eq!(items[0]["textEdit"]["newText"], "Helper.zz_func");
    assert!(items[0]["additionalTextEdits"].is_null());
    client.close();
}

#[test]
fn completion_can_open_a_qualified_module_and_find_re_exports() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::write(
        root.join("Helper.arem"),
        "(** The example answer. *)\npub let answer = 42\n",
    )
    .unwrap();
    fs::write(root.join("Facade.arem"), "open public Helper\n").unwrap();
    let uri = uri(&root.join("Scratch.arem"));
    let mut client = Client::new();
    let source = "let result = Facade.an";
    client.open(&uri, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, "Facade.an");
    assert_eq!(items[0]["textEdit"]["newText"], "answer");
    assert_eq!(
        items[0]["documentation"],
        "pub let answer\n\nThe example answer."
    );
    assert_eq!(
        items[0]["additionalTextEdits"][0]["newText"],
        "open Facade (answer)\n"
    );
    let source = "let result = ident";
    replace(&mut client, &uri, 2, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, "= ident");
    assert_eq!(items[0]["label"], "identity");
    assert!(
        items[0]["documentation"]
            .as_str()
            .unwrap()
            .contains("Return a value unchanged")
    );
    assert_eq!(
        items[0]["additionalTextEdits"][0]["newText"],
        "open Core.Function (identity)\n"
    );
    let source = "let result = hash_ra";
    replace(&mut client, &uri, 3, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, "= hash_ra");
    assert_eq!(items[0]["label"], "hash_raw");
    let docs = items[0]["documentation"].as_str().unwrap();
    assert!(
        docs.contains("pub let hash_raw (password : Vec<U8>)"),
        "{docs}"
    );
    assert!(docs.contains("Returns 32 raw bytes"), "{docs}");
    client.close();
}

#[test]
fn rustc_reports_borrow_errors_in_unsaved_source_and_clears_them_after_edits() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Scratch.arem");
    let uri = uri(&path);
    let source = "open Alloc.String (from)\ntype Row = { value: String }\n\
                  let escape (_ : Unit) : &String = let row = { value = String.from \"local\" } in (&row).value\n\
                  let borrowed = escape ()";
    let mut client = Client::new();
    client.open(&uri, source);
    let diagnostics = client.diagnostics();
    let error = diagnostics["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|error| error["code"] == "E0515")
        .unwrap_or_else(|| panic!("{diagnostics}"));
    assert_eq!(error["source"], "rustc");
    assert!(error["range"]["start"]["line"].as_u64().unwrap() > 0);
    assert!(
        !client
            .request(21, "textDocument/hover", position(&uri, 3, 17))
            .is_null()
    );
    replace(&mut client, &uri, 2, "let value = \"fixed\"");
    assert_eq!(client.diagnostics()["diagnostics"], json!([]));
    assert!(!path.exists());
    client.close();
}

#[test]
fn rustc_checks_arem_test_bodies_without_running_them() {
    let directory = tempfile::tempdir().unwrap();
    let uri = uri(&directory.path().join("Scratch.arem"));
    let source = "pure foreign bad : I32 -> Bool = rust \"i32::abs\"\n\
                  test bad_signature = let _ = bad 42 in ()";
    let mut client = Client::new();
    client.open(&uri, source);
    let diagnostics = client.diagnostics();
    let error = &diagnostics["diagnostics"][0];
    assert_eq!(error["code"], "E0308", "{diagnostics}");
    assert_eq!(error["range"]["start"]["line"], 1, "{diagnostics}");
    client.close();
}

#[test]
fn rustc_validates_the_generated_entrypoint_consumes_main() {
    let directory = tempfile::tempdir().unwrap();
    let uri = uri(&directory.path().join("Main.arem"));
    let mut client = Client::new();
    client.open(&uri, "open Core.IO\nlet main = pure ()\nlet moved = main");
    let diagnostics = client.diagnostics();
    let error = &diagnostics["diagnostics"][0];
    assert_eq!(error["code"], "E0382", "{diagnostics}");
    assert_eq!(error["range"]["start"]["line"], 1, "{diagnostics}");
    client.close();
}

#[test]
fn cargo_checks_rust_dependencies_against_the_unsaved_arem_signature() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir_all(root.join("helper/src")).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("Aremgo.toml"),
        "[package]\nname = 'app'\n[rust-dependencies]\nhelper = { path = 'helper' }\n",
    )
    .unwrap();
    fs::write(
        root.join("helper/Cargo.toml"),
        "[package]\nname = 'helper'\nversion = '0.1.0'\nedition = '2024'\n",
    )
    .unwrap();
    fs::write(
        root.join("helper/src/lib.rs"),
        "pub fn increment(n: i32) -> i32 { n + 1 }",
    )
    .unwrap();
    let path = root.join("src/Worker.arem");
    let uri = uri(&path);
    let mut client = Client::new();
    client.open(
        &uri,
        "pure foreign inc : I32 -> I32 = rust \"helper::increment\"\nlet value = inc 42",
    );
    assert_eq!(client.diagnostics()["diagnostics"], json!([]));
    replace(
        &mut client,
        &uri,
        2,
        "pure foreign inc : I32 -> Bool = rust \"helper::increment\"\nlet value = inc 42",
    );
    let diagnostics = client.diagnostics();
    let error = &diagnostics["diagnostics"][0];
    assert_eq!(error["code"], "E0308", "{diagnostics}");
    assert_eq!(error["range"]["start"]["line"], 1, "{diagnostics}");
    assert!(!root.join("target").exists());
    assert!(!root.join("Aremgo.lock").exists());
    assert!(!path.exists());
    client.close();
}
