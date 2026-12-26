use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

#[test]
fn rust_callbacks_receive_nested_io_without_running_it() {
    let fixture = Fixture::new(
        r#"
open Core.IO
open Core.Result (Result, Ok)

pub let relay
    (callback : FnOnce<IO<IO<Result<I32, Bool>>>, Result<I32, Bool>>)
    (action : IO<IO<Result<I32, Bool>>>) =
  let saved = callback in saved action

pub let curried
    (callback : I32 -> FnOnce<IO<IO<Result<I32, Bool>>>, Result<I32, Bool>>) =
  callback 1i32 (pure (pure (Ok 41i32)))
"#,
    );
    fixture.run(
        r#"
use callables::__arem_io::{defer, unsafe_perform_io as run};
use core::cell::Cell;

fn main() {
    for expected in [Ok(42), Err(true)] {
        let calls = Cell::new(0);
        let count = &calls;
        let outer = defer(move |()| {
            count.set(count.get() + 1);
            defer(move |()| {
                count.set(count.get() + 1);
                expected
            })
        });
        let result: Result<i32, bool> = callables::relay(|action| {
            assert_eq!(calls.get(), 0);
            let inner = run(action);
            assert_eq!(calls.get(), 1);
            let result = run(inner);
            assert_eq!(calls.get(), 2);
            result
        }, outer);
        assert_eq!(result, expected);
    }

    let calls = Cell::new(0);
    let outer = defer(|()| { calls.set(1); defer(|()| Ok(0)) });
    assert_eq!(callables::relay(|action| { drop(action); Err(false) }, outer), Err(false));
    assert_eq!(calls.get(), 0);

    assert_eq!(callables::curried(|offset| move |action| {
        run(run(action)).map(|value| value + offset)
    }), Ok(42));
}
"#,
        true,
    );
}

#[test]
fn rust_callbacks_return_independently_deferred_nested_io() {
    let fixture = Fixture::new(
        r#"
open Core.IO
open Core.Result (Result)

pub let request (callback : FnOnce<Unit, IO<IO<Result<I32, Bool>>>>)
    : IO<IO<Result<I32, Bool>>> =
  callback ()

pub let flatten (callback : FnOnce<Unit, IO<IO<Result<I32, Bool>>>>)
    : IO<Result<I32, Bool>> =
  let* inner = request callback in inner

pub let select (build : Bool -> IO<IO<Result<I32, Bool>>>) (reject : Bool)
    : IO<IO<Result<I32, Bool>>> =
  build reject

pub let curried (build : I32 -> FnOnce<Bool, IO<IO<Result<I32, Bool>>>>)
    (reject : Bool) : IO<IO<Result<I32, Bool>>> =
  build 42i32 reject
"#,
    );
    fixture.run(
        r#"
use callables::__arem_io::{defer, unsafe_perform_io as run};
use core::cell::RefCell;

fn main() {
    let events = RefCell::new(Vec::new());
    let log = &events;
    let source = defer(move |()| {
        log.borrow_mut().push("outer");
        defer(move |()| {
            log.borrow_mut().push("inner");
            Ok(41)
        })
    });
    let owned = String::from("callback");
    let outer = callables::request(move |()| {
        assert_eq!(owned, "callback");
        drop(owned);
        log.borrow_mut().push("callback");
        source
    });
    assert_eq!(*log.borrow(), ["callback"]);
    let inner = run(outer);
    assert_eq!(*log.borrow(), ["callback", "outer"]);
    let result: Result<i32, bool> = run(inner);
    assert_eq!(result, Ok(41));
    assert_eq!(*log.borrow(), ["callback", "outer", "inner"]);

    let build = |reject| defer(move |()| {
        log.borrow_mut().push("selected outer");
        defer(move |()| {
            log.borrow_mut().push("selected inner");
            if reject { Err(true) } else { Ok(7) }
        })
    });
    drop(callables::select(build, false));
    assert_eq!(log.borrow().len(), 3);
    let inner = run(callables::select(build, true));
    assert_eq!(log.borrow().last(), Some(&"selected outer"));
    assert_eq!(run(inner), Err(true));
    assert_eq!(log.borrow().last(), Some(&"selected inner"));

    let flattened = callables::flatten(|()| build(false));
    assert_eq!(log.borrow().len(), 5);
    assert_eq!(run(flattened), Ok(7));
    assert_eq!(&log.borrow()[5..], ["selected outer", "selected inner"]);

    let outer = callables::curried(|value| move |reject| {
        defer(move |()| defer(move |()| if reject { Err(true) } else { Ok(value) }))
    }, false);
    assert_eq!(run(run(outer)), Ok(42));
}
"#,
        true,
    );
    assert!(!fixture.emit(true).unwrap().contains("extern crate alloc"));
}

