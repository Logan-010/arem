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
        Self::with_capabilities(json!({}))
    }

    fn with_capabilities(capabilities: Value) -> Self {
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
        let initialize = client.request(1, "initialize", json!({"capabilities": capabilities}));
        assert_eq!(initialize["capabilities"]["positionEncoding"], "utf-16");
        assert_eq!(initialize["capabilities"]["textDocumentSync"]["change"], 2);
        assert_eq!(initialize["capabilities"]["hoverProvider"], true);
        assert_eq!(initialize["capabilities"]["definitionProvider"], true);
        assert_eq!(
            initialize["capabilities"]["documentHighlightProvider"],
            true
        );
        assert_eq!(
            initialize["capabilities"]["documentFormattingProvider"],
            true
        );
        assert_eq!(initialize["capabilities"]["documentSymbolProvider"], true);
        assert_eq!(initialize["capabilities"]["foldingRangeProvider"], true);
        assert_eq!(
            initialize["capabilities"]["codeActionProvider"]["codeActionKinds"],
            json!(["quickfix", "source.organizeImports"])
        );
        assert_eq!(
            initialize["capabilities"]["completionProvider"]["triggerCharacters"],
            json!([".", "(", ","])
        );
        assert_eq!(
            initialize["capabilities"]["completionProvider"]["resolveProvider"],
            true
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
fn formatting_uses_unsaved_text_and_does_not_edit_unchanged_lines() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Format.arem");
    fs::write(&path, "let on_disk = 0\n").unwrap();
    let uri = uri(&path);
    let mut client = Client::new();
    client.open(&uri, "let prefix = \"🎵\"\nlet n= - 3\nlet tail = 4\n");
    client.diagnostics();
    let params =
        json!({"textDocument": {"uri": uri}, "options": {"tabSize": 4, "insertSpaces": false}});
    assert_eq!(
        client.request(2, "textDocument/formatting", params.clone()),
        json!([{
            "range": {"start": {"line": 1, "character": 0}, "end": {"line": 2, "character": 0}},
            "newText": "let n = -3\n"
        }])
    );
    assert_eq!(fs::read_to_string(path).unwrap(), "let on_disk = 0\n");
    replace(&mut client, &uri, 2, "let n = -3\n");
    client.diagnostics();
    assert_eq!(
        client.request(3, "textDocument/formatting", params.clone()),
        json!([])
    );
    replace(&mut client, &uri, 3, "let n = (");
    client.diagnostics();
    assert!(
        client
            .request(4, "textDocument/formatting", params)
            .is_null()
    );
    client.close();
}

#[test]
fn outline_and_folding_work_without_successful_type_checking() {
    let directory = tempfile::tempdir().unwrap();
    let uri = uri(&directory.path().join("Outline.arem"));
    let source = "open Core.IO\nopen Core.Option\n(** 🎵\n  documentation *)\n\
                  pub type Row = {\n  count : I32\n}\n\
                  trait Size {\n  type Output;\n  let size : Self -> Output\n}\n\
                  let broken = nope\n";
    let mut client = Client::new();
    client.open(&uri, source);
    let diagnostics = client.diagnostics();
    assert!(!diagnostics["diagnostics"].as_array().unwrap().is_empty());
    let params = json!({"textDocument": {"uri": uri}});
    let symbols = client.request(2, "textDocument/documentSymbol", params.clone());
    assert_eq!(symbols[0]["name"], "Row");
    assert_eq!(symbols[0]["children"][0]["name"], "count");
    assert_eq!(
        symbols[0]["selectionRange"],
        json!({"start": {"line": 4, "character": 9}, "end": {"line": 4, "character": 12}})
    );
    assert_eq!(symbols[1]["name"], "Size");
    assert_eq!(symbols[1]["children"][0]["name"], "Output");
    assert_eq!(symbols[1]["children"][1]["name"], "size");
    assert_eq!(symbols[2]["name"], "broken");
    let folds = client.request(3, "textDocument/foldingRange", params);
    assert_eq!(
        folds[0],
        json!({"startLine": 0, "endLine": 1, "kind": "imports"})
    );
    assert_eq!(
        folds[1],
        json!({"startLine": 2, "endLine": 3, "kind": "comment"})
    );
    assert_eq!(folds[2], json!({"startLine": 4, "endLine": 6}));
    client.close();
}

#[test]
fn document_highlights_follow_binding_identity_across_shadowing() {
    let directory = tempfile::tempdir().unwrap();
    let uri = uri(&directory.path().join("Highlight.arem"));
    let mut client = Client::new();
    client.open(
        &uri,
        "let shade = 1\nlet result = let shade = 2 in shade + shade\nlet outer = shade\n",
    );
    client.diagnostics();
    let inner = client.request(2, "textDocument/documentHighlight", position(&uri, 1, 30));
    assert_eq!(
        inner,
        json!([
            {"kind": 3, "range": {"start": {"line": 1, "character": 17}, "end": {"line": 1, "character": 22}}},
            {"kind": 2, "range": {"start": {"line": 1, "character": 30}, "end": {"line": 1, "character": 35}}},
            {"kind": 2, "range": {"start": {"line": 1, "character": 38}, "end": {"line": 1, "character": 43}}}
        ])
    );
    let outer = client.request(3, "textDocument/documentHighlight", position(&uri, 0, 4));
    assert_eq!(
        outer,
        json!([
            {"kind": 3, "range": {"start": {"line": 0, "character": 4}, "end": {"line": 0, "character": 9}}},
            {"kind": 2, "range": {"start": {"line": 2, "character": 12}, "end": {"line": 2, "character": 17}}}
        ])
    );
    client.close();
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
    let preview = client.request(21, "completionItem/resolve", items[0].clone());
    assert_eq!(
        preview["documentation"],
        "Module Library.Queries\n\nanswer : I32"
    );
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
    assert_eq!(items[0]["textEdit"]["newText"], "zz_func");
    assert_eq!(items[0]["additionalTextEdits"][0]["newText"], ", zz_func");
    client.close();
}

#[test]
fn import_selectors_complete_types_constructors_and_public_exports() {
    let directory = tempfile::tempdir().unwrap();
    let library = directory.path().join("Library.arem");
    fs::write(
        &library,
        "pub type Box = Box of I32 | Empty\npub opaque type Secret = Secret of I32\n\
         pub trait Score { let score : Self -> I32 }\npub let shown = 7\nlet hidden = 3\n",
    )
    .unwrap();
    let uri = uri(&directory.path().join("Scratch.arem"));
    let mut client = Client::new();
    let source = "open Library (Bo";
    client.open(&uri, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, "(Bo");
    let edits: Vec<_> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["textEdit"]["newText"].as_str().unwrap())
        .collect();
    assert_eq!(edits, ["Box (Box)", "Box"]);
    let source = "open Library (Box (Empty, B))\nlet result = 0";
    replace(&mut client, &uri, 2, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, ", B");
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["textEdit"]["newText"], "Box");
    let target = client.request(21, "textDocument/definition", position(&uri, 0, 8));
    assert_eq!(
        target["uri"],
        Url::from_file_path(&library).unwrap().as_str()
    );
    let ty = client.request(22, "textDocument/definition", position(&uri, 0, 15));
    assert_eq!(ty["uri"], target["uri"]);
    assert_eq!(ty["range"]["start"], json!({"line": 0, "character": 9}));
    let constructor = client.request(23, "textDocument/hover", position(&uri, 0, 20));
    assert!(
        constructor["contents"]["value"]
            .as_str()
            .unwrap()
            .starts_with("Empty : ")
    );
    let source = "open Library (Bo (Empty))";
    replace(&mut client, &uri, 3, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, "(Bo");
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["textEdit"]["newText"], "Box");
    let source = "open public Library (Sc";
    replace(&mut client, &uri, 4, source);
    client.diagnostics();
    assert_eq!(completion(&mut client, &uri, source, "(Sc"), json!([]));
    let source = "open Library (shown)\nunopen Lib";
    replace(&mut client, &uri, 5, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, "unopen Lib");
    assert_eq!(items[0]["label"], "Library");
    client.close();
}

