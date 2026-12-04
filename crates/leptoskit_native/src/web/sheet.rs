//! The document's scoped styles, in sheets the document adopts.
//!
//! Each element's look is a scope: rules under `[data-lk-style="…"]`. A render
//! used to write every scope it showed into its own `<style>`, and named its
//! root after that set of scopes. A list that scrolled a row with a new style
//! into view therefore replaced the whole sheet and the root's scope, so the
//! browser parsed the sheet again and restyled every element, and every
//! render compiled the CSS of every scope again to compare it.
//!
//! In a browser that adopts constructed stylesheets, the scopes a render
//! shows for the first time go into a new small sheet the document adopts,
//! and a render builds the CSS of only the scopes the document has not seen.
//! A sheet that gains a rule is analysed again whole, and the browser restyles
//! the page for it, while a new sheet costs the browser only its own rules.
//! The scopes of the nodes one frame renders go into one sheet, and small
//! sheets merge in eights of like size, up to a bound, so the document
//! changes its sheets seldom and holds a few dozen at most. The render's own `<style>` keeps the
//! defaults, and adopted sheets follow every `<style>` in the cascade, so a
//! scope's rules still override them; a render's root scope no longer depends
//! on its scopes, so it stays the same from render to render. Those scopes
//! are selected by class, which the element carries beside its own classes:
//! the sheets keep every scope a long list showed, and the browser finds a
//! class's rules by name, where it would try every rule on the scope
//! attribute for each element.
//!
//! A server render, or a browser without adopted stylesheets, writes every
//! scope into the render's `<style>` under the scope attribute, as before.

use std::collections::BTreeMap;

/// Whether this render's scopes go to the document's sheet. Decided once per
/// render, by [`begin`].
pub(super) fn adopting() -> bool {
	#[cfg(target_arch = "wasm32")]
	{
		document::adopting()
	}

	#[cfg(not(target_arch = "wasm32"))]
	false
}

/// Whether the document's sheet already holds `scope`, so a render need not
/// build its CSS.
pub(super) fn known(scope: &str) -> bool {
	#[cfg(target_arch = "wasm32")]
	{
		document::known(scope)
	}

	#[cfg(not(target_arch = "wasm32"))]
	{
		let _ = scope;
		false
	}
}

/// Starts a render: whether its scopes go to the document's sheet.
pub(super) fn begin() -> bool {
	#[cfg(target_arch = "wasm32")]
	{
		document::begin()
	}

	#[cfg(not(target_arch = "wasm32"))]
	false
}

/// How many times the document's sheets started again: a node rendered
/// before the last start had its scopes dropped with them.
pub(super) fn generation() -> u32 {
	#[cfg(target_arch = "wasm32")]
	{
		document::generation()
	}

	#[cfg(not(target_arch = "wasm32"))]
	0
}

/// Runs `build`, which may render memoized elements, and then adopts the
/// scopes they showed for the first time, all in one sheet, unless a call
/// it runs inside will. A list that scrolls several rows into view in one
/// frame changes the document's sheets once.
pub(super) fn batch<T>(build: impl FnOnce() -> T) -> T {
	#[cfg(target_arch = "wasm32")]
	{
		document::batch(build)
	}

	#[cfg(not(target_arch = "wasm32"))]
	build()
}

/// Renders a node after its render's `<style>` was written. Its new scopes
/// wait with those of the other nodes the same [`batch`] renders, which
/// share them, and the document adopts them when the batch ends; CSS the
/// browser refuses gets a `<style>` of its own.
pub(super) fn render_late<T>(render: impl FnOnce(&mut BTreeMap<String, String>) -> T) -> T {
	#[cfg(target_arch = "wasm32")]
	{
		document::render_late(render)
	}

	#[cfg(not(target_arch = "wasm32"))]
	render(&mut BTreeMap::new())
}

/// Adds the scopes a render built to the document's sheet, and returns the
/// CSS of any the browser refused, for the render's own `<style>`.
pub(super) fn adopt(sheets: BTreeMap<String, String>) -> String {
	#[cfg(target_arch = "wasm32")]
	{
		document::adopt(sheets)
	}

	#[cfg(not(target_arch = "wasm32"))]
	sheets.into_values().collect()
}