#[test]
fn rust_consumers_call_opaque_closure_exports_without_allocation() {
    let fixture = Fixture::new(
        "pub let increment (offset : I32) : I32 -> I32 = fun value -> offset + value\n\
         pub let own value : FnOnce<Unit, 'a> = fun once _ -> value\n\
         pub let forward (callback : I32 -> I32) : I32 -> I32 = fun value -> callback value\n\
         pub let positional (offset : I32) = fun (value : I32) -> offset + value",
    );
    for no_std in [false, true] {
        fixture.run(
            "fn main() { let add = callables::increment(20); \
             assert_eq!(add(21), 41); assert_eq!(add(22), 42); \
             let owned = callables::own(String::from(\"owned\")); assert_eq!(owned(()), \"owned\"); \
             let text = String::from(\"borrowed\"); \
             let forwarded = callables::forward(|value| value + text.len() as i32); \
             assert_eq!(forwarded(34), 42); \
             assert_eq!(callables::positional(20, 22), 42); }",
            no_std,
        );
    }
    let rust = fixture.emit(true).unwrap();
    assert!(rust.contains("impl ::core::ops::Fn(i32) -> i32"));
    assert!(rust.contains("impl ::core::ops::FnOnce(()) -> T0"));
    assert!(!rust.contains("extern crate alloc"));
}

#[test]
fn exported_closure_factories_run_strict_prefixes_before_returning() {
    let fixture = Fixture::new(
        "pub let build (observe : I32 -> I32) = \
           let offset = observe 1 in fun (value : I32) -> offset + observe value\n\
         pub let run observe = build observe 41",
    );
    fixture.run(
        "fn main() { let events = std::cell::RefCell::new(Vec::new()); \
         let callback = |value| { events.borrow_mut().push(value); value }; \
         let saved = callables::build(callback); assert_eq!(*events.borrow(), [1]); \
         assert_eq!(saved(41), 42); assert_eq!(saved(42), 43); \
         assert_eq!(*events.borrow(), [1, 41, 42]); \
         assert_eq!(callables::run(callback), 42); }",
        true,
    );
}

#[test]
fn two_stage_closure_exports_preserve_rust_and_arem_call_order() {
    let fixture = Fixture::new(
        r#"
pub let build (observe : I32 -> I32) owned =
  let prefix = observe 1 in
  fun once (first : I32) ->
    let middle = observe (first + prefix) in
    fun once (second : I32) ->
      let finished = observe (second + middle - 2) in owned

pub let run observe (argument : I32 -> I32) owned =
  build observe owned (argument 2) (argument 4)

pub let repeat (offset : I32) : I32 -> FnOnce<I32, I32> =
  fun first -> fun once second -> offset + first + second

pub let forward (callback : I32 -> I32 -> I32) = callback
"#,
    );
    for no_std in [false, true] {
        fixture.run(
            r#"
use core::cell::RefCell;

struct Owned(String);

fn main() {
    let events = RefCell::new(Vec::new());
    let observe = |value| { events.borrow_mut().push(value); value };
    let first = callables::build(observe, Owned(String::from("owned")));
    assert_eq!(*events.borrow(), [1]);
    let second = first(observe(2));
    assert_eq!(*events.borrow(), [1, 2, 3]);
    let owned = second(observe(4));
    assert_eq!(*events.borrow(), [1, 2, 3, 4, 5]);
    assert_eq!(owned.0, "owned");

    events.borrow_mut().clear();
    let owned = callables::run(observe, observe, Owned(String::from("forwarded")));
    assert_eq!(*events.borrow(), [1, 2, 3, 4, 5]);
    assert_eq!(owned.0, "forwarded");

    let repeat = callables::repeat(1);
    let add_two = repeat(2);
    let add_three = repeat(3);
    assert_eq!(add_two(39), 42);
    assert_eq!(add_three(38), 42);
    assert_eq!(callables::forward(|a| move |b| a + b)(40)(2), 42);
}
"#,
            no_std,
        );
    }
    let rust = fixture.emit(true).unwrap();
    assert!(!rust.contains("extern crate alloc"));
}

#[test]
fn two_stage_closure_exports_enforce_fn_once_at_each_stage() {
    let fixture = Fixture::new(
        "pub let build value : FnOnce<Unit, FnOnce<Unit, 'a>> = fun once _ -> fun once _ -> value",
    );
    succeeds(fixture.compile(true));
    for calls in [
        "let first = callables::build(42); let _ = first(()); let _ = first(());",
        "let second = callables::build(42)(()); let _ = second(()); let _ = second(());",
    ] {
        let output = fixture.consumer(&format!("fn main() {{ {calls} }}"));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(
            stderr.contains("error[E0382]") && stderr.contains("moved value"),
            "{stderr}"
        );
    }
}

#[test]
fn opaque_closure_exports_forward_imported_partials_and_keep_source_calls_curried() {
    let fixture = Fixture::new(
        "open Helpers\n\
         pub let make (offset : I32) : I32 -> I32 = Helpers.add offset\n\
         pub let run (offset : I32) (value : I32) = make offset value",
    );
    fixture.write("Helpers.arem", "pub let add (a : I32) (b : I32) = a + b");
    fixture.run("fn main() { let saved = callables::make(20); assert_eq!(saved(22), 42); assert_eq!(callables::run(40, 2), 42); }", true);
}

#[test]
fn consuming_closure_exports_are_single_use_in_rust_consumers() {
    let fixture = Fixture::new(
        "pub let captured value : FnOnce<Unit, 'a> = fun once _ -> value\n\
         pub let capture_free (_ : Unit) : FnOnce<I32, I32> = fun once value -> value",
    );
    succeeds(fixture.compile(true));
    for source in [
        "fn main() { let saved = callables::captured(String::from(\"owned\")); let _ = saved(()); let _ = saved(()); }",
        "fn main() { let saved = callables::capture_free(()); let _ = saved(1); let _ = saved(2); }",
    ] {
        let output = fixture.consumer(source);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("moved value"));
    }
}

