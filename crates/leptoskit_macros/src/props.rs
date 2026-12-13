//! `#[derive(Props)]` and `#[slot]`: typed, compile-time-checked builders for
//! explicit component prop structs and Leptos-style slots.
//!
//! Each required field uses a slot-tuple typestate (`()` until set, `(T,)` once
//! set) with `#[diagnostic::on_unimplemented]` so forgetting a required prop or
//! setting one twice produces a clear compiler error naming the field — without
//! pulling in `typed-builder` or requiring nightly Rust.

use proc_macro2::Span;
use proc_macro2::TokenStream;
use quote::ToTokens;
use quote::format_ident;
use quote::quote;
use quote::quote_spanned;
use syn::Attribute;
use syn::Data;
use syn::DeriveInput;
use syn::Expr;
use syn::Fields;
use syn::GenericParam;
use syn::Ident;
use syn::ItemStruct;
use syn::Path;
use syn::PathArguments;
use syn::Type;
use syn::spanned::Spanned;

/// Expands `#[derive(Props)]` on a struct.
pub fn expand_derive_props(input: TokenStream) -> TokenStream {
	let derive = match syn::parse2::<DeriveInput>(input) {
		Ok(derive) => derive,
		Err(error) => return error.to_compile_error(),
	};

	let mut errors = Vec::new();
	let krate = parse_crate_attr(&derive.attrs, "props", &mut errors);

	let Data::Struct(data) = &derive.data else {
		return syn::Error::new(
			derive.ident.span(),
			"`#[derive(Props)]` can only be derived on structs",
		)
		.to_compile_error();
	};

	let (fields, is_unit) = parse_struct_fields(&data.fields, &derive.ident, &mut errors);

	if !errors.is_empty() {
		let errs = errors.iter().map(syn::Error::to_compile_error);

		return quote!(#(#errs)*);
	}

	let spec = PropsSpec {
		vis: derive.vis,
		ident: derive.ident,
		generics: derive.generics,
		fields,
		is_unit,
		is_slot: false,
		krate,
	};
	spec.into_tokens()
}

/// Expands `#[slot]` on a struct, stripping `#[prop(...)]` attributes from the
/// struct fields and emitting the typed builder plus `Slot` marker impl.
pub fn expand_slot(attribute: &TokenStream, item: TokenStream) -> TokenStream {
	let mut item_struct = match syn::parse2::<ItemStruct>(item) {
		Ok(item_struct) => item_struct,
		Err(error) => return error.to_compile_error(),
	};

	let mut errors = Vec::new();
	let krate = parse_slot_attr(attribute, &mut errors);

	let (fields, is_unit) =
		parse_struct_fields(&item_struct.fields, &item_struct.ident, &mut errors);

	// Strip `#[prop(...)]` attributes from the emitted struct definition so
	// subsequent derives and rustc do not see unknown field attributes.
	if let Fields::Named(named) = &mut item_struct.fields {
		for field in &mut named.named {
			field.attrs.retain(|attr| !attr.path().is_ident("prop"));
		}
	}

	if !errors.is_empty() {
		let errs = errors.iter().map(syn::Error::to_compile_error);

		return quote!(#(#errs)* #item_struct);
	}

	let spec = PropsSpec {
		vis: item_struct.vis.clone(),
		ident: item_struct.ident.clone(),
		generics: item_struct.generics.clone(),
		fields,
		is_unit,
		is_slot: true,
		krate,
	};
	let generated = spec.into_tokens();
	quote! {
		#item_struct
		#generated
	}
}

fn parse_crate_attr(attrs: &[Attribute], name: &str, errors: &mut Vec<syn::Error>) -> Path {
	let mut krate: Path = syn::parse_quote!(::leptoskit);

	for attr in attrs {
		if !attr.path().is_ident(name) {
			continue;
		}
		if let Err(err) = attr.parse_nested_meta(|meta| {
			if meta.path.is_ident("crate") {
				let lit: syn::LitStr = meta.value()?.parse()?;
				krate = lit.parse()?;
				Ok(())
			} else {
				Err(meta.error(format!("unknown `{name}` option; expected `crate = \"…\"`")))
			}
		}) {
			errors.push(err);
		}
	}

	krate
}

fn parse_slot_attr(attribute: &TokenStream, errors: &mut Vec<syn::Error>) -> Path {
	let mut krate: Path = syn::parse_quote!(::leptoskit);

	if attribute.is_empty() {
		return krate;
	}

	let parser = syn::meta::parser(|meta| {
		if meta.path.is_ident("crate") {
			let lit: syn::LitStr = meta.value()?.parse()?;
			krate = lit.parse()?;
			Ok(())
		} else {
			Err(meta.error("unknown `#[slot]` option; expected `crate = \"…\"`"))
		}
	});

	if let Err(err) = syn::parse::Parser::parse2(parser, attribute.clone()) {
		errors.push(err);
	}

	krate
}

struct PropField {
	name: Ident,
	ty: Type,
	docs: Vec<Attribute>,
	kind: FieldKind,
	into: bool,
	is_children: bool,
}

enum FieldKind {
	Required,
	Optional {
		default: Option<Box<Expr>>,
		strip: bool,
	},
	/// Repeated slot field (`#[prop(slot)] items: Vec<SlotType>`).
	RepeatedSlot {
		inner: Box<Type>,
	},
}

#[derive(Default)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "each bool corresponds to an independent #[prop(...)] flag"
)]
struct FieldOptions {
	optional: bool,
	optional_no_strip: bool,
	default: Option<Box<Expr>>,
	into: bool,
	slot: bool,
	span: Option<Span>,
}

