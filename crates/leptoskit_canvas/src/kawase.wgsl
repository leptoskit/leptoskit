// Dual Kawase 5-tap downsample, 8-tap weighted upsample, and direct fullscreen
// blit shaders. Pure uniform + 2D texture bindings (zero storage buffers) for
// universal Metal, Vulkan, Direct3D 12, and WebGL2 / GLES 3.0 portability.

struct KawaseParams {
	// (1/src_width, 1/src_height, offset, unused)
	texel_offset: vec4<f32>,
};

@group(0) @binding(0) var<uniform> kawase: KawaseParams;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;

struct FsTriOut {
	@builtin(position) pos: vec4<f32>,
	@location(0) uv: vec2<f32>,
};

@vertex
fn vs_fs_tri(@builtin(vertex_index) vi: u32) -> FsTriOut {
	let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
	var o: FsTriOut;
	o.pos = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
	o.uv = uv;
	return o;
}

// 5-tap Dual Kawase downsample.
@fragment
fn fs_kawase_down(i: FsTriOut) -> @location(0) vec4<f32> {
	let hp = kawase.texel_offset.xy * kawase.texel_offset.z;
	var sum = textureSampleLevel(src_tex, linear_sampler, i.uv, 0.0) * 4.0;
	sum = sum + textureSampleLevel(src_tex, linear_sampler, i.uv - hp, 0.0);
	sum = sum + textureSampleLevel(src_tex, linear_sampler, i.uv + hp, 0.0);
	sum = sum + textureSampleLevel(src_tex, linear_sampler, i.uv + vec2<f32>(hp.x, -hp.y), 0.0);
	sum = sum + textureSampleLevel(src_tex, linear_sampler, i.uv + vec2<f32>(-hp.x, hp.y), 0.0);
	return sum * 0.125;
}

// 8-tap weighted Dual Kawase upsample.
@fragment
fn fs_kawase_up(i: FsTriOut) -> @location(0) vec4<f32> {
	let hp = kawase.texel_offset.xy * kawase.texel_offset.z;
	var sum = textureSampleLevel(src_tex, linear_sampler, i.uv + vec2<f32>(-hp.x * 2.0, 0.0), 0.0);
	sum = sum + textureSampleLevel(src_tex, linear_sampler, i.uv + vec2<f32>(-hp.x, hp.y), 0.0) * 2.0;
	sum = sum + textureSampleLevel(src_tex, linear_sampler, i.uv + vec2<f32>(0.0, hp.y * 2.0), 0.0);
	sum = sum + textureSampleLevel(src_tex, linear_sampler, i.uv + vec2<f32>(hp.x, hp.y), 0.0) * 2.0;
	sum = sum + textureSampleLevel(src_tex, linear_sampler, i.uv + vec2<f32>(hp.x * 2.0, 0.0), 0.0);
	sum = sum + textureSampleLevel(src_tex, linear_sampler, i.uv + vec2<f32>(hp.x, -hp.y), 0.0) * 2.0;
	sum = sum + textureSampleLevel(src_tex, linear_sampler, i.uv + vec2<f32>(0.0, -hp.y * 2.0), 0.0);
	sum = sum + textureSampleLevel(src_tex, linear_sampler, i.uv + vec2<f32>(-hp.x, -hp.y), 0.0) * 2.0;
	return sum * (1.0 / 12.0);
}

// Direct 1:1 fullscreen blit from offscreen level-0 texture onto final target.
@fragment
fn fs_blit(i: FsTriOut) -> @location(0) vec4<f32> {
	let dims = vec2<i32>(textureDimensions(src_tex));
	let coord = clamp(vec2<i32>(floor(i.pos.xy)), vec2<i32>(0), dims - vec2<i32>(1));
	return textureLoad(src_tex, coord, 0);
}