#[test]
fn reusable_closure_exports_cannot_consume_owned_captures() {
    let fixture =
        Fixture::new("pub let invalid (value : String) : Unit -> String = fun _ -> value");
    let output = fixture.compile(true);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("FnOnce") || stderr.contains("cannot move"),
        "{stderr}"
    );
}

#[test]
fn closure_exports_capture_shared_borrows_without_requiring_static() {
    let fixture = Fixture::new("pub let read (value : &I32) : Unit -> I32 = fun _ -> *value");
    fixture.run(
        "fn main() { let value = 42; let read = callables::read(&value); \
         assert_eq!(read(()), 42); assert_eq!(read(()), 42); }",
        true,
    );
    let output = fixture.consumer(
        "fn main() { let read = { let value = 42; callables::read(&value) }; let _ = read(()); }",
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("does not live long enough"));
}

#[test]
fn named_partials_evaluate_arguments_once_and_strict_prefixes_in_order() {
    let fixture = Fixture::new(
        "let build (observe : I32 -> I32) = \
           let first = observe 1 in fun (value : I32) -> first + value\n\
         let combine (a : I32) (b : I32) (c : I32) = a + b + c\n\
         pub let run (observe : I32 -> I32) (later : I32 -> I32) = \
           let pair = combine (later 0) in \
           let finish = pair (later 2) in \
           let saved = build observe in \
           let first = saved (later 3) in first + saved 4 + finish 5",
    );
    fixture.run(
        "fn main() { let events = std::cell::RefCell::new(Vec::new()); \
         let observe = |value| { events.borrow_mut().push(value); value }; \
         assert_eq!(callables::run(observe, observe), 16); \
         assert_eq!(*events.borrow(), [0, 2, 1, 3]); }",
        true,
    );
}

#[test]
fn imported_named_partials_preserve_definition_site_and_reusable_borrows() {
    let fixture = Fixture::new(
        "open Helpers\nlet count (value : I32) = value + 100\n\
         pub let run (callback : I32 -> I32) n = \
           let saved = Helpers.apply callback in saved n + saved 20",
    );
    fixture.write("Helpers.arem", "let count (value : I32) = value + 1\npub let apply (callback : I32 -> I32) value = count (callback value)");
    fixture.run("fn main() { let owned = String::from(\"a\"); let callback = move |value| value + owned.len() as i32; assert_eq!(callables::run(callback, 18), 42); }", true);
}

#[test]
fn consuming_named_partials_move_captures_and_cannot_be_reused() {
    let source = "let keep value = fun once (_ : Unit) -> value";
    Fixture::new(&format!(
        "{source}\npub let run value = let saved = keep value in saved ()"
    ))
    .run(
        "fn main() { assert_eq!(callables::run(String::from(\"owned\")), \"owned\"); }",
        true,
    );
    for invalid in [
        "pub let run (value : String) = let saved = keep value in let first = saved () in saved ()",
        "pub let run (value : I32) = let saved = keep value in let first = saved () in saved ()",
        "pub let run (value : String) = let saved = keep value in (saved (), value)",
    ] {
        let fixture = Fixture::new(&format!("{source}\n{invalid}"));
        let output = fixture.compile(true);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("moved value"));
    }
}

#[test]
fn annotated_generic_partials_preserve_trait_dispatch_and_recursive_calls() {
    let fixture = Fixture::new(
        "open Core.Ops (Add)\n\
         let combine left right = Add.add left right\n\
         let rec repeat (count : I32) (value : I32) = \
           if count = 0 then value else repeat (count - 1) (value + 1)\n\
         pub let number value = let saved : I32 -> I32 = combine 20i32 in saved value\n\
         pub let float value = let saved : F64 -> F64 = combine 1.0f64 in saved value\n\
         pub let count value = let saved = repeat 2i32 in saved value",
    );
    for no_std in [false, true] {
        fixture.run(
            "fn main() { assert_eq!(callables::number(22), 42); \
             assert_eq!(callables::float(0.5), 1.5); assert_eq!(callables::count(40), 42); }",
            no_std,
        );
    }
}

#[test]
fn top_level_mutual_recursion_is_emitted_as_sibling_functions() {
    let fixture = Fixture::new(
        "let rec even (n : I32) = if n = 0 then true else odd (n - 1)\n\
         and odd (n : I32) = if n = 0 then false else even (n - 1)\n\
         pub let is_even n = even n\n\
         pub let is_odd n = odd n",
    );
    for no_std in [false, true] {
        fixture.run(
            "fn main() { assert!(callables::is_even(10i32)); assert!(callables::is_odd(9i32)); \
             assert!(!callables::is_even(9i32)); assert!(!callables::is_odd(8i32)); }",
            no_std,
        );
    }
}