impl FieldOptions {
	fn read(&mut self, attr: &Attribute) -> syn::Result<()> {
		self.span = Some(attr.span());
		attr.parse_nested_meta(|meta| {
			if meta.path.is_ident("optional") {
				self.optional = true;
			} else if meta.path.is_ident("optional_no_strip") {
				self.optional_no_strip = true;
			} else if meta.path.is_ident("into") {
				self.into = true;
			} else if meta.path.is_ident("slot") {
				self.slot = true;
			} else if meta.path.is_ident("default") {
				self.default = Some(Box::new(meta.value()?.parse()?));
			} else {
				return Err(meta.error(
					"unknown prop option; expected `optional`, `optional_no_strip`, `default = \
					 …`, `into`, or `slot`",
				));
			}

			Ok(())
		})
	}

	fn resolve(&mut self, ty: &Type) -> Result<FieldKind, &'static str> {
		if self.slot
			&& let Some(inner) = vec_inner(ty)
		{
			if self.default.is_some() || self.optional_no_strip {
				return Err(
					"repeated `#[prop(slot)]` `Vec<T>` fields are already optional and cannot \
					 combine with `default` or `optional_no_strip`",
				);
			}
			return Ok(FieldKind::RepeatedSlot {
				inner: Box::new(inner.clone()),
			});
		}

		let optional_kinds = [
			self.optional,
			self.optional_no_strip,
			self.default.is_some(),
		];
		let count = optional_kinds.iter().filter(|set| **set).count();

		if count > 1 {
			return Err(
				"choose one of `optional`, `optional_no_strip`, and `default = …`; each makes the \
				 prop optional",
			);
		}

		if count == 0 {
			if self.slot && option_inner(ty).is_some() {
				return Ok(FieldKind::Optional {
					default: None,
					strip: true,
				});
			}

			return Ok(FieldKind::Required);
		}

		Ok(FieldKind::Optional {
			default: self.default.take(),
			strip: self.optional && option_inner(ty).is_some(),
		})
	}
}