#[test]
fn bundled_imports_preview_and_navigate_to_openable_sources() {
    let directory = tempfile::tempdir().unwrap();
    let scratch = uri(&directory.path().join("Scratch.arem"));
    let source = "open Core.Option (Option, Option (Some), is_some)\n\
                  let present = is_some (&(Some 42))\n";
    let mut client = Client::new();
    client.open(&scratch, source);
    assert_eq!(client.diagnostics()["diagnostics"], json!([]));

    let hover = client.request(10, "textDocument/hover", position(&scratch, 0, 12));
    let preview = hover["contents"]["value"].as_str().unwrap();
    assert!(preview.contains("Module Core.Option"));
    assert!(preview.contains("type Option<'a>"));
    assert!(preview.contains("is_some : &Core.Option.Option<'a> -> Bool"));

    let module = client.request(11, "textDocument/definition", position(&scratch, 0, 12));
    let target_uri = module["uri"].as_str().unwrap();
    let target = Url::parse(target_uri).unwrap().to_file_path().unwrap();
    let library = fs::read_to_string(target).unwrap();
    let symbol = client.request(12, "textDocument/definition", position(&scratch, 1, 16));
    assert_eq!(symbol["uri"], target_uri);
    let line = symbol["range"]["start"]["line"].as_u64().unwrap() as usize;
    assert!(
        library
            .lines()
            .nth(line)
            .unwrap()
            .starts_with("pub let is_some")
    );

    let selector = client.request(13, "textDocument/definition", position(&scratch, 0, 35));
    assert_eq!(selector["uri"], target_uri);
    let line = selector["range"]["start"]["line"].as_u64().unwrap() as usize;
    assert!(
        library
            .lines()
            .nth(line)
            .unwrap()
            .starts_with("pub type Option")
    );

    client.open(target_uri, &library);
    client.diagnostics();
    client.diagnostics();
    let column = library.lines().nth(line).unwrap().find("Option").unwrap() as u32;
    let use_line = library
        .lines()
        .position(|line| line.starts_with("pub let is_some"))
        .unwrap();
    let use_column = library
        .lines()
        .nth(use_line)
        .unwrap()
        .find("&Option")
        .unwrap()
        + 1;
    let ty = client.request(
        14,
        "textDocument/definition",
        position(target_uri, use_line as u32, use_column as u32),
    );
    assert_eq!(ty["uri"], target_uri);
    assert_eq!(
        ty["range"]["start"],
        json!({"line": line, "character": column})
    );
    client.close();
}

