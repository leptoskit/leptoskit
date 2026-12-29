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
    // Four directions on the cosine-weighted hemisphere, at the median
    // polar angle. For uniform radiance L the integral is exactly pi * L.
    let axis=select(vec3f(0.,1.,0.),vec3f(1.,0.,0.),abs(normal.y)>0.9);
    let u=normalize(cross(axis,normal));
    let v=cross(normal,u);
    return 0.78539816*(sky_radiance(normalize(normal+u),1.)+sky_radiance(normalize(normal-u),1.)
                      +sky_radiance(normalize(normal+v),1.)+sky_radiance(normalize(normal-v),1.));
}

fn haze(color:vec3f,world_position:vec3f)->vec3f {
    return color;
}

fn sun_visibility(world_position:vec3f,normal:vec3f,view_depth:f32)->f32 {
    return 1.;
}

// Water-specific lighting. Replace only the environment functions above
// when the main renderer supplies irradiance and shadow visibility.
fn direct_light(point:vec3f,normal:vec3f)->vec3f {
    let view_depth=(p.projection*vec4f(point,1.)).w;
    return p.sunlight.rgb*p.sun.w*sun_visibility(point,normal,view_depth);
}

fn diffuse_light(point:vec3f,sky_flux:vec3f)->vec3f {
    let up=vec3f(0.,1.,0.);
    return (sky_flux+direct_light(point,up)*max(0.,dot(up,p.sun.xyz)))*0.31830989;
}

fn reflected_sky(ray:vec3f, direction:vec3f, roughness:f32)->vec3f {
    let tint=mix(p.grazing_tint.rgb,p.sky_tint.rgb,smoothstep(0.09,0.45,-ray.y));
    return sky_radiance(direction,roughness)*tint;
}
