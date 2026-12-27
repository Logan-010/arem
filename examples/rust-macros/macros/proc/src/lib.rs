use proc_macro::{Delimiter, Group, TokenStream, TokenTree};

#[proc_macro]
pub fn add_one(input: TokenStream) -> TokenStream {
    let mut output = TokenStream::from(TokenTree::Group(Group::new(Delimiter::Parenthesis, input)));
    output.extend("+ 1".parse::<TokenStream>().expect("valid Rust tokens"));
    output
}

#[proc_macro_attribute]
pub fn debug_record(args: TokenStream, item: TokenStream) -> TokenStream {
    if !args.is_empty() {
        return "compile_error!(\"debug_record takes no arguments\");"
            .parse()
            .expect("valid Rust tokens");
    }
    let mut output: TokenStream = "#[derive(Debug)]".parse().expect("valid Rust attribute");
    output.extend(item);
    output
}
