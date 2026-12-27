//! What is different on screen between the two versions.
//!
//! Both versions report the elements they show. The versions are separate
//! builds, so nothing they call an element by matches: a line added at the
//! top of a file moves every key below it. The elements are paired by what
//! they are and where they sit instead, in three passes:
//!
//! 1. Parts that are exactly the same on both sides are paired whole.
//! 2. An element that wasn't paired, but whose contents were, is paired with
//!    the element that holds most of the same contents.
//! 3. Below every pair, children left over are paired in order: first those
//!    with the same words, then the same component, then the same kind.
//!
//! What stays unpaired was added or removed, and a pair with other words or
//! classes changed.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;
use std::hash::DefaultHasher;
use std::hash::Hash;
use std::hash::Hasher;

use leptoskit_devtools_protocol::Frame;
use leptoskit_devtools_protocol::MatchKey;
use leptoskit_devtools_protocol::Node;
use leptoskit_devtools_protocol::NodeRef;
use leptoskit_devtools_protocol::SourceLocation;
use leptoskit_devtools_protocol::Tree;
use serde::Deserialize;
use serde::Serialize;

use crate::words::alike;
use crate::words::own;
use crate::words::restyled;

/// The least two containers share to be the same one, of 1.
const SAME_CONTENTS: f64 = 0.4;

/// The least alike two sets of classes are to be one element restyled, of 1.
const SAME_CLASSES: f64 = 0.5;

/// The most pairs of children compared below one element. Longer lists are
/// paired by position.
const MAX_ALIGNED: usize = 250_000;

/// The longest text shown in a label, in characters.
const LABEL: usize = 40;

/// One difference between the versions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Difference {
	/// What happened to the element.
	pub what: What,
	/// The element in words, such as `“Save” button`.
	pub label: String,
	/// What changed about it, such as `background: blue-500 → green-600`.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub details: Vec<String>,
	/// Where it is in the before version.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub before: Option<Spot>,
	/// Where it is in the after version.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub after: Option<Spot>,
	/// How many elements changed this way, such as every row of a list. The
	/// spots are the first one's.
	#[serde(default = "one", skip_serializing_if = "is_one")]
	pub count: usize,
}

/// What happened to an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
	/// It is only in the after version.
	Added,
	/// It is only in the before version.
	Removed,
	/// It is in both, and looks or reads differently.
	Changed,
	/// It is in both, somewhere else.
	Moved,
}

/// An element in one version.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spot {
	/// The key to point at it with.
	pub key: MatchKey,
	/// Where it is on screen.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub frame: Option<Frame>,
	/// The line that made it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source: Option<SourceLocation>,
	/// The `#[component]` that made it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub component: Option<String>,
}

#[expect(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde passes the field by reference"
)]
fn is_one(count: &usize) -> bool {
	*count == 1
}

fn one() -> usize {
	1
}

/// What changed between the two versions of a screen, in reading order.
#[must_use]
pub fn compare(before: &Tree, after: &Tree) -> Vec<Difference> {
	let before = Side::read(before);
	let after = Side::read(after);

	if before.nodes.is_empty() || after.nodes.is_empty() {
		return Vec::new();
	}

	let mut pairs = Pairs::new(before.nodes.len(), after.nodes.len());
	pair_same(&before, &after, &mut pairs);
	pairs.add(0, 0);
	pair_containers(&before, &after, &mut pairs);
	pair_children(&before, &after, &mut pairs);
	group(differences(&before, &after, &pairs))
}

/// The element in words: what it says, and what it is.
#[must_use]
pub fn label(node: &Node, tree: &Tree) -> String {
	let side = Side::read(tree);
	side.nodes
		.iter()
		.position(|known| known.id == node.id)
		.map_or_else(|| kind_name(&node.kind), |index| side.label(index))
}

/// One version's elements in reading order, each after its parent.
struct Side<'tree> {
	nodes: Vec<&'tree Node>,
	parents: Vec<Option<usize>>,
	children: Vec<Vec<usize>>,
	/// Where each element's contents end: they are the elements after it up
	/// to here.
	ends: Vec<usize>,
	/// What each element and its contents are, as one number.
	hashes: Vec<u64>,
}

