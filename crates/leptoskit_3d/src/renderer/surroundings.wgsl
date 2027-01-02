// Four 90 degree views, looking along +X, +Z, -X, -Z. The mask
// is transparent over the sky. RGB is already multiplied by coverage.
@group(2) @binding(0) var surroundings: texture_2d<f32>;
struct Capture { cylinder: vec4f, pre_exposure: f32 }
@group(2) @binding(1) var<uniform> capture: Capture;

fn complete_reflection(point:vec3f, ray:vec3f, sky_light:vec3f, live:vec4f) -> vec4f {
    let cylinder=capture.cylinder;
    let gap=1.-live.a;
    if gap<0.0001 {return live;}
    // Intersect the reflected ray with the bank, then look back from
    // the capture centre. A direction alone would follow the camera.
    let v=point-cylinder.xyz;
    let a=dot(ray.xz,ray.xz);
    let b=dot(v.xz,ray.xz);
    let c=dot(v.xz,v.xz)-cylinder.w*cylinder.w;
    if c>=0. || a<0.0001 {return live;}
    let hit=v+ray*((sqrt(b*b-a*c)-b)/a);
    let major=max(abs(hit.x),abs(hit.z));
    let elevation=hit.y/max(major,0.0001);
    // Keep the same top angle across all four faces. Fade out near 30°.
    let angle=hit.y/cylinder.w;
    if angle<0. || angle>=0.57735027 {return live;}
    let along_x=abs(hit.x)>abs(hit.z);
    let face=select(select(3.,1.,hit.z>0.),select(2.,0.,hit.x>0.),along_x);
    let across=select(-hit.x,hit.z,along_x)/select(hit.z,hit.x,along_x);
    let edge=0.5/64.;
    let uv=clamp(vec2f(0.5+0.5*across,1.-elevation*1.22474487),vec2f(edge),vec2f(1.-edge));
    let bank=textureSampleLevel(surroundings,linear,vec2f((face+uv.x)*0.25,uv.y),0.);
    // At the cylinder wall the projected bank would collapse onto a line.
    let inside=smoothstep(0.,0.22,-c/(cylinder.w*cylinder.w));
    let weight=inside*gap*(1.-smoothstep(0.5,0.57735027,angle));
    // The stored light includes the camera exposure at capture. Coverage
    // is geometric and stays unchanged when the aperture changes.
    let light=bank.rgb*(globals.air.y/capture.pre_exposure);
    return live+vec4f(light-bank.a*sky_light,bank.a)*weight;
}