#[test]
fn source_closures_pass_to_callbacks_and_keep_outer_generic_types() {
    let fixture = Fixture::new(
        "open Core.Function\npub let tag value = apply (fun owned -> (owned, true)) value\n\
         pub let increase value = (fun (number : I32) -> number + 1) value\n\
         pub let own value = apply_once (fun once (_ : Unit) -> value) ()",
    );
    for no_std in [false, true] {
        fixture.run(
            "fn main() { let (value, flag) = callables::tag(String::from(\"owned\")); \
             assert_eq!(value, \"owned\"); assert!(flag); assert_eq!(callables::increase(41), 42); \
             assert_eq!(callables::own(String::from(\"once\")), \"once\"); }",
            no_std,
        );
    }
    assert!(!fixture.emit(true).unwrap().contains("extern crate alloc"));
}

#[test]
fn local_functions_preserve_shadowing_and_curried_stages() {
    let fixture = Fixture::new(
        "pub let run (offset : I32) (value : I32) = \
         let change (number : I32) (extra : I32) = number + extra + offset in \
         let old = change value in \
         let change (number : I32) = old number in change 2 + change 3",
    );
    fixture.run("fn main() { assert_eq!(callables::run(1, 10), 27); }", true);
}

#[test]
fn source_closure_stages_keep_strict_effect_order_at_the_rust_boundary() {
    let fixture = Fixture::new(
        "pub let run (observe : I32 -> Unit) (argument : Unit -> I32) = \
         let left = observe 0 in \
         let stage = fun once (value : I32) -> \
           let first = observe 1 in fun once (extra : I32) -> \
             let second = observe 3 in value + extra in \
         stage 20 (argument ())",
    );
    fixture.run(
        "fn main() { let events = std::cell::RefCell::new(Vec::new()); \
         let result = callables::run(|step| events.borrow_mut().push(step), \
             |()| { events.borrow_mut().push(2); 22 }); \
         assert_eq!(result, 42); assert_eq!(*events.borrow(), [0, 1, 2, 3]); }",
        true,
    );
}

#[test]
fn local_once_literals_cannot_be_reused_even_without_owned_captures() {
    for expression in ["value", "value + offset"] {
        let fixture = Fixture::new(&format!(
            "pub let invalid (offset : I32) = \
             let run = fun once (value : I32) -> {expression} in \
             let first = run 20 in first + run 22"
        ));
        let output = fixture.compile(true);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("moved value"));
    }
}

#[test]
fn reusable_local_functions_cannot_consume_an_owned_capture() {
    let fixture =
        Fixture::new("pub let invalid (owned : String) = let run (_ : Unit) = owned in run ()");
    let output = fixture.compile(true);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("FnOnce"));
}

struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new(source: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/aremc-library-callable-tests")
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
    fn compile(&self, no_std: bool) -> Output {
        let rust = self.emit(no_std).unwrap();
        assert_eq!(
            rust,
            self.emit(no_std).unwrap(),
            "emission is deterministic"
        );
        self.write("generated.rs", &rust);
        self.rustc(
            "generated.rs",
            &["--crate-type=rlib", "--crate-name=callables"],
            "libcallables.rlib",
        )
    }
    fn consumer(&self, source: &str) -> Output {
        self.write("consumer.rs", source);
        self.rustc(
            "consumer.rs",
            &["--extern", "callables=libcallables.rlib"],
            "consumer",
        )
    }
    fn run(&self, source: &str, no_std: bool) {
        succeeds(self.compile(no_std));
        succeeds(self.consumer(source));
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
fn inferred_and_annotated_reusable_parameters_are_native_rust_generics() {
    let fixture = Fixture::new(
        "unopen Core.Prelude\npub let apply f value = f value\npub let twice (f : I32 -> I32) value = f (f value)",
    );
    for no_std in [false, true] {
        fixture.run("use core::cell::Cell; struct Owned(String); fn read(value: &Owned) -> usize { value.0.len() } fn main() { let count = Cell::new(0); let reference = &count; let owned = Owned(String::from(\"owned\")); let f = move |value| { assert_eq!(read(&owned), 5); reference.set(reference.get() + 1); value + 1 }; assert_eq!(callables::twice(f, 40), 42); assert_eq!(count.get(), 2); assert_eq!(callables::apply(|text: String| text.len(), String::from(\"owned\")), 5); }", no_std);
    }
    let rust = fixture.emit(true).unwrap();
    assert!(rust.contains("::core::ops::Fn("));
    assert!(!rust.contains("extern crate alloc"));
    assert!(!rust.contains("dyn Fn"));
    assert!(!rust.contains("'static"));
}

#[test]
fn consuming_parameters_accept_owned_once_closures_and_forward_them() {
    let fixture = Fixture::new(
        "let invoke (f : FnOnce<String, String>) = fun once value -> f value\npub let forward (f : FnOnce<String, String>) = fun once value -> invoke f value",
    );
    for no_std in [false, true] {
        fixture.run("fn main() { let prefix = String::from(\"owned \"); let take = move |suffix: String| prefix + &suffix; assert_eq!(callables::forward(take, String::from(\"once\")), \"owned once\"); }", no_std);
    }
}

#[test]
fn distinct_parameters_with_the_same_signature_allow_distinct_closure_types() {
    let fixture = Fixture::new(
        "pub let both (first : I32 -> I32) (second : I32 -> I32) value = first value + second value",
    );
    fixture.run("fn main() { let offset = 1; assert_eq!(callables::both(move |value| value + offset, |value| value * 2, 10), 31); }", true);
}

#[test]
fn nonstatic_rust_captures_and_generic_borrowed_results_do_not_need_boxing() {
    let fixture = Fixture::new(
        "unopen Core.Prelude\npub let apply f value = f value\npub let read (f : &I32 -> I32) (value : &I32) = f value\npub let borrow (f : &I32 -> &I32) (value : &I32) : &I32 = f value",
    );
    fixture.run("fn identity(value: &i32) -> &i32 { value } fn main() { let owned = String::from(\"borrowed\"); let result = callables::apply(|()| owned.as_str(), ()); assert_eq!(result, \"borrowed\"); assert_eq!(callables::read(|value: &i32| *value + owned.len() as i32, &34), 42); let input = 42; assert!(core::ptr::eq(callables::borrow(identity, &input), &input)); assert_eq!(owned, \"borrowed\"); }", true);
}

#[test]
fn curried_fn_and_once_result_stages_keep_their_individual_contracts() {
    let fixture = Fixture::new(
        "pub let run (f : I32 -> I32 -> I32) first second = f first second\npub let run_once (f : FnOnce<String, FnOnce<String, String>>) = fun once first second -> f first second\npub let mixed (f : I32 -> FnOnce<String, String>) value = fun once suffix -> f value suffix",
    );
    fixture.run("fn main() { assert_eq!(callables::run(|first| move |second| first + second, 20, 22), 42); let prefix = String::from(\"prefix \"); let f = move |first: String| { let saved = prefix + &first; move |second: String| saved + &second }; assert_eq!(callables::run_once(f, String::from(\"first \"), String::from(\"second\")), \"prefix first second\"); assert_eq!(callables::mixed(|value: i32| { let owned = value.to_string(); move |suffix: String| owned + &suffix }, 42, String::from(\" mixed\")), \"42 mixed\"); }", true);
}

#[test]
fn callback_stages_run_before_evaluating_the_following_argument() {
    let fixture = Fixture::new(
        "pub let run (f : FnOnce<I32, FnOnce<I32, I32>>) (argument : FnOnce<Unit, I32>) = f 20 (argument ())",
    );
    fixture.run("use core::cell::RefCell; fn main() { let events = RefCell::new(Vec::new()); let reference = &events; let f = |first| { reference.borrow_mut().push(1); move |second| { reference.borrow_mut().push(3); first + second } }; let argument = |()| { events.borrow_mut().push(2); 22 }; assert_eq!(callables::run(f, argument), 42); assert_eq!(*events.borrow(), [1, 2, 3]); }", true);
}

#[test]
fn callback_results_preserve_inferred_operator_predicates_and_associated_outputs() {
    let fixture = Fixture::new("pub let calculate f value extra = f value + extra");
    fixture.run("struct Left; struct Right; impl core::ops::Add<Right> for Left { type Output = String; fn add(self, _: Right) -> String { String::from(\"associated\") } } fn main() { assert_eq!(callables::calculate(|()| Left, (), Right), \"associated\"); }", true);
}

#[test]
fn imported_higher_order_functions_forward_callbacks_without_changing_ownership() {
    let fixture = Fixture::new(
        "open Helpers\npub let reusable f value = Helpers.apply f value\npub let consuming (f : FnOnce<String, String>) = fun once value -> Helpers.apply_once f value",
    );
    fixture.write("Helpers.arem", "pub let apply f value = f value\npub let apply_once (f : FnOnce<String, String>) = fun once value -> f value");
    fixture.run("fn main() { assert_eq!(callables::reusable(|value| value + 1, 41), 42); let owned = String::from(\"owned\"); assert_eq!(callables::consuming(move |text: String| owned + &text, String::from(\" once\")), \"owned once\"); }", true);
}

#[test]
fn unary_named_functions_can_be_passed_as_native_function_items() {
    let fixture = Fixture::new(
        "open Core.Function\nlet increment (value : I32) = value + 1\nlet identity value = value\npub let run value = apply increment value\npub let keep value = apply identity value",
    );
    fixture.run("fn main() { assert_eq!(callables::run(41), 42); assert_eq!(callables::keep(String::from(\"owned\")), \"owned\"); }", true);
}

#[test]
fn bundled_function_combinators_accept_native_callback_parameters_when_fully_applied() {
    let fixture = Fixture::new(
        "open Core.Function\npub let compose outer = fun once inner value -> Core.Function.compose outer inner value\npub let once (outer : FnOnce<I32, String>) = fun once (inner : FnOnce<String, I32>) value -> compose_once outer inner value\npub let flip f = fun once second first -> Core.Function.flip f second first",
    );
    fixture.run("fn main() { assert_eq!(callables::compose(|value| value + 1, |value| value * 2, 20), 41); let prefix = String::from(\"length \"); let captured = String::from(\"!\"); assert_eq!(callables::once(move |length: i32| prefix + &length.to_string(), move |text: String| (text + &captured).len() as i32, String::from(\"owned\")), \"length 6\"); assert_eq!(callables::flip(|first| move |second| first - second, 2i32, 44i32), 42); }", true);
}

#[test]
fn once_callback_calls_and_aliases_cannot_be_duplicated_in_generated_rust() {
    for source in [
        "pub let bad (f : FnOnce<Unit, I32>) = let ignored = f () in f ()",
        "pub let bad (f : FnOnce<Unit, I32>) = let alias = f in let ignored = alias () in f ()",
    ] {
        let output = Fixture::new(source).compile(true);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("moved value"));
    }
}

#[test]
fn reusable_callback_calls_borrow_but_forwarding_still_moves_the_value() {
    let fixture =
        Fixture::new("pub let alias (f : I32 -> I32) value = let saved = f in saved (saved value)");
    fixture.run(
        "fn main() { assert_eq!(callables::alias(|value| value + 1, 40), 42); }",
        true,
    );
    let invalid = Fixture::new(
        "let apply (f : I32 -> I32) value = f value\npub let bad (f : I32 -> I32) value = let ignored = apply f value in apply f value",
    );
    let output = invalid.compile(true);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("moved value"));
}

