//! Renders an email [`Node`] tree into cross-client HTML.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::escape::escape_attr;
use crate::escape::escape_html;
use crate::escape::sanitize_style_block;
use crate::node::Element;
use crate::node::ElementKind;
use crate::node::Node;
use crate::style::StyleMap;
use crate::style::format_number;
use crate::style::parse_length_px;
use crate::style::parse_padding;
use crate::style::px_to_pt;
use crate::tailwind::CompiledClasses;
use crate::tailwind::MediaRule;
use crate::tailwind::compile_classes;

/// XHTML 1.0 Transitional DOCTYPE used by React Email for maximum email client
/// compatibility.
pub const DOCTYPE: &str = r#"<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Transitional//EN" "http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd">"#;

const BASE_RESET_CSS: &str = concat!(
	"body,table,td,a{-webkit-text-size-adjust:100%;-ms-text-size-adjust:100%;}",
	"table,td{mso-table-lspace:0pt;mso-table-rspace:0pt;}",
	"img{-ms-interpolation-mode:bicubic;border:0;height:auto;line-height:100%;outline:none;\
	 text-decoration:none;}",
	"table{border-collapse:collapse;}",
	"body{height:100% !important;margin:0 !important;padding:0 !important;width:100% !important;}",
	"a[x-apple-data-detectors]{color:inherit !important;text-decoration:none \
	 !important;font-size:inherit !important;font-family:inherit !important;font-weight:inherit \
	 !important;line-height:inherit !important;}",
	"u+#body a{color:inherit;text-decoration:none;font-size:inherit;font-family:inherit;\
	 font-weight:inherit;line-height:inherit;}",
	"@media only screen and (max-width: 600px){",
	".lk-stack{display:block !important;width:100% !important;max-width:100% \
	 !important;box-sizing:border-box !important;}",
	".lk-full{width:100% !important;max-width:100% !important;}",
	".lk-hide-mobile{display:none !important;max-height:0 !important;overflow:hidden !important;}",
	"}"
);

const OUTLOOK_DPI_XML: &str = "<!--[if gte mso \
                               9]><xml><o:OfficeDocumentSettings><o:AllowPNG/><o:\
                               PixelsPerInch>96</o:PixelsPerInch></o:OfficeDocumentSettings></\
                               xml><![endif]-->";

const MAX_MSO_FONT_WIDTH: f64 = 5.0;

/// Renders `root` into a compact, cross-client HTML email string.
#[must_use]
pub fn render_html(root: &Node) -> String {
	let rules = collect_media_rules(root);
	let mut out = String::with_capacity(4096);
	let starts_with_html = matches!(root, Node::Element(el) if el.tag == "html");

	if starts_with_html {
		out.push_str(DOCTYPE);
	}

	write_node(root, &rules, &mut out);
	out
}

/// Renders `root` into an indented, human-readable HTML email string for
/// debugging and snapshot inspection.
#[must_use]
pub fn render_pretty(root: &Node) -> String {
	let compact = render_html(root);
	prettify_html(&compact)
}

fn collect_media_rules(node: &Node) -> Vec<MediaRule> {
	let mut rules = Vec::new();
	let mut seen = BTreeSet::new();
	walk_for_rules(node, &mut rules, &mut seen);
	rules
}