fn parse_struct_fields(
	fields: &Fields,
	struct_ident: &Ident,
	errors: &mut Vec<syn::Error>,
) -> (Vec<PropField>, bool) {
	match fields {
		Fields::Unit => (Vec::new(), true),
		Fields::Unnamed(_) => {
			errors.push(syn::Error::new(
				struct_ident.span(),
				"tuple structs are not supported; use named fields so the builder can name each \
				 prop",
			));
			(Vec::new(), false)
		}
		Fields::Named(named) => {
			let mut parsed = Vec::with_capacity(named.named.len());
			for field in &named.named {
				let name = field.ident.clone().expect("named field");
				let mut docs = Vec::new();
				let mut options = FieldOptions::default();

				for attr in &field.attrs {
					if attr.path().is_ident("doc") {
						docs.push(attr.clone());
					} else if attr.path().is_ident("prop")
						&& let Err(err) = options.read(attr)
					{
						errors.push(err);
					}
				}

				let kind = match options.resolve(&field.ty) {
					Ok(kind) => kind,
					Err(message) => {
						errors.push(syn::Error::new(
							options.span.unwrap_or_else(|| field.span()),
							message,
						));
						continue;
					}
				};

				let is_children = name == "children" && is_children_type(&field.ty);
				parsed.push(PropField {
					name,
					ty: field.ty.clone(),
					docs,
					kind,
					into: options.into,
					is_children,
				});
			}

			(parsed, false)
		}
	}
}

struct PropsSpec {
	vis: syn::Visibility,
	ident: Ident,
	generics: syn::Generics,
	fields: Vec<PropField>,
	is_unit: bool,
	is_slot: bool,
	krate: Path,
}

impl PropsSpec {
	fn builder_ident(&self) -> Ident {
		format_ident!("{}Builder", self.ident, span = self.ident.span())
	}

	/// Maps each field index to `Some(slot_ident)` if it participates in
	/// typestate, or `None` for repeated `Vec<Slot>` fields.
	fn slot_idents(&self) -> Vec<Option<Ident>> {
		let mut counter = 0usize;
		self.fields
			.iter()
			.map(|field| {
				if matches!(field.kind, FieldKind::RepeatedSlot { .. }) {
					None
				} else {
					let ident = format_ident!("__S{}", counter);
					counter += 1;
					Some(ident)
				}
			})
			.collect()
	}

