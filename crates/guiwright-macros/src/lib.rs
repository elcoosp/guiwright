//! Proc macros for Guiwright (§5.2 `guiwright-kit`: `#[guiwright_kit::test]`,
//! `#[guiwright_kit::seam]`, `register_seams!`, fixtures).
//!
//! `#[test]` turns a plain function taking `&mut App` into a `#[test]`
//! that launches the embedded harness (§5.1 "embedded mode: guiwright-kit
//! calls the adapter directly in the test's process"), runs the body with
//! per-test artifacts wired (trace file, screenshot baselines, nextest
//! naming, §11 process-per-test) and reports the outcome:
//!
//! ```ignore
//! #[guiwright_kit::test]
//! fn login_flow(app: &mut App) {
//!     app.get_by_role(Role::Button, "Save").click().unwrap();
//! }
//!
//! #[guiwright_kit::test]
//! fn checkout(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
//!     app.get_by_label("Email").fill("ada@example.dev")?;
//!     Ok(())
//! }
//! ```
//!
//! Both unit and `Result` bodies work (a failing `Result` fails the test
//! with the error message). Extra attributes (`#[ignore]`,
//! `#[should_panic]`) are carried over to the generated test.
//!
//! A failing test's report carries the §12 deep link: `App::finish`
//! finalizes the archive *before* the outcome reports — a failing
//! scenario's trace is the valuable one (the runner's own rule) — and a
//! recording that was armed (`GW_TRACE` or `enable_trace`) adds
//! `trace: <path> (guiwright show-trace <path>)` under the error line
//! (§12 "'open on failure' deep-links from assertion errors").
//!
//! `#[seam]` (§14 "State seams") marks an app function as a reset/init
//! hook for the mock domain. The original function stays untouched; the
//! macro additionally generates `pub fn __gw_seam_<name>(registry)` that
//! installs a hook compiling the function into a `run_in` task — the
//! adapter's runner context is downcast to the state type, so **state
//! writes run in the runner's context** (§14):
//!
//! ```ignore
//! #[guiwright_kit::seam]
//! fn reset_db(state: &mut AppState) -> Result<(), AppError> {
//!     app_state::reset_to_fixture(state)
//! }
//!
//! // app boot: hand the generated registration to the session
//! guiwright_kit::register_seams![reset_db];
//! // test side:
//! app.mock().reset_state("seed-42").unwrap();
//! ```
//!
//! Accepted shapes: `fn name()`, `fn name(state: &mut S)` and
//! `fn name(state: &mut S, scope: &str)`. The return must be
//! `Result<(), E: Display>` (detail `"ok"`) or `Result<String, E>`
//! (detail = the string).

use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::{ItemFn, ReturnType, parse_macro_input};