#[test]
fn dependency_imports_preview_typed_exports_and_follow_reexports() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir_all(root.join("app/src")).unwrap();
    fs::create_dir_all(root.join("shared/src")).unwrap();
    fs::write(
        root.join("app/Aremgo.toml"),
        "[package]\nname = 'app'\n[dependencies]\nShared = { path = '../shared' }\n",
    )
    .unwrap();
    fs::write(
        root.join("shared/Aremgo.toml"),
        "[package]\nname = 'shared'\n",
    )
    .unwrap();
    let api = root.join("shared/src/Api.arem");
    let implementation = root.join("shared/src/Implementation.arem");
    fs::write(&api, "open public Implementation\n").unwrap();
    fs::write(&implementation,
        "pub type Boxed<'a> = Boxed of 'a\n(** Scale an integer. *)\npub let scale (value : I32) = value\nlet hidden = 0\n",
    ).unwrap();
    let scratch = uri(&root.join("app/src/Scratch.arem"));
    let mut client = Client::new();
    let source = "open Shared.Ap";
    client.open(&scratch, source);
    client.diagnostics();
    let items = completion(&mut client, &scratch, source, "Shared.Ap");
    assert_eq!(items[0]["label"], "Api");
    assert_eq!(items[0]["detail"], "Shared.Api");
    let resolved = client.request(30, "completionItem/resolve", items[0].clone());
    let preview = resolved["documentation"].as_str().unwrap();
    assert!(preview.contains("scale : I32 -> I32"));
    assert!(preview.contains("type Boxed<'a>"));
    assert!(!preview.contains("hidden"));

    let source = "open Shared.Api (Boxed, scale)\nlet result = scale 7\n";
    replace(&mut client, &scratch, 2, source);
    assert_eq!(client.diagnostics()["diagnostics"], json!([]));
    let goto = client.request(31, "textDocument/definition", position(&scratch, 0, 13));
    assert_eq!(goto["uri"], uri(&api));
    for (line, column) in [(0, 25), (1, 14)] {
        let goto = client.request(
            32,
            "textDocument/definition",
            position(&scratch, line, column),
        );
        assert_eq!(goto["uri"], uri(&implementation));
        assert_eq!(goto["range"]["start"]["line"], 2);
    }
    let goto = client.request(33, "textDocument/definition", position(&scratch, 0, 18));
    assert_eq!(goto["uri"], uri(&implementation));
    assert_eq!(goto["range"]["start"]["line"], 0);

    let source = "open Shared.Api (scale)\nlet result = sc";
    replace(&mut client, &scratch, 3, source);
    client.diagnostics();
    let items = completion(&mut client, &scratch, source, "= sc");
    assert_eq!(items[0]["detail"], "I32 -> I32");
    assert!(
        items[0]["documentation"]
            .as_str()
            .unwrap()
            .ends_with("Scale an integer.")
    );
    client.close();
}

