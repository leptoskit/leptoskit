//! Host-side 2D BVH hit-testing (`SceneHitIndex`) and dirty-rect damage
//! tracking (`DamageTracker`) for O(log N) pointer queries and partial repaints.

use std::hash::Hash;
use std::hash::Hasher;

use crate::model::*;

#[derive(Clone, Copy, Debug)]
struct Aabb {
	min_x: f32,
	min_y: f32,
	max_x: f32,
	max_y: f32,
}

impl Aabb {
	const EMPTY: Self = Self {
		min_x: f32::INFINITY,
		min_y: f32::INFINITY,
		max_x: f32::NEG_INFINITY,
		max_y: f32::NEG_INFINITY,
	};

	fn from_rect(rect: Rect) -> Self {
		Self {
			min_x: rect.x,
			min_y: rect.y,
			max_x: rect.x + rect.width.max(0.0),
			max_y: rect.y + rect.height.max(0.0),
		}
	}

	fn to_rect(self) -> Rect {
		Rect::new(
			self.min_x,
			self.min_y,
			(self.max_x - self.min_x).max(0.0),
			(self.max_y - self.min_y).max(0.0),
		)
	}

	fn include_point(self, p: Point) -> Self {
		Self {
			min_x: self.min_x.min(p.x),
			min_y: self.min_y.min(p.y),
			max_x: self.max_x.max(p.x),
			max_y: self.max_y.max(p.y),
		}
	}

	fn union(self, other: Self) -> Self {
		Self {
			min_x: self.min_x.min(other.min_x),
			min_y: self.min_y.min(other.min_y),
			max_x: self.max_x.max(other.max_x),
			max_y: self.max_y.max(other.max_y),
		}
	}

	fn intersect(self, other: Self) -> Option<Self> {
		let min_x = self.min_x.max(other.min_x);
		let min_y = self.min_y.max(other.min_y);
		let max_x = self.max_x.min(other.max_x);
		let max_y = self.max_y.min(other.max_y);
		(max_x > min_x && max_y > min_y).then_some(Self {
			min_x,
			min_y,
			max_x,
			max_y,
		})
	}

	fn contains_point(self, p: Point) -> bool {
		p.x >= self.min_x && p.x <= self.max_x && p.y >= self.min_y && p.y <= self.max_y
	}

	fn overlaps(self, other: Self) -> bool {
		self.min_x <= other.max_x
			&& self.max_x >= other.min_x
			&& self.min_y <= other.max_y
			&& self.max_y >= other.min_y
	}

	fn transformed(self, xform: Affine) -> Self {
		if !self.min_x.is_finite() {
			return Self::EMPTY;
		}

		let corners = [
			xform.apply(Point::new(self.min_x, self.min_y)),
			xform.apply(Point::new(self.max_x, self.min_y)),
			xform.apply(Point::new(self.max_x, self.max_y)),
			xform.apply(Point::new(self.min_x, self.max_y)),
		];
		corners.into_iter().fold(Self::EMPTY, Self::include_point)
	}

	fn expand(self, margin: f32) -> Self {
		Self {
			min_x: self.min_x - margin,
			min_y: self.min_y - margin,
			max_x: self.max_x + margin,
			max_y: self.max_y + margin,
		}
	}

	fn centroid(self) -> (f32, f32) {
		(
			f32::midpoint(self.min_x, self.max_x),
			f32::midpoint(self.min_y, self.max_y),
		)
	}
}

#[derive(Clone)]
enum HitShape {
	RoundedRect { rect: Rect, radii: CornerRadii },
	Path { path: Path, rule: FillRule },
	BoundsOnly,
}

#[derive(Clone)]
struct HitItem {
	command_index: usize,
	bounds: Aabb,
	inv_transform: Option<Affine>,
	shape: HitShape,
}

#[derive(Clone)]
struct BvhNode {
	bounds: Aabb,
	/// Positive: left child index (right is `left + 1`); Negative: leaf `(!index)` into `items`.
	left_or_leaf: i32,
	count: u32,
}

/// Flat 2D Bounding Volume Hierarchy (BVH) accelerating exact pointer hit tests
/// and spatial rectangle queries over any [`Scene`].
#[derive(Clone, Default)]
pub struct SceneHitIndex {
	items: Vec<HitItem>,
	nodes: Vec<BvhNode>,
}

