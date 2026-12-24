//! Pixel-based Tailwind CSS compiler for email clients.
//!
//! Static utility classes are compiled directly into inline CSS declarations
//! using pixel values (`1` spacing unit = `4px`, `1rem` = `16px`) because
//! desktop Outlook and several mobile mail apps ignore or mis-scale `rem`.
//!
//! Conditional variants (`dark:`, `sm:`, `md:`, `max-sm:`, `hover:`) produce
//! sanitized class names and matching `@media` / pseudo-class rules injected
//! into `<head>` with `!important` so capable clients apply them cleanly.

use std::fmt::Write as _;

use crate::style::StyleMap;
use crate::style::format_number;

/// A conditional stylesheet rule generated from a Tailwind variant (`dark:`,
/// `sm:`, `md:`, `max-sm:`, `hover:`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaRule {
	/// The `@media (...)` condition, or `None` for plain selector rules such
	/// as `:hover`.
	pub media: Option<&'static str>,
	/// The CSS selector (e.g. `.lk-tw-dark-bg-16111f` or
	/// `.lk-tw-hover-underline:hover`).
	pub selector: String,
	/// Declarations formatted with `!important`.
	pub declarations: String,
}

/// The compiled output of an element's `class` list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompiledClasses {
	/// Declarations to inline on the element's `style="..."` attribute.
	pub inline: StyleMap,
	/// Class names to keep on the element's `class="..."` attribute (both
	/// unknown/custom classes such as `lk-stack` and generated variant
	/// classes).
	pub kept_classes: Vec<String>,
	/// Generated variant classes whose rules only target `padding*` properties,
	/// so `Container` and `Section` can place them on the inner `<td>`.
	pub td_classes: Vec<String>,
	/// Media-query / pseudo-class rules to emit into `<head>`.
	pub rules: Vec<MediaRule>,
}

/// Compiles `classes` into inline declarations and optional `<head>` rules.
#[must_use]
pub fn compile_classes(classes: &[String]) -> CompiledClasses {
	let mut out = CompiledClasses::default();

	for raw in classes {
		if let Some((variant, utility)) = split_variant(raw) {
			let mut map = StyleMap::new();

			if resolve_utility(utility, &mut map) && !map.is_empty() {
				let class_name = generated_class_name(raw);
				let only_padding = map.iter().all(|(prop, _)| prop.starts_with("padding"));

				if only_padding {
					out.td_classes.push(class_name.clone());
				} else {
					out.kept_classes.push(class_name.clone());
				}

				let (media, suffix) = variant_rule(variant);
				out.rules.push(MediaRule {
					media,
					selector: format!(".{class_name}{suffix}"),
					declarations: map.to_important_css(),
				});
			} else {
				out.kept_classes.push(raw.clone());
			}
		} else if !resolve_utility(raw, &mut out.inline) {
			out.kept_classes.push(raw.clone());
		}
	}

	out
}

fn split_variant(token: &str) -> Option<(&str, &str)> {
	for prefix in ["dark:", "max-sm:", "sm:", "md:", "hover:"] {
		if let Some(rest) = token.strip_prefix(prefix) {
			return Some((&prefix[..prefix.len() - 1], rest));
		}
	}

	None
}

fn variant_rule(variant: &str) -> (Option<&'static str>, &'static str) {
	match variant {
		"dark" => (Some("(prefers-color-scheme: dark)"), ""),
		"max-sm" => (Some("only screen and (max-width: 600px)"), ""),
		"sm" => (Some("only screen and (min-width: 640px)"), ""),
		"md" => (Some("only screen and (min-width: 768px)"), ""),
		"hover" => (None, ":hover"),
		_ => (None, ""),
	}
}

fn generated_class_name(raw: &str) -> String {
	let mut out = String::from("tw-");

	for ch in raw.chars() {
		if ch.is_ascii_alphanumeric() {
			out.push(ch.to_ascii_lowercase());
		} else if ch == '-' {
			out.push('-');
		} else {
			let _ = write!(out, "_{:x}_", u32::from(ch));
		}
	}

	out
}

fn resolve_utility(token: &str, out: &mut StyleMap) -> bool {
	resolve_spacing(token, out)
		|| resolve_sizing(token, out)
		|| resolve_typography(token, out)
		|| resolve_colors(token, out)
		|| resolve_borders(token, out)
		|| resolve_layout(token, out)
}