#[cfg(target_arch = "wasm32")]
mod document {
	use std::cell::Cell;
	use std::cell::RefCell;
	use std::collections::BTreeMap;
	use std::collections::HashSet;

	use wasm_bindgen::JsValue;
	use web_sys::CssStyleSheet;
	use web_sys::js_sys::Array;
	use web_sys::js_sys::Reflect;

	use crate::hash::FastHash;

	/// Scopes the sheets hold before they start again: a screen whose styles
	/// change on every frame, such as an animated colour, would otherwise
	/// grow them without bound. Starting again costs one restyle.
	const LIMIT: usize = 4096;

	/// How many sheets merge into one. A merge takes sheets out of the
	/// document, which makes the browser rebuild its index of every rule and
	/// restyle each element the merged sheets match, where adding a sheet
	/// after the others costs only the elements its own rules match. So
	/// sheets merge seldom, and the document still holds few of them.
	const FANOUT: usize = 8;

	/// The size class of a sheet of `scopes` scopes. [`FANOUT`] sheets of a
	/// class or smaller merge into one, of the next class or smaller, and a
	/// sheet of the last class never merges: a merge parses the merged sheet
	/// in the frame it happens in, so a scope is parsed again only a few
	/// times.
	fn size_class(scopes: usize) -> u8 {
		match scopes {
			0..4 => 0,
			4..32 => 1,
			32..256 => 2,
			_ => LAST_CLASS,
		}
	}

	/// The class of sheets that never merge.
	const LAST_CLASS: u8 = 3;

	/// One adopted sheet, the CSS it was made from, and how many scopes it
	/// holds.
	struct Chunk {
		css: CssStyleSheet,
		text: String,
		scopes: usize,
	}

	struct Sheets {
		/// The sheets in the order the document adopted them.
		chunks: Vec<Chunk>,
		scopes: HashSet<Box<str>, FastHash>,
	}

	/// The document's sheets, made by the first render.
	enum State {
		Unset,
		/// The browser cannot adopt a constructed stylesheet.
		Missing,
		Ready(Sheets),
	}

	thread_local! {
		static SHEETS: RefCell<State> = const { RefCell::new(State::Unset) };
		/// Whether the current render adopts its scopes.
		static ADOPTING: Cell<bool> = const { Cell::new(false) };
		/// How many times the sheets started again.
		static GENERATION: Cell<u32> = const { Cell::new(0) };
		/// Scopes nodes rendered late showed, which the current batch adopts.
		static PENDING: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
		/// How many batches are running.
		static DEPTH: Cell<u32> = const { Cell::new(0) };
	}

	pub(super) fn batch<T>(build: impl FnOnce() -> T) -> T {
		DEPTH.set(DEPTH.get() + 1);
		let output = build();
		DEPTH.set(DEPTH.get() - 1);

		if DEPTH.get() == 0 {
			flush();
		}

		output
	}

	pub(super) fn render_late<T>(render: impl FnOnce(&mut BTreeMap<String, String>) -> T) -> T {
		let mut sheets = PENDING.take();
		let rendered = render(&mut sheets);
		PENDING.with_borrow_mut(|pending| pending.append(&mut sheets));

		if DEPTH.get() == 0 {
			flush();
		}

		rendered
	}

	/// Adopts the scopes nodes rendered late showed.
	fn flush() {
		let pending = PENDING.take();

		if pending.is_empty() {
			return;
		}

		let refused = adopt(pending);

		if !refused.is_empty() {
			append_style(&refused);
		}
	}

	pub(super) fn generation() -> u32 {
		GENERATION.get()
	}

	/// A `<style>` with `css`, for CSS the browser would not adopt.
	fn append_style(css: &str) {
		let Some(document) = web_sys::window().and_then(|window| window.document()) else {
			return;
		};
		let (Ok(style), Some(parent)) = (document.create_element("style"), document.body()) else {
			return;
		};
		style.set_text_content(Some(css));
		let _ = parent.append_child(&style);
	}

	pub(super) fn adopting() -> bool {
		ADOPTING.get()
	}

	pub(super) fn known(scope: &str) -> bool {
		ADOPTING.get()
			&& SHEETS.with_borrow(
				|state| matches!(state, State::Ready(sheets) if sheets.scopes.contains(scope)),
			)
	}