impl SceneHitIndex {
	/// Builds a flat 2D BVH over all visible draw commands in `scene`.
	#[must_use]
	pub fn build(scene: &Scene) -> Self {
		let mut items = Vec::new();
		let mut transform = Affine::IDENTITY;
		let mut clip_stack: Vec<Option<Aabb>> = Vec::new();
		let mut xform_stack: Vec<Affine> = Vec::new();
		let mut active_clip: Option<Aabb> = None;

		let mut push_item = |command_index: usize,
		                     world: Aabb,
		                     active_clip: Option<Aabb>,
		                     transform: Affine,
		                     shape: HitShape| {
			let clipped = match active_clip {
				Some(clip) => clip.intersect(world),
				None => Some(world),
			};

			if let Some(bounds) = clipped {
				items.push(HitItem {
					command_index,
					bounds,
					inv_transform: transform.inverse(),
					shape,
				});
			}
		};

		for (command_index, cmd) in scene.commands.iter().enumerate() {
			match cmd {
				Command::PushTransform(affine) => {
					xform_stack.push(transform);
					transform = affine.then(transform);
				}
				Command::PopTransform => {
					if let Some(prev) = xform_stack.pop() {
						transform = prev;
					}
				}
				Command::PushClip { rect, .. } => {
					clip_stack.push(active_clip);
					let world = Aabb::from_rect(*rect).transformed(transform);
					active_clip = Some(
						active_clip
							.map_or(world, |cur| cur.intersect(world).unwrap_or(Aabb::EMPTY)),
					);
				}
				Command::PushClipPath { path, .. } => {
					clip_stack.push(active_clip);
					let world = path
						.bounds()
						.map_or(Aabb::EMPTY, |r| Aabb::from_rect(r).transformed(transform));
					active_clip = Some(
						active_clip
							.map_or(world, |cur| cur.intersect(world).unwrap_or(Aabb::EMPTY)),
					);
				}
				Command::PopClip => {
					active_clip = clip_stack.pop().flatten();
				}
				Command::FillRect { rect, radii, .. }
				| Command::DrawImage {
					dst: rect, radii, ..
				}
				| Command::BackdropFilter { rect, radii, .. }
				| Command::DrawEffect { rect, radii, .. } => {
					let world = Aabb::from_rect(*rect).transformed(transform);
					push_item(
						command_index,
						world,
						active_clip,
						transform,
						HitShape::RoundedRect {
							rect: *rect,
							radii: *radii,
						},
					);
				}
				Command::FillPath { path, rule, .. } => {
					if let Some(r) = path.bounds() {
						let world = Aabb::from_rect(r).transformed(transform);
						push_item(
							command_index,
							world,
							active_clip,
							transform,
							HitShape::Path {
								path: path.clone(),
								rule: *rule,
							},
						);
					}
				}
				Command::StrokePath { path, stroke, .. } => {
					if let Some(r) = path.bounds() {
						let world = Aabb::from_rect(r)
							.expand(stroke.width * 0.5)
							.transformed(transform);
						push_item(
							command_index,
							world,
							active_clip,
							transform,
							HitShape::BoundsOnly,
						);
					}
				}
				Command::FillMeshGradient { patch } => {
					let bb = patch
						.corners
						.into_iter()
						.fold(Aabb::EMPTY, Aabb::include_point);
					push_item(
						command_index,
						bb.transformed(transform),
						active_clip,
						transform,
						HitShape::BoundsOnly,
					);
				}
				Command::DrawText {
					text,
					origin,
					style,
				} => {
					let (w, h) = crate::text::measure_text(text, *style, None);
					let world =
						Aabb::from_rect(Rect::new(origin.x, origin.y, w, h)).transformed(transform);
					push_item(
						command_index,
						world,
						active_clip,
						transform,
						HitShape::BoundsOnly,
					);
				}
				_ => {}
			}
		}

		let mut index = Self {
			items,
			nodes: Vec::new(),
		};

		if !index.items.is_empty() {
			let len = index.items.len();
			index.nodes.reserve(len * 2);
			index.build_node(0, len);
		}

		index
	}