impl<'tree> Side<'tree> {
	fn read(tree: &'tree Tree) -> Self {
		let by_id: HashMap<&NodeRef, &Node> =
			tree.nodes.iter().map(|node| (&node.id, node)).collect();
		let mut side = Self {
			nodes: Vec::with_capacity(tree.nodes.len()),
			parents: Vec::new(),
			children: Vec::new(),
			ends: Vec::new(),
			hashes: Vec::new(),
		};
		let mut seen = HashSet::new();
		let mut waiting = vec![(None, &tree.root)];

		// A tree comes from another program, so a child that is missing or
		// was already read is passed over rather than trusted.
		while let Some((parent, id)) = waiting.pop() {
			let Some(node) = by_id.get(id).filter(|_| seen.insert(id)) else {
				continue;
			};
			let index = side.nodes.len();
			side.nodes.push(node);
			side.parents.push(parent);
			side.children.push(Vec::new());

			if let Some(parent) = parent {
				let siblings: &mut Vec<usize> = &mut side.children[parent];
				siblings.push(index);
			}

			waiting.extend(node.children.iter().rev().map(|child| (Some(index), child)));
		}

		side.ends = vec![0; side.nodes.len()];
		side.hashes = vec![0; side.nodes.len()];

		for index in (0..side.nodes.len()).rev() {
			let children = &side.children[index];
			side.ends[index] = children.last().map_or(index + 1, |last| side.ends[*last]);
			let node = side.nodes[index];
			let mut classes: Vec<&String> = own(&node.classes).collect();
			classes.sort_unstable();
			let mut hasher = DefaultHasher::new();
			node.kind.hash(&mut hasher);
			node.component.hash(&mut hasher);
			node.text.hash(&mut hasher);
			classes.hash(&mut hasher);

			for child in children {
				side.hashes[*child].hash(&mut hasher);
			}

			side.hashes[index] = hasher.finish();
		}

		side
	}

	fn contents(&self, index: usize) -> std::ops::Range<usize> {
		index + 1..self.ends[index]
	}

	fn is_empty_leaf(&self, index: usize) -> bool {
		self.children[index].is_empty() && self.words(index).is_none()
	}

	fn words(&self, index: usize) -> Option<&'tree str> {
		self.nodes[index]
			.text
			.as_deref()
			.map(str::trim)
			.filter(|text| !text.is_empty())
	}

	/// `“Save” button`, `“Reading list” article row`, or `row`.
	fn label(&self, index: usize) -> String {
		let node = self.nodes[index];
		let name = match (&node.component, node.kind.as_str()) {
			// The words say it is text already.
			(_, "Text") => "text".to_owned(),
			// A component names its outermost element best.
			(Some(component), _)
				if self.parents[index].is_none_or(|parent| {
					self.nodes[parent].component.as_ref() != Some(component)
				}) =>
			{
				component.clone()
			}
			(_, kind) => kind_name(kind),
		};
		let says = self.words(index).or_else(|| {
			let mut words = self.contents(index).filter_map(|inside| self.words(inside));
			let first = words.next()?;
			// Something with a lot in it isn't its first words.
			(words.count() < 4).then_some(first)
		});

		match says {
			Some(says) => format!("“{}” {name}", shorten(says)),
			None => name,
		}
	}

	fn spot(&self, index: usize) -> Spot {
		let node = self.nodes[index];
		Spot {
			key: node.key.clone(),
			frame: node.frame,
			source: node.source.clone(),
			component: node.component.clone(),
		}
	}
}

/// `ScrollView` as `scroll view`.
fn kind_name(kind: &str) -> String {
	let mut name = String::new();

	for (index, character) in kind.chars().enumerate() {
		if index > 0 && character.is_uppercase() {
			name.push(' ');
		}

		name.extend(character.to_lowercase());
	}

	name
}

fn shorten(text: &str) -> String {
	let text = text.split_whitespace().collect::<Vec<_>>().join(" ");

	if text.chars().count() <= LABEL {
		return text;
	}

	let start: String = text.chars().take(LABEL - 1).collect();
	format!("{}…", start.trim_end())
}

