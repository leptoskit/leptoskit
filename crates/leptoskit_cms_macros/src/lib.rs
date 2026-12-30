//! Procedural derive macros for typed LeptosKit CMS schemas:
//! - `#[derive(Slots)]` -> [`leptoskit_cms::CmsSlotKey`]
//! - `#[derive(Document)]` -> [`leptoskit_cms::CmsDocument`]
//! - `#[derive(Collection)]` -> [`leptoskit_cms::CmsCollection`]

use std::collections::BTreeSet;

use convert_case::Case;
use convert_case::Casing as _;
use proc_macro::TokenStream;
use proc_macro_crate::FoundCrate;
use proc_macro2::Span;
use proc_macro2::TokenStream as Tokens;
use quote::quote;
use syn::Attribute;
use syn::Data;
use syn::DeriveInput;
use syn::Expr;
use syn::ExprLit;
use syn::Fields;
use syn::Ident;
use syn::Lit;
use syn::LitInt;
use syn::LitStr;
use syn::Meta;

/// Derives `leptoskit_cms::CmsSlotKey` for a unit-variant enum of CMS slots.
///
/// Each variant may carry `#[cms(...)]` metadata:
/// - `key = "about.office-photo"` (required or defaults to kebab-case of variant name)
/// - `fallback = "/assets/office.webp"` (optional static fallback string)
/// - `freshness = "stale-while-revalidate" | "max-stale" | "live-only" | "no-stale" | "immutable"`
/// - `live_only` (shorthand for `freshness = "live-only"`)
/// - `max_age_seconds = 3600` (optional per-slot max-age override)
/// - `stale_while_revalidate_seconds = 86400` (optional per-slot SWR window override)
/// - `deprecated = "Migrate to SiteSlots::NewSlot"` (or standard Rust `#[deprecated]`)
/// - `kind = "text" | "rich-text" | "image" | "json" | "canvas" | "region" | "zone"`
#[proc_macro_derive(Slots, attributes(cms))]
pub fn derive_slots(input: TokenStream) -> TokenStream {
	match expand_slots(&syn::parse_macro_input!(input as DeriveInput)) {
		Ok(tokens) => tokens.into(),
		Err(error) => error.to_compile_error().into(),
	}
}

/// Derives `leptoskit_cms::CmsDocument` for a singleton or typed CMS document.
///
/// Supported attributes: `#[cms(singleton, slug = "privacy-policy", title = "Privacy Policy")]`.
#[proc_macro_derive(Document, attributes(cms))]
pub fn derive_document(input: TokenStream) -> TokenStream {
	match expand_document(&syn::parse_macro_input!(input as DeriveInput)) {
		Ok(tokens) => tokens.into(),
		Err(error) => error.to_compile_error().into(),
	}
}

/// Derives `leptoskit_cms::CmsCollection` for a typed CMS collection (e.g. blog posts).
///
/// Supported attributes:
/// `#[cms(slug = "posts", title = "Blog Posts", route = "/posts/{slug}", localized)]`.
#[proc_macro_derive(Collection, attributes(cms))]
pub fn derive_collection(input: TokenStream) -> TokenStream {
	match expand_collection(&syn::parse_macro_input!(input as DeriveInput)) {
		Ok(tokens) => tokens.into(),
		Err(error) => error.to_compile_error().into(),
	}
}

/// Derives `leptoskit_cms::CmsBlock` for a typed visual page-builder section
/// usable inside `cms::Zone` drag-and-drop layouts.
///
/// Supported attributes: `#[cms(kind = "hero-banner", title = "Hero Banner", category = "Marketing")]`.
#[proc_macro_derive(Block, attributes(cms))]
pub fn derive_block(input: TokenStream) -> TokenStream {
	match expand_block(&syn::parse_macro_input!(input as DeriveInput)) {
		Ok(tokens) => tokens.into(),
		Err(error) => error.to_compile_error().into(),
	}
}