	fn build_node(&mut self, start: usize, end: usize) -> usize {
		let count = end - start;
		let bounds = self.items[start..end]
			.iter()
			.fold(Aabb::EMPTY, |acc, it| acc.union(it.bounds));
		let node_idx = self.nodes.len();
		self.nodes.push(BvhNode {
			bounds,
			left_or_leaf: !(start as i32),
			count: count as u32,
		});

		if count <= 4 {
			return node_idx;
		}

		let extent_x = bounds.max_x - bounds.min_x;
		let extent_y = bounds.max_y - bounds.min_y;

		let slice = &mut self.items[start..end];

		if extent_x >= extent_y {
			slice.sort_by(|a, b| a.bounds.centroid().0.total_cmp(&b.bounds.centroid().0));
		} else {
			slice.sort_by(|a, b| a.bounds.centroid().1.total_cmp(&b.bounds.centroid().1));
		}

		let mid = start + count / 2;
		let left = self.build_node(start, mid);
		let _right = self.build_node(mid, end);
		self.nodes[node_idx].left_or_leaf = left as i32;
		self.nodes[node_idx].count = 0;
		node_idx
	}

	/// Returns the topmost (highest command index) shape containing `point`.
	#[must_use]
	pub fn hit_test(&self, point: Point) -> Option<usize> {
		let mut best: Option<usize> = None;

		if self.nodes.is_empty() {
			return None;
		}

		let mut stack = [0_usize; 64];
		let mut sp = 1_usize;

		while sp > 0 {
			sp -= 1;
			let node = &self.nodes[stack[sp]];

			if !node.bounds.contains_point(point) {
				continue;
			}

			if node.left_or_leaf < 0 {
				let start = (!node.left_or_leaf) as usize;
				let end = start + node.count as usize;

				for item in &self.items[start..end] {
					if best.is_some_and(|b| item.command_index <= b) {
						continue;
					}

					if item.bounds.contains_point(point) && exact_hit(item, point) {
						best = Some(item.command_index);
					}
				}
			} else if sp + 2 <= stack.len() {
				let left = node.left_or_leaf as usize;
				stack[sp] = left;
				stack[sp + 1] = left + 1;
				sp += 2;
			}
		}

		best
	}

	/// Returns all command indices containing `point`, ordered front-to-back.
	#[must_use]
	pub fn hit_test_all(&self, point: Point) -> Vec<usize> {
		let mut hits = Vec::new();

		if self.nodes.is_empty() {
			return hits;
		}

		let mut stack = [0_usize; 64];
		let mut sp = 1_usize;

		while sp > 0 {
			sp -= 1;
			let node = &self.nodes[stack[sp]];

			if !node.bounds.contains_point(point) {
				continue;
			}

			if node.left_or_leaf < 0 {
				let start = (!node.left_or_leaf) as usize;
				let end = start + node.count as usize;

				for item in &self.items[start..end] {
					if item.bounds.contains_point(point) && exact_hit(item, point) {
						hits.push(item.command_index);
					}
				}
			} else if sp + 2 <= stack.len() {
				let left = node.left_or_leaf as usize;
				stack[sp] = left;
				stack[sp + 1] = left + 1;
				sp += 2;
			}
		}

		hits.sort_unstable_by(|a, b| b.cmp(a));
		hits
	}

	/// Returns all command indices whose bounding boxes intersect `rect`.
	#[must_use]
	pub fn query_rect(&self, rect: Rect) -> Vec<usize> {
		let query = Aabb::from_rect(rect);
		let mut out = Vec::new();

		if self.nodes.is_empty() {
			return out;
		}

		let mut stack = [0_usize; 64];
		let mut sp = 1_usize;

		while sp > 0 {
			sp -= 1;

			let node = &self.nodes[stack[sp]];

			if !node.bounds.overlaps(query) {
				continue;
			}

			if node.left_or_leaf < 0 {
				let start = (!node.left_or_leaf) as usize;
				let end = start + node.count as usize;

				for item in &self.items[start..end] {
					if item.bounds.overlaps(query) {
						out.push(item.command_index);
					}
				}
			} else if sp + 2 <= stack.len() {
				let left = node.left_or_leaf as usize;
				stack[sp] = left;
				stack[sp + 1] = left + 1;
				sp += 2;
			}
		}

		out.sort_unstable();
		out
	}
}

fn exact_hit(item: &HitItem, world_point: Point) -> bool {
	let Some(inv) = item.inv_transform else {
		return false;
	};
	let p = inv.apply(world_point);

	match &item.shape {
		HitShape::BoundsOnly => true,
		HitShape::RoundedRect { rect, radii } => sd_rounded(p, *rect, *radii) <= 0.0,
		HitShape::Path { path, rule } => path.contains(p, *rule),
	}
}

