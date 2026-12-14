//! The style sheets of one browser render root, kept in step with its scopes
//! a few at a time.
//!
//! A render collects one small sheet per style scope. Writing them all into
//! one `<style>` element on every render makes the browser parse the whole
//! sheet again and restyle the whole document whenever a scope comes or goes,
//! as it does on every step of a scrolled list. Here each scope is parsed
//! once: a render's new scopes go into one new constructed sheet, adopted
//! after the others, which the browser checks only against the rules it adds.
//! The root keeps the scope it first rendered with, so its base defaults stay
//! put while the scopes below it change.

use std::collections::BTreeMap;

use js_sys::Array;
use js_sys::Reflect;
use wasm_bindgen::JsValue;
use web_sys::CssStyleSheet;

use crate::styles;
use crate::styles::ScopeSet;

/// Scopes the sheets hold before they start again: a screen whose styles
/// change on every frame, such as an animated colour, would otherwise grow
/// them without bound. Starting again costs one restyle.
const LIMIT: usize = 4096;

/// The most scopes two sheets may hold to be merged: parsing a merged sheet
/// costs the frame it happens in, so merging stops short of a sheet that
/// would take long to parse.
const MERGED: usize = 256;

/// One adopted sheet, the CSS it was made from, and how many scopes it holds.
struct Chunk {
	css: CssStyleSheet,
	text: String,
	scopes: usize,
}

/// How a root's styles reach the document.
enum Target {
	/// Constructed sheets: the theme and base defaults, then the scopes.
	Adopted {
		base: Option<CssStyleSheet>,
		chunks: Vec<Chunk>,
	},
	/// A browser that cannot adopt a constructed sheet: one `<style>`
	/// element holding everything.
	Element(Option<web_sys::Element>),
}

/// The style sheets of one render root.
pub(crate) struct RootStyles {
	/// The root's scope, fixed by its first render.
	scope: Option<String>,
	/// The theme and base defaults last written.
	base: String,
	/// `Theme::generation()` matching `base`, so unchanged renders skip
	/// rebuilding `base_stylesheet`.
	base_generation: Option<usize>,
	/// Scopes already in the document.
	scopes: ScopeSet,
	/// Server-rendered `<style data-lk-styles>` tag whose rules are already
	/// active in the document during hydration under [`Target::Adopted`].
	ssr_style: Option<web_sys::Element>,
	/// Whether the last render holds a subtree the next one may keep.
	holds: bool,
	target: Target,
}

impl RootStyles {
	pub(crate) fn new() -> Self {
		let target = if adoptable() {
			Target::Adopted {
				base: None,
				chunks: Vec::new(),
			}
		} else {
			Target::Element(None)
		};

		Self {
			scope: None,
			base: String::new(),
			base_generation: None,
			scopes: ScopeSet::default(),
			ssr_style: None,
			holds: false,
			target,
		}
	}

	/// Seeds a root's style tracking from a server-rendered
	/// `<style data-lk-styles>` element in `<head>`, so hydration does not
	/// recompile or duplicate stylesheets that SSR already emitted.
	pub(crate) fn for_hydration(doc: &web_sys::Document) -> Self {
		let Some(ssr_el) = doc
			.query_selector("head > style[data-lk-styles]")
			.ok()
			.flatten()
		else {
			return Self::new();
		};
		let css = ssr_el.text_content().unwrap_or_default();
		let (root_scope, scopes) = styles::extract_ssr_scopes(&css);

		if adoptable() {
			let base = root_scope
				.as_deref()
				.map(|scope| styles::base_stylesheet(scope, 0))
				.filter(|expected| css.starts_with(expected.as_str()))
				.unwrap_or_default();
			let base_generation = (!base.is_empty()).then(leptoskit_native::Theme::generation);
			Self {
				scope: root_scope,
				base,
				base_generation,
				scopes,
				ssr_style: Some(ssr_el),
				holds: false,
				target: Target::Adopted {
					base: None,
					chunks: Vec::new(),
				},
			}
		} else {
			Self {
				scope: root_scope,
				base: css,
				base_generation: None,
				scopes: ScopeSet::default(),
				ssr_style: None,
				holds: false,
				target: Target::Element(Some(ssr_el)),
			}
		}
	}

