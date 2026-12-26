use std::collections::BTreeSet;

fn render(source: &str) -> String {
    aremdoc::render_module("Example", source).unwrap()
}

#[test]
fn product_signatures_preserve_nesting_function_precedence_and_borrows() {
    let html = render(
        "pub type Packet<'a> = { pub data: ('a * Bool) * Char; pub callback: (I32 -> Bool) * Char; pub borrowed: &(I32 * Bool) }\npub type List<'a> = Nil | Cons of 'a * List<'a>",
    );
    assert!(html.contains("(&#39;a * Bool) * Char"));
    assert!(html.contains("(I32 -&gt; Bool) * Char"));
    assert!(html.contains("&amp;(I32 * Bool)"));
    assert!(html.contains("Cons of &#39;a * List&lt;&#39;a&gt;"));
    assert!(!html.contains("@tuple"));
}

fn section<'a>(html: &'a str, anchor: &str) -> &'a str {
    html.split_once(&format!("<section id=\"{anchor}\""))
        .unwrap()
        .1
        .split("</section>")
        .next()
        .unwrap()
}

#[test]
fn generic_records_document_all_construction_fields_with_access_visibility() {
    let html = render(
        "(** Record docs. *)\npub type Record<'a> = {\n(** Private access, public construction. *)\nname: String;\n(** Public data. *)\npub data: 'a };\nlet helper value = value",
    );
    let record = section(&html, "type-0");
    assert!(record.contains("pub type Record&lt;&#39;a&gt; = { name: String; pub data: &#39;a }"));
    assert!(record.contains("Record docs."));
    assert!(record.contains("Private access, public construction."));
    assert!(record.contains("Public data."));
    assert!(record.contains("including private fields"));
    assert!(record.contains("id=\"type-0-field-0\""));
    assert!(record.contains("id=\"type-0-field-1\""));
    assert!(!section(&html, "binding-1").contains("Record docs."));
}

#[test]
fn opaque_records_show_public_fields_without_leaking_hidden_fields_or_docs() {
    let html = render(
        "(** Handle docs. *)\npub opaque type Handle = {\n(** HIDDEN_FIELD_DOC *)\nhidden: HiddenType;\n(** Read the age. *)\npub age: U8;\n(** HIDDEN_LAST_DOC *)\nsecret: OtherHidden };\nlet helper value = value",
    );
    assert!(html.contains("pub opaque type Handle = { pub age: U8; ... }"));
    assert!(html.contains("Read the age."));
    assert!(html.contains("External construction and updates are forbidden"));
    for secret in [
        "HIDDEN_FIELD_DOC",
        "HIDDEN_LAST_DOC",
        "HiddenType",
        "OtherHidden",
        "<h3>hidden</h3>",
        "<h3>secret</h3>",
    ] {
        assert!(!html.contains(secret), "{secret}");
    }
    assert_eq!(html.matches("class=\"member\"").count(), 1);
    assert!(!section(&html, "binding-1").contains("Handle docs."));
}

#[test]
fn opaque_algebraic_representations_and_payload_comments_stay_hidden() {
    let html = render(
        "(** Token docs. *)\npub opaque type Token<'a> =\n(** HIDDEN_CONSTRUCTOR_DOC *)\n| HiddenConstructor of PrivatePayload<'a>\n| SecondHidden\nlet helper value = value",
    );
    assert!(html.contains("pub opaque type Token&lt;&#39;a&gt;"));
    assert!(html.contains("Token docs."));
    for secret in [
        "HIDDEN_CONSTRUCTOR_DOC",
        "HiddenConstructor",
        "PrivatePayload",
        "SecondHidden",
    ] {
        assert!(!html.contains(secret), "{secret}");
    }
    assert!(!html.contains("class=\"member\""));
}

#[test]
fn algebraic_constructor_docs_accept_leading_pipes_and_do_not_cross_boundaries() {
    let html = render(
        "pub type Choice<'a> =\n(** Absent. *)\n| None\n| (** Present. *) Some of 'a\nlet helper value = value",
    );
    assert!(html.contains("pub type Choice&lt;&#39;a&gt; = None | Some of &#39;a"));
    assert!(html.contains("Absent."));
    assert!(html.contains("Present."));
    assert!(html.contains("id=\"type-0-constructor-0\""));
    assert!(html.contains("id=\"type-0-constructor-1\""));
    assert!(!section(&html, "binding-1").contains("Present."));
}

