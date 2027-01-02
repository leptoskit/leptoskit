//! Normals that follow the surface of cloth.
//!
//! A vertex turns with its joints, and a shape may turn it further. Neither
//! says anything of its neighbours. Where the weights of the joints change along
//! the cloth it folds, and the light stays as if it had not.
//!
//! So each vertex learns when the model loads how its weights, and its place in
//! each shape, change along two directions of the surface: its tangent, and what
//! is square to that and to the normal. From these slopes the vertex shader
//! works out where both directions go in any pose, and what is square to them
//! there is the normal.

use std::collections::HashMap;
use std::ops::Range;

use glam::Mat2;
use glam::Vec2;
use glam::Vec3;
use glam::Vec4;

use crate::asset::Asset;
use crate::asset::MorphRange;
use crate::asset::Primitive;
use crate::asset::SkinVertex;
use crate::asset::Vertex;
use crate::gltf::LoadError;
use crate::morphs::Targets;
use crate::tangent::fallback_tangent;
use crate::tangent::pack_tangent;
use crate::upload::pack_morphs;

/// How far the slopes of a vertex may be from those of a surface around it.
/// Below it the triangles there have no area, or lie on each other.
const FLATTEST: f32 = 0.05;

impl Asset {
	/// Has the normals of these parts follow their surface as it moves, which is
	/// what light needs to show the folds of skirts, sleeves, and cloaks.
	///
	/// The normals that a file has for a shape are right for one pose at best.
	/// With this, they are worked out for the pose of each frame, from where the
	/// joints and the shapes put the neighbours of each vertex. The file then
	/// needs no normals for the shapes of these parts, and any it has are not
	/// read. At rest, each vertex keeps its own normal from the file.
	///
	/// Ask for it where folds are seen: cloth, close to the camera. Skin that
	/// bends only at its joints gains little. It takes a little time on the GPU
	/// for each vertex and each shape at work, and there 16 bytes for each vertex
	/// and again for each of its shapes. Parts that are not named cost nothing.
	///
	/// Parts go by the names in [`Self::node_names`]. A model that is
	/// [`Self::reloadable`] keeps its meshes from then on, unless this is a part of how
	/// it loads.
	///
	/// ```no_run
	/// # fn load(bytes: &[u8]) -> Result<(), leptoskit_3d::gltf::LoadError> {
	/// use leptoskit_3d::Asset;
	///
	/// let person = Asset::from_slice(bytes)?.with_surface_normals(["Skirt", "Shawl"])?;
	/// # Ok(())
	/// # }
	/// ```
	///
	/// # Errors
	///
	/// [`LoadError::Part`] if the model has no such part, or no joints move it.
	pub fn with_surface_normals(
		mut self,
		parts: impl IntoIterator<Item = impl AsRef<str>>,
	) -> Result<Self, LoadError> {
		self.keep();

		for part in parts {
			let mesh = self.skinned_mesh(part.as_ref())?;

			for index in 0..self.meshes[mesh].primitives.len() {
				self.follow_surface(mesh, index);
			}
		}

		Ok(self)
	}

	/// The mesh of the part with this name, which joints have to move.
	fn skinned_mesh(&self, part: &str) -> Result<usize, LoadError> {
		let node = self.node_named(part).map(|index| &self.nodes[index]);

		node.filter(|node| node.skin.is_some())
			.and_then(|node| node.mesh)
			.ok_or_else(|| {
				let skinned = self.nodes.iter().filter(|node| node.skin.is_some());
				let names: Vec<&str> = skinned.map(|node| node.name.as_str()).collect();
				LoadError::Part(format!(
					"joints move no part called {part:?}, only {names:?}"
				))
			})
	}