	/// Starts a render: past [`LIMIT`] scopes, the sheets start again.
	pub(crate) fn begin(&mut self, doc: &web_sys::Document) {
		if self.scopes.len() < LIMIT {
			return;
		}

		if let Target::Adopted { base, chunks } = &mut self.target {
			let gone: Vec<CssStyleSheet> = chunks.drain(..).map(|chunk| chunk.css).collect();
			if !gone.is_empty() {
				replace(doc, &gone, None);
			}
			if let Some(ssr) = self.ssr_style.take() {
				ssr.remove();
				if base.is_none() {
					self.base.clear();
					self.base_generation = None;
				}
			}
		}
		self.scopes.clear();
	}

	/// The scopes already in the document, whose CSS a render need not
	/// build again: none where one `<style>` element holds everything.
	pub(crate) fn known(&self) -> Option<&ScopeSet> {
		matches!(self.target, Target::Adopted { .. }).then_some(&self.scopes)
	}

	/// Whether the last render holds a subtree a render may keep, and every
	/// scope a past render added is still in the document, so it may keep
	/// the subtree without building its CSS again.
	pub(crate) fn keeps(&self) -> bool {
		self.holds && matches!(self.target, Target::Adopted { .. }) && !self.scopes.is_empty()
	}

	/// Records whether the render just compiled holds a subtree the next one
	/// may keep.
	pub(crate) const fn hold(&mut self, keepable: bool) {
		self.holds = keepable;
	}

	/// The root's scope: the one its first render's `sheets` give.
	pub(crate) fn scope(&mut self, sheets: &BTreeMap<String, String>) -> String {
		self.scope
			.get_or_insert_with(|| styles::root_scope(sheets))
			.clone()
	}

	/// Brings the document's sheets up to `sheets`, a render's scopes. Scopes
	/// no longer rendered stay until the sheets start again.
	pub(crate) fn sync(&mut self, doc: &web_sys::Document, sheets: &BTreeMap<String, String>) {
		let scope = self.scope(sheets);

		match &mut self.target {
			Target::Adopted { base, chunks } => {
				if !sync_adopted_base(
					doc,
					&scope,
					&mut self.base,
					&mut self.base_generation,
					self.ssr_style.is_some(),
					base,
				) {
					return;
				}

				if sheets.is_empty() {
					return;
				}

				let mut text = String::new();
				let mut added = 0;
				for (scope, css) in sheets {
					if !self.scopes.contains(scope) {
						self.scopes.insert(scope.clone());
						if !css.is_empty() {
							text.push_str(css);
							added += 1;
						}
					}
				}

				if added > 0 {
					add(doc, chunks, text, added);
				}
			}
			Target::Element(style) => {
				let len = sheets.values().map(String::len).sum();
				let mut text = styles::base_stylesheet(&scope, len);
				for css in sheets.values() {
					text.push_str(css);
				}
				if text == self.base {
					return;
				}

				if style.is_none() {
					let Some(head) = doc.head() else {
						return;
					};
					let Ok(element) = doc.create_element("style") else {
						return;
					};
					let _ = element.set_attribute("data-lk-styles", "");
					let _ = head.append_child(&element);
					*style = Some(element);
				}

				if let Some(style) = style {
					style.set_text_content(Some(&text));
				}
				self.base = text;
			}
		}
	}

	/// Adopts newly discovered scopes from a reactive region update without
	/// replacing existing scopes in the fallback `<style>` element.
	pub(crate) fn adopt_extra(
		&mut self,
		doc: &web_sys::Document,
		sheets: &BTreeMap<String, String>,
	) {
		if sheets.is_empty() {
			return;
		}

		match &mut self.target {
			Target::Adopted { chunks, .. } => {
				let mut text = String::new();
				let mut added = 0;
				for (scope, css) in sheets {
					if !self.scopes.contains(scope) {
						self.scopes.insert(scope.clone());
						if !css.is_empty() {
							text.push_str(css);
							added += 1;
						}
					}
				}

				if added > 0 {
					add(doc, chunks, text, added);
				}
			}
			Target::Element(style) => {
				let mut added = false;
				for (scope, css) in sheets {
					if !self.scopes.contains(scope) {
						self.scopes.insert(scope.clone());
						if !css.is_empty() {
							self.base.push_str(css);
							added = true;
						}
					}
				}

				if !added {
					return;
				}

				if style.is_none() {
					let Some(head) = doc.head() else {
						return;
					};
					let Ok(element) = doc.create_element("style") else {
						return;
					};
					let _ = element.set_attribute("data-lk-styles", "");
					let _ = head.append_child(&element);
					*style = Some(element);
				}

				if let Some(style) = style {
					style.set_text_content(Some(&self.base));
				}
			}
		}
	}

