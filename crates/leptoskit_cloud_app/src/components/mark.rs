//! The mark and the line icons, drawn as views and vectors (the admin's
//! `mark` and `icon`, with `--admin-` renamed to `--cloud-`).

use leptoskit::native::Paint;
use leptoskit::native::PathData;
use leptoskit::native::Stroke;
use leptoskit::native::VectorPath;
use leptoskit::native::ViewBox;
use leptoskit::prelude::*;

/// An icon, drawn as strokes in the current text colour. `path` is SVG path
/// data in a 24-unit box; `|` separates strokes. A part that doesn't parse is
/// left out, which the icon tests rule out for every constant here.
pub fn icon(path: &str) -> Element {
	icon_sized(path, "h-[18px] w-[18px]")
}

/// A 24px icon, alone on a mark: an empty page's.
pub fn icon_large(path: &str) -> Element {
	icon_sized(path, "h-6 w-6")
}

/// A small icon that sits inside a line of 13px to 15px text: a state's
/// check or cross, or a link's arrow. Drawn, like every icon here, so none
/// falls back to a system font's symbol.
pub fn glyph(path: &str) -> Element {
	icon_sized(path, "h-4 w-4")
}

fn icon_sized(path: &str, size: &str) -> Element {
	let mut vector = match ViewBox::new(0.0, 0.0, 24.0, 24.0) {
		Ok(view_box) => Vector(view_box),
		Err(_) => return View().class(size).class("shrink-0"),
	}
	.class(size)
	.class("shrink-0")
	.aria_hidden(true);

	for part in path.split('|') {
		if let (Ok(data), Ok(stroke)) = (
			PathData::parse(part),
			Stroke::new(Paint::CurrentColor, 1.75),
		) {
			vector = vector.path(VectorPath::new(data).stroke(stroke.round()));
		}
	}

	vector
}

/// Projects: four boxes.
pub const ICON_APPS: &str = "M4 4h6v6H4z|M14 4h6v6h-6z|M4 14h6v6H4z|M14 14h6v6h-6z";
/// Releases: a sheet with lines.
pub const ICON_RELEASES: &str = "M6 3h12v18H6z|M9 8h6|M9 12h6|M9 16h3";
/// To do: a tray.
pub const ICON_INBOX: &str = "M4 13l3-8h10l3 8|M4 13v6h16v-6|M4 13h5l1 2h4l1-2h5";
/// You: a person.
pub const ICON_ACCOUNT: &str = "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8z|M4 21c0-4 4-6 8-6s8 2 8 6";
/// Filter: a lens.
pub const ICON_SEARCH: &str = "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14z|M20 20l-4-4";
/// New: a plus.
pub const ICON_PLUS: &str = "M12 5v14|M5 12h14";
/// Switch: two arrows.
pub const ICON_SWITCH: &str = "M7 7h12l-3-3|M17 17H5l3 3";
/// Billing: a card.
pub const ICON_BILLING: &str = "M3 6h18v12H3z|M3 10h18|M7 15h4";
/// An organisation's settings: two people.
pub const ICON_PEOPLE: &str = "M9 11a3 3 0 1 0 0-6 3 3 0 0 0 0 6z|M3 20c0-3 3-5 6-5s6 2 6 5|M16 5a3 3 0 0 1 0 6|M18 15c2 1 3 3 3 5";
/// Operator: the controls of the cloud, three sliders.
pub const ICON_OPERATOR: &str = "M6 4v16|M12 4v16|M18 4v16|M4 15h4|M10 8h4|M16 13h4";
/// Good, done, chosen: a tick.
pub const ICON_CHECK: &str = "M5 12.5l4.5 4.5L19 7";
/// Bad, failed: a cross.
pub const ICON_CROSS: &str = "M6 6l12 12|M18 6L6 18";
/// Needs you: a mark of attention in a circle.
pub const ICON_ALERT: &str = "M12 3.5a8.5 8.5 0 1 0 0 17 8.5 8.5 0 0 0 0-17z|M12 8v5|M12 16.5v.01";
/// Waiting or quiet: a small ring.
pub const ICON_DOT: &str = "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z";
/// A link that stays in the console.
pub const ICON_ARROW: &str = "M5 12h14|M13 6l6 6-6 6";
/// A link that leaves it.
pub const ICON_EXTERNAL: &str = "M7 17L17 7|M9 7h8v8";
/// A jump further down the same page.
pub const ICON_ARROW_DOWN: &str = "M12 5v14|M6 13l6 6 6-6";
/// A jump further up the same page.
pub const ICON_ARROW_UP: &str = "M12 19V5|M6 11l6-6 6 6";
/// A link up, to the page this one belongs to.
pub const ICON_BACK: &str = "M19 12H5|M11 6l-6 6 6 6";
/// A disclosure's chevron, pointing down while what it shows is folded.
pub const ICON_CHEVRON_DOWN: &str = "M6 9l6 6 6-6";

/// The same chevron pointing up, once it's open.
pub const ICON_CHEVRON_UP: &str = "M6 15l6-6 6 6";

/// A note in the margin: a pencil.
pub const ICON_NOTE: &str = "M4 20l1-5L16 4l4 4L9 19z|M14 6l4 4";

/// Every icon, for the test that checks each one parses.
#[cfg(test)]
const ICONS: &[&str] = &[
	ICON_APPS,
	ICON_RELEASES,
	ICON_INBOX,
	ICON_ACCOUNT,
	ICON_SEARCH,
	ICON_PLUS,
	ICON_SWITCH,
	ICON_BILLING,
	ICON_PEOPLE,
	ICON_OPERATOR,
	ICON_CHECK,
	ICON_CROSS,
	ICON_ALERT,
	ICON_DOT,
	ICON_ARROW,
	ICON_BACK,
	ICON_NOTE,
	ICON_EXTERNAL,
];

/// The leptoskit mark: two coral boxes and the mint piece that arrives over
/// the air, tilted −12°. It's the brand's own drawing (`docs/src/assets/
/// mark.svg`, served as the favicon), gradients and all, in both themes:
/// the mark never follows the theme (`docs/src/brand.md`).
pub fn mark(size: f32) -> Element {
	Image(crate::style::FAVICON_PATH)
		.class(format!("h-[{size:.0}px] w-[{size:.0}px] shrink-0"))
		.aria_hidden(true)
}

#[cfg(test)]
mod tests {
	use leptoskit::native::PathData;

	use super::ICONS;

	#[test]
	fn every_icon_parses() {
		for icon in ICONS {
			for part in icon.split('|') {
				assert!(PathData::parse(part).is_ok(), "{part}");
			}
		}
	}
}