	/// Works out the slopes of a primitive that has none yet.
	fn follow_surface(&mut self, mesh: usize, index: usize) {
		let primitive = &self.meshes[mesh].primitives[index];
		let Some(skin) = primitive.skin_base.filter(|_| primitive.slopes.is_none()) else {
			return;
		};
		let count = primitive.vertex_count as usize;
		let morph = primitive.morph;
		let vertices = &mut self.vertices[primitive.base_vertex as usize..][..count];
		vertices.iter_mut().for_each(mend_tangent);
		let surface = Surface::new(self, primitive);
		let skin = &mut self.skin_vertices[skin as usize..][..count];
		surface.borrow_joints(skin);

		let weights = (0..count).map(|vertex| {
			let joints = skin[vertex].joints;
			let own = weights_of(&skin[vertex], joints);
			let slopes = surface.slopes(vertex, |other| weights_of(&skin[other], joints));
			both(slopes.map(|slope| balanced(slope, own).truncate()))
		});
		let mut packed = vec![[0; 4]; count];
		pack_morphs(&weights.collect::<Vec<_>>(), &mut packed);

		let shapes = morph.map_or(0..0, MorphRange::targets);
		let mut targets = Targets::default();

		for target in shapes {
			let moves = self.morphs.whole(target, count);
			let moves = |vertex: usize| {
				let [x, y, z, ..] = moves[vertex];
				Vec4::new(x, y, z, 0.0)
			};
			let slopes: Vec<[f32; 9]> = (0..count)
				.map(|vertex| {
					let [along, across] = surface.slopes(vertex, moves);
					let [x, y, z, _] = moves(vertex).to_array();
					[
						x, y, z, along.x, along.y, along.z, across.x, across.y, across.z,
					]
				})
				.collect();
			targets.push(&slopes);
		}

		targets.shrink();
		let after = self.slopes().map(|slopes| slopes.first + slopes.texels());
		let first = after.max().unwrap_or(self.morphs.vertices() as u32);
		self.meshes[mesh].primitives[index].slopes = Some(Slopes {
			first,
			weights: packed,
			targets,
		});
	}
}

/// How a primitive changes along its surface.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Slopes {
	/// Their first texel, after the morph targets of the asset. There is one for
	/// each vertex with the slopes of its weights, and then one for each vertex
	/// with the slopes of a target, target after target.
	pub first: u32,
	/// The texel of each vertex's weights, with room for two more halves: the
	/// last of each four.
	pub weights: Vec<[u32; 4]>,
	/// For each vertex, target after target: where the target takes it, and how
	/// that changes along both directions of the surface.
	pub targets: Targets<9>,
}

fn both([along, across]: [Vec3; 2]) -> [f32; 6] {
	[along.x, along.y, along.z, across.x, across.y, across.z]
}

impl Slopes {
	fn texels(&self) -> u32 {
		(self.weights.len() * (1 + self.targets.len())) as u32
	}

	/// Adds its texels to `texels`.
	pub fn pack(&self, texels: &mut Vec<[u32; 4]>) {
		let count = self.weights.len();
		texels.extend(&self.weights);

		for target in 0..self.targets.len() {
			let start = texels.len();
			texels.resize(start + count, [0; 4]);
			self.targets.visit(target, 0..count, |first, deltas| {
				let slopes: Vec<[f32; 6]> = deltas
					.iter()
					.map(|[_, _, _, slopes @ ..]| *slopes)
					.collect();
				pack_morphs(&slopes, &mut texels[start + first..][..slopes.len()]);
			});
		}
	}
}

/// How much a vertex follows each of `joints`. One that is named twice counts
/// where it comes first.
fn weights_of(vertex: &SkinVertex, joints: [u16; 4]) -> Vec4 {
	let weights = [0, 1, 2, 3].map(|slot| {
		if joints[..slot].contains(&joints[slot]) {
			return 0.0;
		}

		let own = vertex.joints.iter().zip(vertex.weights);
		own.filter(|(joint, _)| **joint == joints[slot])
			.map(|(_, weight)| f32::from(weight) / f32::from(u16::MAX))
			.sum()
	});
	Vec4::from_array(weights)
}

/// The slopes of a vertex's weights without the last. Weights always add up to
/// one, so it is what the others leave. A joint of a neighbour that there was no
/// place for is taken to go where the vertex does.
fn balanced(slope: Vec4, weights: Vec4) -> Vec4 {
	let slope = slope - weights * slope.element_sum();
	slope.truncate().extend(0.0)
}