#[test]
fn type_and_trait_completion_offer_the_right_imports_in_each_namespace() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(
        directory.path().join("Library.arem"),
        "pub type RowShape = RowShape of I32\npub trait RowScore { let score : Self -> I32 }\n",
    )
    .unwrap();
    let uri = uri(&directory.path().join("Scratch.arem"));
    let mut client = Client::new();
    let source = "let carry (shape : RowSh) = shape\n";
    client.open(&uri, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, ": RowSh");
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["label"], "RowShape");
    assert_eq!(items[0]["detail"], "type RowShape — Library");
    assert_eq!(
        items[0]["additionalTextEdits"][0]["newText"],
        "open Library (RowShape)\n"
    );
    let source = "let carry<'a : RowSc> (shape : 'a) = shape\n";
    replace(&mut client, &uri, 2, source);
    client.diagnostics();
    let items = completion(&mut client, &uri, source, ": RowSc");
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["kind"], 8);
    assert_eq!(
        items[0]["additionalTextEdits"][0]["newText"],
        "open Library (RowScore)\n"
    );
    let source = "let carry<'a : RowScore> (shape : 'a) = shape\n";
    replace(&mut client, &uri, 3, source);
    let diagnostic = client.diagnostics()["diagnostics"][0].clone();
    let actions = client.request(
        21,
        "textDocument/codeAction",
        json!({
            "textDocument": {"uri": uri}, "range": diagnostic["range"],
            "context": {"only": ["quickfix"], "diagnostics": [diagnostic]}
        }),
    );
    assert_eq!(
        actions[0]["edit"]["changes"][&uri][0]["newText"],
        "open Library (RowScore)\n"
    );
    replace(
        &mut client,
        &uri,
        4,
        "open Library (RowScore)\nlet carry<'a : RowScore> (shape : 'a) = shape\n",
    );
    assert_eq!(client.diagnostics()["diagnostics"], json!([]));
    let target = client.request(22, "textDocument/definition", position(&uri, 1, 17));
    assert_eq!(
        target["uri"],
        Url::from_file_path(directory.path().join("Library.arem"))
            .unwrap()
            .as_str()
    );
    assert_eq!(target["range"]["start"]["line"], 1);
    client.close();
}

