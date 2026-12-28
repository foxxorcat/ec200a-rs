//! Compile-time glue only. Preserve the caller's tokens, including macro hygiene.

use proc_macro::{Delimiter, Group, TokenStream, TokenTree};

fn reject(message: &str) -> TokenStream {
    format!("compile_error!({message:?});").parse().unwrap()
}

/// Start one synchronous `fn main() -> !` on the runtime's application thread.
///
/// Use `#![no_std]` and `#![no_main]`. Keep the `ec200a-rt` dependency under
/// its standard name. Do not define another `rust_main` or `.keep` anchor.
/// For async main use `embassy_executor::main` with the EC200A entry and executor.
#[proc_macro_attribute]
pub fn entry(args: TokenStream, item: TokenStream) -> TokenStream {
    if !args.is_empty() {
        return reject("#[entry] takes no arguments");
    }
    let mut tokens = item.clone().into_iter().peekable();
    // Leave doc comments and lint attributes on the private Rust function.
    while matches!(tokens.peek(), Some(TokenTree::Punct(p)) if p.as_char() == '#') {
        tokens.next();
        if !matches!(tokens.next(), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Bracket)
        {
            return reject("expected an outer attribute");
        }
    }
    let Some(TokenTree::Ident(keyword)) = tokens.next() else {
        return reject("#[entry] expects a function");
    };
    if keyword.to_string() == "async" {
        return reject(
            "#[entry] cannot wrap async fn directly; use #[embassy_executor::main] with entry and executor",
        );
    }
    if keyword.to_string() != "fn" {
        return reject("#[entry] expects a private, safe Rust fn main() -> !");
    }
    let Some(TokenTree::Ident(name)) = tokens.next() else {
        return reject("#[entry] expects a named function");
    };
    if !matches!(tokens.next(), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis && g.stream().is_empty())
    {
        return reject("#[entry] expects no parameters or generics");
    }
    if !['-', '>', '!']
        .into_iter()
        .all(|c| matches!(tokens.next(), Some(TokenTree::Punct(p)) if p.as_char() == c))
        || !matches!(tokens.next(), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace)
        || tokens.next().is_some()
    {
        return reject("#[entry] requires an explicit -> ! return type and a function body");
    }

    // Keep the callable item local to the ABI shim. Only its exported symbol
    // is visible to the existing Thumb stub. Never stringify the user's body.
    let mut shim: TokenStream = r#"
        #[unsafe(export_name = "rust_main")]
        extern "C" fn __ec200a_start(_: usize) -> !
    "#
    .parse()
    .unwrap();
    let mut body: TokenStream = r#"
        #[used]
        #[unsafe(link_section = ".keep")]
        static RT_ANCHOR: &u8 = &::ec200a_rt::EC200A_RT_ANCHOR;
    "#
    .parse()
    .unwrap();
    body.extend(item);
    body.extend([
        TokenTree::Ident(name),
        TokenTree::Group(Group::new(Delimiter::Parenthesis, TokenStream::new())),
    ]);
    shim.extend([TokenTree::Group(Group::new(Delimiter::Brace, body))]);
    let mut scoped: TokenStream = "const _: () =".parse().unwrap();
    scoped.extend([TokenTree::Group(Group::new(Delimiter::Brace, shim))]);
    scoped.extend(";".parse::<TokenStream>().unwrap());
    scoped
}