/// Which element of one version is which of the other.
struct Pairs {
	to_after: Vec<Option<usize>>,
	to_before: Vec<Option<usize>>,
}

impl Pairs {
	fn new(before: usize, after: usize) -> Self {
		Self {
			to_after: vec![None; before],
			to_before: vec![None; after],
		}
	}

	fn add(&mut self, before: usize, after: usize) {
		if self.to_after[before].is_none() && self.to_before[after].is_none() {
			self.to_after[before] = Some(after);
			self.to_before[after] = Some(before);
		}
	}

	fn has(&self, before: usize, after: usize) -> bool {
		self.to_after[before] == Some(after)
	}
}

/// Pairs parts that are the same on both sides, largest first.
fn pair_same(before: &Side<'_>, after: &Side<'_>, pairs: &mut Pairs) {
	let mut places: BTreeMap<u64, (Vec<usize>, Vec<usize>)> = BTreeMap::new();

	for (index, hash) in before.hashes.iter().enumerate() {
		places.entry(*hash).or_default().0.push(index);
	}

	for (index, hash) in after.hashes.iter().enumerate() {
		places.entry(*hash).or_default().1.push(index);
	}

	for index in 0..before.nodes.len() {
		// An empty box says nothing about which empty box it is.
		if pairs.to_after[index].is_some() || before.is_empty_leaf(index) {
			continue;
		}

		let (from, to) = &places[&before.hashes[index]];

		// With another number of copies on each side, their order doesn't
		// say which is which. Their parents do, later on.
		if from.len() != to.len() {
			continue;
		}

		let Some(place) = from.iter().position(|place| *place == index) else {
			continue;
		};
		let twin = to[place];
		let size = before.ends[index] - index;

		if pairs.to_before[twin].is_some() || after.ends[twin] - twin != size {
			continue;
		}

		for offset in 0..size {
			pairs.add(index + offset, twin + offset);
		}
	}
}

/// Pairs containers by what is in them, innermost first.
fn pair_containers(before: &Side<'_>, after: &Side<'_>, pairs: &mut Pairs) {
	for index in (0..before.nodes.len()).rev() {
		if pairs.to_after[index].is_some() || before.children[index].is_empty() {
			continue;
		}

		let mut shared: BTreeMap<usize, usize> = BTreeMap::new();

		for inside in before.contents(index) {
			let mut above = pairs.to_after[inside].and_then(|twin| after.parents[twin]);

			while let Some(candidate) = above {
				if pairs.to_before[candidate].is_none()
					&& after.nodes[candidate].kind == before.nodes[index].kind
				{
					*shared.entry(candidate).or_default() += 1;
				}

				above = after.parents[candidate];
			}
		}

		let best = shared
			.into_iter()
			.map(|(candidate, shared)| {
				let sizes = before.contents(index).len() + after.contents(candidate).len();
				(candidate, 2.0 * shared as f64 / sizes as f64)
			})
			.filter(|(_, share)| *share >= SAME_CONTENTS)
			.max_by(|one, other| one.1.total_cmp(&other.1));

		if let Some((twin, _)) = best {
			pairs.add(index, twin);
		}
	}
}

/// Pairs what is left below every pair, from the top down.
fn pair_children(before: &Side<'_>, after: &Side<'_>, pairs: &mut Pairs) {
	// A parent comes before its children, so pairs made on the way are
	// reached too.
	for index in 0..before.nodes.len() {
		let Some(twin) = pairs.to_after[index] else {
			continue;
		};

		if before.hashes[index] == after.hashes[twin] {
			continue;
		}

		for likeness in LIKENESSES {
			let from: Vec<usize> = before.children[index]
				.iter()
				.copied()
				.filter(|child| pairs.to_after[*child].is_none())
				.collect();
			let to: Vec<usize> = after.children[twin]
				.iter()
				.copied()
				.filter(|child| pairs.to_before[*child].is_none())
				.collect();

			if from.is_empty() || to.is_empty() {
				break;
			}

			for (one, other) in align(&from, &to, |one, other| likeness(before, one, after, other))
			{
				pairs.add(one, other);
			}
		}
	}
}