	pub(super) fn begin() -> bool {
		let adopting = SHEETS.with_borrow_mut(|state| {
			if matches!(state, State::Unset) {
				*state = if supported() {
					State::Ready(Sheets {
						chunks: Vec::new(),
						scopes: HashSet::with_hasher(FastHash::new()),
					})
				} else {
					State::Missing
				};
			}

			let State::Ready(sheets) = state else {
				return false;
			};

			if sheets.scopes.len() >= LIMIT {
				replace(&sheets.chunks, None);
				sheets.chunks.clear();
				sheets.scopes.clear();
				GENERATION.set(GENERATION.get().wrapping_add(1));
			}

			true
		});
		ADOPTING.set(adopting);
		adopting
	}

	pub(super) fn adopt(sheets: BTreeMap<String, String>) -> String {
		SHEETS.with_borrow_mut(|state| {
			let State::Ready(adopted) = state else {
				return sheets.into_values().collect();
			};
			let mut text = String::new();
			let mut scopes = Vec::new();

			for (scope, css) in sheets {
				if !adopted.scopes.contains(scope.as_str()) {
					text.push_str(&css);
					scopes.push(scope.into_boxed_str());
				}
			}

			if scopes.is_empty() {
				return String::new();
			}

			if !add(&mut adopted.chunks, text.clone(), scopes.len()) {
				return text;
			}

			adopted.scopes.extend(scopes);
			String::new()
		})
	}

	/// Adopts a sheet of `text`, holding `scopes` scopes, after the others,
	/// or returns `false` where the browser makes none. Where the sheets it
	/// follows of its class or smaller make [`FANOUT`] with it, they merge
	/// into it, and so on up the classes, so the document changes its sheets
	/// once.
	fn add(chunks: &mut Vec<Chunk>, text: String, scopes: usize) -> bool {
		let mut merged = scopes;
		let mut start = chunks.len();

		loop {
			let class = size_class(merged);

			if class == LAST_CLASS {
				break;
			}

			let run = chunks[..start]
				.iter()
				.rev()
				.take_while(|chunk| size_class(chunk.scopes) <= class)
				.count();

			if run + 1 < FANOUT {
				break;
			}

			start -= run;
			merged += chunks[start..start + run]
				.iter()
				.map(|chunk| chunk.scopes)
				.sum::<usize>();
		}

		if start < chunks.len() {
			let mut joined: String = chunks[start..]
				.iter()
				.map(|old| old.text.as_str())
				.collect();
			joined.push_str(&text);

			if let Some(css) = sheet(&joined) {
				let gone: Vec<Chunk> = chunks.drain(start..).collect();
				replace(&gone, Some(&css));
				chunks.push(Chunk {
					css,
					text: joined,
					scopes: merged,
				});
				return true;
			}
		}

		let Some(css) = sheet(&text) else {
			return false;
		};
		replace(&[], Some(&css));
		chunks.push(Chunk { css, text, scopes });
		true
	}

	/// Takes `gone` out of the document's adopted sheets and adopts `new`
	/// after the rest.
	fn replace(gone: &[Chunk], new: Option<&CssStyleSheet>) {
		let Some(document) = web_sys::window().and_then(|window| window.document()) else {
			return;
		};
		let adopted = document.adopted_style_sheets();
		let sheets = if gone.is_empty() {
			adopted
		} else {
			adopted
				.iter()
				.filter(|sheet| {
					!gone
						.iter()
						.any(|old| AsRef::<JsValue>::as_ref(&old.css) == sheet)
				})
				.collect::<Array>()
		};

		if let Some(new) = new {
			sheets.push(new);
		}

		document.set_adopted_style_sheets(&sheets);
	}

	/// A constructed sheet holding `text`, or `None` where the browser makes
	/// none.
	fn sheet(text: &str) -> Option<CssStyleSheet> {
		let css = CssStyleSheet::new().ok()?;
		css.replace_sync(text).ok()?;
		Some(css)
	}

	/// Whether the document adopts constructed stylesheets.
	fn supported() -> bool {
		web_sys::window()
			.and_then(|window| window.document())
			.is_some_and(|document| {
				Reflect::has(&document, &JsValue::from_str("adoptedStyleSheets")).unwrap_or(false)
					&& CssStyleSheet::new().is_ok()
			})
	}
}