#[test]
fn rust_once_or_mutable_only_closures_cannot_satisfy_a_reusable_contract() {
    let fixture = Fixture::new("pub let run (f : Unit -> I32) = f ()");
    succeeds(fixture.compile(true));
    for source in [
        "fn main() { let owned = String::from(\"owned\"); let f = move |()| { drop(owned); 42 }; let _ = callables::run(f); }",
        "fn main() { let mut count = 0; let f = |()| { count += 1; count }; let _ = callables::run(f); }",
    ] {
        let output = fixture.consumer(source);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("Fn"));
    }
}

#[test]
fn unsupported_callable_shapes_remain_explicit_diagnostics() {
    for source in [
        "pub let returned (f : I32 -> I32 -> I32 -> I32) = f",
        "pub let choose flag (f : I32 -> I32 -> I32 -> I32) (g : I32 -> I32 -> I32 -> I32) = if flag then f else g",
        "pub let accept (f : (I32 -> I32) -> I32) (g : I32 -> I32) = f g",
        "open Core.Function\nopen Core.Ops (Neg)\npub let run (value : I32) = apply Neg.neg value",
        "open Core.Function\ntrait Step { let step : Self -> Self }\nimpl Step for I32 { let step value = value + 1 }\npub let run (value : I32) = apply Step.step value",
        "pub let borrowed (f : Unit -> &I32) = f ()",
        "pub let ambiguous (f : (&I32 * &I32) -> &I32) (pair : &I32 * &I32) = f pair",
    ] {
        let fixture = Fixture::new(source);
        assert!(fixture.emit(true).is_err());
        let output = Command::new(env!("CARGO_BIN_EXE_aremc"))
            .current_dir(&fixture.root)
            .args(["--emit-rust", "--no-std", "Main.arem", "-o", "generated.rs"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(!fixture.root.join("generated.rs").exists());
    }
}

#[test]
fn runtime_selected_callables_preserve_native_fn_and_fn_once_contracts() {
    let fixture = Fixture::new(
        r#"
pub let reusable (test : Unit -> Bool) (observe : I32 -> I32) =
  if test () then
    let offset = observe 1 in fun (value : &I32) -> *value + offset
  else
    let offset = observe 2 in fun (value : &I32) -> *value - offset

pub let consuming tag (first : FnOnce<Unit, 'a>) (second : FnOnce<Unit, 'a>) (fallback : FnOnce<Unit, 'a>) =
  match tag with
  | 0i32 -> first
  | 1i32 -> second
  | _ -> fallback

pub let apply_selected flag (f : I32 -> I32) (g : I32 -> I32) value =
  (if flag then f else g) value

pub let twice_selected flag (f : I32 -> I32) (g : I32 -> I32) value =
  let selected = if flag then f else g in selected (selected value)

pub let select_capture flag owned fallback =
  if flag then fun once (_ : Unit) -> owned else fun once (_ : Unit) -> fallback
"#,
    );
    let rust = fixture.emit(true).unwrap();
    assert!(rust.contains("mod __arem_choice"));
    assert!(!rust.contains("Box<"));
    assert!(!rust.contains("extern crate alloc"));
    fixture.run(
        r#"
use std::cell::{Cell, RefCell};

fn reused(f: impl Fn(&i32) -> i32) -> (i32, i32) {
    (f(&20), f(&41))
}

fn consumed(f: impl FnOnce(()) -> String) -> String {
    f(())
}

fn main() {
    let events = RefCell::new(Vec::new());
    let trace = &events;
    let select = |flag| callables::reusable(
        move |()| { trace.borrow_mut().push(0); flag },
        move |n| { trace.borrow_mut().push(n); n },
    );
    let left = select(true);
    let right = select(false);
    assert_eq!(*events.borrow(), [0, 1, 0, 2]);
    assert_eq!(reused(left), (21, 42));
    assert_eq!(reused(right), (18, 39));
    assert_eq!(*events.borrow(), [0, 1, 0, 2]);
    assert_eq!(callables::apply_selected(false, |x| x - 1, |x| x + 1, 41), 42);
    assert_eq!(callables::twice_selected(true, |x| x + 1, |x| x - 1, 40), 42);

    let calls = Cell::new(0);
    for (tag, expected, count) in [(0, "first", 1), (1, "second", 2), (2, "fallback", 2)] {
        let first = String::from("first");
        let second = String::from("second");
        let before = calls.get();
        let chosen = callables::consuming(
            tag,
            |()| { calls.set(calls.get() + 1); first },
            |()| { calls.set(calls.get() + 1); second },
            |()| String::from("fallback"),
        );
        assert_eq!(calls.get(), before);
        assert_eq!(consumed(chosen), expected);
        assert_eq!(calls.get(), count);
    }
    assert_eq!(consumed(callables::select_capture(true, String::from("owned"), String::new())), "owned");
}
"#,
        true,
    );
    let failure = fixture.consumer(
        r#"
fn main() {
    let chosen = callables::consuming(0, |()| String::new(), |()| String::new(), |()| String::new());
    let _ = chosen(());
    let _ = chosen(());
}
"#,
    );
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("moved value"));
}

#[test]
fn runtime_selected_two_stage_exports_preserve_order_and_ownership() {
    let fixture = Fixture::new(
        r#"
pub let build (test : Unit -> Bool) (observe : I32 -> I32) left right =
  if test () then
    let prefix = observe 10 in
    fun once (first : I32) ->
      let middle = observe (first + prefix) in
      fun once (second : I32) ->
        let finished = observe (second + middle) in left
  else
    let prefix = observe 20 in
    fun once (first : I32) ->
      let middle = observe (first + prefix) in
      fun once (second : I32) ->
        let finished = observe (second + middle) in right

pub let run test observe (argument : I32 -> I32) left right =
  let selected = build test observe left right in
  selected (argument 1) (argument 2)

pub let matched (tag : Unit -> I32) (observe : I32 -> I32) =
  match tag () with
  | 0i32 when observe 1 = 0i32 ->
    let offset = observe 2 in fun (a : I32) -> fun (b : &I32) -> a + *b + offset
  | 0i32 ->
    let offset = observe 3 in fun (a : I32) -> fun (b : &I32) -> a + *b + offset
  | _ ->
    let offset = observe 4 in fun (a : I32) -> fun (b : &I32) -> a - *b + offset
"#,
    );
    for no_std in [false, true] {
        fixture.run(
            r#"
use core::cell::RefCell;

struct Owned(String);

fn main() {
    let events = RefCell::new(Vec::new());
    let observe = |value| { events.borrow_mut().push(value); value };
    for (flag, mark, expected) in [(true, 10, "left"), (false, 20, "right")] {
        events.borrow_mut().clear();
        let test = |()| { observe(0); flag };
        let first = callables::build(test, observe, Owned("left".into()), Owned("right".into()));
        assert_eq!(*events.borrow(), [0, mark]);
        let second = first(observe(1));
        assert_eq!(*events.borrow(), [0, mark, 1, mark + 1]);
        assert_eq!(second(observe(2)).0, expected);
        assert_eq!(*events.borrow(), [0, mark, 1, mark + 1, 2, mark + 3]);

        events.borrow_mut().clear();
        let result = callables::run(test, observe, observe, Owned("left".into()), Owned("right".into()));
        assert_eq!(result.0, expected);
        assert_eq!(*events.borrow(), [0, mark, 1, mark + 1, 2, mark + 3]);
    }

    events.borrow_mut().clear();
    let chosen = callables::matched(|()| observe(0), observe);
    assert_eq!(*events.borrow(), [0, 1, 3]);
    let next = chosen(10);
    assert_eq!(next(&29), 42);
    assert_eq!(next(&30), 43);
    assert_eq!(chosen(20)(&19), 42);
    assert_eq!(*events.borrow(), [0, 1, 3]);

    events.borrow_mut().clear();
    let guarded = callables::matched(|()| observe(0), |n| { observe(n); if n == 1 { 0 } else { n } });
    assert_eq!(guarded(20)(&20), 42);
    assert_eq!(*events.borrow(), [0, 1, 2]);

    events.borrow_mut().clear();
    let fallback = callables::matched(|()| { observe(0); 1 }, observe);
    assert_eq!(fallback(40)(&2), 42);
    assert_eq!(*events.borrow(), [0, 4]);
}
"#,
            no_std,
        );
    }
    let rust = fixture.emit(true).unwrap();
    assert!(!rust.contains("extern crate alloc") && !rust.contains("Box<"));

    for calls in [
        "let _ = first(1); let _ = first(1);",
        "let second = first(1); let _ = second(2); let _ = second(2);",
    ] {
        let output = fixture.consumer(&format!(
            "fn main() {{ let first = callables::build(|()| true, |n| n, 1, 2); {calls} }}"
        ));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(
            stderr.contains("error[E0382]") && stderr.contains("moved value"),
            "{stderr}"
        );
    }
}

#[test]
fn runtime_selected_polymorphic_callables_have_one_concrete_storage_type() {
    let fixture = Fixture::new(
        r#"
let identity value = value
let bump value = value + 1

pub let selected (flag : Bool) : I32 =
  let chosen = if flag then identity else bump in chosen 41i32

pub let once_selected (flag : Bool) : I32 =
  let chosen = if flag then (fun once value -> value) else (fun once value -> value + 1) in
  chosen 41i32
"#,
    );
    for no_std in [false, true] {
        fixture.run(
            "fn main() { \
             assert_eq!(callables::selected(true), 41); \
             assert_eq!(callables::selected(false), 42); \
             assert_eq!(callables::once_selected(true), 41); \
             assert_eq!(callables::once_selected(false), 42); }",
            no_std,
        );
    }
    let rust = fixture.emit(true).unwrap();
    assert!(!rust.contains("extern crate alloc"));
    // A dead local selection stays unconstrained and is a type error now.
    let fixture = Fixture::new(
        "pub let run (flag : Bool) : I32 = let chosen = if flag then (fun value -> value) else (fun value -> value) in 42",
    );
    assert!(
        fixture
            .emit(true)
            .unwrap_err()
            .to_string()
            .contains("runtime-selected local callables must have one concrete type")
    );
}

#[test]
fn branches_can_call_distinct_callback_types_without_merging_callable_values() {
    let fixture = Fixture::new(
        "pub let choose flag first second value = if flag then first value else second value",
    );
    fixture.run("fn main() { assert_eq!(callables::choose(true, |value| value + 1, |value| value * 2, 41), 42); assert_eq!(callables::choose(false, |text: String| text.len(), |text: String| text.len() + 1, String::from(\"owned\")), 6); }", true);
}

#[test]
fn a_callback_result_stage_can_be_saved_and_called_locally() {
    let fixture = Fixture::new(
        "pub let run (f : I32 -> I32 -> I32) first second = let saved = f first in saved second",
    );
    fixture.run("fn main() { assert_eq!(callables::run(|first| move |second| first + second, 20, 22), 42); }", true);
}

#[test]
fn bundled_option_higher_order_helpers_emit_native_generic_callbacks() {
    let fixture = Fixture::new("");
    let checked = aremc::project::check_core(&["Core".into(), "Option".into()]).unwrap();
    let rust = aremc::codegen::emit_rust_no_std(&checked).unwrap();
    assert!(!rust.contains("extern crate alloc"));
    fixture.write("generated.rs", &rust);
    succeeds(fixture.rustc(
        "generated.rs",
        &["--crate-type=rlib", "--crate-name=callables"],
        "libcallables.rlib",
    ));
    succeeds(fixture.consumer("fn main() { let mapped = callables::map(|text: String| text.len(), callables::Option::Some(String::from(\"owned\"))); assert_eq!(callables::unwrap_or(mapped, 0usize), 5); let chained = callables::and_then(callables::Option::Some(41i32), |value| callables::Option::Some(value + 1)); assert_eq!(callables::unwrap_or(chained, 0), 42); let absent: callables::Option<i32> = callables::map(|_: String| panic!(\"must not run\"), callables::Option::None); assert!(callables::is_none(&absent)); }"));
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );
}

#[test]
fn the_complete_core_function_module_compiles_as_an_alloc_free_library() {
    let fixture = Fixture::new("");
    let checked = aremc::project::check_core(&["Core".into(), "Function".into()]).unwrap();
    let rust = aremc::codegen::emit_rust_no_std(&checked).unwrap();
    assert!(!rust.contains("extern crate alloc"));
    fixture.write("generated.rs", &rust);
    succeeds(fixture.rustc(
        "generated.rs",
        &["--crate-type=rlib", "--crate-name=callables"],
        "libcallables.rlib",
    ));
    succeeds(fixture.consumer("struct Owned; fn main() { assert_eq!(callables::identity(String::from(\"owned\")), \"owned\"); assert_eq!(callables::apply(|value| value + 1, 41), 42); let saved = String::from(\"owned\"); assert_eq!(callables::apply_once(move |suffix: String| saved + &suffix, String::from(\" once\")), \"owned once\"); assert_eq!(callables::compose(|value| value + 1, |value| value * 2, 20), 41); assert_eq!(callables::compose_once(|value| value + 1, |value| value * 2, 20), 41); let _: Owned = callables::constant(Owned, ()); let value = String::from(\"borrowed\"); assert!(core::ptr::eq(callables::constant_ref(&value, ()), &value)); assert_eq!(callables::flip(|first| move |second| first - second, 2, 44), 42); }"));
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );
}

