//! Everything that stands in a place, as one set of triangles that rays can be
//! sent through.

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

use glam::Mat4;
use glam::Vec2;
use glam::Vec3;
use glam::Vec3A;

use super::Standing;
use super::colors::Color;
use super::colors::OUTLINE;
use super::colors::Paint;
use super::colors::Picture;
use super::colors::Pictures;
use super::colors::Point;
use super::colors::uv;
use crate::asset::AlphaMode;
use crate::asset::Asset;
use crate::asset::Material;
use crate::asset::Primitive;
use crate::asset::TextureRef;
use crate::asset::Vertex;
use crate::bvh::BoxTree;
use crate::reload::Whole;

/// A triangle as a ray meets it: a corner, and two edges from there.
#[derive(Clone, Copy)]
struct Face {
	corner: Vec3A,
	along: Vec3A,
	up: Vec3A,
	/// Its place in [`Obstacles::cuts`], or [`WHOLE`].
	cut: u32,
	/// Which triangle it is, in the order they were gathered in.
	triangle: u32,
}

/// A face without holes.
const WHOLE: u32 = u32::MAX;

/// A triangle with a cut-out texture: where its corner and its edges are on it.
#[derive(Clone, Copy)]
struct Cut {
	corner: Vec2,
	along: Vec2,
	up: Vec2,
	mask: u32,
}

/// The holes of a cut-out texture: where its alpha is less than this.
struct Mask {
	picture: Arc<Picture>,
	least: f32,
}

/// Which [`Mask`] a material has, and which texture coordinates it is at.
#[derive(Clone, Copy)]
struct Holes {
	mask: u32,
	set: u8,
}

/// Triangles that follow each other and have one material.
struct Run<'a> {
	/// The first one, in the order they were gathered in.
	first: u32,
	arrays: Whole<'a>,
	/// Where its corners are in the asset's indices, and what they count from.
	first_index: u32,
	base_vertex: u32,
	paint: Arc<Paint>,
	double_sided: bool,
	thin: bool,
}

pub(super) struct Obstacles<'a> {
	tree: BoxTree,
	/// In the tree's order.
	faces: Vec<Face>,
	cuts: Vec<Cut>,
	masks: Vec<Mask>,
	runs: Vec<Run<'a>>,
}

pub(super) struct Hit {
	pub distance: f32,
	/// Out of the side that the ray meets. Unit length.
	pub normal: Vec3,
	/// Whether that side is the back, which the corners go around clockwise.
	pub is_back: bool,
}

/// A point on a surface.
pub(super) struct Spot {
	pub place: Vec3,
	pub normal: Vec3,
	/// Whether the other side is drawn too, and whether light from there comes
	/// through.
	pub double_sided: bool,
	pub thin: bool,
	/// Its face, and where on that, for [`Obstacles::color`].
	on: (usize, f32, f32),
}

/// The triangles of the things, before the tree sorts them.
#[derive(Default)]
struct Gathered<'a> {
	corners: Vec<Vec3>,
	/// For each triangle: its cut.
	cut: Vec<u32>,
	cuts: Vec<Cut>,
	masks: Vec<Mask>,
	runs: Vec<Run<'a>>,
	pictures: Pictures,
}

