// Local implementations until the shared lighting module lands. Radiance
// and direct illuminance already have the frame's exposure applied.
@group(0) @binding(1) var linear: sampler;
@group(0) @binding(5) var sky: texture_2d<f32>;

fn sky_radiance(direction:vec3f, roughness:f32) -> vec3f {
    let uv=vec2f(atan2(direction.z,direction.x+1.e-8)*0.15915494,
                -asin(clamp(direction.y,-1.,1.))*0.31830989)+0.5;
    return textureSampleLevel(sky,linear,uv,roughness*5.).rgb;
}

fn irradiance(normal:vec3f)->vec3f {
    return sky_radiance(normal,1.);
}

fn haze(color:vec3f,world_position:vec3f)->vec3f {
    return color;
}

fn sun_visibility(world_position:vec3f,normal:vec3f,view_depth:f32)->f32 {
    return 1.;
}
