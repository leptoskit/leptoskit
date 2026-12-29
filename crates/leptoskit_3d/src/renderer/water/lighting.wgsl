// Binding 5 is the scene's cloud map when a sky is set and a latitude-
// longitude panorama otherwise. Both supply linear light before output.
@group(0) @binding(1) var linear: sampler;
@group(0) @binding(5) var sky_image: texture_2d<f32>;
@group(1) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(1) var environment: texture_cube<f32>;
@group(1) @binding(2) var environment_sampler: sampler;
@group(1) @binding(5) var air_colors: texture_2d<f32>;

fn panorama(direction:vec3f, roughness:f32) -> vec3f {
    let uv=vec2f(atan2(direction.z,direction.x+1.e-8)*0.15915494,
                -asin(clamp(direction.y,-1.,1.))*0.31830989)+0.5;
    return textureSampleLevel(sky_image,linear,uv,roughness*5.).rgb;
}

fn outdoor_light(direction:vec3f, roughness:f32) -> vec3f {
    if globals.air.x==0. {return panorama(direction,roughness);}
    // The cubemap softens small clouds. A smooth face resolves them as
    // clearly as looking straight at the sky. The sun has its own glint.
    let blur=smoothstep(0.055,0.15,roughness);
    if blur>=1. {return sky_radiance(direction,roughness)*globals.light_color.w;}
    let texel=textureSampleLevel(sky_image,linear,cloud_map_uv(direction),0.).r;
    let sharp=cloudy_sky(globals.sky,direction,texel);
    if blur<=0. {return sharp;}
    return mix(sharp,sky_radiance(direction,roughness)*globals.light_color.w,blur);
}

// The scene already drew its background, including the solar disc.
fn background_light(ray:vec3f, base:vec4f)->vec4f {
    if globals.air.x>0. {return base;}
    return vec4f(to_target(panorama(ray,0.)),1.);
}

fn sky_illuminance()->vec3f {
    let up=vec3f(0.,1.,0.);
    if globals.air.x>0. {return irradiance(up)*(PI*globals.light_color.w);}
    // A separate HDR picture has no harmonic coefficients. Integrate
    // four directions on the cosine-weighted hemisphere once per vertex.
    let u=vec3f(0.,0.,1.);
    let v=vec3f(1.,0.,0.);
    return 0.78539816*(panorama(normalize(up+u),1.)+panorama(normalize(up-u),1.)
                      +panorama(normalize(up+v),1.)+panorama(normalize(up-v),1.));
}

// The main camera chooses the shadow cascade for every surface sample.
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
    return outdoor_light(direction,roughness)*tint;
}