impl<'a> Obstacles<'a> {
	pub fn new(things: &[Standing<'a>]) -> Self {
		let mut gathered = Gathered::default();

		for thing in things {
			gathered.add(thing);
		}

		let Gathered {
			corners,
			cut,
			cuts,
			masks,
			runs,
			..
		} = gathered;

		let corners = corners.as_chunks::<3>().0;
		let (tree, order) = BoxTree::new(
			corners
				.iter()
				.map(|[a, b, c]| [a.min(*b).min(*c), a.max(*b).max(*c)]),
		);
		let faces = order
			.iter()
			.map(|index| {
				let [a, b, c] = corners[*index as usize].map(Vec3A::from);
				Face {
					corner: a,
					along: b - a,
					up: c - a,
					cut: cut[*index as usize],
					triangle: *index,
				}
			})
			.collect();

		Self {
			tree,
			faces,
			cuts,
			masks,
			runs,
		}
	}

	/// What a ray meets first.
	pub fn hit(&self, from: Vec3, toward: Vec3) -> Option<Hit> {
		let (face, distance) = self.walk::<false>(from, toward)?;
		let front = self.faces[face].normal();
		let is_back = front.dot(toward) > 0.0;

		Some(Hit {
			distance,
			normal: if is_back { -front } else { front },
			is_back,
		})
	}

	/// Whether anything is in the way.
	pub fn blocks(&self, from: Vec3, toward: Vec3) -> bool {
		self.walk::<true>(from, toward).is_some()
	}

	/// The area of all the triangles, in square metres.
	pub fn area(&self) -> f32 {
		self.faces.iter().map(Face::area).sum()
	}

	/// Points spread evenly over the surfaces, `each` of them for a square
	/// metre. `random` gives numbers from 0 to 1.
	pub fn spots(&self, each: f32, mut random: impl FnMut() -> f32, mut take: impl FnMut(Spot)) {
		let mut due = random();

		for (index, face) in self.faces.iter().enumerate() {
			// A broken face has no area that is a number.
			due += face.area().max(0.0) * each;

			while due >= 1.0 {
				due -= 1.0;
				let spot = self.spot(index, random(), random());
				spot.into_iter().for_each(&mut take);
			}
		}
	}

	/// The point of a face that `u` and `v` pick, each from 0 to 1, unless there
	/// is a hole.
	fn spot(&self, index: usize, u: f32, v: f32) -> Option<Spot> {
		let face = &self.faces[index];
		// They pick one of a parallelogram, whose other half folds onto the face.
		let (u, v) = if u + v > 1.0 {
			(1.0 - u, 1.0 - v)
		} else {
			(u, v)
		};
		let run = self.run(face);

		(!self.is_hole(face, u, v)).then(|| Spot {
			place: (face.corner + face.along * u + face.up * v).into(),
			normal: face.normal(),
			double_sided: run.double_sided,
			thin: run.thin,
			on: (index, u, v),
		})
	}

	/// How much of each colour of light the surface sends on at `spot`.
	pub fn color(&self, spot: &Spot) -> Color {
		let (face, u, v) = spot.on;
		let face = &self.faces[face];
		let run = self.run(face);
		let first = (run.first_index + (face.triangle - run.first) * 3) as usize;
		let corner = |index: usize| {
			let vertex = run.base_vertex + run.arrays.indices[first + index];
			&run.arrays.vertices[vertex as usize]
		};
		run.paint.at(&Point {
			place: spot.place,
			corners: [corner(0), corner(1), corner(2)],
			parts: [1.0 - u - v, u, v],
		})
	}

	/// The triangles that `face` is one of.
	fn run(&self, face: &Face) -> &Run<'a> {
		let after = self.runs.partition_point(|run| run.first <= face.triangle);
		&self.runs[after - 1]
	}

	fn is_hole(&self, face: &Face, u: f32, v: f32) -> bool {
		let Some(cut) = self.cuts.get(face.cut as usize) else {
			return false;
		};
		let Mask { picture, least } = &self.masks[cut.mask as usize];
		let [.., alpha] = picture.read(cut.corner + cut.along * u + cut.up * v);
		f32::from(alpha) < *least
	}

	/// The face a ray meets first and how far away, or any it meets.
	fn walk<const ANY: bool>(&self, from: Vec3, toward: Vec3) -> Option<(usize, f32)> {
		let ray = Ray::new(from, toward);
		let mut nearest = f32::INFINITY;
		let mut met = None;

		self.tree.visit(
			nearest,
			|min, max| ray.enter(min, max),
			|places| {
				if let Some((index, far)) = self.meet::<ANY>(places, &ray, nearest) {
					met = Some((index, far));
					nearest = far;
				}

				// Nothing is nearer than this, so the search ends.
				let is_done = ANY && met.is_some();
				if is_done { f32::NEG_INFINITY } else { nearest }
			},
		);

		met
	}

	/// The same for the faces at `places`, if one is nearer than `nearest`.
	fn meet<const ANY: bool>(
		&self,
		places: impl Iterator<Item = usize>,
		ray: &Ray,
		nearest: f32,
	) -> Option<(usize, f32)> {
		let mut met = places.filter_map(|index| {
			let face = &self.faces[index];
			let (far, u, v) = face.meet(ray.from, ray.toward)?;
			let is_there = far < nearest && !self.is_hole(face, u, v);
			is_there.then_some((index, far))
		});

		if ANY {
			met.next()
		} else {
			met.min_by(|(_, one), (_, other)| one.total_cmp(other))
		}
	}
}

struct Ray {
	from: Vec3A,
	toward: Vec3A,
	/// One over `toward`.
	inverse: Vec3A,
}

impl Ray {
	fn new(from: Vec3, toward: Vec3) -> Self {
		let toward = Vec3A::from(toward);
		Self {
			from: from.into(),
			toward,
			inverse: toward.recip(),
		}
	}

	/// Where it goes into a box, or infinity where it doesn't.
	fn enter(&self, min: Vec3, max: Vec3) -> f32 {
		let one = (Vec3A::from(min) - self.from) * self.inverse;
		let other = (Vec3A::from(max) - self.from) * self.inverse;
		let near = one.min(other).max_element().max(0.0);

		if near <= one.max(other).min_element() {
			near
		} else {
			f32::INFINITY
		}
	}
}

