//! Asks web pages on an Android device what their browser leaves out of the
//! accessibility tree while no screen reader is on: whether a box is ticked,
//! how far a slider goes, and since Chrome 158 everything.

use std::fmt::Write as _;
use std::ops::Range;
use std::thread;
use std::time::Duration;
use std::time::Instant;

use roxmltree::Document;
use roxmltree::Node;
use serde::Deserialize;
use serde_json::Map;
use serde_json::Value;

use super::super::devtools::Page;
use super::super::devtools::Reply;
use super::super::devtools::Socket;
use super::super::devtools::Tab;
use super::super::remote::Remote;
use super::super::snapshot::Bounds;
use super::super::snapshot::parse_android_bounds;

/// Tells what a web page shows.
const READ: &str = include_str!("page.js");

/// Types into a web page. It is a function of the text and of whether that
/// replaces what the input holds.
const TYPE: &str = include_str!("type.js");

/// The attribute with which the helper marks a page. It says whether the browser
/// hides what is on it, or tells it but may be out of date.
const HIDDEN: &str = "hidden-page";
const DOUBTFUL: &str = "doubtful";

/// What the helper writes where a page may know more.
const UNKNOWN: &str = "unknown";

/// A page counts as still when it says the same thing twice, this far apart.
const STILL: Duration = Duration::from_millis(300);
const PATIENCE: Duration = Duration::from_secs(3);

/// How often a page that has loaded is asked while it keeps changing, as one
/// with a clock or a video does.
const LOOKS: usize = 3;

/// How long an input gets to take the focus.
const FOCUS: Duration = Duration::from_secs(1);

/// How many tabs are asked at once whether they are the one on the screen, and
/// how often. The most likely ones come first.
const BATCH: usize = 6;
const BATCHES: usize = 4;

/// How long the page on the screen may be busy, and how long the ones are
/// listened to that are likely in the background.
const BUSY: Duration = Duration::from_secs(3);
const AWAY: Duration = Duration::from_secs(1);

/// How far a page's height may be off: it is rounded on its way through its
/// own unit.
const SLACK: i64 = 4;

/// What a page says about itself.
#[derive(Debug, PartialEq, Deserialize)]
struct Told {
	title: String,
	ready: bool,
	/// Of the part that shows, in pixels of the screen.
	height: i64,
	scrollable: bool,
	elements: Vec<Element>,
}

/// How deep an element is, its place from the corner of the page, and the
/// attributes that `uiautomator dump` would give it.
#[derive(Debug, PartialEq, Deserialize)]
struct Element(usize, [i64; 4], Map<String, Value>);

impl Element {
	fn place(&self, (left, top): (i64, i64)) -> Bounds {
		let [x1, y1, x2, y2] = self.1;
		Bounds {
			x1: x1 + left,
			y1: y1 + top,
			x2: x2 + left,
			y2: y2 + top,
		}
	}
}

/// The web pages on a screen. A frame on one is part of it.
fn web_pages<'a>(tree: &'a Document<'a>) -> impl Iterator<Item = Node<'a, 'a>> {
	let is_page = |node: &Node<'_, '_>| node.has_attribute(HIDDEN);

	tree.descendants()
		.filter(is_page)
		.filter(move |page| !page.ancestors().skip(1).any(|outer| is_page(&outer)))
}

/// A screen with what its web pages say themselves.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Completed {
	pub(super) tree: String,
	/// Whether a page stays hidden that only its browser can still show.
	pub(super) needs_browser: bool,
}

/// Adds to a screen what its web pages say themselves. A page that doesn't
/// answer stays as it is.
pub(super) fn completed(remote: Option<&Remote>, serial: &str, tree: &str) -> Option<Completed> {
	let document = Document::parse(tree).ok()?;
	let mut edits = Vec::new();
	let mut needs_browser = false;

	for page in web_pages(&document) {
		let hidden = page.attribute(HIDDEN) == Some("true");
		let replaced = hidden || page.attribute(HIDDEN) == Some(DOUBTFUL);

		if !replaced && unknowns(page).next().is_none() {
			continue;
		}

		match ask(remote, serial, page, READ) {
			Reply::Told(mut line, answer) if replaced => {
				let told = until_still(&mut line, answer);
				edits.extend(told.and_then(|told| shown(page, &told)));
			}
			Reply::Told(_, answer) => {
				let told = serde_json::from_value(answer).ok();
				edits.extend(told.iter().flat_map(|told| filled(page, told)));
			}
			Reply::Silent => {}
			Reply::Nobody => needs_browser |= hidden && !is_covered(page),
		}
	}

	Some(Completed {
		tree: edited(tree, edits),
		needs_browser,
	})
}