	fn into_tokens(self) -> TokenStream {
		let vis = &self.vis;
		let ident = &self.ident;
		let builder = self.builder_ident();
		let krate = &self.krate;

		let (impl_generics, ty_generics, where_clause) = self.generics.split_for_impl();
		let struct_params_no_defaults: Vec<GenericParam> = self
			.generics
			.params
			.iter()
			.cloned()
			.map(strip_default)
			.collect();
		let struct_ty_args: Vec<TokenStream> = self
			.generics
			.params
			.iter()
			.map(generic_arg_tokens)
			.collect();

		let slot_map = self.slot_idents();
		let slot_params: Vec<&Ident> = slot_map.iter().flatten().collect();
		let empty_slots = vec![quote!(()); slot_params.len()];
		let has_struct_generics = !struct_params_no_defaults.is_empty();

		let builder_fields: Vec<TokenStream> = self
			.fields
			.iter()
			.zip(&slot_map)
			.map(|(field, slot)| {
				let name = &field.name;
				if let Some(slot_ident) = slot {
					quote!(#name: #slot_ident)
				} else {
					let ty = &field.ty;
					quote!(#name: #ty)
				}
			})
			.collect();

		let builder_init_fields: Vec<TokenStream> = self
			.fields
			.iter()
			.zip(&slot_map)
			.map(|(field, slot)| {
				let name = &field.name;
				if slot.is_some() {
					quote!(#name: ())
				} else {
					quote!(#name: ::std::vec::Vec::new())
				}
			})
			.collect();

		let marker_field = has_struct_generics
			.then(|| quote!(_marker: ::core::marker::PhantomData<fn() -> #ident #ty_generics>,));
		let marker_init =
			has_struct_generics.then(|| quote!(_marker: ::core::marker::PhantomData,));

		let requirements = self.requirements();
		let setters = self.setters(&slot_map, &struct_ty_args, has_struct_generics);
		let build = self.build(&slot_map, &ty_generics);

		let slot_trait_impl = self.is_slot.then(|| {
			quote! {
				impl #impl_generics #krate::__private::Slot for #ident #ty_generics #where_clause {}
			}
		});

		let builder_generic_decls = quote!(#(#struct_params_no_defaults,)* __F #(, #slot_params)*);
		let builder_generic_args = quote!(#(#struct_ty_args,)* __F #(, #slot_params)*);
		let builder_empty_identity = quote!(
			#(#struct_ty_args,)*
			#krate::__private::IdentityFinisher
			#(, #empty_slots)*
		);
		let builder_empty_finisher = quote!(
			#(#struct_ty_args,)*
			__F
			#(, #empty_slots)*
		);

		quote! {
			#[doc(hidden)]
			#[must_use = "call `.build()` to finish building props"]
			#[allow(dead_code, clippy::type_complexity)]
			#vis struct #builder<#builder_generic_decls> #where_clause {
				__finisher: __F,
				#marker_field
				#(#builder_fields,)*
			}

			impl #impl_generics #ident #ty_generics #where_clause {
				/// Starts building this props struct with compile-time checks for required fields.
				#[inline]
				#[allow(dead_code, clippy::type_complexity)]
				#vis fn builder() -> #builder<#builder_empty_identity> {
					Self::builder_with(#krate::__private::IdentityFinisher)
				}

				/// Starts building this props struct with a custom finisher (used by `#[component]`).
				#[doc(hidden)]
				#[inline]
				#[allow(dead_code, clippy::type_complexity)]
				#vis fn builder_with<__F>(finisher: __F) -> #builder<#builder_empty_finisher> {
					#builder {
						__finisher: finisher,
						#marker_init
						#(#builder_init_fields,)*
					}
				}
			}

			impl #impl_generics #krate::__private::Props for #ident #ty_generics #where_clause {
				type Builder<__F> = #builder<#builder_empty_finisher>;

				#[inline]
				fn builder_with<__F>(finisher: __F) -> Self::Builder<__F> {
					Self::builder_with(finisher)
				}
			}

			#slot_trait_impl
			#requirements

			#[allow(dead_code)]
			impl<#builder_generic_decls> #builder<#builder_generic_args> #where_clause {
				#setters
				#build
			}
		}
	}

	fn requirements(&self) -> TokenStream {
		let ident = &self.ident;
		let vis = &self.vis;
		let traits = self.fields.iter().filter_map(|field| {
			if !matches!(field.kind, FieldKind::Required) {
				return None;
			}

			let trait_name = requirement_trait(ident, &field.name);
			let message = format!("`{ident}` is missing the required prop `{}`", field.name);
			let label = if field.is_children {
				"add children with `.child(…)` or `.children(…)`".to_owned()
			} else {
				format!("set it with `.{}(…)`", field.name)
			};

			Some(quote! {
				#[doc(hidden)]
				#[allow(non_camel_case_types)]
				#[diagnostic::on_unimplemented(message = #message, label = #label)]
				#vis trait #trait_name<__T> {
					fn value(self) -> __T;
				}

				impl<__T> #trait_name<__T> for (__T,) {
					#[inline]
					fn value(self) -> __T {
						self.0
					}
				}
			})
		});
		quote!(#(#traits)*)
	}

	fn setters(
		&self,
		slot_map: &[Option<Ident>],
		struct_ty_args: &[TokenStream],
		has_struct_generics: bool,
	) -> TokenStream {
		let has_child_field = self.fields.iter().any(|field| field.name == "child");
		let methods = self.fields.iter().enumerate().map(|(index, field)| {
			self.setter(
				index,
				field,
				slot_map,
				struct_ty_args,
				has_struct_generics,
				has_child_field,
			)
		});
		quote!(#(#methods)*)
	}

	fn setter(
		&self,
		index: usize,
		field: &PropField,
		slot_map: &[Option<Ident>],
		struct_ty_args: &[TokenStream],
		has_struct_generics: bool,
		has_child_field: bool,
	) -> TokenStream {
		let name = &field.name;
		let docs = &field.docs;
		let krate = &self.krate;

		if let FieldKind::RepeatedSlot { inner } = &field.kind {
			let extend_name = format_ident!("extend_{}", name.to_string().trim_start_matches("r#"));
			let (arg, value_expr) = if field.into {
				(
					quote!(impl ::core::convert::Into<#inner>),
					quote!(value.into()),
				)
			} else {
				(inner.to_token_stream(), quote!(value))
			};
			return quote_spanned! {name.span()=>
				#(#docs)*
				#[inline]
				#[allow(clippy::type_complexity)]
				pub fn #name(mut self, value: #arg) -> Self {
					self.#name.push(#value_expr);
					self
				}

				/// Appends multiple slots to this repeated slot field.
				#[inline]
				#[allow(clippy::type_complexity)]
				pub fn #extend_name(
					mut self,
					values: impl ::core::iter::IntoIterator<Item = #arg>,
				) -> Self {
					self.#name.extend(values.into_iter().map(|value| #value_expr));
					self
				}
			};
		}

		let builder = self.builder_ident();
		let slot_ident = slot_map[index].as_ref().expect("non-repeated slot");
		let ty = &field.ty;

		let next_slots: Vec<TokenStream> = slot_map
			.iter()
			.enumerate()
			.filter_map(|(other_idx, slot)| {
				let ident = slot.as_ref()?;
				if other_idx == index {
					if field.is_children {
						Some(quote!((#krate::Fragment,)))
					} else {
						Some(quote!((#ty,)))
					}
				} else {
					Some(ident.to_token_stream())
				}
			})
			.collect();
		let next_ty = quote!(#builder<#(#struct_ty_args,)* __F #(, #next_slots)*>);

		let others: Vec<&Ident> = self
			.fields
			.iter()
			.map(|other| &other.name)
			.filter(|other| *other != name)
			.collect();
		let kept: Vec<Ident> = others
			.iter()
			.map(|other| format_ident!("__{}", other.to_string().trim_start_matches("r#")))
			.collect();
		let marker_pat = has_struct_generics.then(|| quote!(_marker: _,));
		let marker_init =
			has_struct_generics.then(|| quote!(_marker: ::core::marker::PhantomData,));

		if field.is_children {
			let child_helper = (!has_child_field).then(|| {
				quote_spanned! {name.span()=>
					/// Appends a child (or children) into this component's `children` fragment.
					#[inline]
					#[allow(clippy::type_complexity)]
					pub fn child(self, value: impl #krate::IntoChildren) -> #next_ty
					where
						#slot_ident: #krate::__private::ChildSlot,
					{
						let Self {
							__finisher,
							#marker_pat
							#name: __current_children,
							#(#others: #kept,)*
						} = self;
						#builder {
							__finisher,
							#marker_init
							#name: #krate::__private::ChildSlot::push_child(__current_children, value),
							#(#others: #kept,)*
						}
					}
				}
			});

			return quote_spanned! {name.span()=>
				#(#docs)*
				#[inline]
				#[allow(clippy::type_complexity)]
				pub fn #name(self, value: impl #krate::IntoChildren) -> #next_ty
				where
					#slot_ident: #krate::__private::ChildSlot,
				{
					let Self {
						__finisher,
						#marker_pat
						#name: __current_children,
						#(#others: #kept,)*
					} = self;
					#builder {
						__finisher,
						#marker_init
						#name: #krate::__private::ChildSlot::push_child(__current_children, value),
						#(#others: #kept,)*
					}
				}
				#child_helper
			};
		}

		let (argument, stored) = setter_argument(field);
		quote_spanned! {name.span()=>
			#(#docs)*
			#[inline]
			#[allow(clippy::type_complexity)]
			pub fn #name(self, value: #argument) -> #next_ty
			where
				#slot_ident: #krate::__private::Unset,
			{
				let Self {
					__finisher,
					#marker_pat
					#name: _,
					#(#others: #kept,)*
				} = self;
				#builder {
					__finisher,
					#marker_init
					#name: (#stored,),
					#(#others: #kept,)*
				}
			}
		}
	}

	fn build(
		&self,
		slot_map: &[Option<Ident>],
		ty_generics: &syn::TypeGenerics<'_>,
	) -> TokenStream {
		let ident = &self.ident;
		let krate = &self.krate;

		let mut predicates: Vec<TokenStream> = Vec::new();
		let mut inits: Vec<TokenStream> = Vec::new();

		for (field, slot) in self.fields.iter().zip(slot_map) {
			let name = &field.name;
			let ty = &field.ty;

			match &field.kind {
				FieldKind::Required => {
					let slot_ident = slot.as_ref().expect("required slot");
					let req = requirement_trait(ident, name);
					predicates.push(quote!(#slot_ident: #req<#ty>));
					inits.push(quote!(#name: #req::value(self.#name)));
				}
				FieldKind::Optional { default, .. } => {
					let slot_ident = slot.as_ref().expect("optional slot");
					let default_expr = default.as_ref().map_or_else(
						|| quote!(::core::default::Default::default()),
						ToTokens::to_token_stream,
					);
					predicates.push(quote!(#slot_ident: #krate::__private::Optional<#ty>));
					inits.push(quote!(
						#name: #krate::__private::Optional::value_or(self.#name, || #default_expr)
					));
				}
				FieldKind::RepeatedSlot { .. } => {
					inits.push(quote!(#name: self.#name));
				}
			}
		}

		let construct = if self.is_unit {
			quote!(#ident)
		} else {
			quote!(#ident { #(#inits,)* })
		};

		quote! {
			/// Finishes building the props (or renders the component when called via `Component::builder()`).
			#[inline]
			#[allow(clippy::type_complexity)]
			pub fn build(self) -> <__F as #krate::__private::PropFinisher<#ident #ty_generics>>::Output
			where
				__F: #krate::__private::PropFinisher<#ident #ty_generics>,
				#(#predicates,)*
			{
				let __props = #construct;
				#krate::__private::PropFinisher::finish(self.__finisher, __props)
			}
		}
	}
}

fn setter_argument(field: &PropField) -> (TokenStream, TokenStream) {
	let ty = &field.ty;

	match (&field.kind, field.into) {
		(FieldKind::Optional { strip: true, .. }, true) => {
			let inner = option_inner(ty).expect("stripped optional field is Option<T>");
			(
				quote!(impl ::core::convert::Into<#inner>),
				quote!(::core::option::Option::Some(value.into())),
			)
		}
		(FieldKind::Optional { strip: true, .. }, false) => {
			let inner = option_inner(ty).expect("stripped optional field is Option<T>");
			(
				inner.to_token_stream(),
				quote!(::core::option::Option::Some(value)),
			)
		}
		(_, true) => (
			quote!(impl ::core::convert::Into<#ty>),
			quote!(value.into()),
		),
		(_, false) => (ty.to_token_stream(), quote!(value)),
	}
}

fn requirement_trait(struct_ident: &Ident, field: &Ident) -> Ident {
	let field = field.to_string();
	format_ident!(
		"__{}_requires_{}",
		struct_ident,
		field.trim_start_matches("r#")
	)
}

fn strip_default(parameter: GenericParam) -> GenericParam {
	match parameter {
		GenericParam::Type(mut ty) => {
			ty.default = None;
			GenericParam::Type(ty)
		}
		GenericParam::Const(mut constant) => {
			constant.default = None;
			GenericParam::Const(constant)
		}
		lifetime @ GenericParam::Lifetime(_) => lifetime,
	}
}

fn generic_arg_tokens(parameter: &GenericParam) -> TokenStream {
	match parameter {
		GenericParam::Lifetime(lt) => lt.lifetime.to_token_stream(),
		GenericParam::Type(ty) => ty.ident.to_token_stream(),
		GenericParam::Const(c) => c.ident.to_token_stream(),
	}
}

fn option_inner(ty: &Type) -> Option<&Type> {
	single_type_arg(ty, "Option")
}

fn vec_inner(ty: &Type) -> Option<&Type> {
	single_type_arg(ty, "Vec")
}

fn single_type_arg<'a>(ty: &'a Type, expected: &str) -> Option<&'a Type> {
	let Type::Path(path) = ty else { return None };
	let segment = path.path.segments.last()?;

	if segment.ident != expected {
		return None;
	}

	let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
		return None;
	};

	match arguments.args.first() {
		Some(syn::GenericArgument::Type(inner)) if arguments.args.len() == 1 => Some(inner),
		_ => None,
	}
}

fn is_children_type(ty: &Type) -> bool {
	let Type::Path(path) = ty else { return false };
	let Some(segment) = path.path.segments.last() else {
		return false;
	};
	matches!(segment.ident.to_string().as_str(), "Children" | "Fragment")
		&& segment.arguments.is_empty()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn pretty(tokens: TokenStream) -> String {
		prettyplease::unparse(&syn::parse2::<syn::File>(tokens).expect("valid Rust"))
	}

	#[test]
	fn derive_props_generates_builder_with_slots_and_children() {
		let tokens = expand_derive_props(quote! {
			pub struct CardProps<'a, T: Clone> {
				/// Card heading.
				#[prop(into)]
				pub title: String,
				#[prop(optional, into)]
				pub subtitle: Option<String>,
				#[prop(default = true)]
				pub elevated: bool,
				#[prop(slot)]
				pub header: Option<CardHeader>,
				#[prop(slot)]
				pub actions: Vec<CardAction>,
				pub payload: &'a T,
				#[prop(optional)]
				pub children: Children,
			}
		});
		let code = pretty(tokens);
		assert!(code.contains("struct CardPropsBuilder"), "{code}");
		assert!(code.contains("pub fn title"), "{code}");
		assert!(code.contains("pub fn subtitle"), "{code}");
		assert!(code.contains("pub fn actions"), "{code}");
		assert!(code.contains("pub fn extend_actions"), "{code}");
		assert!(code.contains("pub fn child("), "{code}");
		assert!(
			code.contains("impl<'a, T: Clone> ::leptoskit::__private::Props for CardProps<'a, T>"),
			"{code}"
		);
	}

	#[test]
	fn slot_strips_prop_attrs_and_implements_slot_trait() {
		let tokens = expand_slot(
			&TokenStream::new(),
			quote! {
				#[derive(Clone, Debug)]
				pub struct CardHeader {
					#[prop(into)]
					pub title: String,
					#[prop(optional)]
					pub children: Children,
				}
			},
		);
		let code = pretty(tokens);
		assert!(!code.contains("#[prop("), "{code}");
		assert!(
			code.contains("impl ::leptoskit::__private::Slot for CardHeader"),
			"{code}"
		);
		assert!(code.contains("pub fn builder()"), "{code}");
	}

	#[test]
	fn unit_props_struct_works() {
		let tokens = expand_derive_props(quote! {
			pub struct DividerProps;
		});
		let code = pretty(tokens);
		assert!(code.contains("struct DividerPropsBuilder<__F>"), "{code}");
		assert!(code.contains("let __props = DividerProps;"), "{code}");
	}
}
