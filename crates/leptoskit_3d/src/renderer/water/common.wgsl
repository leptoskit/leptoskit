struct Hull {bounds:vec4f, data:vec4f, edges:array<vec4f,16>}
struct Impact { shape:vec4f, velocity:vec4f }
struct Impulses { info:vec4f, list:array<Impact,64> }
struct Params {
    inverse: mat4x4f, projection: mat4x4f, mirror: mat4x4f,
    eye: vec4f, sun: vec4f, sunlight: vec4f, absorption: vec4f, scatter: vec4f,
    gust:vec4f, breeze:vec4f, flecks:vec4f,
    sediment:vec4f, foam:vec4f, scum:vec4f, bed_tint:vec4f, sky_tint:vec4f, grazing_tint:vec4f,
    shore: vec4f, pools: array<vec4f,16>, motion:vec4f, waves:array<vec4f,3>, obstacles:array<vec4f,16>, region:vec4f, hulls:array<Hull,8>, spray:array<Impact,32>, strokes:array<Impact,4>, wet:array<vec4f,8>,
}
@group(0) @binding(0) var<uniform> p: Params;
// Reuse the nearest edge search for the sub-cell hull transition.
fn current_and_clearance(q:vec2f) -> vec3f {
    var clearance=0.6;
    var v = p.motion.xy;
    for(var i=0u;i<u32(p.shore.z);i++) {
        let o = p.obstacles[i];
        let delta = q-o.xy;
        let r2 = max(dot(delta,delta),0.00001);
        v += min(1.,o.z*o.z/r2)*(p.motion.xy-2.*dot(p.motion.xy,delta)*delta/r2);
    }
    for(var i=0u;i<u32(p.shore.w);i++){
        let b=p.hulls[i].bounds;
        if any(q<b.xy-0.6) || any(q>b.zw+0.6) { continue; }
        var nearest=0.36;
        var normal=vec2f(0.);
        for(var j=0u;j<u32(p.hulls[i].data.x);j++){
            let e=p.hulls[i].edges[j];
            let edge=e.zw-e.xy;
            let delta=q-e.xy-edge*clamp(dot(q-e.xy,edge)/dot(edge,edge),0.,1.);
            if dot(delta,delta)<nearest {
                nearest=dot(delta,delta);
                normal=normalize(vec2f(-edge.y,edge.x));
            }
        }
        let distance=sqrt(nearest);
        clearance=min(clearance,distance);
        let weight=1.-distance/0.6;
        v-=normal*dot(normal,v)*weight*weight;
    }
    return vec3f(v,clearance);
}

fn masked(q:vec2f)->bool {
    for(var i=0u;i<u32(p.shore.w);i++){
        let b=p.hulls[i].bounds;
        if any(q<b.xy) || any(q>b.zw) { continue; }
        var inside=false;
        for(var j=0u;j<u32(p.hulls[i].data.x);j++){
            let e=p.hulls[i].edges[j];
            if ((e.y>q.y)!=(e.w>q.y)) && q.x<e.x+(q.y-e.y)*(e.z-e.x)/(e.w-e.y) {
                inside=!inside;
            }
        }
        if inside {return true;}
    }
    return false;
}

// The field transports air concentration. The surface turns the fine
// bubble rims through the same angle, without another history texture.
struct Eddy {
    d:vec2f, axis:vec2f, spin:f32, radius:f32, strength:f32,
    angle:f32, across:f32,
}

fn blade_eddy(q:vec2f,stroke:Impact) -> Eddy {
    let t=stroke.velocity.z;
    let speed=length(stroke.velocity.xy);
    let axis=stroke.velocity.xy/speed;
    let lateral=vec2f(-axis.y,axis.x);
    let radius=max(3.*p.region.z/p.region.w,stroke.shape.z);
    let decay=exp(-1.1*t);
    let drift=min(1.5,speed)*(1.-decay);
    let centre=stroke.shape.xy+p.motion.xy*t+axis*0.24*drift;
    let delta=(q-centre)/radius;
    if dot(delta,delta)>25. {return Eddy();}
    let across=dot(delta,lateral);
    let side=select(-1.,1.,across>0.);
    let d=delta-side*lateral*(1.+0.22*t);
    let core=side/(0.44+dot(d,d));
    let strength=min(1.,speed*0.67)*decay;
    return Eddy(d,axis,core,radius,strength,core*drift/radius,abs(across));
}