/// Types into the input that has the focus in the web page on this screen, and
/// says whether there was one.
pub(super) fn enter(
	remote: Option<&Remote>,
	serial: &str,
	tree: &str,
	text: &str,
	replace: bool,
) -> bool {
	let Ok(tree) = Document::parse(tree) else {
		return false;
	};
	let Some(page) = web_pages(&tree).next() else {
		return false;
	};
	let question = typing(text, replace);
	let end = Instant::now() + FOCUS;

	// The input may only just have been touched.
	loop {
		let reply = ask(remote, serial, page, &question);

		if matches!(&reply, Reply::Told(_, answer) if *answer == true) {
			return true;
		}

		if matches!(reply, Reply::Nobody) || Instant::now() > end {
			return false;
		}

		thread::sleep(FOCUS / 10);
	}
}

fn typing(text: &str, replace: bool) -> String {
	let function = TYPE.trim_end().trim_end_matches(';');
	format!("{function}({}, {replace})", Value::from(text))
}

/// Asks the tab that this page is, over a line that stays open.
fn ask(remote: Option<&Remote>, serial: &str, page: Node<'_, '_>, question: &str) -> Reply {
	let sockets = page.attribute("devtools").unwrap_or_default();
	let covered = is_covered(page);
	let mut reply = Reply::Nobody;

	for name in sockets.split_whitespace() {
		let socket = Socket {
			remote,
			serial,
			name,
		};

		// A phone may let nobody ask this one.
		let tabs = socket.tabs().unwrap_or_default();
		let (likely, others): (Vec<_>, Vec<_>) = tabs.into_iter().partition(|tab| fits(tab, page));
		let batches = likely
			.chunks(BATCH)
			.map(|tabs| (tabs, if covered { AWAY } else { BUSY }))
			.chain(others.chunks(BATCH).map(|tabs| (tabs, AWAY)));

		// A page that waits for an answer to its own question gives none.
		for (tabs, patience) in batches.take(if covered { 1 } else { BATCHES }) {
			match socket.ask(tabs, question, patience) {
				Reply::Nobody => {}
				Reply::Silent => reply = Reply::Silent,
				told @ Reply::Told(..) => return told,
			}
		}
	}

	reply
}

/// Whether this page can be that tab: it has its title, or its address is in the
/// browser's own bar. Some versions add a remark about the connection there.
fn fits(tab: &Tab, page: Node<'_, '_>) -> bool {
	let owner = page.attribute("package").unwrap_or_default();
	let bar = format!("{owner}:id/url_bar");
	let address = page
		.document()
		.descendants()
		.find(|node| node.attribute("resource-id") == Some(&bar))
		.and_then(|bar| bar.attribute("text")?.split_whitespace().next())
		.map(|address| address.trim_end_matches(['.', '/']));

	(!tab.title.is_empty() && page.attribute("text") == Some(&tab.title))
		|| address.is_some_and(|address| !address.is_empty() && tab.url.contains(address))
}

/// Whether something to press lies over the middle of a page, such as the
/// question that a page asks with `confirm`. It would go away with the browser.
fn is_covered(page: Node<'_, '_>) -> bool {
	let place = |node: Node<'_, '_>| parse_android_bounds(node.attribute("bounds")?);
	let Some(whole) = place(page) else {
		return false;
	};
	let edge = (whole.y2 - whole.y1) / 4;

	page.document()
		.descendants()
		.filter(|node| node.attribute("clickable") == Some("true"))
		.filter(|node| !page.ancestors().any(|outer| outer == *node))
		.filter(|node| !node.ancestors().any(|outer| outer == page))
		.filter_map(place)
		.map(|control| control.center().1)
		.any(|middle| middle > whole.y1 + edge && middle < whole.y2 - edge)
}