#[test]
fn traits_preserve_interleaved_member_order_and_member_documentation() {
    let html = render(
        "(** Trait docs. *)\npub trait Combine<'rhs> {\n(** Output docs. *)\ntype Output;\n(** Method docs. *)\nlet combine : &Self -> FnOnce<'rhs, Output>;\n(** Family docs. *)\ntype Wrapped<'a>;\n}",
    );
    assert!(html.contains("pub trait Combine&lt;&#39;rhs&gt;"));
    let output = html.find("id=\"trait-0-associated-0\"").unwrap();
    let method = html.find("id=\"trait-0-method-1\"").unwrap();
    let family = html.find("id=\"trait-0-associated-2\"").unwrap();
    assert!(output < method && method < family);
    assert!(html.contains("Output docs."));
    assert!(html.contains("Method docs."));
    assert!(html.contains("Family docs."));
    assert!(html.contains("let combine : &amp;Self -&gt; FnOnce&lt;&#39;rhs, Output&gt;"));
}

#[test]
fn pure_rust_trait_paths_and_method_renames_are_escaped_without_internal_docs() {
    let html = render(
        "pub pure foreign trait Compare<'rhs> = rust \"core::cmp::PartialOrd\" {\n(** Compare docs. *)\nlet less : &Self -> &'rhs -> Bool = rust (** INTERNAL_RENAME_DOC *) \"lt\";\n(** Output docs. *)\ntype Output;\n}",
    );
    assert!(html.contains(
        "pub pure foreign trait Compare&lt;&#39;rhs&gt; = rust &quot;core::cmp::PartialOrd&quot;"
    ));
    assert!(html.contains("= rust &quot;lt&quot;"));
    assert!(html.contains("Compare docs."));
    assert!(html.contains("Output docs."));
    assert!(!html.contains("INTERNAL_RENAME_DOC"));
    assert!(html.contains("purity is an explicit promise, not a proof"));
}

#[test]
fn foreign_types_and_native_result_signatures_are_documented() {
    let html = render(
        "(** Foreign error. *)\npub foreign type Error = rust \"std::io::Error\"\n(** Read text. *)\npub foreign read : String -> IO<Result<String, Error>> = rust \"std::fs::read_to_string\"\n(** Borrow text. *)\npub foreign is_empty<lifetime 'a> : &'a String -> IO<Bool> = rust \"std::string::String::is_empty\"\n(** Identity. *)\npub foreign identity<'a> : 'a -> IO<'a> = rust \"core::convert::identity\"",
    );
    assert!(html.contains("pub foreign type Error = rust &quot;std::io::Error&quot;"));
    assert!(html.contains("pub foreign read : String -&gt; IO&lt;Result&lt;String, Error&gt;&gt;"));
    assert!(html.contains("Result&lt;String, Error&gt;"));
    assert!(html.contains(
        "pub foreign is_empty&lt;lifetime &#39;a&gt; : &amp;&#39;a String -&gt; IO&lt;Bool&gt;"
    ));
    assert!(html.contains("pub foreign identity&lt;&#39;a&gt; : &#39;a -&gt; IO&lt;&#39;a&gt;"));
    assert!(section(&html, "type-0").contains("Foreign error."));
    assert!(!section(&html, "foreign-1").contains("Foreign error."));
    assert!(section(&html, "foreign-1").contains("Read text."));
}

#[test]
fn implementation_bodies_and_inner_comments_are_not_rendered() {
    let html = render(
        "(** Implementation docs. *)\nimpl Combine for I32 {\n(** Method docs. *)\nlet combine left right = let hidden = \"BODY_SECRET\" in (** INTERNAL_BODY_DOC *) left + right;\n(** Output docs. *)\ntype Output = I32;\n}",
    );
    assert!(html.contains("impl Combine for I32"));
    assert!(html.contains("let combine left right"));
    assert!(html.contains("type Output = I32"));
    assert!(html.contains("Implementation docs."));
    assert!(html.contains("Method docs."));
    assert!(html.contains("Output docs."));
    assert!(!html.contains("BODY_SECRET"));
    assert!(!html.contains("INTERNAL_BODY_DOC"));
    assert!(
        html.find("id=\"impl-0-method-0\"").unwrap()
            < html.find("id=\"impl-0-associated-1\"").unwrap()
    );
}