#[test]
fn constructor_quick_fix_extends_an_import_and_versions_the_edit() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(
        directory.path().join("Palette.arem"),
        "pub type Shade = CrimsonTint | DeepBlue\n",
    )
    .unwrap();
    let uri = uri(&directory.path().join("Scratch.arem"));
    let mut client = Client::with_capabilities(
        json!({"workspace": {"workspaceEdit": {"documentChanges": true}}}),
    );
    client.open(&uri, "open Palette (Shade)\nlet tint = CrimsonTint\n");
    let diagnostic = client.diagnostics()["diagnostics"][0].clone();
    let params = json!({
        "textDocument": {"uri": uri},
        "range": diagnostic["range"],
        "context": {"only": ["quickfix"], "diagnostics": [diagnostic]}
    });
    let actions = client.request(2, "textDocument/codeAction", params.clone());
    assert_eq!(actions.as_array().unwrap().len(), 1);
    assert_eq!(actions[0]["title"], "Import `CrimsonTint` from `Palette`");
    assert_eq!(actions[0]["isPreferred"], true);
    let change = &actions[0]["edit"]["documentChanges"][0];
    assert_eq!(change["textDocument"], json!({"uri": uri, "version": 1}));
    assert_eq!(
        change["edits"],
        json!([{
            "range": {"start": {"line": 0, "character": 19}, "end": {"line": 0, "character": 19}},
            "newText": ", Shade (CrimsonTint)"
        }])
    );
    replace(
        &mut client,
        &uri,
        2,
        "open Palette (Shade, Shade (CrimsonTint))\nlet tint = CrimsonTint\n",
    );
    assert_eq!(client.diagnostics()["diagnostics"], json!([]));
    assert_eq!(
        client.request(3, "textDocument/codeAction", params),
        json!([])
    );
    client.close();
}

#[test]
fn a_module_typo_quick_fix_changes_only_the_misspelled_segment() {
    let directory = tempfile::tempdir().unwrap();
    fs::create_dir(directory.path().join("Package")).unwrap();
    fs::write(
        directory.path().join("Package/Numbers.arem"),
        "pub let answer = 42\n",
    )
    .unwrap();
    let uri = uri(&directory.path().join("Scratch.arem"));
    let mut client = Client::new();
    client.open(&uri, "open Package.Numebrs (answer)\nlet result = answer\n");
    let diagnostic = client.diagnostics()["diagnostics"][0].clone();
    let actions = client.request(
        2,
        "textDocument/codeAction",
        json!({
            "textDocument": {"uri": uri},
            "range": diagnostic["range"],
            "context": {"diagnostics": [diagnostic]}
        }),
    );
    assert_eq!(actions.as_array().unwrap().len(), 1);
    assert_eq!(actions[0]["title"], "Use module `Package.Numbers`");
    assert_eq!(
        actions[0]["edit"]["changes"][&uri],
        json!([{
            "range": {"start": {"line": 0, "character": 13}, "end": {"line": 0, "character": 20}},
            "newText": "Numbers"
        }])
    );
    replace(
        &mut client,
        &uri,
        2,
        "open Package.Numbers (answer)\nlet result = answer\n",
    );
    assert_eq!(client.diagnostics()["diagnostics"], json!([]));
    client.close();
}