fn resolve_spacing(token: &str, out: &mut StyleMap) -> bool {
	if token == "mx-auto" {
		out.set("margin-left", "auto");
		out.set("margin-right", "auto");

		return true;
	}

	if token == "my-auto" {
		out.set("margin-top", "auto");
		out.set("margin-bottom", "auto");

		return true;
	}

	if token == "m-auto" {
		out.set("margin", "auto");

		return true;
	}

	let (neg, body) = token
		.strip_prefix('-')
		.map_or((false, token), |rest| (true, rest));

	let Some((prefix, raw_val)) = body.split_once('-') else {
		return false;
	};
	let Some(val) = parse_spacing_value(raw_val, neg) else {
		return false;
	};

	match prefix {
		"p" => out.set("padding", val),
		"px" => {
			out.set("padding-left", val.clone());
			out.set("padding-right", val);
		}
		"py" => {
			out.set("padding-top", val.clone());
			out.set("padding-bottom", val);
		}
		"pt" => out.set("padding-top", val),
		"pr" => out.set("padding-right", val),
		"pb" => out.set("padding-bottom", val),
		"pl" => out.set("padding-left", val),
		"m" => out.set("margin", val),
		"mx" => {
			out.set("margin-left", val.clone());
			out.set("margin-right", val);
		}
		"my" => {
			out.set("margin-top", val.clone());
			out.set("margin-bottom", val);
		}
		"mt" => out.set("margin-top", val),
		"mr" => out.set("margin-right", val),
		"mb" => out.set("margin-bottom", val),
		"ml" => out.set("margin-left", val),
		_ => return false,
	}

	true
}

fn resolve_sizing(token: &str, out: &mut StyleMap) -> bool {
	if let Some(rest) = token.strip_prefix("max-w-") {
		if let Some(val) = parse_max_width(rest) {
			out.set("max-width", val);

			return true;
		}

		return false;
	}

	if let Some(rest) = token.strip_prefix("min-w-") {
		if let Some(val) = parse_size_value(rest) {
			out.set("min-width", val);

			return true;
		}

		return false;
	}

	if let Some(rest) = token.strip_prefix("max-h-") {
		if let Some(val) = parse_size_value(rest) {
			out.set("max-height", val);

			return true;
		}

		return false;
	}

	if let Some(rest) = token.strip_prefix("min-h-") {
		if let Some(val) = parse_size_value(rest) {
			out.set("min-height", val);

			return true;
		}

		return false;
	}

	if let Some(rest) = token.strip_prefix("w-") {
		if let Some(val) = parse_size_value(rest) {
			out.set("width", val);

			return true;
		}

		return false;
	}

	if let Some(rest) = token.strip_prefix("h-") {
		if let Some(val) = parse_size_value(rest) {
			out.set("height", val);

			return true;
		}

		return false;
	}

	false
}

fn resolve_typography(token: &str, out: &mut StyleMap) -> bool {
	if resolve_font_keyword(token, out)
		|| resolve_text_size(token, out)
		|| resolve_leading(token, out)
		|| resolve_tracking(token, out)
	{
		return true;
	}

	match token {
		"text-left" => out.set("text-align", "left"),
		"text-center" => out.set("text-align", "center"),
		"text-right" => out.set("text-align", "right"),
		"text-justify" => out.set("text-align", "justify"),
		"italic" => out.set("font-style", "italic"),
		"not-italic" => out.set("font-style", "normal"),
		"underline" => out.set("text-decoration", "underline"),
		"no-underline" => out.set("text-decoration", "none"),
		"line-through" => out.set("text-decoration", "line-through"),
		"uppercase" => out.set("text-transform", "uppercase"),
		"lowercase" => out.set("text-transform", "lowercase"),
		"capitalize" => out.set("text-transform", "capitalize"),
		"normal-case" => out.set("text-transform", "none"),
		"tabular-nums" => out.set("font-variant-numeric", "tabular-nums"),
		"antialiased" => {
			out.set("-webkit-font-smoothing", "antialiased");
			out.set("-moz-osx-font-smoothing", "grayscale");
		}
		"whitespace-nowrap" => out.set("white-space", "nowrap"),
		"whitespace-pre" => out.set("white-space", "pre"),
		"whitespace-pre-wrap" => out.set("white-space", "pre-wrap"),
		"break-all" => out.set("word-break", "break-all"),
		"break-words" => out.set("overflow-wrap", "break-word"),
		_ => return false,
	}

	true
}