/// The vertices of a primitive with what is around them.
struct Surface {
	/// Where the neighbours of each vertex are in `neighbours`.
	around: Vec<Range<usize>>,
	/// A vertex, and its share in how something changes along the tangent and
	/// along what is square to it.
	neighbours: Vec<(usize, Vec2)>,
}

impl Surface {
	fn new(asset: &Asset, primitive: &Primitive) -> Self {
		let vertices = &asset.vertices[primitive.base_vertex as usize..];
		let vertices = &vertices[..primitive.vertex_count as usize];
		let indices = &asset.indices[primitive.first_index as usize..];
		let indices = &indices[..primitive.index_count as usize];
		let same = without_seams(vertices);
		let edges = edges(indices, &same);
		let mut neighbours = Vec::with_capacity(edges.len());
		let around = vertices.iter().zip(&same).map(|(vertex, same)| {
			let first = edges.partition_point(|[from, _]| from < same);
			let edges = edges[first..].iter().take_while(|[from, _]| from == same);
			let start = neighbours.len();
			neighbours.extend(shares(vertex, vertices, edges.map(|[_, to]| *to)));
			start..neighbours.len()
		});
		let around = around.collect();
		Self { around, neighbours }
	}

	/// The vertices around `vertex`, with their shares.
	fn around(&self, vertex: usize) -> &[(usize, Vec2)] {
		&self.neighbours[self.around[vertex].clone()]
	}

	/// How `value` changes from `vertex` along both directions, for each metre or
	/// whatever the mesh is measured in.
	fn slopes(&self, vertex: usize, value: impl Fn(usize) -> Vec4) -> [Vec4; 2] {
		let own = value(vertex);
		let mut slopes = [Vec4::ZERO; 2];

		for (other, share) in self.around(vertex) {
			let change = value(*other) - own;
			slopes[0] += change * share.x;
			slopes[1] += change * share.y;
		}

		slopes
	}

	/// Puts joints that only its neighbours follow where a vertex has a joint
	/// to spare. They weigh nothing there, but the shader then knows where they
	/// take the neighbours.
	fn borrow_joints(&self, skin: &mut [SkinVertex]) {
		let from = skin.to_vec();

		for (vertex, own) in skin.iter_mut().enumerate() {
			for slot in 0..4 {
				if own.weights[slot] > 0 {
					continue;
				}

				let followed = |joint: u16| {
					let mut held = own.joints.iter().zip(own.weights).enumerate();
					held.any(|(at, (held, weight))| *held == joint && (weight > 0 || at < slot))
				};
				let around = self.around(vertex).iter().map(|(other, _)| &from[*other]);
				let joints = around.flat_map(|other| other.weights.into_iter().zip(other.joints));
				let strongest = joints
					.filter(|(weight, joint)| *weight > 0 && !followed(*joint))
					.max();

				if let Some((_, joint)) = strongest {
					own.joints[slot] = joint;
				}
			}
		}
	}
}

/// For each vertex, the first one at its place with its normal. A seam in the
/// texture has two of each, and the surface goes on across it.
fn without_seams(vertices: &[Vertex]) -> Vec<usize> {
	let mut first = HashMap::with_capacity(vertices.len());
	let place = |vertex: &Vertex| {
		let normal = vertex.normal.map(|value| (value * 1000.0).round() as i32);
		(vertex.position.map(f32::to_bits), normal)
	};

	vertices
		.iter()
		.enumerate()
		.map(|(index, vertex)| *first.entry(place(vertex)).or_insert(index))
		.collect()
}

/// The edges of the triangles from each of their ends, in order.
fn edges(indices: &[u32], same: &[usize]) -> Vec<[usize; 2]> {
	let mut edges: Vec<[usize; 2]> = indices
		.as_chunks::<3>()
		.0
		.iter()
		.map(|corners| corners.map(|corner| same[corner as usize]))
		.flat_map(|[a, b, c]| [[a, b], [b, a], [b, c], [c, b], [c, a], [a, c]])
		.filter(|[from, to]| from != to)
		.collect();
	edges.sort_unstable();
	edges.dedup();
	edges
}