/// How alike two children are, of 1. Nothing at all isn't the same element.
type Alike = fn(&Side<'_>, usize, &Side<'_>, usize) -> f64;

/// The ways two children can be the same element, strictest first.
const LIKENESSES: [Alike; 5] = [
	|before, one, after, other| f64::from(before.hashes[one] == after.hashes[other]),
	|before, one, after, other| {
		f64::from(
			same_kind(before, one, after, other)
				&& before.words(one).is_some()
				&& before.words(one) == after.words(other),
		)
	},
	|before, one, after, other| {
		f64::from(
			same_kind(before, one, after, other)
				&& before.nodes[one].component != component_above(before, one)
				&& before.nodes[one].component.is_some(),
		)
	},
	|before, one, after, other| {
		if !same_kind(before, one, after, other) {
			return 0.0;
		}

		let alike = alike(&before.nodes[one].classes, &after.nodes[other].classes);
		if alike < SAME_CLASSES { 0.0 } else { alike }
	},
	|before, one, after, other| {
		// The only one of its kind left on both sides.
		let is_only = |side: &Side<'_>, index: usize| {
			side.parents[index].is_none_or(|parent| {
				side.children[parent]
					.iter()
					.filter(|sibling| side.nodes[**sibling].kind == side.nodes[index].kind)
					.count() == 1
			})
		};
		f64::from(
			same_kind(before, one, after, other) && is_only(before, one) && is_only(after, other),
		)
	},
];

fn same_kind(before: &Side<'_>, one: usize, after: &Side<'_>, other: usize) -> bool {
	before.nodes[one].kind == after.nodes[other].kind
		&& before.nodes[one].component == after.nodes[other].component
}

fn component_above(side: &Side<'_>, index: usize) -> Option<String> {
	side.parents[index].and_then(|parent| side.nodes[parent].component.clone())
}

/// The pairs that are alike, in order on both sides, and together as alike as
/// they can be.
fn align(from: &[usize], to: &[usize], alike: impl Fn(usize, usize) -> f64) -> Vec<(usize, usize)> {
	if from.len().saturating_mul(to.len()) > MAX_ALIGNED {
		return from
			.iter()
			.copied()
			.zip(to.iter().copied())
			.filter(|(one, other)| alike(*one, *other) > 0.0)
			.collect();
	}

	let width = to.len() + 1;
	let mut best = vec![0.0_f64; (from.len() + 1) * width];
	let mut is_pair = vec![false; from.len() * to.len()];

	for row in (0..from.len()).rev() {
		for column in (0..to.len()).rev() {
			let without = best[(row + 1) * width + column].max(best[row * width + column + 1]);
			let likeness = alike(from[row], to[column]);
			let paired = likeness + best[(row + 1) * width + column + 1];
			// Of two ways that are as good, the first in order.
			let pairs = likeness > 0.0 && paired >= without;
			is_pair[row * to.len() + column] = pairs;
			best[row * width + column] = if pairs { paired } else { without };
		}
	}

	let (mut row, mut column) = (0, 0);
	let mut found = Vec::new();

	while row < from.len() && column < to.len() {
		if is_pair[row * to.len() + column] {
			found.push((from[row], to[column]));
			row += 1;
			column += 1;
		} else if best[(row + 1) * width + column] >= best[row * width + column + 1] {
			row += 1;
		} else {
			column += 1;
		}
	}

	found
}