/// Asks a page again until it has loaded and stands still, but not forever.
fn until_still(line: &mut Page, first: Value) -> Option<Told> {
	let end = Instant::now() + PATIENCE;
	let mut told: Told = serde_json::from_value(first).ok()?;
	let mut looks = 0;

	while looks < LOOKS && Instant::now() < end {
		thread::sleep(STILL);
		let next = line.evaluate(READ).ok().map(serde_json::from_value::<Told>);

		// It goes away while another one opens.
		let Some(Ok(next)) = next else {
			break;
		};

		looks += usize::from(next.ready);
		let still = next.ready && next == told;
		told = next;

		if still {
			break;
		}
	}

	Some(told)
}

/// Writes a hidden page with its elements.
fn shown(page: Node<'_, '_>, told: &Told) -> Option<(Range<usize>, String)> {
	let place = part_that_shows(page, told.height)?;
	let owner = page.attribute("package").unwrap_or_default();
	let mut xml = String::from("<node");
	attribute(&mut xml, "index", page.attribute("index").unwrap_or("0"));
	attribute(&mut xml, "text", &told.title);
	attribute(&mut xml, "class", "android.webkit.WebView");
	attribute(&mut xml, "package", owner);
	attribute(&mut xml, "scrollable", &told.scrollable.to_string());
	bounds(&mut xml, place);
	xml.push('>');
	let mut open = 0;

	for element in &told.elements {
		while open > element.0 {
			xml.push_str("</node>");
			open -= 1;
		}

		xml.push_str("<node");
		attribute(&mut xml, "package", owner);
		bounds(&mut xml, element.place((place.x1, place.y1)));

		for (name, value) in &element.2 {
			match value {
				Value::Bool(false) if name != "enabled" => {}
				Value::Bool(is) => attribute(&mut xml, name, &is.to_string()),
				Value::String(text) if !text.is_empty() => attribute(&mut xml, name, text),
				_ => {}
			}
		}

		xml.push('>');
		open += 1;
	}

	xml.push_str(&"</node>".repeat(open + 1));
	Some((page.range(), xml))
}

/// Where a hidden page can be seen, given how high that part is. Its element
/// also covers what lies behind the browser's own bars.
fn part_that_shows(page: Node<'_, '_>, height: i64) -> Option<Bounds> {
	let place = |node: Node<'_, '_>| parse_android_bounds(node.attribute("bounds")?);
	let whole = place(page)?;
	let all = whole.y2 - whole.y1;
	let bars = page
		.document()
		.descendants()
		.filter_map(place)
		.filter(|bar| bar.x1 <= whole.x1 && bar.x2 >= whole.x2 && bar.y1 <= whole.y1)
		.map(|bar| bar.y2)
		.filter(|end| *end - whole.y1 < all / 2);
	let top = if all - height > SLACK {
		bars.fold(whole.y1, i64::max)
	} else {
		whole.y1
	};

	Some(Bounds {
		y1: top,
		y2: whole.y2.min(top + height),
		..whole
	})
}

/// The attributes in a page that its browser leaves open.
fn unknowns<'a>(
	page: Node<'a, 'a>,
) -> impl Iterator<Item = (Node<'a, 'a>, roxmltree::Attribute<'a, 'a>)> {
	page.descendants().flat_map(|node| {
		node.attributes()
			.filter(|attribute| attribute.value() == UNKNOWN)
			.filter(|attribute| matches!(attribute.name(), "checked" | "range"))
			.map(move |attribute| (node, attribute))
	})
}