/// The share of each vertex of `around` in how something changes from `vertex`
/// along its tangent and along what is square to it: the slopes of the plane
/// that fits best, with the surface around the vertex rolled out flat. None when
/// there is no such plane.
fn shares(
	vertex: &Vertex,
	vertices: &[Vertex],
	around: impl Iterator<Item = usize>,
) -> Vec<(usize, Vec2)> {
	let [along, across] = directions(vertex);
	let flat = |edge: Vec3| Vec2::new(edge.dot(along), edge.dot(across));
	let from = Vec3::from(vertex.position);
	let edges: Vec<(usize, Vec3)> = around
		.map(|other| (other, Vec3::from(vertices[other].position) - from))
		.collect();

	// Near ones count for more, by the square of how near they are.
	let spread = edges.iter().fold(Mat2::ZERO, |spread, (_, edge)| {
		let toward = flat(*edge).normalize_or_zero();
		spread + Mat2::from_cols(toward * toward.x, toward * toward.y)
	});
	let steadied =
		spread + Mat2::from_diagonal(Vec2::splat(spread.x_axis.x + spread.y_axis.y)) * 1e-3;
	let fit = steadied.inverse();
	let shares = edges.iter().map(|(other, edge)| {
		let toward = flat(*edge).normalize_or_zero();
		(*other, fit * toward / edge.length().max(f32::MIN_POSITIVE))
	});
	let shares: Vec<(usize, Vec2)> = shares.collect();

	// What they make of the surface at rest has to be the two directions, so
	// that it keeps its normal.
	let rest = edges.iter().zip(&shares);
	let rest = rest.fold(Mat2::ZERO, |rest, ((_, edge), (_, share))| {
		let edge = flat(*edge);
		rest + Mat2::from_cols(*share * edge.x, *share * edge.y)
	});

	if !rest.is_finite() || rest.determinant() < FLATTEST {
		return Vec::new();
	}

	let straight = rest.inverse() * along.length_squared();
	let shares = shares.into_iter();
	shares
		.map(|(other, share)| (other, straight * share))
		.collect()
}

/// Gives a vertex another tangent if its own points along its normal, as those
/// of a broken file may. The surface has no direction there otherwise.
fn mend_tangent(vertex: &mut Vertex) {
	if directions(vertex)[0].length_squared() < FLATTEST {
		let tangent = fallback_tangent(Vec3::from(vertex.normal));
		vertex.tangent = pack_tangent(tangent.extend(1.0));
	}
}