fn resolve_font_keyword(token: &str, out: &mut StyleMap) -> bool {
	match token {
		"font-sans" => {
			out.set(
				"font-family",
				"-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,'Helvetica \
				 Neue',Arial,sans-serif",
			);
		}
		"font-serif" => {
			out.set(
				"font-family",
				"Georgia,Cambria,'Times New Roman',Times,serif",
			);
		}
		"font-mono" => {
			out.set(
				"font-family",
				"ui-monospace,SFMono-Regular,Menlo,Monaco,Consolas,'Liberation Mono','Courier \
				 New',monospace",
			);
		}
		"font-thin" => out.set("font-weight", "100"),
		"font-extralight" => out.set("font-weight", "200"),
		"font-light" => out.set("font-weight", "300"),
		"font-normal" => out.set("font-weight", "400"),
		"font-medium" => out.set("font-weight", "500"),
		"font-semibold" => out.set("font-weight", "600"),
		"font-bold" => out.set("font-weight", "700"),
		"font-extrabold" => out.set("font-weight", "800"),
		"font-black" => out.set("font-weight", "900"),
		_ => return false,
	}

	true
}

fn resolve_text_size(token: &str, out: &mut StyleMap) -> bool {
	let Some(rest) = token.strip_prefix("text-") else {
		return false;
	};

	if let Some(arb) = parse_arbitrary(rest) {
		if looks_like_length(arb) {
			out.set("font-size", arb.to_owned());

			return true;
		}

		return false;
	}

	let (size, line_height) = match rest {
		"xs" => ("12px", "16px"),
		"sm" => ("14px", "20px"),
		"base" => ("16px", "24px"),
		"lg" => ("18px", "28px"),
		"xl" => ("20px", "28px"),
		"2xl" => ("24px", "32px"),
		"3xl" => ("30px", "36px"),
		"4xl" => ("36px", "40px"),
		"5xl" => ("48px", "48px"),
		_ => return false,
	};

	out.set("font-size", size);
	out.set("line-height", line_height);
	true
}

fn resolve_leading(token: &str, out: &mut StyleMap) -> bool {
	let Some(rest) = token.strip_prefix("leading-") else {
		return false;
	};

	let value = match rest {
		"none" => "1".to_owned(),
		"tight" => "1.25".to_owned(),
		"snug" => "1.375".to_owned(),
		"normal" => "1.5".to_owned(),
		"relaxed" => "1.625".to_owned(),
		"loose" => "2".to_owned(),
		other => {
			if let Some(arb) = parse_arbitrary(other) {
				arb.to_owned()
			} else if let Some(px) = parse_spacing_value(other, false) {
				px
			} else {
				return false;
			}
		}
	};

	out.set("line-height", value);
	true
}

fn resolve_tracking(token: &str, out: &mut StyleMap) -> bool {
	let Some(rest) = token.strip_prefix("tracking-") else {
		return false;
	};

	let value = match rest {
		"tighter" => "-0.05em".to_owned(),
		"tight" => "-0.025em".to_owned(),
		"normal" => "0em".to_owned(),
		"wide" => "0.025em".to_owned(),
		"wider" => "0.05em".to_owned(),
		"widest" => "0.1em".to_owned(),
		other => {
			if let Some(arb) = parse_arbitrary(other) {
				arb.to_owned()
			} else {
				return false;
			}
		}
	};

	out.set("letter-spacing", value);
	true
}

fn resolve_colors(token: &str, out: &mut StyleMap) -> bool {
	if let Some(rest) = token.strip_prefix("bg-") {
		if let Some(color) = parse_color(rest) {
			out.set("background-color", color);

			return true;
		}

		return false;
	}

	if let Some(rest) = token.strip_prefix("text-") {
		if let Some(color) = parse_color(rest) {
			out.set("color", color);

			return true;
		}

		return false;
	}

	if let Some(rest) = token.strip_prefix("border-")
		&& let Some(color) = parse_color(rest)
	{
		out.set("border-color", color);

		return true;
	}
	// An underline's own colour, so a link's words and its line can
	// differ (`decoration-[#fb6a50] dark:decoration-[#ff8c70]`).
	if let Some(rest) = token.strip_prefix("decoration-")
		&& let Some(color) = parse_color(rest)
	{
		out.set("text-decoration-color", color);

		return true;
	}
	// How far under the baseline an underline sits.
	if let Some(rest) = token.strip_prefix("underline-offset-")
		&& let Some(length) = parse_arbitrary(rest).filter(|value| looks_like_length(value))
	{
		out.set("text-underline-offset", length.to_owned());

		return true;
	}
	// A hard or soft shadow, its parts joined by underscores
	// (`shadow-[4px_4px_0_#2a1a40]`); clients that draw none (Outlook)
	// leave the element as it is without it.
	if let Some(rest) = token.strip_prefix("shadow-")
		&& let Some(shadow) = parse_arbitrary(rest)
	{
		out.set("box-shadow", shadow.replace('_', " "));

		return true;
	}
	false
}

