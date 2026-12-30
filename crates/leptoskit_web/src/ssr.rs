//! Server-side rendering (sync and Async SSR with suspense settlement,
//! `MemorySharedContext` dehydration, `<head>` metadata flushing, and CSP
//! nonces).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use leptoskit_native::Element;
use leptoskit_reactive::MemorySharedContext;
use leptoskit_reactive::Owner;
use leptoskit_reactive::SharedContext as _;

use crate::html::HtmlNode;
use crate::html::MetaContext;
use crate::html::ShellOptions;
use crate::html::escape_json_for_script;
use crate::html::write_escaped_attr;
use crate::suspense::SuspenseContext;
use crate::vdom::TreeScan;
use crate::vdom::VNode;
use crate::vdom::compile_element;
use crate::vdom::compile_html;
use crate::vdom::compile_html_with_options;
use crate::vdom::write_vnode_html;

/// DOM `id` of the `<script type="application/json">` element carrying
/// dehydrated [`MemorySharedContext`] payloads from SSR to client hydration.
pub const HYDRATION_SCRIPT_ID: &str = "__leptoskit_hydration__";

/// Configuration for rendering a full HTML document during SSR.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SsrOptions {
	/// Shell bundle loader options (`output_name`, `site_pkg_dir`, `islands`,
	/// `csp_nonce`, `lang`).
	pub shell: ShellOptions,
	/// Maximum time Async SSR waits for suspended resources and shared-context
	/// async tasks to settle before flushing the document.
	pub timeout: Duration,
}

impl Default for SsrOptions {
	fn default() -> Self {
		Self {
			shell: ShellOptions::default(),
			timeout: Duration::from_secs(10),
		}
	}
}

impl SsrOptions {
	/// Creates SSR options with the given [`ShellOptions`].
	#[must_use]
	pub fn new(shell: ShellOptions) -> Self {
		Self {
			shell,
			..Self::default()
		}
	}

	/// Sets the async suspense settlement timeout.
	#[must_use]
	pub const fn timeout(mut self, timeout: Duration) -> Self {
		self.timeout = timeout;
		self
	}
}

/// Output of rendering a full SSR HTML document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SsrOutput {
	/// Complete `<!DOCTYPE html>...` document HTML.
	pub html: String,
	/// Whether all suspended async tasks settled within [`SsrOptions::timeout`].
	pub settled: bool,
	/// Number of dehydrated payload entries emitted into the hydration script.
	pub hydration_entries: usize,
}

/// Writes an [`Element`]'s compiled HTML (without wrapping `<style>`) directly
/// into `out`.
pub fn write_element_html(out: &mut String, element: &Element) {
	let compiled = compile_element(element.clone());
	write_vnode_html(out, &compiled.root);
}

/// Renders an [`Element`] together with its scoped `<style data-lk-styles>` tag
/// to an HTML string.
#[must_use]
pub fn render_element_to_string(element: Element) -> String {
	let compiled = compile_element(element);
	let mut out = String::new();

	if !compiled.stylesheet.is_empty() {
		let _ = write!(out, "<style data-lk-styles>{}</style>", compiled.stylesheet);
	}

	write_vnode_html(&mut out, &compiled.root);
	out
}

/// Synchronously renders an [`HtmlNode`] fragment to an HTML string inside a
/// fresh reactive [`Owner`].
#[must_use]
pub fn render_to_string(view: impl FnOnce() -> HtmlNode) -> String {
	let shared = MemorySharedContext::new_ssr();
	let owner = Owner::new_root(Some(shared));
	let html = owner.with(|| {
		let _meta = MetaContext::provide();
		let _suspense = SuspenseContext::provide();
		let screen_state = leptoskit_native::remember::ScreenState::new();
		screen_state.provide();
		let node = leptoskit_native::reactive::defer_regions_scope(|| screen_state.build(view));
		let mut stylesheets = Vec::new();
		let mut scan = TreeScan::default();
		let vnode = compile_html(&node, &mut stylesheets, &mut scan);
		let mut out = String::new();
		for sheet in stylesheets {
			let _ = write!(out, "<style data-lk-styles>{sheet}</style>");
		}

		write_vnode_html(&mut out, &vnode);
		out
	});
	owner.dispose();
	html
}

/// Synchronously renders a complete `<!DOCTYPE html>` document including
/// `<head>` metadata, deduplicated stylesheets, client loader scripts, and
/// dehydrated [`MemorySharedContext`] payloads.
#[must_use]
pub fn render_document_sync(
	options: &SsrOptions,
	provide_ctx: impl FnOnce(),
	app: impl FnOnce() -> HtmlNode,
) -> SsrOutput {
	let shared = MemorySharedContext::new_ssr();
	let owner = Owner::new_root(Some(shared.clone()));
	let output = owner.with(|| {
		let meta = MetaContext::provide();
		let _suspense = SuspenseContext::provide();
		let screen_state = leptoskit_native::remember::ScreenState::new();
		screen_state.provide();
		provide_ctx();
		let node = leptoskit_native::reactive::defer_regions_scope(|| screen_state.build(app));
		assemble_document(options, &meta, &shared, &node, true)
	});
	owner.dispose();
	output
}

