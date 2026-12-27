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