/// Every difference, in the after version's reading order, with what was
/// removed where it used to be.
fn differences(before: &Side<'_>, after: &Side<'_>, pairs: &Pairs) -> Vec<Difference> {
	let mut found: Vec<(usize, Difference)> = Vec::new();
	let moved = moved(before, after, pairs);

	for index in 0..after.nodes.len() {
		let Some(twin) = pairs.to_before[index] else {
			if is_whole(after, index, &pairs.to_before) {
				found.push((
					index,
					Difference {
						what: What::Added,
						label: after.label(index),
						details: Vec::new(),
						before: None,
						after: Some(after.spot(index)),
						count: 1,
					},
				));
			}

			continue;
		};
		let details = details(before.nodes[twin], after.nodes[index]);
		let what = if !details.is_empty() {
			What::Changed
		} else if moved.contains(&index) {
			What::Moved
		} else {
			continue;
		};
		found.push((
			index,
			Difference {
				what,
				label: after.label(index),
				details,
				before: Some(before.spot(twin)),
				after: Some(after.spot(index)),
				count: 1,
			},
		));
	}

	// The nearest element before it that is still there says where a removed
	// one was.
	let mut last = 0;

	for index in 0..before.nodes.len() {
		if let Some(twin) = pairs.to_after[index] {
			last = twin;
		} else if is_whole(before, index, &pairs.to_after) {
			found.push((
				last,
				Difference {
					what: What::Removed,
					label: before.label(index),
					details: Vec::new(),
					before: Some(before.spot(index)),
					after: None,
					count: 1,
				},
			));
		}
	}

	found.sort_by_key(|(place, _)| *place);
	found
		.into_iter()
		.map(|(_, difference)| difference)
		.collect()
}

/// Whether an unpaired element is the one to report: nothing in it was
/// paired, and what holds it was, or only wraps things that were.
fn is_whole(side: &Side<'_>, index: usize, pairs: &[Option<usize>]) -> bool {
	let is_new = |index: usize| {
		pairs[index].is_none() && side.contents(index).all(|inside| pairs[inside].is_none())
	};
	is_new(index)
		&& !side.is_empty_leaf(index)
		&& side.parents[index].is_none_or(|parent| !is_new(parent))
}

/// What reads or looks different about an element.
fn details(before: &Node, after: &Node) -> Vec<String> {
	let mut details = Vec::new();
	let says = |node: &Node| {
		node.text
			.as_deref()
			.map(str::trim)
			.unwrap_or_default()
			.to_owned()
	};
	let (was, is) = (says(before), says(after));

	if was != is {
		details.push(match (was.is_empty(), is.is_empty()) {
			(true, _) => format!("text: “{}”", shorten(&is)),
			(_, true) => format!("text: “{}” → none", shorten(&was)),
			_ => format!("text: “{}” → “{}”", shorten(&was), shorten(&is)),
		});
	}

	details.extend(restyled(&before.classes, &after.classes));
	details
}

/// The outermost elements that are somewhere else, by their place in the
/// after version.
fn moved(before: &Side<'_>, after: &Side<'_>, pairs: &Pairs) -> HashSet<usize> {
	let mut moved = HashSet::new();

	for (index, twin) in pairs.to_after.iter().enumerate() {
		let Some(twin) = *twin else { continue };

		// Another holder, passing over wrappers only one version has.
		if let (Some(was), Some(is)) = (
			holder(before, index, &pairs.to_after),
			holder(after, twin, &pairs.to_before),
		) && !pairs.has(was, is)
			&& !before.is_empty_leaf(index)
		{
			moved.insert(twin);
		}

		// Another order below the same holder.
		let order: Vec<usize> = before.children[index]
			.iter()
			.filter_map(|child| pairs.to_after[*child])
			.filter(|child| after.parents[*child] == Some(twin))
			.collect();
		let kept = longest_rising(&order);
		moved.extend(
			order
				.into_iter()
				.filter(|child| !kept.contains(child) && !after.is_empty_leaf(*child)),
		);
	}

	// Something inside a part that moved, moved with it.
	let outermost = moved.iter().copied().filter(|index| {
		let mut above = after.parents[*index];

		while let Some(parent) = above {
			if moved.contains(&parent) {
				return false;
			}

			above = after.parents[parent];
		}

		true
	});
	outermost.collect()
}

fn holder(side: &Side<'_>, index: usize, pairs: &[Option<usize>]) -> Option<usize> {
	let mut above = side.parents[index];

	while let Some(parent) = above {
		if pairs[parent].is_some() {
			return Some(parent);
		}

		above = side.parents[parent];
	}

	None
}