/// Asynchronously renders a complete `<!DOCTYPE html>` document, awaiting all
/// pending [`SuspenseContext`] and [`MemorySharedContext`] async tasks up to
/// [`SsrOptions::timeout`] before emitting the settled HTML and hydration
/// payload.
#[cfg(feature = "ssr")]
pub async fn render_document_async<F>(options: &SsrOptions, app: F) -> SsrOutput
where
	F: Fn() -> HtmlNode,
{
	render_document_with_context_async(options, || {}, app).await
}

/// Like [`render_document_async`], but runs `provide_ctx` on the request's
/// root reactive [`Owner`] before rendering (to provide `RequestParts`,
/// `ResponseOptions`, database pools, auth sessions, etc.).
#[cfg(feature = "ssr")]
pub async fn render_document_with_context_async<C, F>(
	options: &SsrOptions,
	provide_ctx: C,
	app: F,
) -> SsrOutput
where
	C: FnOnce(),
	F: Fn() -> HtmlNode,
{
	let shared = MemorySharedContext::new_ssr();
	let owner = Owner::new_root(Some(shared.clone()));

	let (meta, suspense, screen_state, first_pass) = owner.with(|| {
		let meta = MetaContext::provide();
		let suspense = SuspenseContext::provide();
		let screen_state = leptoskit_native::remember::ScreenState::new();
		screen_state.provide();
		provide_ctx();
		let node = leptoskit_native::reactive::defer_regions_scope(|| screen_state.build(&app));
		(meta, suspense, screen_state, node)
	});

	let has_pending = shared.pending_async_tasks() > 0 || suspense.pending_untracked() > 0;

	let (final_node, settled) = if has_pending {
		let wait_fut = async {
			loop {
				if shared.pending_async_tasks() > 0 {
					shared.wait_idle().await;
				}

				if suspense.pending_untracked() > 0 {
					suspense.wait_all().await;
				}

				if shared.pending_async_tasks() == 0 && suspense.pending_untracked() == 0 {
					break;
				}
			}
		};

		let settled = tokio::time::timeout(options.timeout, wait_fut)
			.await
			.is_ok();
		// Pass 1 already registered every async hydration payload; pass 2 only
		// re-renders settled state into HTML without duplicating hydration
		// slots, head tags, or kicking off a second SSR fetch.
		shared.set_is_hydrating(false);
		meta.clear();
		let rerendered = owner
			.with(|| leptoskit_native::reactive::defer_regions_scope(|| screen_state.build(&app)));
		(rerendered, settled)
	} else {
		(first_pass, true)
	};

	let output = owner.with(|| assemble_document(options, &meta, &shared, &final_node, settled));
	owner.dispose();
	output
}

/// The language the app names on the element around the whole page, which is
/// then the page's: the title is in it too.
fn page_language(node: &VNode) -> Option<&str> {
	match node {
		VNode::Element(element) => {
			let named = element
				.attrs
				.iter()
				.find(|(name, _)| name == "lang")
				.and_then(|(_, tag)| tag.as_deref());

			named.or_else(|| match element.children.as_slice() {
				[only] => page_language(only),
				_ => None,
			})
		}

		VNode::Fragment(nodes) => match nodes.as_slice() {
			[only] => page_language(only),
			_ => None,
		},
		VNode::Text(_) | VNode::RawHtml(_) | VNode::Island(_) => None,
	}
}

/// Returns `true` when `trimmed` is valid JSON that can be embedded directly
/// as a raw JSON value inside the hydration payload map without ambiguity.
///
/// JSON strings (starting with `"`), as well as non-JSON text, remain
/// string-encoded so `parse_hydration_payload` can cleanly distinguish a
/// quoted JSON string entry (e.g. `"\"server-seeded\""`) from a legacy
/// double-encoded object/array string (`"{\"a\":1}"`).
fn is_embeddable_raw_json(trimmed: &str) -> bool {
	let Some(&first) = trimmed.as_bytes().first() else {
		return false;
	};

	if first == b'"' {
		return false;
	}

	serde_json::from_str::<serde::de::IgnoredAny>(trimmed).is_ok()
}