#[test]
fn foreign_impl_docs_include_the_foreign_prefix_span() {
    let source = "(** Evidence docs. *)\nforeign impl Add<I32> for I32 { type Output = I32 }";
    let parsed = aremc::parser::parse(source).unwrap();
    let span = parsed.items[0].span();
    assert_eq!(
        &source[span.start..span.end],
        "foreign impl Add<I32> for I32 { type Output = I32 }"
    );
    let html = render(source);
    assert!(html.contains("Evidence docs."));
    assert!(html.contains("foreign impl Add&lt;I32&gt; for I32"));
    assert!(html.contains("validated by rustc, not by aremdoc --infer"));
}

#[test]
fn source_binding_anchors_stay_stable_and_every_navigation_target_is_unique() {
    let source = "let same value = value\ntype Same = { same: I32 }\ntrait Same { type Same; let same : Self -> Self }\nimpl Same for I32 { type Same = I32; let same value = value }\nforeign same : String -> IO<Unit> = rust \"example\"\nlet same value = value";
    let html = render(source);
    assert_eq!(html, render(source));
    for anchor in [
        "binding-0",
        "type-1",
        "trait-2",
        "impl-3",
        "foreign-4",
        "binding-5",
    ] {
        assert!(html.contains(&format!("id=\"{anchor}\"")));
    }
    let ids = html
        .split(" id=\"")
        .skip(1)
        .map(|part| part.split('"').next().unwrap())
        .collect::<Vec<_>>();
    let unique: BTreeSet<_> = ids.iter().copied().collect();
    assert_eq!(ids.len(), unique.len());
    for target in html
        .split("href=\"#")
        .skip(1)
        .map(|part| part.split('"').next().unwrap())
    {
        assert!(unique.contains(target), "missing {target}");
    }
}

#[test]
fn declaration_html_is_escaped_in_paths_docs_and_types() {
    let html = render(
        "(** <script>alert(1)</script> & text *)\nforeign type Error = rust \"<script>&\\\"\"\ntrait Trait { let method : &(I32 -> I32) -> Option<String> }\nimpl Trait for Container<String> { let method value = value }",
    );
    assert!(!html.contains("<script>"));
    assert!(html.contains("&lt;script&gt;"));
    assert!(html.contains("&amp;"));
    assert!(html.contains("&amp;(I32 -&gt; I32) -&gt; Option&lt;String&gt;"));
    assert!(html.contains("Trait for Container&lt;String&gt;"));
}

#[test]
fn declaration_type_rendering_omits_internal_comments_and_preserves_arrow_grouping() {
    let html = render(
        "type Call = Callback of (I32 -> I32) -> I32\ntype Record = { call: (* INTERNAL_TYPE_COMMENT *) &(I32 -> I32) }\ntrait Trait { let method (* INTERNAL_HEADER_COMMENT *) : (I32 -> I32) -> I32 }",
    );
    assert!(html.contains("Callback of (I32 -&gt; I32) -&gt; I32"));
    assert!(html.contains("call: &amp;(I32 -&gt; I32)"));
    assert!(!html.contains("INTERNAL_TYPE_COMMENT"));
    assert!(!html.contains("INTERNAL_HEADER_COMMENT"));
}

#[test]
fn all_registered_core_modules_render_checked_declaration_docs_without_source_files() {
    for core in aremc::stdlib::CORE_MODULES {
        let name = core
            .name
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>();
        let project = aremc::project::check_core(&name).unwrap();
        let html = aremdoc::render_checked_module(&name.join("."), &project).unwrap();
        assert!(html.contains("</html>"));
        assert!(html.contains("aria-label=\"Declarations\""));
        assert!(!html.contains("Standalone"));
        if core.name == ["Core", "IO"] {
            let io = html
                .split("<h2>IO</h2>")
                .nth(1)
                .unwrap()
                .split("</section>")
                .next()
                .unwrap();
            assert!(io.contains("pub opaque type IO&lt;&#39;a&gt;"));
            assert!(!io.contains("FnOnce"));
        }
    }
}

