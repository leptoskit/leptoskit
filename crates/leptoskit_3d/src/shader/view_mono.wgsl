// One view per pass: its globals, and the entry points.

@group(0) @binding(0) var<uniform> globals: Globals;

@vertex
fn vs_static(vertex: Vertex, instance: Instance) -> Varyings {
	return on_ground(static_vertex(vertex, instance), instance.params.x);
}

@vertex
fn vs_skinned(vertex: Vertex, skin: Skin, instance: Instance) -> Varyings {
	return on_ground(skinned_vertex(vertex, skin, instance), NONE);
}

@vertex
fn vs_static_slim(vertex: Vertex, instance: SlimInstance) -> SlimVaryings {
	return static_vertex_slim(vertex, instance);
}

@vertex
fn vs_skinned_slim(vertex: Vertex, skin: Skin, instance: SlimInstance) -> SlimVaryings {
	return skinned_vertex_slim(vertex, skin, instance);
}

@vertex
fn vs_static_compact(vertex: CompactVertex, instance: CompactInstance) -> CompactVaryings {
	return static_vertex_compact(vertex, instance);
}

@vertex
fn vs_skinned_compact(vertex: CompactVertex, skin: Skin, instance: CompactInstance) -> CompactVaryings {
	return skinned_vertex_compact(vertex, skin, instance);
}

@vertex
fn vs_static_compact_normal(
	vertex: CompactNormalVertex,
	instance: CompactInstance,
) -> CompactNormalVaryings {
	return static_vertex_compact_normal(vertex, instance);
}

@vertex
fn vs_skinned_compact_normal(
	vertex: CompactNormalVertex,
	skin: Skin,
	instance: CompactInstance,
) -> CompactNormalVaryings {
	return skinned_vertex_compact_normal(vertex, skin, instance);
}

@fragment
fn fs_mesh(in: Varyings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
	return mesh_fragment(in, front);
}

@fragment
fn fs_mesh_solid(in: Varyings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
	return mesh_fragment_solid(in, front);
}

@fragment
fn fs_mesh_covered(in: Varyings, @builtin(front_facing) front: bool) -> Covered {
	return covered_samples(mesh_fragment(in, front));
}

@fragment
fn fs_mesh_slim(in: SlimVaryings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
	return mesh_fragment(unpack_slim(in), front);
}

@fragment
fn fs_mesh_solid_slim(in: SlimVaryings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
	return mesh_fragment_solid(unpack_slim(in), front);
}

@fragment
fn fs_mesh_covered_slim(in: SlimVaryings, @builtin(front_facing) front: bool) -> Covered {
	return covered_samples(mesh_fragment(unpack_slim(in), front));
}

@fragment
fn fs_mesh_compact(in: CompactVaryings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
	return mesh_fragment(unpack_compact(in), front);
}

@fragment
fn fs_mesh_solid_compact(in: CompactVaryings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
	return mesh_fragment_solid(unpack_compact(in), front);
}

@fragment
fn fs_mesh_covered_compact(in: CompactVaryings, @builtin(front_facing) front: bool) -> Covered {
	return covered_samples(mesh_fragment(unpack_compact(in), front));
}

@fragment
fn fs_mesh_compact_normal(in: CompactNormalVaryings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
	return mesh_fragment(unpack_compact_normal(in), front);
}

@fragment
fn fs_mesh_solid_compact_normal(in: CompactNormalVaryings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
	return mesh_fragment_solid(unpack_compact_normal(in), front);
}

@fragment
fn fs_mesh_covered_compact_normal(in: CompactNormalVaryings, @builtin(front_facing) front: bool) -> Covered {
	return covered_samples(mesh_fragment(unpack_compact_normal(in), front));
}

@vertex
fn vs_outline_static(
	vertex: OutlineVertex,
	instance: OutlineInstance,
	@location(15) ink_vertex: vec4<f32>,
) -> OutlineVaryings {
	return outline_static_vertex(vertex, instance, ink_vertex);
}

@vertex
fn vs_outline_skinned(
	vertex: OutlineVertex,
	skin: Skin,
	instance: OutlineInstance,
	@location(15) ink_vertex: vec4<f32>,
) -> OutlineVaryings {
	return outline_skinned_vertex(vertex, skin, instance, ink_vertex);
}

@fragment
fn fs_outline(in: OutlineVaryings) -> @location(0) vec4<f32> {
	return outline_fragment(in);
}

@fragment
fn fs_outline_solid(in: OutlineVaryings) -> @location(0) vec4<f32> {
	return outline_solid_fragment(in);
}

@vertex
fn vs_knockout_static(
	vertex: KnockoutVertex,
	instance: KnockoutInstance,
	@location(15) ink_vertex: vec4<f32>,
) -> KnockoutVaryings {
	return knockout_static_vertex(vertex, instance, ink_vertex);
}

@vertex
fn vs_knockout_skinned(
	vertex: KnockoutVertex,
	skin: Skin,
	instance: KnockoutInstance,
	@location(15) ink_vertex: vec4<f32>,
) -> KnockoutVaryings {
	return knockout_skinned_vertex(vertex, skin, instance, ink_vertex);
}

@fragment
fn fs_knockout(in: KnockoutVaryings) -> @location(0) vec4<f32> {
	return knockout_fragment(in);
}

@fragment
fn fs_knockout_solid(in: KnockoutVaryings) -> @location(0) vec4<f32> {
	return knockout_solid_fragment(in);
}

@vertex
fn vs_sky(@builtin(vertex_index) index: u32) -> SkyVaryings {
	return sky_vertex(index);
}

@fragment
fn fs_sky(in: SkyVaryings) -> @location(0) vec4<f32> {
	return sky_fragment(in);
}

@vertex
fn vs_shadow(@builtin(vertex_index) index: u32, instance: ShadowInstance) -> ShadowVaryings {
	return ground_shadow_vertex(index, instance);
}

@fragment
fn fs_shadow(in: ShadowVaryings) -> @location(0) vec4<f32> {
	return ground_shadow_fragment(in);
}
