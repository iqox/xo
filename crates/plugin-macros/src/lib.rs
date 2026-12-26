#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use quote::{format_ident, quote};
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{Error, Expr, ExprLit, FnArg, Ident, ItemFn, Lit, Pat, Token, Type, parse_macro_input};

type EventShape = (&'static str, &'static str, &'static [&'static str]);

const EVENTS: [EventShape; 22] = [
    ("start", "Start", &[]),
    ("join", "Join", &["player"]),
    ("leave", "Leave", &["player", "name"]),
    ("chat", "Chat", &["player", "message"]),
    ("break_block", "BreakBlock", &["player", "block"]),
    ("place_block", "PlaceBlock", &["player", "block"]),
    ("click_block", "ClickBlock", &["player", "block"]),
    ("drop_item", "DropItem", &["player", "item"]),
    ("hurt", "Hurt", &["player", "attacker", "amount"]),
    ("moved", "Moved", &["player", "position"]),
    ("death", "Death", &["player", "killer"]),
    ("respawn", "Respawn", &["player"]),
    ("use_item", "UseItem", &["player", "item"]),
    ("release_item", "ReleaseItem", &["player", "item", "ticks"]),
    ("consume", "Consume", &["player", "item"]),
    ("click_player", "ClickPlayer", &["player", "other"]),
    (
        "projectile_hit",
        "ProjectileHit",
        &[
            "projectile",
            "thrower",
            "player",
            "block",
            "position",
            "velocity",
        ],
    ),
    ("prepare", "Prepare", &[]),
    ("tick", "Tick", &[]),
    ("swing", "Swing", &["player"]),
    ("was_hurt", "WasHurt", &["player", "attacker", "amount"]),
    ("dying", "Dying", &["player", "killer"]),
];
const FARTHEST_GUESS: usize = 3;