fn cms_crate_path() -> Tokens {
	match proc_macro_crate::crate_name("leptoskit_cms") {
		Ok(FoundCrate::Itself) => {
			if std::env::var("CARGO_CRATE_NAME").ok().as_deref() == Some("leptoskit_cms") {
				quote!(crate)
			} else {
				quote!(::leptoskit_cms)
			}
		}
		Ok(FoundCrate::Name(name)) => {
			let ident = Ident::new(&name, Span::call_site());
			quote!(::#ident)
		}
		Err(_) => quote!(::leptoskit_cms),
	}
}

struct ParsedVariant {
	ident: Ident,
	key: String,
	fallback: Option<String>,
	freshness: FreshnessSpec,
	max_age_seconds: Option<u64>,
	swr_seconds: Option<u64>,
	deprecated: Option<String>,
	kind: SlotKindSpec,
}

#[derive(Clone, Copy)]
enum FreshnessSpec {
	Default,
	StaleWhileRevalidate,
	MaxStale,
	LiveOnly,
	Immutable,
}

#[derive(Clone, Copy)]
enum SlotKindSpec {
	Text,
	RichText,
	Image,
	Json,
	Canvas,
	Region,
	Zone,
}

fn parse_freshness_str(raw: &str, span: Span) -> syn::Result<FreshnessSpec> {
	match raw {
		"stale-while-revalidate" | "stale_while_revalidate" => {
			Ok(FreshnessSpec::StaleWhileRevalidate)
		}
		"max-stale" | "max_stale" => Ok(FreshnessSpec::MaxStale),
		"live-only" | "live_only" | "no-stale" | "no_stale" => Ok(FreshnessSpec::LiveOnly),
		"immutable" => Ok(FreshnessSpec::Immutable),
		other => Err(syn::Error::new(
			span,
			format!(
				"unknown CMS freshness policy `{other}`; expected `stale-while-revalidate`, \
				 `max-stale`, `live-only`, `no-stale`, or `immutable`"
			),
		)),
	}
}

fn parse_kind_str(raw: &str, span: Span) -> syn::Result<SlotKindSpec> {
	match raw {
		"text" => Ok(SlotKindSpec::Text),
		"rich-text" | "rich_text" => Ok(SlotKindSpec::RichText),
		"image" => Ok(SlotKindSpec::Image),
		"json" => Ok(SlotKindSpec::Json),
		"canvas" => Ok(SlotKindSpec::Canvas),
		"region" => Ok(SlotKindSpec::Region),
		"zone" => Ok(SlotKindSpec::Zone),
		other => Err(syn::Error::new(
			span,
			format!(
				"unknown CMS slot kind `{other}`; expected `text`, `rich-text`, `image`, \
				 `json`, `canvas`, `region`, or `zone`"
			),
		)),
	}
}

fn parse_deprecated_attr(attr: &Attribute) -> String {
	match &attr.meta {
		Meta::Path(_) => String::new(),
		Meta::NameValue(nv) => match &nv.value {
			Expr::Lit(ExprLit {
				lit: Lit::Str(lit), ..
			}) => lit.value(),
			_ => String::new(),
		},
		Meta::List(_) => {
			let mut note = String::new();
			let _ = attr.parse_nested_meta(|nested| {
				if nested.path.is_ident("note")
					&& let Ok(value) = nested.value()
					&& let Ok(lit) = value.parse::<LitStr>()
				{
					note = lit.value();
				} else if let Ok(value) = nested.value() {
					let _ = value.parse::<Expr>();
				}
				Ok(())
			});
			note
		}
	}
}

fn parse_slot_variant(variant: &syn::Variant) -> syn::Result<ParsedVariant> {
	if !matches!(variant.fields, Fields::Unit) {
		return Err(syn::Error::new_spanned(
			&variant.fields,
			"`#[derive(cms::Slots)]` variants must be unit variants without fields",
		));
	}

	let mut key: Option<String> = None;
	let mut fallback: Option<String> = None;
	let mut freshness = FreshnessSpec::Default;
	let mut max_age_seconds: Option<u64> = None;
	let mut swr_seconds: Option<u64> = None;
	let mut deprecated: Option<String> = None;
	let mut kind = SlotKindSpec::Text;

	for attr in &variant.attrs {
		if attr.path().is_ident("cms") {
			attr.parse_nested_meta(|meta| {
				if meta.path.is_ident("key") {
					let lit = meta.value()?.parse::<LitStr>()?;
					key = Some(lit.value());
					Ok(())
				} else if meta.path.is_ident("fallback") {
					let lit = meta.value()?.parse::<LitStr>()?;
					fallback = Some(lit.value());
					Ok(())
				} else if meta.path.is_ident("freshness") {
					let lit = meta.value()?.parse::<LitStr>()?;
					freshness = parse_freshness_str(&lit.value(), lit.span())?;
					Ok(())
				} else if meta.path.is_ident("live_only") {
					freshness = FreshnessSpec::LiveOnly;
					Ok(())
				} else if meta.path.is_ident("max_age_seconds") {
					let lit = meta.value()?.parse::<LitInt>()?;
					max_age_seconds = Some(lit.base10_parse::<u64>()?);
					Ok(())
				} else if meta.path.is_ident("stale_while_revalidate_seconds") {
					let lit = meta.value()?.parse::<LitInt>()?;
					swr_seconds = Some(lit.base10_parse::<u64>()?);
					Ok(())
				} else if meta.path.is_ident("deprecated") {
					let note = if meta.input.peek(syn::Token![=]) {
						meta.value()?.parse::<LitStr>()?.value()
					} else {
						String::new()
					};
					deprecated = Some(note);
					Ok(())
				} else if meta.path.is_ident("kind") {
					let lit = meta.value()?.parse::<LitStr>()?;
					kind = parse_kind_str(&lit.value(), lit.span())?;
					Ok(())
				} else {
					Err(meta.error(
						"unsupported `#[cms(...)]` slot option; expected `key`, `fallback`, \
						 `freshness`, `live_only`, `max_age_seconds`, \
						 `stale_while_revalidate_seconds`, `deprecated`, or `kind`",
					))
				}
			})?;
		} else if attr.path().is_ident("deprecated") {
			deprecated = Some(parse_deprecated_attr(attr));
		}
	}

	let key = key.unwrap_or_else(|| variant.ident.to_string().to_case(Case::Kebab));
	if key.trim().is_empty()
		|| key.len() > 128
		|| key.chars().any(char::is_whitespace)
		|| key.chars().any(char::is_control)
	{
		return Err(syn::Error::new_spanned(
			&variant.ident,
			format!(
				"CMS slot key `{key}` must be 1..=128 non-whitespace characters \
				 (for example `about.office-photo`)"
			),
		));
	}

	Ok(ParsedVariant {
		ident: variant.ident.clone(),
		key,
		fallback,
		freshness,
		max_age_seconds,
		swr_seconds,
		deprecated,
		kind,
	})
}

fn freshness_tokens(cms: &Tokens, variant: &ParsedVariant) -> Tokens {
	let max_age = variant.max_age_seconds.unwrap_or(3_600);
	let swr = variant.swr_seconds.unwrap_or(86_400);
	match variant.freshness {
		FreshnessSpec::Default | FreshnessSpec::StaleWhileRevalidate => quote! {
			#cms::FreshnessPolicy::StaleWhileRevalidate {
				max_age_seconds: #max_age,
				stale_while_revalidate_seconds: #swr,
			}
		},
		FreshnessSpec::MaxStale => quote! {
			#cms::FreshnessPolicy::MaxStale {
				max_age_seconds: #max_age,
				max_stale_seconds: #swr,
			}
		},
		FreshnessSpec::LiveOnly => quote!(#cms::FreshnessPolicy::LiveOnly),
		FreshnessSpec::Immutable => quote!(#cms::FreshnessPolicy::Immutable),
	}
}

fn kind_tokens(cms: &Tokens, kind: SlotKindSpec) -> Tokens {
	match kind {
		SlotKindSpec::Text => quote!(#cms::SlotKind::Text),
		SlotKindSpec::RichText => quote!(#cms::SlotKind::RichText),
		SlotKindSpec::Image => quote!(#cms::SlotKind::Image),
		SlotKindSpec::Json => quote!(#cms::SlotKind::Json),
		SlotKindSpec::Canvas => quote!(#cms::SlotKind::Canvas),
		SlotKindSpec::Region => quote!(#cms::SlotKind::Region),
		SlotKindSpec::Zone => quote!(#cms::SlotKind::Zone),
	}
}

fn opt_str_tokens(opt: Option<&str>) -> Tokens {
	if let Some(s) = opt {
		quote!(::core::option::Option::Some(#s))
	} else {
		quote!(::core::option::Option::None)
	}
}

fn expand_slots(input: &DeriveInput) -> syn::Result<Tokens> {
	if !input.generics.params.is_empty() {
		return Err(syn::Error::new_spanned(
			&input.generics,
			"`#[derive(cms::Slots)]` enums cannot have generic parameters",
		));
	}

	let Data::Enum(data) = &input.data else {
		return Err(syn::Error::new_spanned(
			&input.ident,
			"`#[derive(cms::Slots)]` can only be derived on enums",
		));
	};

	if data.variants.is_empty() {
		return Err(syn::Error::new_spanned(
			&input.ident,
			"`#[derive(cms::Slots)]` enum must declare at least one slot variant",
		));
	}

	let mut parsed = Vec::with_capacity(data.variants.len());
	let mut seen_keys = BTreeSet::new();

	for variant in &data.variants {
		let info = parse_slot_variant(variant)?;
		if !seen_keys.insert(info.key.clone()) {
			return Err(syn::Error::new_spanned(
				&variant.ident,
				format!("duplicate CMS slot key `{}` in the same enum", info.key),
			));
		}
		parsed.push(info);
	}

	let cms = cms_crate_path();
	let enum_ident = &input.ident;

	let key_arms = parsed.iter().map(|v| {
		let ident = &v.ident;
		let key = &v.key;
		quote!(Self::#ident => #key)
	});

	let freshness_arms = parsed.iter().map(|v| {
		let ident = &v.ident;
		let policy = freshness_tokens(&cms, v);
		quote!(Self::#ident => #policy)
	});

	let fallback_arms = parsed.iter().map(|v| {
		let ident = &v.ident;
		let fb = opt_str_tokens(v.fallback.as_deref());
		quote!(Self::#ident => #fb)
	});

	let deprecated_arms = parsed.iter().map(|v| {
		let ident = &v.ident;
		let dep = opt_str_tokens(v.deprecated.as_deref());
		quote!(Self::#ident => #dep)
	});

	let descriptor_items = parsed.iter().map(|v| {
		let variant_name = v.ident.to_string();
		let key = &v.key;
		let policy = freshness_tokens(&cms, v);
		let fb = opt_str_tokens(v.fallback.as_deref());
		let dep = opt_str_tokens(v.deprecated.as_deref());
		let kind = kind_tokens(&cms, v.kind);
		quote! {
			#cms::SlotDescriptor {
				key: #key,
				variant: #variant_name,
				kind: #kind,
				freshness: #policy,
				fallback: #fb,
				deprecated: #dep,
			}
		}
	});

	let descriptor_arms = parsed.iter().enumerate().map(|(idx, v)| {
		let ident = &v.ident;
		quote!(Self::#ident => <Self as #cms::CmsSlotKey>::ALL_SLOTS[#idx])
	});

	Ok(quote! {
		#[allow(deprecated)]
		impl #cms::CmsSlotKey for #enum_ident {
			const ALL_SLOTS: &'static [#cms::SlotDescriptor] = &[
				#(#descriptor_items,)*
			];

			fn key(self) -> &'static str {
				match self {
					#(#key_arms,)*
				}
			}

			fn freshness(self) -> #cms::FreshnessPolicy {
				match self {
					#(#freshness_arms,)*
				}
			}

			fn fallback(self) -> ::core::option::Option<&'static str> {
				match self {
					#(#fallback_arms,)*
				}
			}

			fn deprecated(self) -> ::core::option::Option<&'static str> {
				match self {
					#(#deprecated_arms,)*
				}
			}

			fn descriptor(self) -> #cms::SlotDescriptor {
				match self {
					#(#descriptor_arms,)*
				}
			}
		}
	})
}

fn expand_document(input: &DeriveInput) -> syn::Result<Tokens> {
	let Data::Struct(_) = &input.data else {
		return Err(syn::Error::new_spanned(
			&input.ident,
			"`#[derive(cms::Document)]` can only be derived on structs",
		));
	};

	let mut singleton = false;
	let mut slug: Option<String> = None;
	let mut title: Option<String> = None;

	for attr in input.attrs.iter().filter(|a| a.path().is_ident("cms")) {
		attr.parse_nested_meta(|meta| {
			if meta.path.is_ident("singleton") {
				singleton = true;
				Ok(())
			} else if meta.path.is_ident("slug") {
				slug = Some(meta.value()?.parse::<LitStr>()?.value());
				Ok(())
			} else if meta.path.is_ident("title") {
				title = Some(meta.value()?.parse::<LitStr>()?.value());
				Ok(())
			} else {
				Err(meta.error(
					"unsupported `#[cms(...)]` document option; expected `singleton`, `slug`, or \
					 `title`",
				))
			}
		})?;
	}

	let ident = &input.ident;
	let slug = slug.unwrap_or_else(|| ident.to_string().to_case(Case::Kebab));
	let title = title.unwrap_or_else(|| ident.to_string());
	let cms = cms_crate_path();
	let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

	Ok(quote! {
		impl #impl_generics #cms::CmsDocument for #ident #ty_generics #where_clause {
			const SLUG: &'static str = #slug;
			const TITLE: &'static str = #title;
			const SINGLETON: bool = #singleton;
		}
	})
}

fn expand_collection(input: &DeriveInput) -> syn::Result<Tokens> {
	let Data::Struct(_) = &input.data else {
		return Err(syn::Error::new_spanned(
			&input.ident,
			"`#[derive(cms::Collection)]` can only be derived on structs",
		));
	};

	let mut slug: Option<String> = None;
	let mut title: Option<String> = None;
	let mut route: Option<String> = None;
	let mut localized = false;

	for attr in input.attrs.iter().filter(|a| a.path().is_ident("cms")) {
		attr.parse_nested_meta(|meta| {
			if meta.path.is_ident("slug") {
				slug = Some(meta.value()?.parse::<LitStr>()?.value());
				Ok(())
			} else if meta.path.is_ident("title") {
				title = Some(meta.value()?.parse::<LitStr>()?.value());
				Ok(())
			} else if meta.path.is_ident("route") {
				route = Some(meta.value()?.parse::<LitStr>()?.value());
				Ok(())
			} else if meta.path.is_ident("localized") {
				localized = true;
				Ok(())
			} else {
				Err(meta.error(
					"unsupported `#[cms(...)]` collection option; expected `slug`, `title`, \
					 `route`, or `localized`",
				))
			}
		})?;
	}

	let ident = &input.ident;
	let slug = slug.unwrap_or_else(|| ident.to_string().to_case(Case::Kebab));
	let title = title.unwrap_or_else(|| ident.to_string());
	let route = opt_str_tokens(route.as_deref());
	let cms = cms_crate_path();
	let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

	Ok(quote! {
		impl #impl_generics #cms::CmsCollection for #ident #ty_generics #where_clause {
			const SLUG: &'static str = #slug;
			const TITLE: &'static str = #title;
			const ROUTE: ::core::option::Option<&'static str> = #route;
			const LOCALIZED: bool = #localized;
		}
	})
}

fn expand_block(input: &DeriveInput) -> syn::Result<Tokens> {
	let Data::Struct(data_struct) = &input.data else {
		return Err(syn::Error::new_spanned(
			&input.ident,
			"`#[derive(cms::Block)]` can only be derived on structs",
		));
	};

	let mut kind: Option<String> = None;
	let mut title: Option<String> = None;
	let mut category: Option<String> = None;

	for attr in input.attrs.iter().filter(|a| a.path().is_ident("cms")) {
		attr.parse_nested_meta(|meta| {
			if meta.path.is_ident("kind") {
				kind = Some(meta.value()?.parse::<LitStr>()?.value());
				Ok(())
			} else if meta.path.is_ident("title") {
				title = Some(meta.value()?.parse::<LitStr>()?.value());
				Ok(())
			} else if meta.path.is_ident("category") {
				category = Some(meta.value()?.parse::<LitStr>()?.value());
				Ok(())
			} else {
				Err(meta.error(
					"unsupported `#[cms(...)]` block option; expected `kind`, `title`, or `category`",
				))
			}
		})?;
	}

	let ident = &input.ident;
	let kind = kind.unwrap_or_else(|| ident.to_string().to_case(Case::Kebab));
	let title = title.unwrap_or_else(|| ident.to_string());
	let category = category.unwrap_or_else(|| "General".to_owned());

	let field_names: Vec<String> = match &data_struct.fields {
		Fields::Named(named) => named
			.named
			.iter()
			.filter_map(|f| f.ident.as_ref().map(ToString::to_string))
			.collect(),
		Fields::Unnamed(_) | Fields::Unit => Vec::new(),
	};
	let props_json: Vec<String> = field_names
		.iter()
		.map(|name| format!("\"{name}\":{{\"type\":\"string\"}}"))
		.collect();
	let schema_json = format!(
		"{{\"type\":\"object\",\"properties\":{{{}}}}}",
		props_json.join(",")
	);

	let cms = cms_crate_path();
	let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

	Ok(quote! {
		impl #impl_generics #cms::CmsBlock for #ident #ty_generics #where_clause {
			const KIND: &'static str = #kind;
			const TITLE: &'static str = #title;
			const CATEGORY: &'static str = #category;
			const SCHEMA_JSON: &'static str = #schema_json;
		}
	})
}