fn walk_for_rules(
	node: &Node,
	rules: &mut Vec<MediaRule>,
	seen: &mut BTreeSet<(Option<&'static str>, String)>,
) {
	match node {
		Node::Element(el) => {
			let compiled = compile_classes(&el.classes);
			for rule in compiled.rules {
				if seen.insert((rule.media, rule.selector.clone())) {
					rules.push(rule);
				}
			}
			for child in &el.children {
				walk_for_rules(child, rules, seen);
			}
		}
		Node::Fragment(children) => {
			for child in children {
				walk_for_rules(child, rules, seen);
			}
		}
		Node::Text(_) | Node::RawHtml(_) => {}
	}
}

fn format_collected_rules(rules: &[MediaRule]) -> String {
	let mut plain = String::new();
	let mut by_media: BTreeMap<&'static str, String> = BTreeMap::new();

	for rule in rules {
		let entry = format!("{}{{{}}}", rule.selector, rule.declarations);

		match rule.media {
			None => plain.push_str(&entry),
			Some(media) => by_media.entry(media).or_default().push_str(&entry),
		}
	}

	let mut out = String::from(BASE_RESET_CSS);
	out.push_str(&plain);

	for (media, body) in by_media {
		let _ = write!(out, "@media {media}{{{body}}}");
	}

	out
}

fn write_node(node: &Node, rules: &[MediaRule], out: &mut String) {
	match node {
		Node::Text(text) => out.push_str(&escape_html(text)),
		Node::RawHtml(raw) => out.push_str(raw),
		Node::Fragment(children) => {
			for child in children {
				write_node(child, rules, out);
			}
		}
		Node::Element(el) => write_element(el, rules, out),
	}
}

fn write_element(el: &Element, rules: &[MediaRule], out: &mut String) {
	match el.kind {
		ElementKind::Head => write_head(el, rules, out),
		ElementKind::Body => write_body(el, rules, out),
		ElementKind::Container => write_container(el, rules, out),
		ElementKind::Section => write_section(el, rules, out),
		ElementKind::Button => write_button(el, rules, out),
		ElementKind::Style => write_style_tag(el, out),
		ElementKind::Normal | ElementKind::Preview => write_normal_element(el, rules, out),
	}
}

fn merged_styles(el: &Element) -> (StyleMap, CompiledClasses) {
	let compiled = compile_classes(&el.classes);
	let mut styles = compiled.inline.clone();
	styles.extend_from(&el.styles);
	(styles, compiled)
}

fn write_head(el: &Element, rules: &[MediaRule], out: &mut String) {
	out.push_str("<head");
	write_attrs(&el.attrs, &[], &StyleMap::new(), out);
	out.push('>');
	out.push_str(r#"<meta http-equiv="Content-Type" content="text/html; charset=UTF-8" />"#);
	out.push_str(r#"<meta name="viewport" content="width=device-width, initial-scale=1.0" />"#);
	out.push_str(r#"<meta name="x-apple-disable-message-reformatting" />"#);
	out.push_str(
		r#"<meta name="format-detection" content="telephone=no, date=no, address=no, email=no" />"#,
	);
	out.push_str(r#"<meta name="color-scheme" content="light dark" />"#);

	out.push_str(r#"<meta name="supported-color-schemes" content="light dark" />"#);
	out.push_str(OUTLOOK_DPI_XML);
	let css = format_collected_rules(rules);
	let _ = write!(out, r#"<style type="text/css">{css}</style>"#);

	for child in &el.children {
		write_node(child, rules, out);
	}

	out.push_str("</head>");
}

fn write_style_tag(el: &Element, out: &mut String) {
	out.push_str("<style");
	write_attrs(&el.attrs, &[], &StyleMap::new(), out);
	out.push('>');

	for child in &el.children {
		if let Node::Text(css) | Node::RawHtml(css) = child {
			out.push_str(&sanitize_style_block(css));
		}
	}

	out.push_str("</style>");
}

fn write_body(el: &Element, rules: &[MediaRule], out: &mut String) {
	let (styles, compiled) = merged_styles(el);
	let mut body_style = StyleMap::new();

	if let Some(bg) = styles.get("background") {
		body_style.set("background", bg);
	}

	if let Some(bg) = styles.get("background-color") {
		body_style.set("background-color", bg);
	}

	body_style.set("margin", "0");
	body_style.set("padding", "0");

	let mut td_classes = compiled.kept_classes.clone();
	td_classes.extend(compiled.td_classes.clone());

	let dir = el.get_attr("dir").unwrap_or("ltr");
	let lang = el.get_attr("lang").unwrap_or("en");

	out.push_str("<body");
	let mut body_attrs = el.attrs.clone();

	if el.get_attr("id").is_none() {
		body_attrs.push(("id".to_owned(), "body".to_owned()));
	}

	write_attrs(&body_attrs, &compiled.kept_classes, &body_style, out);
	out.push('>');

	// Yahoo/AOL strip styles from `<body>`, so mirror them onto an inner
	// presentation cell.
	out.push_str(
		r#"<table border="0" width="100%" cellpadding="0" cellspacing="0" role="presentation" align="center"><tbody><tr><td"#,
	);
	let td_attrs = vec![
		("dir".to_owned(), dir.to_owned()),
		("lang".to_owned(), lang.to_owned()),
	];
	write_attrs(&td_attrs, &td_classes, &styles, out);
	out.push('>');

	for child in &el.children {
		write_node(child, rules, out);
	}

	out.push_str("</td></tr></tbody></table></body>");
}

fn write_container(el: &Element, rules: &[MediaRule], out: &mut String) {
	let (mut styles, compiled) = merged_styles(el);
	styles.set_default("max-width", "600px");
	styles.set_default("margin-left", "auto");
	styles.set_default("margin-right", "auto");
	let (mut table_style, td_style) = styles.split_padding();

	if table_style.contains("border-radius") {
		table_style.set_default("border-collapse", "separate");
		table_style.set_default("border-spacing", "0");
	}

	let mso_width = table_style
		.get("max-width")
		.and_then(parse_length_px)
		.map(|px| px.round() as u32);

	if let Some(width) = mso_width {
		let _ = write!(
			out,
			r#"<!--[if mso]><table role="presentation" align="center" border="0" cellpadding="0" cellspacing="0" width="{width}"><tr><td><![endif]-->"#
		);
	}

	out.push_str("<table");
	write_attrs(&el.attrs, &compiled.kept_classes, &table_style, out);
	out.push_str(r#"><tbody><tr style="width:100%"><td"#);
	write_attrs(&[], &compiled.td_classes, &td_style, out);
	out.push('>');

	for child in &el.children {
		write_node(child, rules, out);
	}

	out.push_str("</td></tr></tbody></table>");

	if mso_width.is_some() {
		out.push_str("<!--[if mso]></td></tr></table><![endif]-->");
	}
}

fn write_section(el: &Element, rules: &[MediaRule], out: &mut String) {
	let (styles, compiled) = merged_styles(el);
	let (mut table_style, td_style) = styles.split_padding();

	if table_style.contains("border-radius") {
		table_style.set_default("border-collapse", "separate");
		table_style.set_default("border-spacing", "0");
	}

	out.push_str("<table");
	write_attrs(&el.attrs, &compiled.kept_classes, &table_style, out);
	out.push_str("><tbody><tr><td");
	write_attrs(&[], &compiled.td_classes, &td_style, out);
	out.push('>');

	for child in &el.children {
		write_node(child, rules, out);
	}

	out.push_str("</td></tr></tbody></table>");
}

fn write_button(el: &Element, rules: &[MediaRule], out: &mut String) {
	let (user_styles, compiled) = merged_styles(el);
	let padding = parse_padding(&user_styles);
	let pt = padding.top.unwrap_or(0.0);
	let pr = padding.right.unwrap_or(0.0);
	let pb = padding.bottom.unwrap_or(0.0);
	let pl = padding.left.unwrap_or(0.0);

	let mut anchor_style = StyleMap::new();
	anchor_style.set("line-height", "100%");
	anchor_style.set("text-decoration", "none");
	anchor_style.set("display", "inline-block");
	anchor_style.set("max-width", "100%");
	anchor_style.set("mso-padding-alt", "0px");
	anchor_style.extend_from(&user_styles);

	let text_raise = px_to_pt(pt + pb);
	let pb_raise = px_to_pt(pb);
	let (left_font_width, left_spaces) = compute_mso_spacing(pl);
	let (right_font_width, right_spaces) = compute_mso_spacing(pr);

	let mut all_classes = compiled.kept_classes;
	all_classes.extend(compiled.td_classes);

	out.push_str("<a");
	write_attrs(&el.attrs, &all_classes, &anchor_style, out);
	out.push('>');

	let _ = write!(
		out,
		r#"<span><!--[if mso]><i style="mso-font-width:{}%;mso-text-raise:{}px" hidden>{}</i><![endif]--></span>"#,
		format_number(left_font_width * 100.0),
		format_number(text_raise),
		"&#8202;".repeat(left_spaces),
	);

	let _ = write!(
		out,
		r#"<span style="max-width:100%;display:inline-block;line-height:120%;mso-padding-alt:0px;mso-text-raise:{}px">"#,
		format_number(pb_raise),
	);

	for child in &el.children {
		write_node(child, rules, out);
	}

	out.push_str("</span>");

	let _ = write!(
		out,
		r#"<span><!--[if mso]><i style="mso-font-width:{}%" hidden>{}&#8203;</i><![endif]--></span>"#,
		format_number(right_font_width * 100.0),
		"&#8202;".repeat(right_spaces),
	);
	out.push_str("</a>");
}

/// Computes `(mso_font_width, hair_space_count)` matching React Email's
/// Outlook Word-engine padding algorithm (`mso-font-width` stays `<= 500%`).
fn compute_mso_spacing(expected_px: f64) -> (f64, usize) {
	if expected_px <= 0.0 {
		return (0.0, 0);
	}

	let mut spaces: usize = 1;

	loop {
		let width = expected_px / (spaces as f64) / 2.0;

		if width <= MAX_MSO_FONT_WIDTH {
			return (width, spaces);
		}

		spaces += 1;
	}
}

fn write_normal_element(el: &Element, rules: &[MediaRule], out: &mut String) {
	let (mut styles, compiled) = merged_styles(el);

	let is_row = el.get_attr("data-lk-row").is_some();
	let is_text = el.get_attr("data-lk-text").is_some();
	let is_link = el.get_attr("data-lk-link").is_some();

	if is_text {
		styles.set_default("font-size", "14px");
		styles.set_default("line-height", "24px");

		if !styles.contains("margin") {
			styles.set_default("margin-top", "16px");
			styles.set_default("margin-bottom", "16px");
		}
	}

	if is_link {
		styles.set_default("color", "#067df7");
		styles.set_default("text-decoration", "underline");
	}

	let attrs: Vec<(String, String)> = el
		.attrs
		.iter()
		.filter(|(key, _)| key != "data-lk-row" && key != "data-lk-text" && key != "data-lk-link")
		.cloned()
		.collect();

	let mut all_classes = compiled.kept_classes;
	all_classes.extend(compiled.td_classes);

	out.push('<');
	out.push_str(&el.tag);
	write_attrs(&attrs, &all_classes, &styles, out);

	if el.void {
		out.push_str(" />");

		return;
	}

	out.push('>');

	if is_row {
		out.push_str(r#"<tbody style="width:100%"><tr style="width:100%">"#);

		for child in &el.children {
			write_node(child, rules, out);
		}

		out.push_str("</tr></tbody>");
	} else {
		for child in &el.children {
			write_node(child, rules, out);
		}
	}

	let _ = write!(out, "</{}>", el.tag);
}

fn write_attrs(
	attrs: &[(String, String)],
	classes: &[String],
	styles: &StyleMap,
	out: &mut String,
) {
	for (name, value) in attrs {
		let _ = write!(out, r#" {name}="{}""#, escape_attr(value));
	}

	if !classes.is_empty() {
		let joined = classes.join(" ");
		let _ = write!(out, r#" class="{}""#, escape_attr(&joined));
	}

	if !styles.is_empty() {
		let css = styles.to_css();
		let _ = write!(out, r#" style="{}""#, escape_attr(&css));
	}
}

fn prettify_html(html: &str) -> String {
	let mut out = String::with_capacity(html.len() + 256);
	let mut depth: usize = 0;
	let mut chars = html.chars().peekable();

	while let Some(ch) = chars.next() {
		if ch == '<' {
			let mut tag = String::from("<");

			for inner in chars.by_ref() {
				tag.push(inner);

				if inner == '>' {
					break;
				}
			}

			let is_closing = tag.starts_with("</");
			let is_self_closing =
				tag.ends_with("/>") || tag.starts_with("<!") || tag.starts_with("<?");
			let is_inline = is_inline_tag(&tag);

			if is_closing && !is_inline {
				depth = depth.saturating_sub(1);
				push_indent(&mut out, depth);
				out.push_str(&tag);
			} else if !is_inline {
				push_indent(&mut out, depth);
				out.push_str(&tag);

				if !is_self_closing {
					depth += 1;
				}
			} else {
				out.push_str(&tag);
			}
		} else {
			out.push(ch);
		}
	}

	out.trim().to_owned()
}

fn push_indent(out: &mut String, depth: usize) {
	if !out.is_empty() && !out.ends_with('\n') {
		out.push('\n');
	}

	for _ in 0..depth {
		out.push_str("  ");
	}
}

fn is_inline_tag(tag: &str) -> bool {
	let trimmed = tag
		.trim_start_matches("</")
		.trim_start_matches('<')
		.split(|c: char| c.is_whitespace() || c == '>' || c == '/')
		.next()
		.unwrap_or("");
	matches!(
		trimmed,
		"span" | "strong" | "em" | "code" | "a" | "br" | "del" | "i"
	)
}