#[test]
fn named_generic_calls_can_immediately_invoke_their_callback_results() {
    let fixture = Fixture::new(
        "let identity value = value\nlet apply f value = f value\npub let run (f : I32 -> I32 -> I32) first second = apply f first second\npub let direct (f : I32 -> I32) value = identity f value\npub let once (f : FnOnce<Unit, I32>) = identity f ()",
    );
    fixture.run("fn main() { assert_eq!(callables::run(|first| move |second| first + second, 20, 22), 42); assert_eq!(callables::direct(|value| value + 1, 41), 42); let saved = String::from(\"owned\"); assert_eq!(callables::once(move |()| { drop(saved); 42 }), 42); }", true);
}

#[test]
fn parameter_patterns_destructure_alternatives_and_aliases_in_libraries() {
    let fixture = Fixture::new(
        "pub type Choice = First of I32 | Second of I32\npub let label (First x | Second x) = if x = 1 then 1 else 0\npub let pick (whole as (a, b)) = if a > b then a else b",
    );
    fixture.run("fn main() { assert_eq!(callables::label(callables::Choice::First(1)), 1); assert_eq!(callables::label(callables::Choice::Second(7)), 0); assert_eq!(callables::pick((3, 5)), 5); assert_eq!(callables::pick((9, 2)), 9); }", true);
}