fn resolve_borders(token: &str, out: &mut StyleMap) -> bool {
	if resolve_rounded(token, out) {
		return true;
	}

	match token {
		"border" => {
			out.set("border-width", "1px");
			out.set("border-style", "solid");
		}
		"border-0" => out.set("border-width", "0px"),
		"border-2" => {
			out.set("border-width", "2px");
			out.set("border-style", "solid");
		}
		"border-4" => {
			out.set("border-width", "4px");
			out.set("border-style", "solid");
		}
		"border-t" => {
			out.set("border-top-width", "1px");
			out.set("border-top-style", "solid");
		}
		"border-b" => {
			out.set("border-bottom-width", "1px");
			out.set("border-bottom-style", "solid");
		}
		"border-l" => {
			out.set("border-left-width", "1px");
			out.set("border-left-style", "solid");
		}
		"border-r" => {
			out.set("border-right-width", "1px");
			out.set("border-right-style", "solid");
		}
		"border-solid" => out.set("border-style", "solid"),
		"border-dashed" => out.set("border-style", "dashed"),
		"border-dotted" => out.set("border-style", "dotted"),
		"border-none" => out.set("border-style", "none"),
		_ => return false,
	}

	true
}

fn resolve_rounded(token: &str, out: &mut StyleMap) -> bool {
	let value = match token {
		"rounded-none" => "0px".to_owned(),
		"rounded-sm" => "2px".to_owned(),
		"rounded" => "4px".to_owned(),
		"rounded-md" => "6px".to_owned(),
		"rounded-lg" => "8px".to_owned(),
		"rounded-xl" => "12px".to_owned(),
		"rounded-2xl" => "16px".to_owned(),
		"rounded-3xl" => "24px".to_owned(),
		"rounded-full" => "9999px".to_owned(),
		_ => {
			if let Some(rest) = token.strip_prefix("rounded-") {
				if let Some(arb) = parse_arbitrary(rest) {
					arb.to_owned()
				} else {
					return false;
				}
			} else {
				return false;
			}
		}
	};

	out.set("border-radius", value);
	true
}

fn resolve_layout(token: &str, out: &mut StyleMap) -> bool {
	match token {
		"block" => out.set("display", "block"),
		"inline" => out.set("display", "inline"),
		"inline-block" => out.set("display", "inline-block"),
		"table" => out.set("display", "table"),
		"hidden" => out.set("display", "none"),
		"align-top" => out.set("vertical-align", "top"),
		"align-middle" => out.set("vertical-align", "middle"),
		"align-bottom" => out.set("vertical-align", "bottom"),
		"overflow-hidden" => out.set("overflow", "hidden"),
		"box-border" => out.set("box-sizing", "border-box"),
		_ => return false,
	}

	true
}

fn parse_arbitrary(token: &str) -> Option<&str> {
	let inner = token.strip_prefix('[')?.strip_suffix(']')?;

	if inner.is_empty() { None } else { Some(inner) }
}

fn looks_like_length(value: &str) -> bool {
	value.starts_with(|ch: char| ch.is_ascii_digit() || ch == '.' || ch == '-')
}

fn parse_spacing_value(raw: &str, negative: bool) -> Option<String> {
	if let Some(arb) = parse_arbitrary(raw) {
		return Some(if negative {
			format!("-{arb}")
		} else {
			arb.to_owned()
		});
	}

	if raw == "px" {
		return Some(if negative { "-1px" } else { "1px" }.to_owned());
	}

	let units = raw.parse::<f64>().ok()?;
	let px = units * 4.0;
	let signed = if negative { -px } else { px };

	if signed == 0.0 {
		Some("0px".to_owned())
	} else {
		Some(format!("{}px", format_number(signed)))
	}
}