/// Fills in what the page says about the controls that its browser says too
/// little of.
fn filled(page: Node<'_, '_>, told: &Told) -> Vec<(Range<usize>, String)> {
	let corner = page
		.attribute("bounds")
		.and_then(parse_android_bounds)
		.map_or((0, 0), |bounds| (bounds.x1, bounds.y1));

	unknowns(page)
		.filter_map(|(control, unknown)| {
			let place = parse_android_bounds(control.attribute("bounds")?)?;
			let near = (place.x2 - place.x1).max(place.y2 - place.y1) / 2;
			let (_, says) = told
				.elements
				.iter()
				.filter_map(|element| {
					let says = element.2.get(unknown.name())?.as_str()?;
					Some((apart(element.place(corner), place), says))
				})
				.filter(|(off, says)| *off < near && !says.is_empty())
				.min_by_key(|(off, _)| *off)?;

			Some((unknown.range_value(), escaped(says)))
		})
		.collect()
}

/// How far apart the sides of two places are at most.
fn apart(one: Bounds, other: Bounds) -> i64 {
	[
		one.x1 - other.x1,
		one.y1 - other.y1,
		one.x2 - other.x2,
		one.y2 - other.y2,
	]
	.map(i64::abs)
	.into_iter()
	.max()
	.unwrap_or_default()
}

fn edited(text: &str, mut edits: Vec<(Range<usize>, String)>) -> String {
	let mut text = text.to_owned();
	edits.sort_by_key(|(place, _)| std::cmp::Reverse(place.start));

	for (place, new) in edits {
		text.replace_range(place, &new);
	}

	text
}

fn bounds(xml: &mut String, place: Bounds) {
	let Bounds { x1, y1, x2, y2 } = place;
	attribute(xml, "bounds", &format!("[{x1},{y1}][{x2},{y2}]"));
}

fn attribute(xml: &mut String, name: &str, value: &str) {
	let _ = write!(xml, " {name}=\"{}\"", escaped(value));
}

