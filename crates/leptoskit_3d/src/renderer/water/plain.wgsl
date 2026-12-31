// GLSL ES 3.0 can compare depth but cannot translate depth textureLoad.
@group(0) @binding(2) var scene:texture_2d<f32>;
@group(0) @binding(3) var depths:texture_depth_2d;
@group(0) @binding(4) var test_depth:sampler_comparison;

@vertex fn vs(@builtin(vertex_index) i:u32)->@builtin(position) vec4f {
    return vec4f(f32(i & 1u)*4.-1.,f32(i & 2u)*2.-1.,0.,1.);
}

@fragment fn fs(@builtin(position) pos:vec4f)->@location(0) vec4f {
    let uv=pos.xy/vec2f(textureDimensions(scene));
    let world=p.inverse*vec4f(uv*vec2f(2.,-2.)+vec2f(-1.,1.),0.5,1.);
    let ray=normalize(world.xyz/world.w-p.eye.xyz);
    let point=p.eye.xyz+ray*((p.eye.w-p.eye.y)/min(-0.0001,ray.y));
    let clip=p.projection*vec4f(point,1.);
    let z=select(clip.z/clip.w,1.,ray.y>=-0.0001);
    let visible=textureSampleCompare(depths,test_depth,uv,z);
    let base=textureSampleLevel(scene,linear,uv,0.);
    if visible<0.5 || masked(point.xz) {return base;}
    if ray.y>=-0.0001 {return background_light(ray,base);}
    let light=reflected_sky(ray,vec3f(ray.x,-ray.y,ray.z),0.);
    let fresnel=0.02037+0.97963*pow(clamp(1.+ray.y,0.,1.),5.);
    let color=mix(p.scatter.rgb*diffuse_light(point,sky_illuminance()),light,fresnel);
    return vec4f(to_target(haze(color,point,pos.xy)),1.);
}