#[proc_macro_attribute]
pub fn event(_: TokenStream, item: TokenStream) -> TokenStream {
    let function = parse_macro_input!(item as ItemFn);
    let call = expand_event(&function).unwrap_or_else(Error::into_compile_error);
    quote!(#function #call).into()
}

#[proc_macro_attribute]
pub fn command(options: TokenStream, item: TokenStream) -> TokenStream {
    let function = parse_macro_input!(item as ItemFn);
    let call = expand_command(options, &function).unwrap_or_else(Error::into_compile_error);
    quote!(#function #call).into()
}

fn expand_event(function: &ItemFn) -> Result<Tokens, Error> {
    let name = &function.sig.ident;
    let known = EVENTS.iter().find(|(event, ..)| name == event);
    let Some((event, variant, fields)) = known else {
        let names = EVENTS.map(|(event, ..)| event);
        let help = suggest(&name.to_string(), &names);
        return Err(Error::new(
            name.span(),
            format!("there is no event `{name}`. {help}"),
        ));
    };
    let state = state(function)?;
    let mut wanted = Vec::new();
    let mut given = Vec::new();
    for (parameter, kind) in parameters(function)? {
        if is_state(&kind) {
            given.push(quote!(state));
            continue;
        }
        if !fields.iter().any(|field| parameter == *field) {
            let help = if fields.is_empty() {
                "It has no parameters".to_owned()
            } else {
                suggest(&parameter.to_string(), fields)
            };
            return Err(Error::new(
                parameter.span(),
                format!("the event `{event}` has no `{parameter}`. {help}"),
            ));
        }
        given.push(quote!(::xo::inner::Known::know(#parameter)));
        wanted.push(parameter);
    }
    let work = keep(
        state.as_ref(),
        quote!(::core::convert::Into::into(#name(#(#given),*))),
    );
    let variant = format_ident!("{variant}");
    let export = format!("xo1:event:{event}");
    Ok(quote! {
        const _: () = {
            #[unsafe(export_name = #export)]
            pub extern "C" fn call() {
                ::xo::inner::event(|event| match event {
                    ::xo::inner::Event::#variant { #(#wanted,)* .. } => #work,
                    _ => ::xo::allow(),
                });
            }
        };
    })
}

fn expand_command(options: TokenStream, function: &ItemFn) -> Result<Tokens, Error> {
    let name = &function.sig.ident;
    let options = Punctuated::<Expr, Token![,]>::parse_terminated.parse(options)?;
    let mut description = String::new();
    let mut for_operators = false;
    for option in options {
        match &option {
            Expr::Lit(ExprLit {
                lit: Lit::Str(text),
                ..
            }) => description = text.value(),
            Expr::Path(path) if path.path.is_ident("operator") => for_operators = true,
            _ => {
                return Err(Error::new_spanned(
                    option,
                    "write a description between quotes, or `operator`",
                ));
            }
        }
    }
    let state = state(function)?;
    let mut names = Vec::new();
    let mut kinds = Vec::new();
    let mut reads = Vec::new();
    let mut given = Vec::new();
    for (parameter, kind) in parameters(function)? {
        if is_state(&kind) {
            given.push(quote!(state));
            continue;
        }
        if reads.is_empty() && is_player(&kind) {
            reads.push(quote!(let #parameter = call.caller()?;));
        } else {
            reads.push(quote!(let #parameter = call.argument::<#kind>()?;));
            names.push(parameter.to_string());
            kinds.push(kind);
        }
        given.push(quote!(#parameter));
    }
    let work = keep(
        state.as_ref(),
        quote!(::xo::inner::Outcome::verdict(#name(#(#given),*))),
    );
    let export = format!("xo1:command:{name}");
    Ok(quote! {
        const _: () = {
            #[unsafe(export_name = #export)]
            pub extern "C" fn call() {
                let parameters = || vec![#(::xo::inner::parameter::<#kinds>(#names)),*];
                ::xo::inner::command(#description, #for_operators, parameters, |mut call| {
                    #(#reads)*
                    ::core::result::Result::Ok(#work)
                });
            }
        };
    })
}

fn parameters(function: &ItemFn) -> Result<Vec<(Ident, Type)>, Error> {
    let read = |input: &FnArg| match input {
        FnArg::Typed(typed) => match typed.pat.as_ref() {
            Pat::Ident(name) => Ok((name.ident.clone(), typed.ty.as_ref().clone())),
            other => Err(Error::new_spanned(other, "give this parameter a name")),
        },
        FnArg::Receiver(own) => Err(Error::new_spanned(own, "use a function without `self`")),
    };
    function.sig.inputs.iter().map(read).collect()
}

fn is_state(kind: &Type) -> bool {
    matches!(kind, Type::Reference(reference) if reference.mutability.is_some())
}

fn state(function: &ItemFn) -> Result<Option<Type>, Error> {
    let mut found = None;
    for (name, kind) in parameters(function)? {
        if let Type::Reference(reference) = kind
            && reference.mutability.is_some()
            && found.replace(*reference.elem).is_some()
        {
            return Err(Error::new(
                name.span(),
                "a function can use one `&mut` state, put both in one struct",
            ));
        }
    }
    Ok(found)
}

fn keep(state: Option<&Type>, work: Tokens) -> Tokens {
    match state {
        Some(state) => quote!(::xo::inner::with_state(|state: &mut #state| #work)),
        None => work,
    }
}

fn is_player(kind: &Type) -> bool {
    let Type::Path(path) = kind else {
        return false;
    };
    let last = path.path.segments.last();
    last.is_some_and(|last| last.ident == "Player")
}

fn suggest(written: &str, known: &[&str]) -> String {
    let nearest = known.iter().min_by_key(|name| distance(written, name));
    match nearest {
        Some(name) if distance(written, name) <= FARTHEST_GUESS => {
            format!("Did you mean `{name}`?")
        }
        _ => format!("Use one of these: {}", known.join(", ")),
    }
}

fn distance(one: &str, other: &str) -> usize {
    let mut row: Vec<usize> = (0..=other.chars().count()).collect();
    for (line, sign) in one.chars().enumerate() {
        let mut corner = line;
        let mut left = line + 1;
        for (cell, place) in other.chars().zip(row.iter_mut().skip(1)) {
            let change = corner + usize::from(cell != sign);
            corner = *place;
            left = change.min(left + 1).min(*place + 1);
            *place = left;
        }
        if let Some(first) = row.first_mut() {
            *first = line + 1;
        }
    }
    row.last().copied().unwrap_or_default()
}