fn escaped(text: &str) -> String {
	let mut safe = String::with_capacity(text.len());

	for letter in text.chars() {
		match letter {
			'&' => safe.push_str("&amp;"),
			'<' => safe.push_str("&lt;"),
			'"' => safe.push_str("&quot;"),
			'\n' => safe.push_str("&#10;"),
			// XML can't hold these at all.
			'\0'..=' ' | '\u{FFFE}' | '\u{FFFF}' => safe.push(' '),
			_ => safe.push(letter),
		}
	}

	safe
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	const TOOLBAR: &str = r#"<node resource-id="com.android.chrome:id/url_bar" text="shop.test/cart" bounds="[100,120][900,270]"/>"#;

	/// Chrome 159: the page also covers what lies behind the two bars.
	fn screen() -> String {
		format!(
			r#"<hierarchy><node package="com.android.chrome" bounds="[0,0][1200,2670]"><node index="1" class="android.widget.FrameLayout" package="com.android.chrome" content-desc="Web View" bounds="[0,110][1200,2670]" hidden-page="true" devtools="chrome_devtools_remote"/><node bounds="[0,110][1200,278]">{TOOLBAR}</node><node bounds="[0,2430][1200,2598]"/></node></hierarchy>"#
		)
	}

	fn told(height: i64) -> Told {
		serde_json::from_value(json!({
			"title": "Cart & more", "ready": true, "width": 1200, "height": height,
			"scrollable": true,
			"elements": [
				[0, [0, 0, 1200, 300], { "class": "android.view.View", "text": "", "enabled": true }],
				[1, [40, 20, 600, 120], {
					"class": "android.widget.TextView", "text": "\"Tea\" <3\nnow", "heading": true,
				}],
				[0, [40, 400, 140, 500], {
					"class": "android.widget.CheckBox", "text": "Gift", "checkable": true,
					"checked": "true", "enabled": false, "heading": false, "range": "",
				}],
			],
		}))
		.unwrap()
	}

	fn tab(title: &str, url: &str) -> Tab {
		serde_json::from_value(json!({ "title": title, "url": url })).unwrap()
	}

	#[test]
	fn a_frame_is_part_of_its_page() {
		let screen = r#"<hierarchy><node hidden-page="false" index="0"><node><node hidden-page="false" index="1"/></node></node><node hidden-page="doubtful" index="2"/></hierarchy>"#;
		let tree = Document::parse(screen).unwrap();
		let pages: Vec<_> = web_pages(&tree)
			.filter_map(|page| page.attribute("index"))
			.collect();

		assert_eq!(pages, ["0", "2"]);
	}

	#[test]
	fn a_hidden_page_is_written_with_its_elements_below_the_toolbar() {
		let screen = screen();
		let tree = Document::parse(&screen).unwrap();
		let edit = shown(web_pages(&tree).next().unwrap(), &told(2152)).unwrap();
		let new = edited(&screen, vec![edit]);

		let new = Document::parse(&new).unwrap();
		let page = new
			.descendants()
			.find(|node| node.attribute("text") == Some("Cart & more"))
			.unwrap();
		assert_eq!(page.attribute("bounds"), Some("[0,278][1200,2430]"));
		assert_eq!(web_pages(&new).next(), None);
		let [group, gift] = page.children().collect::<Vec<_>>()[..] else {
			panic!("{page:?}");
		};
		let tea = group.first_child().unwrap();
		assert_eq!(tea.attribute("text"), Some("\"Tea\" <3\nnow"));
		assert_eq!(tea.attribute("heading"), Some("true"));
		assert_eq!(tea.attribute("bounds"), Some("[40,298][600,398]"));
		assert_eq!(gift.attribute("checked"), Some("true"));
		assert_eq!(gift.attribute("enabled"), Some("false"));
		assert_eq!(gift.attribute("heading"), None);
		// What came after the page is still there.
		assert!(
			new.descendants()
				.any(|node| node.attribute("bounds") == Some("[0,2430][1200,2598]"))
		);
	}

	#[test]
	fn a_page_that_was_scrolled_starts_where_the_toolbar_was() {
		let screen = screen();
		let tree = Document::parse(&screen).unwrap();
		let place = part_that_shows(web_pages(&tree).next().unwrap(), 2559).unwrap();

		assert_eq!((place.y1, place.y2), (110, 2669));
	}

	#[test]
	fn a_box_is_ticked_when_the_page_says_so_about_its_place() {
		let screen = r#"<hierarchy><node class="android.webkit.WebView" hidden-page="false" bounds="[0,200][1200,2400]"><node checked="unknown" bounds="[42,601][140,700]"/><node checked="unknown" bounds="[42,801][140,900]"/></node></hierarchy>"#;
		let tree = Document::parse(screen).unwrap();
		let page = tree.root_element().first_child().unwrap();

		assert_eq!(
			edited(screen, filled(page, &told(2200))),
			screen.replacen(UNKNOWN, "true", 1)
		);
	}

	#[test]
	fn a_page_is_the_tab_with_the_address_in_the_toolbar() {
		let fits = |url: &str, bar: &str| {
			let screen = screen().replace("shop.test/cart", bar);
			let tree = Document::parse(&screen).unwrap();
			let page = web_pages(&tree).next().unwrap();
			fits(&tab("Cart", url), page)
		};

		let cart = "https://www.shop.test/cart?from=mail";
		assert!(fits(cart, "shop.test/cart"));
		assert!(fits(cart, "shop.test/cart. Connection is not secure"));
		assert!(fits(cart, "shop.test/"));
		assert!(!fits("https://news.test/", "shop.test/cart"));
		assert!(!fits(cart, ""));
	}

	#[test]
	fn a_page_is_covered_by_its_own_question_and_not_by_the_toolbars() {
		let button = |top: i64| {
			format!(
				r#"<node clickable="true" bounds="[700,{top}][900,{}]"/>"#,
				top + 100
			)
		};
		let covered = |screen: &str| {
			let tree = Document::parse(screen).unwrap();
			is_covered(web_pages(&tree).next().unwrap())
		};
		let with =
			|node: &str| screen().replacen("</hierarchy>", &format!("{node}</hierarchy>"), 1);

		assert!(covered(&with(&button(1500))));
		assert!(!covered(&with(&button(2450))));
		assert!(!covered(&with(&button(120))));
	}

	#[test]
	fn any_text_reaches_the_page_as_it_is() {
		let question = typing("Zoë's \"日本\"\n", true);

		assert!(question.ends_with(r#"})("Zoë's \"日本\"\n", true)"#));
	}
}