/// Serializes the SSR hydration payload map in deterministic key order,
/// embedding valid non-string JSON entries directly as raw JSON to avoid
/// double-encoding and `\"` quote bloat.
fn serialize_hydration_payload(ordered: &BTreeMap<u64, String>) -> String {
	let capacity = ordered.values().map(String::len).sum::<usize>() + ordered.len() * 8 + 2;
	let mut out = String::with_capacity(capacity);
	out.push('{');

	for (idx, (id, value)) in ordered.iter().enumerate() {
		if idx > 0 {
			out.push(',');
		}

		let _ = write!(out, "\"{id}\":");
		let trimmed = value.trim();

		if is_embeddable_raw_json(trimmed) {
			out.push_str(trimmed);
		} else if let Ok(encoded) = serde_json::to_string(value) {
			out.push_str(&encoded);
		} else {
			out.push_str("\"\"");
		}
	}

	out.push('}');
	out
}

fn assemble_document(
	options: &SsrOptions,
	meta: &MetaContext,
	shared: &MemorySharedContext,
	node: &HtmlNode,
	settled: bool,
) -> SsrOutput {
	let mut stylesheets = Vec::new();
	let mut scan = TreeScan::default();
	let vnode = compile_html_with_options(
		node,
		&mut stylesheets,
		&mut scan,
		options.shell.static_tailwind,
	);

	let mut body_html = String::new();
	write_vnode_html(&mut body_html, &vnode);

	let payload_map = shared.take_all_data();
	let hydration_entries = payload_map.len();

	let mut html = String::with_capacity(body_html.len() + 512);
	html.push_str("<!DOCTYPE html><html lang=\"");
	write_escaped_attr(
		&mut html,
		page_language(&vnode).unwrap_or(&options.shell.lang),
	);
	html.push('"');

	for (name, value) in meta.html_attrs() {
		if name == "lang" {
			continue;
		}

		html.push(' ');
		html.push_str(&name);
		html.push_str("=\"");
		write_escaped_attr(&mut html, &value);
		html.push('"');
	}

	html.push_str("><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">");
	options.shell.theme_head().write_html(&mut html);
	meta.write_head_tags(&mut html);

	if !stylesheets.is_empty() {
		html.push_str("<style data-lk-styles");

		if let Some(nonce) = &options.shell.csp_nonce {
			html.push_str(" nonce=\"");
			write_escaped_attr(&mut html, nonce);
			html.push('"');
		}

		html.push('>');

		for sheet in stylesheets {
			html.push_str(&sheet);
		}

		html.push_str("</style>");
	}

	options.shell.hydration_scripts().write_html(&mut html);
	html.push_str("</head><body");

	if let Some(body_class) = meta.body_class() {
		html.push_str(" class=\"");
		write_escaped_attr(&mut html, &body_class);
		html.push('"');
	}

	html.push('>');
	html.push_str(&body_html);

	if !payload_map.is_empty() {
		// Serialize with deterministic BTreeMap key order for snapshot stability.
		let ordered: BTreeMap<u64, String> = payload_map.into_iter().collect();
		let json = serialize_hydration_payload(&ordered);
		let safe_json = escape_json_for_script(&json);
		html.push_str("<script id=\"");
		html.push_str(HYDRATION_SCRIPT_ID);
		html.push_str("\" type=\"application/json\"");

		if let Some(nonce) = &options.shell.csp_nonce {
			html.push_str(" nonce=\"");

			write_escaped_attr(&mut html, nonce);
			html.push('"');
		}

		html.push('>');
		html.push_str(&safe_json);
		html.push_str("</script>");
	}

	html.push_str("</body></html>");

	SsrOutput {
		html,
		settled,
		hydration_entries,
	}
}

#[cfg(test)]
mod tests {
	use leptoskit_native::components::Button;
	use leptoskit_native::components::Text;
	use leptoskit_native::components::View;
	use leptoskit_yoga::Dimension;

	use super::*;
	use crate::dom::parse_hydration_payload;
	use crate::html::div;

	fn extract_hydration_script(html: &str) -> &str {
		let marker = format!("id=\"{HYDRATION_SCRIPT_ID}\" type=\"application/json\">");
		let start = html.find(&marker).expect("hydration script tag") + marker.len();
		let end = html[start..].find("</script>").expect("closing script") + start;
		&html[start..end]
	}

	#[test]
	fn ssr_hydration_payload_embeds_raw_json_without_double_encoding_and_roundtrips() {
		let output = render_document_sync(
			&SsrOptions::default(),
			|| {},
			|| {
				let shared = Owner::current_shared_context().expect("ssr shared context");
				let id0 = shared.next_id();
				shared.write_data(
					id0,
					r#"{"data":{"user":"Ada","tags":["rust","wasm"]},"updated_at":1700000000}"#
						.to_owned(),
				);
				let id1 = shared.next_id();
				shared.write_data(id1, r#"[1,true,null,"</script>"]"#.to_owned());
				let id2 = shared.next_id();
				shared.write_data(id2, "42".to_owned());
				let id3 = shared.next_id();
				shared.write_data(id3, r#""server-seeded""#.to_owned());
				let id4 = shared.next_id();
				shared.write_data(id4, "plain non-json text".to_owned());
				div().text("ok").into()
			},
		);

		assert_eq!(output.hydration_entries, 5);
		let script_body = extract_hydration_script(&output.html);

		// Raw JSON objects/arrays/numbers appear directly without double-quoted `\"` bloat.
		assert!(
			script_body.contains(
				r#""0":{"data":{"user":"Ada","tags":["rust","wasm"]},"updated_at":1700000000}"#
			),
			"expected raw JSON object without double-encoding: {script_body}"
		);
		assert!(
			!script_body.contains(r#"\"data\""#),
			"unexpected double-escaped JSON keys: {script_body}"
		);
		assert!(
			script_body.contains(r#""1":[1,true,null,"<\/script>"]"#),
			"expected raw JSON array with script breakout escaped: {script_body}"
		);
		assert!(
			script_body.contains(r#""2":42"#),
			"expected raw JSON number: {script_body}"
		);

		// Round-trips cleanly through the hydration payload decoder.
		let decoded = parse_hydration_payload(script_body);
		assert_eq!(decoded.len(), 5);

		let val0: serde_json::Value = serde_json::from_str(&decoded[&0]).unwrap();
		assert_eq!(val0["data"]["user"], "Ada");
		assert_eq!(val0["data"]["tags"][1], "wasm");
		assert_eq!(val0["updated_at"], 1_700_000_000);

		let val1: serde_json::Value = serde_json::from_str(&decoded[&1]).unwrap();
		assert_eq!(val1[0], 1);
		assert_eq!(val1[1], serde_json::Value::Bool(true));
		assert_eq!(val1[2], serde_json::Value::Null);
		assert_eq!(val1[3], "</script>");

		assert_eq!(serde_json::from_str::<u64>(&decoded[&2]).unwrap(), 42);
		assert_eq!(
			serde_json::from_str::<String>(&decoded[&3]).unwrap(),
			"server-seeded"
		);
		assert_eq!(decoded[&4], "plain non-json text");
	}

	#[test]
	fn multiple_native_subtrees_in_one_ssr_document_deduplicate_base_defaults() {
		let output = render_document_sync(
			&SsrOptions::default(),
			|| {},
			|| {
				div()
					.child(HtmlNode::native(View().class("p-4").child(Text("Header"))))
					.child(HtmlNode::native(View().class("p-4").child(Text("Footer"))))
					.into()
			},
		);

		let reset = "appearance:none;margin:0;border:0 solid transparent;";
		assert_eq!(
			output.html.matches(reset).count(),
			1,
			"base defaults should be emitted once per document: {}",
			output.html
		);
		assert_eq!(
			output.html.matches("padding-top:1rem;").count(),
			1,
			"identical scoped rules should be deduplicated across native subtrees: {}",
			output.html
		);
		assert_eq!(
			output.html.matches("data-lk-root=\"").count(),
			4,
			"two selector occurrences in the single root rule plus two native root elements: {}",
			output.html
		);
	}

	#[test]
	fn ssr_static_tailwind_omits_inline_utility_rules_while_keeping_base_and_controls() {
		let app = || {
			HtmlNode::native(
				View()
					.class("p-4 rounded-xl")
					.with_style(|s| s.width = Dimension::Points(230.0))
					.child(Button("Save")),
			)
		};

		let with_inline = render_document_sync(
			&SsrOptions::new(ShellOptions::new("demo").static_tailwind(false)),
			|| {},
			app,
		);
		assert!(
			with_inline.html.contains("padding-top:1rem;"),
			"inline Tailwind utility CSS expected when static_tailwind is false: {}",
			with_inline.html
		);
		assert!(with_inline.html.contains("width:230px;"));

		let with_static = render_document_sync(
			&SsrOptions::new(ShellOptions::new("demo").static_tailwind(true)),
			|| {},
			app,
		);
		assert!(
			with_static
				.html
				.contains(r#"<link rel="stylesheet" href="/pkg/leptoskit-tailwind.css">"#),
			"{}",
			with_static.html
		);
		assert!(
			!with_static.html.contains("padding-top:1rem;"),
			"inline Tailwind utility CSS should be omitted when static_tailwind is true: {}",
			with_static.html
		);
		assert!(
			with_static.html.contains("width:230px;"),
			"typed base styles must remain in <style data-lk-styles>: {}",
			with_static.html
		);
		assert!(
			with_static.html.contains("filter:opacity(0.7);"),
			"control rules must remain in <style data-lk-styles>: {}",
			with_static.html
		);
	}
}