#[test]
fn opaque_empty_and_all_private_records_have_no_member_navigation() {
    for source in [
        "pub opaque type Empty = {}",
        "pub opaque type Hidden = {\n(** HIDDEN_DOC *)\nsecret: HiddenType }",
    ] {
        let html = render(source);
        assert!(!html.contains("aria-label=\"Members\""));
        assert!(!html.contains("class=\"member\""));
        assert!(!html.contains("HIDDEN_DOC"));
        assert!(!html.contains("HiddenType"));
    }
}

#[test]
fn trait_method_span_recovery_handles_grouped_types_unicode_and_generic_implementations() {
    let html = render(
        "trait Trait<'rhs> {\n(** λ docs. *)\nlet method (* header comment *) : (&Self -> &'rhs -> Self);\n}\nimpl<'a> Trait<'a> for Box<'a> {\n(** Associated docs. *)\ntype Wrapped<'b> = Box<'b>;\n(** Method docs. *)\nlet method value = value\n}",
    );
    assert!(html.contains("λ docs."));
    assert!(html.contains("impl&lt;&#39;a&gt; Trait&lt;&#39;a&gt; for Box&lt;&#39;a&gt;"));
    assert!(html.contains("type Wrapped&lt;&#39;b&gt; = Box&lt;&#39;b&gt;"));
    assert!(html.contains("Associated docs."));
    assert!(html.contains("Method docs."));
    assert!(!html.contains("header comment"));
}

#[test]
fn rust_method_renames_match_spans_even_with_duplicate_names_and_adjacent_closers() {
    let html = render(
        "pure foreign trait Trait = rust \"core::default::Default\" {\n(** First docs. *)\nlet method : Unit -> FnOnce<Unit, Unit>=rust \"first\";\n(** Second docs. *)\nlet method : Unit -> Self;\n(** Third docs. *)\nlet method : Unit -> FnOnce<Unit, FnOnce<Unit, Unit>>=rust \"third\";\n}",
    );
    let first = html
        .split("id=\"trait-0-method-0\"")
        .nth(1)
        .unwrap()
        .split("</div>")
        .next()
        .unwrap();
    let second = html
        .split("id=\"trait-0-method-1\"")
        .nth(1)
        .unwrap()
        .split("</div>")
        .next()
        .unwrap();
    let third = html
        .split("id=\"trait-0-method-2\"")
        .nth(1)
        .unwrap()
        .split("</div>")
        .next()
        .unwrap();
    assert!(first.contains("= rust &quot;first&quot;"));
    assert!(first.contains("First docs."));
    assert!(!second.contains("= rust"));
    assert!(second.contains("Second docs."));
    assert!(third.contains("= rust &quot;third&quot;"));
    assert!(third.contains("Third docs."));
}

#[test]
fn implementation_and_let_header_comments_are_not_copied_into_signatures() {
    let html = render(
        "let helper<'a: (* BOUND_SECRET *) Trait> (value : (* PARAM_SECRET *) 'a) : Wrapper<(* RESULT_SECRET *) 'a> = body\nimpl Trait for I32 {\n(** Method docs. *)\nlet method (value : (** HEADER_SECRET *) I32) : Box<(* IMPL_SECRET *) I32> = value\n}",
    );
    assert!(html.contains("Method docs."));
    for secret in [
        "BOUND_SECRET",
        "PARAM_SECRET",
        "RESULT_SECRET",
        "HEADER_SECRET",
        "IMPL_SECRET",
    ] {
        assert!(!html.contains(secret), "{secret}");
    }
    assert!(html.contains("let method (value :"));
}

#[test]
fn opaque_public_fields_may_document_private_named_types_without_exposing_private_fields() {
    let html = render("pub opaque type Carrier = { pub token: PrivateToken; hidden: HiddenType }");
    assert!(html.contains("pub token: PrivateToken"));
    assert!(!html.contains("HiddenType"));
    assert!(!html.contains("<h3>hidden</h3>"));
    assert!(html.contains("External construction and updates are forbidden"));
}