	/// Takes the root's sheets out of the document.
	pub(crate) fn remove(&mut self, doc: &web_sys::Document) {
		match &mut self.target {
			Target::Adopted { base, chunks } => {
				let gone: Vec<CssStyleSheet> = base
					.take()
					.into_iter()
					.chain(chunks.drain(..).map(|chunk| chunk.css))
					.collect();
				if !gone.is_empty() {
					replace(doc, &gone, None);
				}
			}
			Target::Element(style) => {
				if let Some(style) = style.take() {
					style.remove();
				}
			}
		}
		if let Some(ssr) = self.ssr_style.take() {
			ssr.remove();
		}
		self.scopes.clear();
		self.base.clear();
		self.base_generation = None;
		self.holds = false;
	}
}

/// Updates the constructed base stylesheet only when `Theme::generation()` has
/// advanced or no base/SSR stylesheet is installed yet.
fn sync_adopted_base(
	doc: &web_sys::Document,
	scope: &str,
	cached_base: &mut String,
	cached_generation: &mut Option<usize>,
	has_ssr_style: bool,
	base: &mut Option<CssStyleSheet>,
) -> bool {
	let generation = leptoskit_native::Theme::generation();
	if *cached_generation == Some(generation) && (base.is_some() || has_ssr_style) {
		return true;
	}

	let text = styles::base_stylesheet(scope, 0);
	if text != *cached_base || (base.is_none() && !has_ssr_style) {
		if let Some(sheet) = base {
			let _ = sheet.replace_sync(&text);
		} else {
			let Some(sheet) = sheet(&text) else {
				return false;
			};
			replace(doc, &[], Some(&sheet));
			*base = Some(sheet);
		}
		*cached_base = text;
	}
	*cached_generation = Some(generation);
	true
}

/// Adopts a sheet of `text`, holding `scopes` scopes, after the others. The
/// last sheets merge into it while each is no more than twice the size of
/// what it joins and the merged sheet stays within [`MERGED`] scopes, so a
/// scope is parsed again a few times at most and the document keeps a few
/// dozen sheets.
fn add(doc: &web_sys::Document, chunks: &mut Vec<Chunk>, text: String, scopes: usize) {
	let mut merged = scopes;
	let mut start = chunks.len();

	for last in chunks.iter().rev() {
		if last.scopes > 2 * merged || last.scopes + merged > MERGED {
			break;
		}

		merged += last.scopes;
		start -= 1;
	}

	if start < chunks.len() {
		let mut joined: String = chunks[start..]
			.iter()
			.map(|old| old.text.as_str())
			.collect();
		joined.push_str(&text);

		if let Some(css) = sheet(&joined) {
			let gone: Vec<CssStyleSheet> = chunks.drain(start..).map(|chunk| chunk.css).collect();
			replace(doc, &gone, Some(&css));
			chunks.push(Chunk {
				css,
				text: joined,
				scopes: merged,
			});
			return;
		}
	}

	if let Some(css) = sheet(&text) {
		replace(doc, &[], Some(&css));
		chunks.push(Chunk { css, text, scopes });
	}
}

/// Takes `gone` out of the document's adopted sheets and adopts `new` after
/// the rest.
fn replace(doc: &web_sys::Document, gone: &[CssStyleSheet], new: Option<&CssStyleSheet>) {
	let adopted = doc.adopted_style_sheets();
	let sheets = if gone.is_empty() {
		adopted
	} else {
		adopted
			.iter()
			.filter(|sheet| {
				!gone
					.iter()
					.any(|old| AsRef::<JsValue>::as_ref(old) == sheet)
			})
			.collect::<Array>()
	};

	if let Some(new) = new {
		sheets.push(new);
	}

	doc.set_adopted_style_sheets(&sheets);
}

/// A constructed sheet holding `text`, or `None` where the browser makes
/// none.
fn sheet(text: &str) -> Option<CssStyleSheet> {
	let css = CssStyleSheet::new().ok()?;
	css.replace_sync(text).ok()?;
	Some(css)
}

/// Whether the document adopts constructed stylesheets.
fn adoptable() -> bool {
	web_sys::window()
		.and_then(|window| window.document())
		.is_some_and(|document| {
			Reflect::has(&document, &JsValue::from_str("adoptedStyleSheets")).unwrap_or(false)
				&& CssStyleSheet::new().is_ok()
		})
}