/// The longest part of `order` that only goes up: what stayed in place when
/// the rest moved around it.
fn longest_rising(order: &[usize]) -> HashSet<usize> {
	let mut ends: Vec<usize> = Vec::new();
	let mut previous: Vec<Option<usize>> = vec![None; order.len()];

	for (index, value) in order.iter().enumerate() {
		let length = ends.partition_point(|end| order[*end] < *value);
		previous[index] = length.checked_sub(1).map(|length| ends[length]);

		if length == ends.len() {
			ends.push(index);
		} else {
			ends[length] = index;
		}
	}

	let mut kept = HashSet::new();
	let mut next = ends.last().copied();

	while let Some(index) = next {
		kept.insert(order[index]);
		next = previous[index];
	}

	kept
}

/// Joins the same change to elements one line of code made, such as the rows
/// of a list, into one difference.
fn group(differences: Vec<Difference>) -> Vec<Difference> {
	let mut grouped: Vec<Difference> = Vec::new();
	let mut places: HashMap<(What, String, Vec<String>), usize> = HashMap::new();

	for difference in differences {
		let line = difference
			.after
			.as_ref()
			.or(difference.before.as_ref())
			.and_then(|spot| spot.source.as_ref())
			.map(|source| format!("{}:{}:{}", source.file, source.line, source.column));
		let Some(line) = line else {
			grouped.push(difference);
			continue;
		};
		let key = (difference.what, line, difference.details.clone());

		if let Some(place) = places.get(&key) {
			grouped[*place].count += 1;
		} else {
			places.insert(key, grouped.len());
			grouped.push(difference);
		}
	}

	grouped
}

#[cfg(test)]
mod tests {
	use std::fmt::Write as _;

	use super::*;
	use crate::testing::Element;
	use crate::testing::button;
	use crate::testing::text;
	use crate::testing::tree;
	use crate::testing::view;

	fn row(title: &str) -> Element {
		view(vec![text(title), button("Open")])
			.made_by("ArticleRow")
			.class("flex gap-2 p-4")
	}

	fn shown(before: Element, after: Element) -> Vec<String> {
		compare(&tree(before), &tree(after))
			.into_iter()
			.map(|difference| {
				let what = match difference.what {
					What::Added => "added",
					What::Removed => "removed",
					What::Changed => "changed",
					What::Moved => "moved",
				};
				let mut line = format!("{what} {}", difference.label);

				if difference.count > 1 {
					let _ = write!(line, " ×{}", difference.count);
				}

				for detail in difference.details {
					let _ = write!(line, "; {detail}");
				}

				line
			})
			.collect()
	}

	#[test]
	fn the_same_screen_has_no_differences() {
		let screen = || view(vec![row("One"), row("Two"), view(vec![])]);
		assert_eq!(shown(screen(), screen()), Vec::<String>::new());
	}

	#[test]
	fn a_restyled_and_reworded_button_is_one_change() {
		assert_eq!(
			shown(
				view(vec![text("Title"), button("Save").class("p-2 bg-blue-500")]),
				view(vec![
					text("Title"),
					button("Save now").class("p-2 bg-green-600")
				]),
			),
			[
				"changed “Save now” button; text: “Save” → “Save now”; background: blue-500 → green-600"
			]
		);
	}

	#[test]
	fn a_new_row_is_added_once_and_not_piece_by_piece() {
		assert_eq!(
			shown(
				view(vec![row("One"), row("Two")]),
				view(vec![row("One"), row("New"), row("Two")]),
			),
			["added “New” ArticleRow"]
		);
	}

	#[test]
	fn a_removed_part_is_listed_where_it_was() {
		assert_eq!(
			shown(
				view(vec![text("One"), button("Old"), text("Two")]),
				view(vec![text("One"), text("Two!")]),
			),
			[
				"removed “Old” button",
				"changed “Two!” text; text: “Two” → “Two!”"
			]
		);
	}

	#[test]
	fn a_wrapper_around_the_same_things_is_not_a_change_to_them() {
		assert_eq!(
			shown(
				view(vec![row("One"), row("Two")]),
				view(vec![
					view(vec![row("One"), row("Two")]).class("rounded shadow"),
					text("Two articles")
				]),
			),
			["added “Two articles” text"]
		);
	}

