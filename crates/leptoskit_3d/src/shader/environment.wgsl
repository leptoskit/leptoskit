// Light from the surroundings: the environment map for reflections, and its
// spherical harmonics for diffuse light.
//
// These functions are the only way a shader reads the environment. Another
// shader can use them too, as water does with bindings of its own: it joins
// `globals.wgsl` and this module, and binds `globals`, `environment`, and
// `environment_sampler` in any group. The renderer's own group of globals has them
// at 0, 1, and 2.
//
// This light is given before the scene's strength for it, `globals.light_color.w`.

// The light a surface facing `n` gathers from all around, over pi: what a white
// one sends back. Under an even sky it is the sky's own brightness.
fn irradiance(n: vec3<f32>) -> vec3<f32> {
	let sh = globals.sh;
	return max(vec3<f32>(0.0),
		sh[0].rgb
		+ sh[1].rgb * n.y + sh[2].rgb * n.z + sh[3].rgb * n.x
		+ sh[4].rgb * n.x * n.y + sh[5].rgb * n.y * n.z
		+ sh[6].rgb * (3.0 * n.z * n.z - 1.0)
		+ sh[7].rgb * n.x * n.z + sh[8].rgb * (n.x * n.x - n.y * n.y));
}

// The same light averaged over every direction, for flat ambient shading.
fn average_irradiance() -> vec3<f32> {
	return globals.sh[0].rgb;
}

// The light that comes from `direction`, blurred as a surface of `roughness`
// (0 to 1) reflects it.
fn sky_radiance(direction: vec3<f32>, roughness: f32) -> vec3<f32> {
	return textureSampleLevel(environment, environment_sampler, direction, roughness * globals.params.w).rgb;
}