impl Face {
	/// Out of the side its corners go around anticlockwise. Unit length.
	fn normal(&self) -> Vec3 {
		self.along.cross(self.up).normalize_or_zero().into()
	}

	fn area(&self) -> f32 {
		self.along.cross(self.up).length() * 0.5
	}

	/// How far along the ray they meet, and where on the face. Both sides.
	fn meet(&self, from: Vec3A, toward: Vec3A) -> Option<(f32, f32, f32)> {
		let across = toward.cross(self.up);
		let inverse = self.along.dot(across).recip();
		let offset = from - self.corner;
		let turned = offset.cross(self.along);
		let u = offset.dot(across) * inverse;
		let v = toward.dot(turned) * inverse;
		let far = self.up.dot(turned) * inverse;
		// A face on edge gives numbers that fail one of these.
		(u >= 0.0 && v >= 0.0 && u + v <= 1.0 && far >= 0.0).then_some((far, u, v))
	}
}

impl<'a> Gathered<'a> {
	fn add(&mut self, thing: &Standing<'a>) {
		let asset = thing.asset;
		let moving: HashSet<&str> = thing.moving.iter().map(AsRef::as_ref).collect();
		let still = still_nodes(asset, &moving);
		let places = asset.rest_matrices();
		let mut materials = HashMap::new();

		// What has bones moves.
		let nodes = asset.nodes.iter().zip(places).zip(still);
		let nodes = nodes.filter(|((node, _), still)| *still && node.skin.is_none());
		let meshes =
			nodes.filter_map(|((node, place), _)| Some((&asset.meshes[node.mesh?], place)));

		for (mesh, place) in meshes {
			let place = thing.place * place;

			for primitive in &mesh.primitives {
				self.primitive(thing, primitive, &place, &mut materials);
			}
		}
	}

	/// Adds a part of a mesh, unless it is of glass or the like.
	fn primitive(
		&mut self,
		thing: &Standing<'a>,
		primitive: &Primitive,
		place: &Mat4,
		materials: &mut HashMap<usize, (Option<Holes>, Arc<Paint>)>,
	) {
		let asset = thing.asset;
		let material = &asset.materials[primitive.material];

		if material.alpha == AlphaMode::Blend || material.transmission > 0.0 {
			return;
		}

		let arrays = asset.whole();
		let (holes, paint) = materials.entry(primitive.material).or_insert_with(|| {
			let paint = Paint::new(asset, material, thing.place, &mut self.pictures);
			(self.holes(asset, material), Arc::new(paint))
		});
		self.runs.push(Run {
			first: self.cut.len() as u32,
			arrays: arrays.clone(),
			first_index: primitive.first_index,
			base_vertex: primitive.base_vertex,
			paint: Arc::clone(paint),
			double_sided: material.double_sided,
			thin: material.thin.is_some(),
		});
		let first = primitive.first_index as usize;
		let indices = &arrays.indices[first..][..primitive.index_count as usize];

		for corners in indices.as_chunks::<3>().0 {
			let corners =
				corners.map(|corner| &arrays.vertices[(primitive.base_vertex + corner) as usize]);
			self.triangle(place, corners, *holes);
		}
	}

	fn triangle(&mut self, place: &Mat4, corners: [&Vertex; 3], holes: Option<Holes>) {
		let cut = holes.map_or(WHOLE, |Holes { mask, set }| {
			let [a, b, c] = corners.map(|corner| uv(corner, set));
			self.cuts.push(Cut {
				corner: a,
				along: b - a,
				up: c - a,
				mask,
			});
			self.cuts.len() as u32 - 1
		});
		self.cut.push(cut);
		self.corners
			.extend(corners.map(|corner| place.transform_point3(Vec3::from(corner.position))));
	}

	/// The holes of a material, if it is cut out of its texture.
	fn holes(&mut self, asset: &Asset, material: &Material) -> Option<Holes> {
		let AlphaMode::Mask(cutoff) = material.alpha else {
			return None;
		};
		let TextureRef {
			image, tex_coord, ..
		} = material.base_color_texture?;
		let picture = self.pictures.get(&asset.images[image], OUTLINE);
		self.masks.push(Mask {
			picture,
			least: cutoff / material.base_color[3].max(1.0e-6) * 255.0,
		});
		Some(Holes {
			mask: self.masks.len() as u32 - 1,
			set: tex_coord,
		})
	}
}

/// Which of the asset's nodes neither move nor hang from one that does.
fn still_nodes(asset: &Asset, moving: &HashSet<&str>) -> Vec<bool> {
	let mut still = vec![false; asset.nodes.len()];
	let mut ahead = asset.roots.clone();

	while let Some(index) = ahead.pop() {
		let node = &asset.nodes[index];

		if !moving.contains(node.name.as_str()) {
			still[index] = true;
			ahead.extend(&node.children);
		}
	}

	still
}
