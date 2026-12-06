// GPU Compute Particle System (`RenderTier::Modern`).
//
// Simulates up to millions of GPU particles in parallel with gravity, drag,
// 3D divergence-free curl-noise turbulence, floor plane collision bounce, and
// deterministic emission recycling.

struct Particle {
	// xyz = world position, w = current age (seconds).
	pos_age: vec4<f32>,
	// xyz = world velocity (m/s), w = max lifetime (seconds; <= 0 means dead).
	vel_life: vec4<f32>,
	// Linear RGBA color (alpha modulated over lifetime).
	color: vec4<f32>,
	// x = size, y = base_alpha, z = seed, w = flags.
	extra: vec4<f32>,
}

struct ParticleUniforms {
	// xyz = gravity vector (m/s^2), w = dt (seconds).
	gravity_dt: vec4<f32>,
	// x = linear_drag, y = curl_strength, z = curl_freq, w = time.
	turbulence: vec4<f32>,
	// x = floor_y, y = bounce_restitution, z = floor_enabled (0/1), w = particle_count (f32).
	collision: vec4<f32>,
	// xyz = emitter origin, w = respawn_enabled (0/1).
	emitter_origin: vec4<f32>,
	// xyz = initial velocity bias, w = initial velocity spread.
	emitter_vel: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: ParticleUniforms;
@group(0) @binding(1) var<storage, read_write> particles: array<Particle>;

fn hash31(p: vec3<f32>) -> f32 {
	var p3 = fract(p * 0.1031);
	p3 += dot(p3, p3.yzx + 33.33);
	return fract((p3.x + p3.y) * p3.z);
}

fn value_noise(p: vec3<f32>) -> f32 {
	let i = floor(p);
	let f = fract(p);
	let u = f * f * (3.0 - 2.0 * f);
	let n000 = hash31(i + vec3<f32>(0.0, 0.0, 0.0));
	let n100 = hash31(i + vec3<f32>(1.0, 0.0, 0.0));
	let n010 = hash31(i + vec3<f32>(0.0, 1.0, 0.0));
	let n110 = hash31(i + vec3<f32>(1.0, 1.0, 0.0));
	let n001 = hash31(i + vec3<f32>(0.0, 0.0, 1.0));
	let n101 = hash31(i + vec3<f32>(1.0, 0.0, 1.0));
	let n011 = hash31(i + vec3<f32>(0.0, 1.0, 1.0));
	let n111 = hash31(i + vec3<f32>(1.0, 1.0, 1.0));
	let nx00 = mix(n000, n100, u.x);
	let nx10 = mix(n010, n110, u.x);
	let nx01 = mix(n001, n101, u.x);
	let nx11 = mix(n011, n111, u.x);
	return mix(mix(nx00, nx10, u.y), mix(nx01, nx11, u.y), u.z);
}

// Finite-difference divergence-free 3D curl of a 3-channel noise potential.
fn curl_noise(p: vec3<f32>) -> vec3<f32> {
	let e = 0.05;
	let dx = vec3<f32>(e, 0.0, 0.0);
	let dy = vec3<f32>(0.0, e, 0.0);
	let dz = vec3<f32>(0.0, 0.0, e);

	let p_off_y = vec3<f32>(31.416, -47.853, 12.679);
	let p_off_z = vec3<f32>(-19.231, 63.112, -28.904);

	let d_z_dy = (value_noise(p + p_off_z + dy) - value_noise(p + p_off_z - dy)) / (2.0 * e);
	let d_y_dz = (value_noise(p + p_off_y + dz) - value_noise(p + p_off_y - dz)) / (2.0 * e);
	let d_x_dz = (value_noise(p + dz) - value_noise(p - dz)) / (2.0 * e);
	let d_z_dx = (value_noise(p + p_off_z + dx) - value_noise(p + p_off_z - dx)) / (2.0 * e);
	let d_y_dx = (value_noise(p + p_off_y + dx) - value_noise(p + p_off_y - dx)) / (2.0 * e);
	let d_x_dy = (value_noise(p + dy) - value_noise(p - dy)) / (2.0 * e);

	return vec3<f32>(d_z_dy - d_y_dz, d_x_dz - d_z_dx, d_y_dx - d_x_dy);
}

@compute @workgroup_size(64, 1, 1)
fn cs_particle_step(@builtin(global_invocation_id) gid: vec3<u32>) {
	let idx = gid.x;
	if (idx >= u32(params.collision.w)) {
		return;
	}
	var p = particles[idx];
	let dt = max(params.gravity_dt.w, 0.0);
	var age = p.pos_age.w + dt;
	let life = p.vel_life.w;

	if (life <= 0.0 || age >= life) {
		if (params.emitter_origin.w > 0.5) {
			let s = p.extra.z + params.turbulence.w;
			let rx = hash31(vec3<f32>(f32(idx), s, 1.0)) * 2.0 - 1.0;
			let ry = hash31(vec3<f32>(f32(idx), s, 2.0)) * 2.0 - 1.0;
			let rz = hash31(vec3<f32>(f32(idx), s, 3.0)) * 2.0 - 1.0;
			p.pos_age = vec4<f32>(params.emitter_origin.xyz, 0.0);
			p.vel_life = vec4<f32>(
				params.emitter_vel.xyz + vec3<f32>(rx, ry, rz) * params.emitter_vel.w,
				max(life, 1.0),
			);
			p.color.a = p.extra.y;
			particles[idx] = p;
		} else {
			p.pos_age.w = max(life, 0.0);
			p.color.a = 0.0;
			particles[idx] = p;
		}
		return;
	}

	var pos = p.pos_age.xyz;
	var vel = p.vel_life.xyz;

	// Gravity + optional divergence-free curl turbulence.
	vel += params.gravity_dt.xyz * dt;
	if (params.turbulence.y > 0.0) {
		let curl = curl_noise(pos * max(params.turbulence.z, 0.05) + vec3<f32>(0.0, params.turbulence.w * 0.25, 0.0));
		vel += curl * params.turbulence.y * dt;
	}
	// Exponential drag damping.
	vel *= clamp(1.0 - params.turbulence.x * dt, 0.0, 1.0);
	pos += vel * dt;

	// Floor plane bounce with restitution & friction.
	if (params.collision.z > 0.5 && pos.y < params.collision.x) {
		pos.y = params.collision.x;
		if (vel.y < 0.0) {
			vel.y = -vel.y * clamp(params.collision.y, 0.0, 1.0);
			vel.x *= 0.85;
			vel.z *= 0.85;
		}
	}

	let t = clamp(age / max(life, 1.0e-4), 0.0, 1.0);
	p.pos_age = vec4<f32>(pos, age);
	p.vel_life = vec4<f32>(vel, life);
	p.color.a = p.extra.y * (1.0 - t * t);
	particles[idx] = p;
}