fn sd_rounded(p: Point, rect: Rect, radii: CornerRadii) -> f32 {
	let hx = rect.width * 0.5;
	let hy = rect.height * 0.5;
	let qx = p.x - (rect.x + hx);
	let qy = p.y - (rect.y + hy);
	let r = if qx > 0.0 {
		if qy > 0.0 {
			radii.bottom_right
		} else {
			radii.top_right
		}
	} else if qy > 0.0 {
		radii.bottom_left
	} else {
		radii.top_left
	};

	let r = r.min(hx).min(hy);
	let dx = qx.abs() - hx + r;
	let dy = qy.abs() - hy + r;
	dx.max(dy).min(0.0) + dx.max(0.0).hypot(dy.max(0.0)) - r
}

/// Dirty-rect repaint status returned by [`DamageTracker::diff`].
#[derive(Clone, Debug, PartialEq)]
pub enum Damage {
	/// Scene is identical to the previous frame — skip GPU submission!
	None,
	/// Only these screen-space bounding regions changed.
	Regions(Vec<Rect>),
	/// Viewport resized or backdrop/global effects changed — repaint full canvas.
	Full,
}

#[derive(Clone, Copy)]
struct TrackedEntry {
	hash: u64,
	bounds: Aabb,
}

/// Tracks command hashes and bounding boxes across frames to skip unchanged
/// frames (`Damage::None`) or compute tight dirty-rect repaint regions.
#[derive(Clone, Default)]
pub struct DamageTracker {
	viewport: (u32, u32),
	prev_hash: u64,
	entries: Vec<TrackedEntry>,
}

impl DamageTracker {
	/// Creates an empty tracker.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Compares `scene` against the previously submitted frame and returns the
	/// minimal [`Damage`] needed to repaint.
	pub fn diff(&mut self, scene: &Scene, width: u32, height: u32) -> Damage {
		let scene_hash = hash_scene(scene);

		if self.viewport == (width, height)
			&& self.prev_hash == scene_hash
			&& !self.entries.is_empty()
		{
			return Damage::None;
		}

		let next_entries = collect_tracked_entries(scene);
		let resized = self.viewport != (width, height);
		let has_backdrop = scene
			.commands
			.iter()
			.any(|c| matches!(c, Command::BackdropFilter { .. }));
		self.viewport = (width, height);
		self.prev_hash = scene_hash;

		if resized || has_backdrop || self.entries.is_empty() {
			self.entries = next_entries;

			return Damage::Full;
		}

		let mut dirty: Vec<Aabb> = Vec::new();
		let max_len = self.entries.len().max(next_entries.len());

		for i in 0..max_len {
			match (self.entries.get(i), next_entries.get(i)) {
				(Some(a), Some(b)) if a.hash == b.hash => {}
				(Some(a), Some(b)) => {
					dirty.push(a.bounds);
					dirty.push(b.bounds);
				}
				(Some(a), None) => dirty.push(a.bounds),
				(None, Some(b)) => dirty.push(b.bounds),
				(None, None) => {}
			}
		}

		self.entries = next_entries;

		if dirty.is_empty() {
			return Damage::None;
		}

		let canvas = Aabb::from_rect(Rect::new(0.0, 0.0, width as f32, height as f32));
		let mut merged: Vec<Aabb> = Vec::new();

		for bb in dirty {
			let Some(clipped) = bb.expand(2.0).intersect(canvas) else {
				continue;
			};

			if let Some(existing) = merged.iter_mut().find(|m| m.overlaps(clipped)) {
				*existing = existing.union(clipped);
			} else {
				merged.push(clipped);
			}
		}

		if merged.is_empty() {
			Damage::None
		} else {
			Damage::Regions(merged.into_iter().map(Aabb::to_rect).collect())
		}
	}
}

fn collect_tracked_entries(scene: &Scene) -> Vec<TrackedEntry> {
	let mut entries = Vec::with_capacity(scene.commands.len());
	let mut transform = Affine::IDENTITY;
	let mut stack = Vec::new();

	for cmd in &scene.commands {
		match cmd {
			Command::PushTransform(a) => {
				stack.push(transform);
				transform = a.then(transform);
			}
			Command::PopTransform => {
				if let Some(prev) = stack.pop() {
					transform = prev;
				}
			}
			_ => {}
		}

		let bounds = command_bounds(cmd, transform);
		let hash = hash_command(cmd, transform);
		entries.push(TrackedEntry { hash, bounds });
	}

	entries
}