#[test]
fn organize_imports_sorts_selectors_without_moving_opens_or_comments() {
    let directory = tempfile::tempdir().unwrap();
    let uri = uri(&directory.path().join("Scratch.arem"));
    let mut client = Client::new();
    client.open(
        &uri,
        "open Core.Option (Option (Some), Option, Option (None, Some))\n\
                       open Core.Bool (or_, (* keep *) not)\n\
                       open Core.Result (is_ok, is_err, is_ok)\n",
    );
    assert_eq!(client.diagnostics()["diagnostics"], json!([]));
    let actions = client.request(
        2,
        "textDocument/codeAction",
        json!({
            "textDocument": {"uri": uri},
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
            "context": {"only": ["source.organizeImports"], "diagnostics": []}
        }),
    );
    assert_eq!(actions.as_array().unwrap().len(), 1);
    let edits = actions[0]["edit"]["changes"][&uri].as_array().unwrap();
    assert_eq!(edits.len(), 2);
    assert_eq!(
        edits[0]["range"]["start"],
        json!({"line": 0, "character": 17})
    );
    assert_eq!(edits[0]["newText"], "(Option, Option (None, Some))");
    assert_eq!(
        edits[1]["range"]["start"],
        json!({"line": 2, "character": 17})
    );
    assert_eq!(edits[1]["newText"], "(is_err, is_ok)");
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
    let borrow = "(&row).value";
    let line = source.lines().nth(2).unwrap();
    let start = line.find(borrow).unwrap();
    assert_eq!(
        error["range"],
        json!({
            "start": {"line": 2, "character": start},
            "end": {"line": 2, "character": start + borrow.len()}
        })
    );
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
fn rustc_reports_move_and_use_ranges_in_utf16() {
    let directory = tempfile::tempdir().unwrap();
    let uri = uri(&directory.path().join("Scratch.arem"));
    let line = "let result = let local = String.from \"💡\" in let moved = local in local";
    let mut client = Client::with_capabilities(json!({
        "textDocument": {"publishDiagnostics": {"relatedInformation": true}}
    }));
    client.open(&uri, &format!("open Alloc.String (from)\n{line}"));
    let diagnostics = client.diagnostics();
    let error = &diagnostics["diagnostics"][0];
    assert_eq!(error["code"], "E0382", "{diagnostics}");
    assert_eq!(
        error["message"], "use of moved value: `local`",
        "{diagnostics}"
    );
    let later_use = line[..line.rfind("local").unwrap()].encode_utf16().count();
    assert_eq!(
        error["range"],
        json!({
            "start": {"line": 1, "character": later_use},
            "end": {"line": 1, "character": later_use + "local".len()}
        }),
        "{diagnostics}"
    );
    let first_use = line[..line.find("= local").unwrap() + 2]
        .encode_utf16()
        .count();
    assert!(
        error["relatedInformation"]
            .as_array()
            .unwrap()
            .iter()
            .any(|info| {
                info["message"] == "value moved here"
                    && info["location"]
                        == json!({
                            "uri": uri,
                            "range": {
                                "start": {"line": 1, "character": first_use},
                                "end": {"line": 1, "character": first_use + "local".len()}
                            }
                        })
            }),
        "{diagnostics}"
    );
    client.close();
}

#[test]
fn rustc_points_at_captured_moves_and_explains_consuming_stages() {
    let directory = tempfile::tempdir().unwrap();
    let uri = uri(&directory.path().join("Scratch.arem"));
    let definition = "let consume (input : String) (_ : Unit) = input";
    let mut client = Client::new();
    client.open(&uri, &format!(
        "open Alloc.String (from)\n{definition}\nlet result = consume (String.from \"owned\") ()"
    ));
    let diagnostics = client.diagnostics();
    let error = &diagnostics["diagnostics"][0];
    assert_eq!(error["code"], "E0507", "{diagnostics}");
    let start = definition.rfind("input").unwrap();
    assert_eq!(
        error["range"],
        json!({
            "start": {"line": 1, "character": start},
            "end": {"line": 1, "character": start + "input".len()}
        }),
        "{diagnostics}"
    );
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains("cannot move out of `input`, a value captured by a reusable function"),
        "{diagnostics}"
    );
    assert!(message.contains("`fun once`"), "{diagnostics}");
    assert!(!message.contains("__value_"), "{diagnostics}");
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
        "[package]\nname = 'app'\n[cargo.dependencies]\nhelper = { path = 'helper' }\n",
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