	#[test]
	fn a_part_that_changed_places_moved() {
		assert_eq!(
			shown(
				view(vec![text("A"), text("B"), text("C"), button("D")]),
				view(vec![button("D"), text("A"), text("B"), text("C")]),
			),
			["moved “D” button"]
		);
		assert_eq!(
			shown(
				view(vec![
					view(vec![text("Top"), text("bar"), button("Search")]),
					view(vec![text("Bottom"), text("row")]),
				]),
				view(vec![
					view(vec![text("Top"), text("bar")]),
					view(vec![text("Bottom"), text("row"), button("Search")]),
				]),
			),
			["moved “Search” button"]
		);
	}

	#[test]
	fn a_container_that_was_restyled_keeps_its_contents() {
		assert_eq!(
			shown(
				view(vec![row("One")]),
				view(vec![row("One").class("flex gap-4 p-4 border")]),
			),
			["changed “One” ArticleRow; border width: none → default; gap: 2 → 4"]
		);
	}

	#[test]
	fn the_same_change_to_every_row_is_said_once() {
		let screen = |class: &str| {
			let mut tree = tree(view(
				(0..5)
					.map(|index| view(vec![text(&format!("Row {index}"))]).class(class))
					.collect(),
			));

			for node in &mut tree.nodes {
				node.source = Some(SourceLocation {
					file: "src/list.rs".into(),
					line: if node.kind == "Text" { 2 } else { 1 },
					column: 1,
				});
			}

			tree
		};
		let differences = compare(&screen("p-2 flex"), &screen("p-4 flex"));
		assert_eq!(differences.len(), 1, "{differences:#?}");
		assert_eq!(differences[0].count, 5);
		assert_eq!(differences[0].details, ["padding: 2 → 4"]);
	}

	#[test]
	fn a_broken_tree_is_read_as_far_as_it_goes() {
		let mut broken = tree(view(vec![text("One")]));
		let root = broken.root.clone();
		broken.nodes[1].children = vec![root, NodeRef::Native(99)];
		assert_eq!(compare(&broken, &broken), []);

		let empty = Tree {
			root: NodeRef::Native(0),
			nodes: Vec::new(),
		};
		assert_eq!(compare(&empty, &broken), []);
	}

	#[test]
	fn long_text_is_cut_between_characters() {
		let words = "日本語 ".repeat(30);
		let label = label_of(text(&words));
		assert!(label.ends_with("…” text"), "{label}");
		assert_eq!(label_of(view(vec![])), "view");
	}

	fn label_of(element: Element) -> String {
		let tree = tree(element);
		label(&tree.nodes[0], &tree)
	}

	#[test]
	fn a_heading_that_was_rewritten_and_restyled_is_the_same_one() {
		let before = tree(view(vec![
			text("leptoskit").class("text-sm font-semibold text-indigo-300 lk-1a90de4910cfbd29"),
			text("Hello, leptoskit").class("text-4xl font-bold text-white lk-2a90de4910cfbd29"),
		]));
		let after =
			tree(view(vec![text("Good morning").class(
				"text-5xl font-semibold text-white lk-3a90de4910cfbd29",
			)]));
		let differences = compare(&before, &after);
		let found: Vec<_> = differences
			.iter()
			.map(|difference| (difference.what, difference.label.as_str()))
			.collect();
		assert_eq!(
			found,
			[
				(What::Removed, "“leptoskit” text"),
				(What::Changed, "“Good morning” text"),
			]
		);
		assert_eq!(
			differences[1].details,
			[
				"text: “Hello, leptoskit” → “Good morning”",
				"font weight: bold → semibold",
				"text size: 4xl → 5xl",
			]
		);
	}

	#[test]
	fn the_renderer_s_own_classes_are_no_difference() {
		let of = |class: &str| tree(view(vec![text("Same").class(class)]));
		assert_eq!(
			compare(
				&of("p-4 lk-1a90de4910cfbd29"),
				&of("p-4 lk-2a90de4910cfbd29")
			),
			[]
		);
	}
}