fn command_bounds(cmd: &Command, xform: Affine) -> Aabb {
	match cmd {
		Command::FillRect { rect, .. }
		| Command::DrawImage { dst: rect, .. }
		| Command::BackdropFilter { rect, .. }
		| Command::DrawEffect { rect, .. } => Aabb::from_rect(*rect).transformed(xform),
		Command::BoxShadow { rect, shadow, .. } => {
			let margin = shadow.spread.max(0.0) + shadow.blur * 3.0;
			let shifted = Rect::new(
				rect.x + shadow.offset_x,
				rect.y + shadow.offset_y,
				rect.width,
				rect.height,
			);
			Aabb::from_rect(shifted).expand(margin).transformed(xform)
		}
		Command::FillPath { path, .. } => path
			.bounds()
			.map_or(Aabb::EMPTY, |r| Aabb::from_rect(r).transformed(xform)),
		Command::StrokePath { path, stroke, .. } => path.bounds().map_or(Aabb::EMPTY, |r| {
			Aabb::from_rect(r)
				.expand(stroke.width * 0.5)
				.transformed(xform)
		}),
		Command::FillMeshGradient { patch } => patch
			.corners
			.into_iter()
			.fold(Aabb::EMPTY, Aabb::include_point)
			.transformed(xform),
		Command::DrawText {
			text,
			origin,
			style,
		} => {
			let (w, h) = crate::text::measure_text(text, *style, None);
			Aabb::from_rect(Rect::new(origin.x, origin.y, w, h)).transformed(xform)
		}
		_ => Aabb::EMPTY,
	}
}

fn hash_scene(scene: &Scene) -> u64 {
	let mut h = std::collections::hash_map::DefaultHasher::new();
	scene.commands.len().hash(&mut h);

	for cmd in &scene.commands {
		format!("{cmd:?}").hash(&mut h);
	}

	h.finish()
}

fn hash_command(cmd: &Command, xform: Affine) -> u64 {
	let mut h = std::collections::hash_map::DefaultHasher::new();
	format!("{cmd:?}").hash(&mut h);

	for v in xform.0 {
		v.to_bits().hash(&mut h);
	}

	h.finish()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn bvh_hit_test_finds_topmost_rounded_rect_and_respects_clips() {
		let scene = Scene::new()
			.fill_rounded_rect(Rect::new(0.0, 0.0, 100.0, 100.0), 20.0, Color::BLACK)
			.fill_path(
				Path::new().circle(50.0, 50.0, 20.0),
				FillRule::NonZero,
				Color::WHITE,
			);
		let index = SceneHitIndex::build(&scene);
		// Rounded corner outside arc misses rect 0.
		assert_eq!(index.hit_test(Point::new(2.0, 2.0)), None);
		// Inside rect 0, outside circle 1 -> hits command 0.
		assert_eq!(index.hit_test(Point::new(20.0, 20.0)), Some(0));
		// Inside both -> hits topmost command 1.
		assert_eq!(index.hit_test(Point::new(50.0, 50.0)), Some(1));
		assert_eq!(index.hit_test_all(Point::new(50.0, 50.0)), vec![1, 0]);
		assert_eq!(
			index.query_rect(Rect::new(45.0, 45.0, 10.0, 10.0)),
			vec![0, 1]
		);
	}

	#[test]
	fn damage_tracker_skips_unchanged_frames_and_bounds_moved_shapes() {
		let mut tracker = DamageTracker::new();
		let s1 = Scene::new()
			.fill_rect(Rect::new(10.0, 10.0, 20.0, 20.0), Color::BLACK)
			.fill_rect(Rect::new(100.0, 100.0, 20.0, 20.0), Color::WHITE);
		assert_eq!(tracker.diff(&s1, 200, 200), Damage::Full);
		assert_eq!(tracker.diff(&s1, 200, 200), Damage::None);

		let s2 = Scene::new()
			.fill_rect(Rect::new(10.0, 10.0, 20.0, 20.0), Color::BLACK)
			.fill_rect(Rect::new(105.0, 100.0, 20.0, 20.0), Color::WHITE);

		match tracker.diff(&s2, 200, 200) {
			Damage::Regions(regions) => {
				assert_eq!(regions.len(), 1);
				assert!(regions[0].x >= 95.0 && regions[0].width <= 35.0);
			}
			other => panic!("expected tight dirty region, got {other:?}"),
		}
	}
}