/// The two directions of the surface, as the shader has them.
fn directions(vertex: &Vertex) -> [Vec3; 2] {
	let normal = Vec3::from(vertex.normal);
	let [x, y, z, _] = vertex.tangent.map(|value| f32::from(value) / 127.0);
	let tangent = Vec3::new(x, y, z);
	let along = tangent - normal * normal.dot(tangent);
	[along, normal.cross(along)]
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A vertex of the plane that faces +z, with its tangent along +x.
	fn vertex(x: f32, y: f32) -> Vertex {
		Vertex {
			position: [x, y, 0.0],
			normal: [0.0, 0.0, 1.0],
			uv: [0.0; 4],
			color: [255; 4],
			tangent: [127, 0, 0, 127],
		}
	}

	/// The surface of these triangles.
	fn surface(vertices: Vec<Vertex>, indices: Vec<u32>) -> Surface {
		let primitive = Primitive {
			base_vertex: 0,
			vertex_count: vertices.len() as u32,
			first_index: 0,
			index_count: indices.len() as u32,
			material: 0,
			bounds: crate::asset::Aabb::EMPTY,
			skin_base: Some(0),
			morph: None,
			slopes: None,
			has_open_edges: false,
			bvh: crate::bvh::MeshBvh::default(),
		};
		let asset = Asset {
			vertices,
			indices,
			..Asset::default()
		};
		Surface::new(&asset, &primitive)
	}

	/// Four uneven triangles around a vertex, the first, which a seam cuts in two:
	/// the last is a copy of it, and has the last two triangles.
	fn fan() -> (Vec<Vertex>, Vec<u32>) {
		let corners = [
			(0.1, 0.0),
			(1.0, 0.1),
			(0.0, 0.5),
			(-2.0, -0.1),
			(0.2, -1.0),
		];
		let mut vertices: Vec<Vertex> = corners.map(|(x, y)| vertex(x, y)).to_vec();
		vertices.push(vertices[0]);
		(vertices, vec![0, 1, 2, 0, 2, 3, 5, 3, 4, 5, 4, 1])
	}

	#[test]
	fn slopes_are_those_of_the_plane_and_go_on_across_a_seam() {
		let (vertices, indices) = fan();
		let points: Vec<[f32; 3]> = vertices.iter().map(|vertex| vertex.position).collect();
		let surface = surface(vertices, indices);
		let value = |vertex: usize| {
			let [x, y, _] = points[vertex];
			Vec4::new(3.0 * x - 2.0 * y, y, 7.0, -x)
		};

		for vertex in [0, 5] {
			let slopes = surface.slopes(vertex, value);
			assert!(slopes[0].abs_diff_eq(Vec4::new(3.0, 0.0, 0.0, -1.0), 1e-4));
			assert!(slopes[1].abs_diff_eq(Vec4::new(-2.0, 1.0, 0.0, 0.0), 1e-4));
		}
	}

	#[test]
	fn a_hard_edge_is_no_seam() {
		let one = vertex(0.0, 0.0);
		let edge = Vertex {
			normal: [0.0, 0.6, 0.8],
			..one
		};
		assert_eq!(without_seams(&[one, edge, one]), [0, 1, 0]);
	}

	#[test]
	fn a_vertex_with_no_surface_around_it_has_no_slopes() {
		// All in one line, and one at the same place as another.
		let line = [0.0, 1.0, 2.0].map(|x| vertex(x, 0.0)).to_vec();
		let of_line = surface(line, vec![0, 1, 2]);
		let alone = surface(vec![vertex(0.0, 0.0); 3], vec![0, 1, 2]);
		let steep = |vertex: usize| Vec4::splat(vertex as f32);

		for vertex in 0..3 {
			assert_eq!(of_line.slopes(vertex, steep), [Vec4::ZERO; 2]);
			assert_eq!(alone.slopes(vertex, steep), [Vec4::ZERO; 2]);
		}
	}

	#[test]
	fn a_vertex_knows_the_joints_of_its_neighbours() {
		let (vertices, indices) = fan();
		let surface = surface(vertices, indices);
		let follows = |joints, weights| SkinVertex { joints, weights };
		let all = u16::MAX;
		let mut skin = [
			follows([9, 8, 0, 0], [0, all, 0, 0]),
			follows([8, 0, 0, 0], [all, 0, 0, 0]),
			follows([6, 8, 0, 0], [all / 3, all / 3 * 2, 0, 0]),
			follows([7, 0, 0, 0], [all, 0, 0, 0]),
			follows([5, 6, 0, 0], [all / 3 * 2, all / 3, 0, 0]),
			follows([9, 8, 0, 0], [0, all, 0, 0]),
		];
		surface.borrow_joints(&mut skin);
		assert_eq!(skin[0], follows([7, 8, 5, 6], [0, all, 0, 0]));
		assert_eq!(skin[5], skin[0]);

		// A joint named twice counts once.
		let twice = follows([4, 4, 0, 0], [all / 5, all / 5 * 4, 0, 0]);
		assert_eq!(
			weights_of(&twice, [4, 0, 4, 1]).to_array(),
			[1.0, 0.0, 0.0, 0.0]
		);
	}

	#[test]
	fn a_tangent_along_the_normal_is_mended() {
		let mut broken = vertex(0.0, 0.0);
		broken.tangent = [0, 0, 127, 127];
		mend_tangent(&mut broken);
		assert!((directions(&broken)[0].length() - 1.0).abs() < 0.02);

		let whole = vertex(0.0, 0.0);
		let mut same = whole;
		mend_tangent(&mut same);
		assert_eq!(same, whole);
	}
}