fn parse_size_value(raw: &str) -> Option<String> {
	match raw {
		"full" => Some("100%".to_owned()),
		"auto" => Some("auto".to_owned()),
		"screen" => Some("100vw".to_owned()),
		"none" => Some("none".to_owned()),
		"1/2" => Some("50%".to_owned()),
		"1/3" => Some("33.333333%".to_owned()),
		"2/3" => Some("66.666667%".to_owned()),
		"1/4" => Some("25%".to_owned()),
		"3/4" => Some("75%".to_owned()),
		_ => parse_spacing_value(raw, false),
	}
}

fn parse_max_width(raw: &str) -> Option<String> {
	match raw {
		"none" => Some("none".to_owned()),
		"xs" => Some("320px".to_owned()),
		"sm" => Some("384px".to_owned()),
		"md" => Some("448px".to_owned()),
		"lg" => Some("512px".to_owned()),
		"xl" => Some("576px".to_owned()),
		"2xl" => Some("672px".to_owned()),
		"full" => Some("100%".to_owned()),
		_ => parse_size_value(raw),
	}
}

fn parse_color(raw: &str) -> Option<String> {
	if let Some(arb) = parse_arbitrary(raw) {
		if arb.starts_with('#')
			|| arb.starts_with("rgb(")
			|| arb.starts_with("rgba(")
			|| arb.starts_with("hsl(")
		{
			return Some(arb.to_owned());
		}

		return None;
	}

	let hex = match raw {
		"transparent" => "transparent",
		"black" => "#000000",
		"white" => "#ffffff",
		"slate-50" => "#f8fafc",
		"slate-100" => "#f1f5f9",
		"slate-200" => "#e2e8f0",
		"slate-300" => "#cbd5e1",
		"slate-400" => "#94a3b8",
		"slate-500" => "#64748b",
		"slate-600" => "#475569",
		"slate-700" => "#334155",
		"slate-800" => "#1e293b",
		"slate-900" => "#0f172a",
		"slate-950" => "#020617",
		"gray-50" => "#f9fafb",
		"gray-100" => "#f3f4f6",
		"gray-200" => "#e5e7eb",
		"gray-300" => "#d1d5db",
		"gray-400" => "#9ca3af",
		"gray-500" => "#6b7280",
		"gray-600" => "#4b5563",
		"gray-700" => "#374151",
		"gray-800" => "#1f2937",
		"gray-900" => "#111827",
		"gray-950" => "#030712",
		"zinc-50" | "neutral-50" => "#fafafa",
		"zinc-100" => "#f4f4f5",
		"zinc-200" => "#e4e4e7",
		"zinc-300" => "#d4d4d8",
		"zinc-400" => "#a1a1aa",
		"zinc-500" => "#71717a",
		"zinc-600" => "#52525b",
		"zinc-700" => "#3f3f46",
		"zinc-800" => "#27272a",
		"zinc-900" => "#18181b",
		"zinc-950" => "#09090b",
		"neutral-100" => "#f5f5f5",
		"neutral-200" => "#e5e5e5",
		"neutral-300" => "#d4d4d4",
		"neutral-400" => "#a3a3a3",
		"neutral-500" => "#737373",
		"neutral-600" => "#525252",
		"neutral-700" => "#404040",
		"neutral-800" => "#262626",
		"neutral-900" => "#171717",
		"neutral-950" => "#0a0a0a",
		"stone-50" => "#fafaf9",
		"stone-100" => "#f5f5f4",
		"stone-200" => "#e7e5e4",
		"stone-500" => "#78716c",
		"stone-700" => "#44403c",
		"stone-900" => "#1c1917",
		"red-50" => "#fef2f2",
		"red-100" => "#fee2e2",
		"red-500" => "#ef4444",
		"red-600" => "#dc2626",
		"red-700" => "#b91c1c",
		"amber-50" => "#fffbeb",
		"amber-100" => "#fef3c7",
		"amber-500" => "#f59e0b",
		"amber-600" => "#d97706",
		"amber-700" => "#b45309",
		"emerald-50" => "#ecfdf5",
		"emerald-100" => "#d1fae5",
		"emerald-500" => "#10b981",
		"emerald-600" => "#059669",
		"emerald-700" => "#047857",
		"blue-50" => "#eff6ff",
		"blue-500" => "#3b82f6",
		"blue-600" => "#2563eb",
		"blue-700" => "#1d4ed8",
		"indigo-500" => "#6366f1",
		"indigo-600" => "#4f46e5",
		"rose-500" => "#f43f5e",
		"rose-600" => "#e11d48",
		_ => return None,
	};

	Some(hex.to_owned())
}
