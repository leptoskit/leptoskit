//! Convert droidsim's view tree to the XML consumed by Android snapshot selectors.

use std::fmt::Write as _;

use serde::Deserialize;

use super::Error;

/// Minimum visible strip (in pixels) along an axis for a partially clipped view
/// inside a scroll viewport to stay tappable on screen.
const MIN_VISIBLE_SLIVER: i64 = 12;

#[derive(Deserialize)]
struct Dump {
	#[serde(default)]
	display: Option<Display>,
	windows: Vec<Window>,
}

#[derive(Clone, Copy, Deserialize)]
struct Display {
	width: i64,
	height: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Window {
	#[serde(default)]
	focused: bool,
	#[serde(default)]
	has_window_focus: bool,
	root: View,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(
	clippy::struct_excessive_bools,
	reason = "dump-views supplies independent Android view flags"
)]
struct View {
	class: String,
	resource_id: Option<String>,
	id: Option<String>,
	text: Option<String>,
	#[serde(rename = "desc", alias = "contentDescription")]
	content_description: Option<String>,
	#[serde(default)]
	hint: Option<String>,
	bounds: [i64; 4],
	shown: bool,
	visibility: String,
	enabled: bool,
	clickable: bool,
	#[serde(default)]
	long_clickable: bool,
	#[serde(default)]
	checkable: bool,
	#[serde(default)]
	checked: bool,
	#[serde(default)]
	selected: bool,
	#[serde(default)]
	scrollable: bool,
	focused: bool,
	focusable: bool,
	#[serde(default)]
	progress: Option<i64>,
	#[serde(default)]
	max: Option<i64>,
	#[serde(default)]
	children: Vec<View>,
}

#[derive(Clone, Copy)]
struct Viewport {
	screen: Option<Display>,
	clip: Option<[i64; 4]>,
}

fn escaped(value: &str) -> String {
	value
		.replace('&', "&amp;")
		.replace('<', "&lt;")
		.replace('"', "&quot;")
		.replace('\n', "&#10;")
		.replace('\r', "&#13;")
		.replace('\t', "&#9;")
}

fn class_tail(class_name: &str) -> &str {
	let segment = class_name.rsplit('.').next().unwrap_or(class_name);
	segment.rsplit('$').next().unwrap_or(segment)
}

fn is_list_view(class_name: &str) -> bool {
	matches!(
		class_tail(class_name),
		"ListView" | "DropDownListView" | "ExpandableListView"
	)
}

fn is_scroll_container(class_name: &str) -> bool {
	matches!(
		class_tail(class_name),
		"ScrollView"
			| "HorizontalScrollView"
			| "NestedScrollView"
			| "NativeScrollView"
			| "RecyclerView"
			| "ListView"
			| "DropDownListView"
			| "GridView"
	)
}

fn is_clipping_scroll_viewport(class_name: &str) -> bool {
	matches!(
		class_tail(class_name),
		"ScrollView"
			| "HorizontalScrollView"
			| "NestedScrollView"
			| "NativeScrollView"
			| "RecyclerView"
	)
}

fn intersect(a: [i64; 4], b: [i64; 4]) -> Option<[i64; 4]> {
	let left = a[0].max(b[0]);
	let top = a[1].max(b[1]);
	let right = a[2].min(b[2]);
	let bottom = a[3].min(b[3]);

	if right > left && bottom > top {
		Some([left, top, right, bottom])
	} else {
		None
	}
}

fn shift_hidden_axis(
	start: i64,
	end: i64,
	clip_start: i64,
	clip_end: i64,
	screen_extent: i64,
	check_sliver: bool,
) -> (i64, i64) {
	let before_clip = (end <= clip_start && end > 0)
		|| (check_sliver && start < clip_start && end - clip_start < MIN_VISIBLE_SLIVER);

	if before_clip {
		return (start - end, 0);
	}

	let after_clip = (start >= clip_end && start < screen_extent)
		|| (check_sliver && end > clip_end && clip_end - start < MIN_VISIBLE_SLIVER);

	if after_clip {
		let shift = screen_extent - start;
		return (screen_extent, end + shift);
	}

	(start, end)
}

/// Clips bounds inside a scroll viewport so partially visible fields target
/// their visible strip (above bottom bars), while items hidden behind a bar are
/// shifted past the screen edge so they stay in `source` and trigger scroll
/// hints rather than bogus on-screen refs.
fn adjust_bounds(bounds: [i64; 4], viewport: Viewport) -> [i64; 4] {
	let Some(clip) = viewport.clip else {
		return bounds;
	};

	if bounds[2] <= bounds[0] || bounds[3] <= bounds[1] {
		return bounds;
	}

	if let Some(visible) = intersect(bounds, clip)
		&& visible_enough(visible, bounds)
	{
		return visible;
	}

	let Some(screen) = viewport.screen else {
		return bounds;
	};

	let (top, bottom) =
		shift_hidden_axis(bounds[1], bounds[3], clip[1], clip[3], screen.height, true);
	let (left, right) =
		shift_hidden_axis(bounds[0], bounds[2], clip[0], clip[2], screen.width, false);

	[left, top, right, bottom]
}

fn visible_enough(visible: [i64; 4], original: [i64; 4]) -> bool {
	let visible_w = visible[2] - visible[0];
	let visible_h = visible[3] - visible[1];
	let wide_enough = visible_w >= MIN_VISIBLE_SLIVER || visible_w == original[2] - original[0];
	let tall_enough = visible_h >= MIN_VISIBLE_SLIVER || visible_h == original[3] - original[1];

	wide_enough && tall_enough
}

fn next_viewport(class_name: &str, bounds: [i64; 4], viewport: Viewport) -> Viewport {
	let clip = if is_clipping_scroll_viewport(class_name)
		&& bounds[2] > bounds[0]
		&& bounds[3] > bounds[1]
	{
		viewport
			.clip
			.map_or(Some(bounds), |existing| intersect(existing, bounds))
	} else {
		viewport.clip
	};

	Viewport {
		screen: viewport.screen,
		clip,
	}
}

fn write_bool_flags(view: &View, scrollable: bool, xml: &mut String) {
	let flags = [
		(view.long_clickable, r#" long-clickable="true""#),
		(view.checkable, r#" checkable="true""#),
		(view.checked, r#" checked="true""#),
		(view.selected, r#" selected="true""#),
		(scrollable, r#" scrollable="true""#),
	];

	for (active, attr) in flags {
		if active {
			xml.push_str(attr);
		}
	}
}

fn write_node_open(view: &View, bounds: [i64; 4], clickable: bool, xml: &mut String) {
	let [left, top, right, bottom] = bounds;
	let resource_id = view
		.resource_id
		.as_deref()
		.or(view.id.as_deref())
		.unwrap_or_default();

	write!(
		xml,
		r#"<node class="{}" resource-id="{}" text="{}" content-desc="{}" bounds="[{left},{top}][{right},{bottom}]" enabled="{}" clickable="{clickable}" focused="{}" focusable="{}""#,
		escaped(&view.class),
		escaped(resource_id),
		escaped(view.text.as_deref().unwrap_or_default()),
		escaped(view.content_description.as_deref().unwrap_or_default()),
		view.enabled,
		view.focused,
		view.focusable,
	)
	.expect("writing a String");

	if let Some(hint) = &view.hint {
		write!(xml, r#" hint="{}""#, escaped(hint)).expect("writing a String");
	}

	write_bool_flags(
		view,
		view.scrollable || is_scroll_container(&view.class),
		xml,
	);

	if let (Some(progress), Some(max)) = (view.progress, view.max)
		&& max > 0
	{
		write!(xml, r#" range="0,{max},{progress}""#).expect("writing a String");
	}

	xml.push('>');
}

/// Emits one visible droidsim view and its clipped descendants as XML.
fn append(view: View, viewport: Viewport, list_item: bool, xml: &mut String) {
	if !view.shown || view.visibility != "VISIBLE" {
		return;
	}

	let bounds = adjust_bounds(view.bounds, viewport);
	let list_view = is_list_view(&view.class);
	let has_visible_children = view
		.children
		.iter()
		.any(|child| child.shown && child.visibility == "VISIBLE");
	let clickable = !(list_view && has_visible_children) && (view.clickable || list_item);

	write_node_open(&view, bounds, clickable, xml);

	let child_viewport = next_viewport(&view.class, bounds, viewport);

	for child in view.children {
		append(child, child_viewport, list_view, xml);
	}

	xml.push_str("</node>");
}

/// Keep physical pixel bounds and discard hidden subtrees before assigning refs.
pub(super) fn hierarchy(json: &str) -> Result<String, Error> {
	let dump: Dump = serde_json::from_str(json)?;
	let mut xml = String::new();

	if let Some(display) = dump.display
		&& display.width > 0
		&& display.height > 0
	{
		write!(
			xml,
			r#"<hierarchy width="{}" height="{}">"#,
			display.width, display.height
		)
		.expect("writing a String");
	} else {
		xml.push_str("<hierarchy>");
	}

	let viewport = Viewport {
		screen: dump
			.display
			.filter(|display| display.width > 0 && display.height > 0),
		clip: None,
	};

	let has_focused = dump.windows.len() > 1
		&& dump
			.windows
			.iter()
			.any(|window| window.focused || window.has_window_focus);

	for window in dump.windows {
		if has_focused && !window.focused && !window.has_window_focus {
			continue;
		}

		append(window.root, viewport, false, &mut xml);
	}

	xml.push_str("</hierarchy>");
	Ok(xml)
}