/// The `#[test]` attribute (used as `#[guiwright_kit::test]`).
///
/// Two launcher forms:
///
/// * `#[guiwright_kit::test]` — launches the built-in fixture
///   (`guiwright_kit::App::launch_fixture`); the body takes
///   `app: &mut App` (the mock adapter).
/// * `#[guiwright_kit::test(app = my_app())]` — launches the app the
///   attribute expression returns (`App::launch(name, adapter)` for a
///   real framework); the body takes `app: &mut App<MyAdapter>`. This is
///   the form real-app tests use — it keeps the macro's artifact wiring,
///   trace-on-failure deep link and outcome reporting.
#[proc_macro_attribute]
pub fn test(attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    let launcher = match parse_launcher(attr) {
        Ok(launcher) => launcher,
        Err(err) => return err.to_compile_error().into(),
    };
    let name = &input.sig.ident;
    let vis = &input.vis;
    let attrs = &input.attrs;
    let output = &input.sig.output;
    let body = &input.block;
    let Some(app_arg) = input.sig.inputs.first() else {
        return syn::Error::new_spanned(
            &input.sig,
            "#[guiwright_kit::test] functions must take exactly one argument: `app: &mut guiwright_kit::App`",
        )
        .to_compile_error()
        .into();
    };

    // Unit bodies report `()`; Result bodies propagate the error message
    // (any `Result<(), E: Display>` shape works — the standard one).
    //
    // The §12 "open on failure" deep link: `finish` finalizes the archive
    // BEFORE the outcome reports — a failing scenario's trace is the
    // valuable one (the CLI runner's own rule) — and the armed
    // recording's path rides the report through
    // `TestOutcome::report_with_trace` (`None` = no archive, the legacy
    // line unchanged). Both body shapes share the order.
    let outcome = match &input.sig.output {
        ReturnType::Default => quote! {
            let __gw_outcome = __gw_body(&mut __gw_app);
            let __gw_trace = __gw_app.finish();
            guiwright_kit::TestOutcome::report_with_trace(
                __gw_outcome,
                __GW_NAME,
                __gw_trace.as_deref(),
            );
        },
        ReturnType::Type(_, _) => quote! {
            let __gw_outcome = __gw_body(&mut __gw_app);
            let __gw_trace = __gw_app.finish();
            match __gw_outcome {
                Ok(()) => guiwright_kit::TestOutcome::report_with_trace(
                    Ok::<(), String>(()),
                    __GW_NAME,
                    __gw_trace.as_deref(),
                ),
                Err(__gw_err) => guiwright_kit::TestOutcome::report_with_trace(
                    Err::<(), String>(__gw_err.to_string()),
                    __GW_NAME,
                    __gw_trace.as_deref(),
                ),
            }
        },
    };

    // The launcher: `app = <expr>` uses the expression (an `App<A>` the
    // caller built); no attribute uses the built-in fixture. The body's
    // first-argument type is the caller's (`&mut App` for the fixture,
    // `&mut App<MyAdapter>` for a real launcher) — the macro never names
    // the adapter type, so both forms type-check unchanged.
    let launch = if let Some(expr) = launcher {
        quote! { let mut __gw_app = #expr; }
    } else {
        quote! { let mut __gw_app = guiwright_kit::App::launch_fixture(__GW_NAME); }
    };

    let expanded = quote! {
        #(#attrs)*
        #[::core::prelude::v1::test]
        #vis fn #name() {
            const __GW_NAME: &str = stringify!(#name);
            fn __gw_body(#app_arg) #output #body
            #launch
            #outcome
        }
    };
    expanded.into()
}

/// Parse the `#[test(...)]` attribute: empty → the fixture launcher;
/// `app = <expr>` → the expression launcher. Any other shape is a typed
/// compile error naming the accepted form.
fn parse_launcher(attr: TokenStream) -> Result<Option<TokenStream2>, syn::Error> {
    if attr.is_empty() {
        return Ok(None);
    }
    let meta = syn::parse2::<syn::MetaNameValue>(attr.into())?;
    if !meta.path.is_ident("app") {
        return Err(syn::Error::new_spanned(
            &meta.path,
            "#[guiwright_kit::test] accepts only `app = <expr>` (an expression returning `guiwright_kit::App`)",
        ));
    }
    let value = &meta.value;
    Ok(Some(quote! { #value }))
}

/// The `#[seam]` attribute (§14 state seams; used as `#[guiwright_kit::seam]`).
#[proc_macro_attribute]
pub fn seam(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    if let Err(err) = validate_seam(&input) {
        return err.to_compile_error().into();
    }

    let name = &input.sig.ident;
    let register_name = quote::format_ident!("__gw_seam_{}", name);
    let id_literal = name.to_string();
    let (call, ok_map) = seam_call(&input);

    let expanded = quote! {
        #input

        /// Registers `#id_literal` into a `guiwright_kit::SeamRegistry`
        /// (§14). The hook compiles into a `run_in` task: the adapter's
        /// runner context is downcast to the state type, so the seam writes
        /// app state **inside the runner's context**.
        pub fn #register_name(registry: &mut ::guiwright_kit::SeamRegistry) {
            registry.register(#id_literal, |
                __gw_ctx: &mut dyn ::std::any::Any,
                __gw_scope: &str,
            | {
                #call
                #ok_map
            });
        }
    };
    expanded.into()
}

/// The `register_seams!` function-like macro (§14 app boot): expands to an
/// expression that builds a `guiwright_kit::SeamRegistry` with the
/// `#[seam]`-generated registration functions:
///
/// ```ignore
/// app.register_seams(&guiwright_kit::register_seams![reset_db, seed_users]);
/// ```
#[proc_macro]
pub fn register_seams(input: TokenStream) -> TokenStream {
    use syn::parse::Parser as _;
    let names = match syn::punctuated::Punctuated::<syn::Ident, syn::token::Comma>::parse_terminated
        .parse(input)
    {
        Ok(p) => p.into_iter().collect::<Vec<_>>(),
        Err(e) => return e.to_compile_error().into(),
    };
    let calls = names.iter().map(|n| {
        let reg_fn = quote::format_ident!("__gw_seam_{}", n);
        quote! { #reg_fn(&mut __gw_registry); }
    });
    // `mut` only when seams are registered — an empty `register_seams![]`
    // must not emit unused-mut warnings into the app's crate.
    let registry = if names.is_empty() {
        quote! { let __gw_registry = ::guiwright_kit::SeamRegistry::new(); }
    } else {
        quote! { let mut __gw_registry = ::guiwright_kit::SeamRegistry::new(); }
    };
    quote! {{
        #registry
        #(#calls)*
        __gw_registry
    }}
    .into()
}

/// Shape validation: return must be `Result<_, E>`; params must be none,
/// `&mut S` or `&mut S, &str`.
fn validate_seam(input: &ItemFn) -> Result<(), syn::Error> {
    let mut params = input.sig.inputs.iter();
    let first = params.next();
    let second = params.next();
    if params.next().is_some() {
        return Err(syn::Error::new_spanned(
            &input.sig,
            "#[seam] takes at most (state: &mut S, scope: &str)",
        ));
    }
    if let Some(arg) = first {
        if !is_mut_ref(fn_arg_type(arg)) {
            return Err(syn::Error::new_spanned(
                arg,
                "#[seam] state parameter must be `&mut S` (the runner context)",
            ));
        }
    }
    if let Some(arg) = second {
        if !is_str_ref(fn_arg_type(arg)) {
            return Err(syn::Error::new_spanned(
                arg,
                "#[seam] scope parameter must be `&str`",
            ));
        }
    }
    match &input.sig.output {
        ReturnType::Default => Err(syn::Error::new_spanned(
            &input.sig,
            "#[seam] must return Result<_, E: Display>",
        )),
        ReturnType::Type(_, ty) if result_ok_type(ty).is_some() => Ok(()),
        ReturnType::Type(_, ty) => Err(syn::Error::new_spanned(
            ty,
            "#[seam] must return Result<_, E: Display>",
        )),
    }
}

fn seam_takes_scope(input: &ItemFn) -> bool {
    input.sig.inputs.len() == 2
}

/// Build the call expression for the registered hook, adapting the
/// arguments (state downcast + optional scope pass-through).
fn seam_call(input: &ItemFn) -> (TokenStream2, TokenStream2) {
    let name = &input.sig.ident;
    let state_ty = input
        .sig
        .inputs
        .first()
        .map(|arg| inner_of_mut_ref(fn_arg_type(arg)));
    let has_scope = seam_takes_scope(input);

    let call = match (&state_ty, has_scope) {
        (None, false) => quote! { let __gw_result = #name(); },
        // Both validated-shape holes: `#[seam]` rejects these combos.
        (None, true) | (Some(None), _) => unreachable!("validated"),
        (Some(Some(ty)), false) => quote! {
            let __gw_state = __gw_ctx
                .downcast_mut::<#ty>()
                .ok_or("wrong runner context type")?;
            let __gw_result = #name(__gw_state);
        },
        (Some(Some(ty)), true) => quote! {
            let __gw_state = __gw_ctx
                .downcast_mut::<#ty>()
                .ok_or("wrong runner context type")?;
            let __gw_result = #name(__gw_state, __gw_scope);
        },
    };

    // `Result<(), E>` → detail "ok"; `Result<String, E>` → the string.
    let ok_ty = match &input.sig.output {
        ReturnType::Type(_, ty) => result_ok_type(ty).expect("validated as Result"),
        ReturnType::Default => unreachable!("validated"),
    };
    let ok_map = if is_unit(ok_ty) {
        quote! { __gw_result.map(|()| ::std::string::String::from("ok")) }
    } else {
        quote! { __gw_result.map(|__gw_detail| ::std::string::ToString::to_string(&__gw_detail)) }
    };
    (call, ok_map)
}

// --- small syn helpers ------------------------------------------------------

fn fn_arg_type(arg: &syn::FnArg) -> &syn::Type {
    match arg {
        syn::FnArg::Typed(pat) => &pat.ty,
        syn::FnArg::Receiver(_) => {
            // A `self` receiver fails the is_mut_ref/is_str_ref checks and
            // produces a spanned error; seam functions never take self.
            unreachable!("seam functions do not take receivers")
        }
    }
}

fn is_unit(ty: &syn::Type) -> bool {
    matches!(ty, syn::Type::Tuple(t) if t.elems.is_empty())
}

fn is_mut_ref(ty: &syn::Type) -> bool {
    matches!(
        ty,
        syn::Type::Reference(r) if r.mutability.is_some()
    )
}

fn is_str_ref(ty: &syn::Type) -> bool {
    matches!(ty, syn::Type::Reference(r)
        if r.mutability.is_none()
            && matches!(&*r.elem, syn::Type::Path(p)
                if p.path.is_ident("str")))
}

/// `&mut S` → `S` (None when `ty` is not a `&mut` reference).
fn inner_of_mut_ref(ty: &syn::Type) -> Option<&syn::Type> {
    match ty {
        syn::Type::Reference(r) if r.mutability.is_some() => Some(&r.elem),
        _ => None,
    }
}

/// `Result<Ok, E>` → `Ok` type (None when `ty` is not a `Result`).
fn result_ok_type(ty: &syn::Type) -> Option<&syn::Type> {
    let syn::Type::Path(p) = ty else {
        return None;
    };
    let last = p.path.segments.last()?;
    if last.ident != "Result" {
        return None;
    }
    match &last.arguments {
        syn::PathArguments::AngleBracketed(args) => args.args.first().and_then(|a| match a {
            syn::GenericArgument::Type(t) => Some(t),
            _ => None,
        }),
        _ => None,
    }
}
