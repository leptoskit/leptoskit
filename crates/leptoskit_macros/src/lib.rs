//! <!-- {=macrosSummary|trim|linePrefix:"//! ":true} -->
//!
//! Use them through `leptoskit::prelude`. The macro parses rstml markup and
//! emits builder calls, so markup and builder code produce one element tree and
//! neither is a second-class path.
//!
//! <!-- {/macrosSummary} -->
//!
//! Use these through `leptoskit::prelude`, which also exports the traits the
//! expansions name. See the `leptoskit` crate for the guide.
//!
//! - [`view!`](macro@view) parses [rstml](https://github.com/rs-tml/rstml)
//!   markup and expands it into the same builder calls you would write by hand,
//!   so it renders on the web and on every native backend.
//! - [`#[component]`](macro@component) gives a function a props builder, so
//!   `view!` can call it with named props, while builder code keeps calling it
//!   positionally.

mod component;
mod lazy;
mod platform_module;
mod props;
mod store;
mod view;

/// Builds a view from markup.
///
/// Every tag is a component: a built-in such as `<View>` or `<Text>`, or a
/// function marked `#[component]`.
///
/// - `name=value` calls the builder method `name`, so `class="p-4"` applies
///   Tailwind and `<Image source=url/>` sets a built-in's prop. A bare `name`
///   passes `true`, and a tuple spreads into several arguments: `border=(1.0,
///   color)`. Wrap a tuple in braces to pass it whole.
/// - `on:press=handler` calls `on_press`; any `on:event` calls `on_event`.
/// - Children are text in quotes, `{expressions}`, and nested tags. `Text` and
///   `Button` take text children as their content.
/// - `<>…</>`, or more than one root, makes a `Fragment`.
///
/// One root tag evaluates to an `Element`.
#[proc_macro]
pub fn view(tokens: proc_macro::TokenStream) -> proc_macro::TokenStream {
	view::expand(tokens.into()).into()
}

/// Makes an uppercase function a component with `DevTools` scoping and a typed
/// builder.
///
/// Supports explicit prop structs (`#[derive(Props)]`):
///
/// ```ignore
/// #[derive(Props)]
/// pub struct CardProps {
///     #[prop(into)]
///     pub title: String,
///     #[prop(optional)]
///     pub children: Children,
/// }
///
/// #[component]
/// pub fn Card(props: CardProps) -> impl IntoView {
///     View().child(Text(props.title)).children(props.children)
/// }
/// ```
///
/// Both `Card(props)` and
/// `Card::builder().title("Hi").child(Text("Body")).build()` work out of the
/// box. Use `#[component(island)]` or `#[component(island, lazy)]`
/// for partial-hydration islands, and `#[component(props)]` to explicitly opt
/// into prop-struct mode when the single parameter is not named `props`.
#[proc_macro_attribute]
pub fn component(
	attribute: proc_macro::TokenStream,
	item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	component::expand(&attribute.into(), item.into()).into()
}

/// Marks an uppercase component as a partial-hydration island (shorthand for
/// `#[component(island)]`, or `#[island(lazy)]` for `#[component(island,
/// lazy)]`).
#[proc_macro_attribute]
pub fn island(
	attribute: proc_macro::TokenStream,
	item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	component::expand_island(&attribute.into(), item.into()).into()
}

/// Derives a compile-time-checked builder for an explicit component props
/// struct.
///
/// Supported field attributes under `#[prop(...)]`:
/// - `optional`: defaults to `Default::default()`; strips `Option<T>` on the
///   setter.
/// - `optional_no_strip`: defaults to `Default::default()` without stripping
///   `Option<T>`.
/// - `default = expr`: defaults to `expr` when omitted.
/// - `into`: accepts `impl Into<FieldType>` (or `impl Into<T>` when stripped).
/// - `slot`: single required/optional slot (`T` / `Option<T>`) or repeated slot
///   (`Vec<T>`, exposing `.field(slot)` and `.extend_field(iter)`).
#[proc_macro_derive(Props, attributes(prop, props))]
pub fn derive_props(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
	props::expand_derive_props(input.into()).into()
}

/// Declares a Leptos-style slot struct with a compile-time-checked builder.
///
/// Strips `#[prop(...)]` attributes from fields, generates
/// `SlotName::builder()`, and implements the `Slot` marker trait.
#[proc_macro_attribute]
pub fn slot(
	attribute: proc_macro::TokenStream,
	item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	props::expand_slot(&attribute.into(), item.into()).into()
}

/// Derives fine-grained reactive field getters (`<Struct>StoreFields`) for a
/// struct held in `leptoskit_reactive`'s `ArcStore`, `Store`, or nested
/// `Subfield`.
#[proc_macro_derive(Store, attributes(store))]
pub fn derive_store(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
	store::expand_derive_store(input.into()).into()
}

/// Derives `leptoskit_reactive::PatchField` so `.patch(next)` notifies only the
/// fields whose values changed.
#[proc_macro_derive(Patch, attributes(patch))]
pub fn derive_patch(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
	store::expand_derive_patch(input.into()).into()
}

/// Splits a function into a lazily loaded Wasm chunk via `wasm_split_helpers`.
///
/// Fallible by default (`Result<T, SplitLoaderError>`). Pass
/// `#[lazy(infallible)]` to opt out, or `#[lazy(chunk_name, preload =
/// preload_fn)]` to name the chunk and expose a preload helper.
#[proc_macro_attribute]
pub fn lazy(
	attribute: proc_macro::TokenStream,
	item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	lazy::expand(&attribute.into(), item.into()).into()
}

/// Declares a module with an optional platform-specific source file.
///
/// ```ignore
/// leptoskit::platform_module!(pub mod profile = "routes/profile");
/// ```
///
/// Paths are relative to the application's `src` directory, including in
/// nested modules. `routes/profile.rs` is required as the shared fallback;
/// `routes/profile.ios.rs` replaces it for the `ios` application feature,
/// and likewise for `web`, `android`, `macos`, `windows`, and `linux`.
/// Imports keep using `profile` on every platform. Ordinary Rust `mod`
/// declarations remain available for modules that never need an override.
///
/// Selected modules use Rust's `#[path]` lookup rules: inside
/// `src/routes/profile.rs` or `profile.ios.rs`, a plain `mod details;`
/// searches `src/routes/details.rs`, rather than
/// `src/routes/profile/details.rs`. Register children with their
/// source-root-relative stem to retain the logical directory and allow
/// independent platform overrides:
///
/// ```ignore
/// // Inside src/routes/profile.rs and any profile.<platform>.rs override:
/// leptoskit::platform_module!(pub mod details = "routes/profile/details");
/// ```
///
/// The selected file remains a normal module: `self`, `super`, inner
/// attributes, and compiler source locations retain their usual meaning.
///
/// The application must call `leptoskit_build::platforms()` in its build
/// script so source additions and removals invalidate Cargo's cache and
/// native Wasm guests receive the selected device identity.
#[proc_macro]
pub fn platform_module(tokens: proc_macro::TokenStream) -> proc_macro::TokenStream {
	platform_module::expand(tokens.into()).into()
}
