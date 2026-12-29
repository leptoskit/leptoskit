@group(0) @binding(1) var linear: sampler;
@group(0) @binding(2) var scene: texture_2d<f32>;
@group(0) @binding(3) var depths: texture_depth_2d;
@group(0) @binding(4) var mirror: texture_2d<f32>;
@group(0) @binding(5) var sky: texture_2d<f32>;
@group(0) @binding(6) var waves: texture_2d<f32>;

struct Vertex {
    @builtin(position) position:vec4f,
    @location(0) uv:vec2f,
    @location(1) @interpolate(flat) drop:f32,
}

@vertex fn vs(@builtin(vertex_index) vertex:u32) -> Vertex {
    let i=vertex%3u;
    let instance=vertex/3u;
    let uv=vec2f(f32(i & 1u)*4.-1., f32(i & 2u)*2.-1.);
    if instance==0u { return Vertex(vec4f(uv,0.,1.),uv,0.); }
    let event=p.spray[(instance-1u)/48u];
    let seed=vec2f(f32(instance),event.velocity.z);
    let t=p.scatter.w-event.velocity.z;
    let theta=hash(seed)*6.283185;
    let dir=vec2f(cos(theta),sin(theta));
    let speed=abs(event.shape.w)*60.;
    let vertical=speed*(0.45+0.96*hash(seed+4.));
    let h=t*(vertical-4.905*t);
    let radius=event.shape.z;
    let q=event.shape.xy + t*event.velocity.xy*0.25 + dir*(radius*0.4 + speed*t*(0.13+0.55*hash(seed+1.)));
    let clip=p.projection*vec4f(q.x,p.eye.w+h,q.y,1.);
    let size=clamp(radius*0.045,0.001,0.009)*(0.45+hash(seed+3.));
    let offset=vec2f(p.projection[0].x,p.projection[1].y)*uv*size;
    if h<=0. {return Vertex(vec4f(2.,2.,0.,1.),uv,1.);}
    return Vertex(clip+vec4f(offset,0.,0.),uv,1.);
}

fn environment(d: vec3f) -> vec3f {
    let uv = vec2f(atan2(d.z,d.x)*0.15915494, -asin(clamp(d.y,-1.,1.))*0.31830989) + 0.5;
    return textureSampleLevel(sky,linear,uv,0.).rgb;
}

fn position(uv: vec2f, z: f32) -> vec3f {
    let world = p.inverse * vec4f(uv * vec2f(2.,-2.) + vec2f(-1.,1.), z, 1.);
    return world.xyz / world.w;
}

fn project(clip: vec4f) -> vec2f {
    return clip.xy / clip.w * vec2f(0.5,-0.5) + 0.5;
}

fn display(c: vec3f) -> vec4f { return vec4f(c,1.); }

fn hash(q: vec2f) -> f32 {
    let r = fract(vec3f(q.xyx)*vec3f(0.1031,0.1030,0.0973));
    let t = r + dot(r,r.yzx+33.33);
    return fract((t.x+t.y)*t.z);
}

fn noise(q: vec2f) -> f32 {
    let k = floor(q);
    let t = fract(q);
    let u = t*t*(3.-2.*t);
    return mix(mix(hash(k),hash(k+vec2f(1.,0.)),u.x),
        mix(hash(k+vec2f(0.,1.)),hash(k+1.),u.x),u.y);
}

fn mud(bed: vec3f, base: vec3f, ray: vec3f, up: f32) -> vec3f {
    let fine = noise(bed.xz*92.);
    let grain = noise(bed.xz*15.)*0.4 + fine*0.6;
    let wet = (1.-smoothstep(-0.015,0.035,bed.y-p.shore.x+0.05*(grain-0.5))) * up;
    var pool = 0.;
    for(var i=0u; i<u32(p.shore.y); i++) {
        let foot = p.pools[i];
        let q = (bed.xz-foot.xy)/foot.z;
        let width = 0.19 + 0.035*sin(q.y*8.) - 0.065*exp(-100.*q.y*q.y);
        let radius = length(q/vec2f(width,0.49)) + 0.08*grain;
        pool = max(pool, (1.-smoothstep(0.88,1.,radius))*(1.-smoothstep(35.,90.,p.scatter.w-foot.w)));
    }
    let spec = environment(reflect(ray,vec3f(0.,1.,0.)));
    let diffuse = base * (0.52 + grain*0.75) * (1.-0.62*wet);
    let sheen = 0.025 + 0.65*pow(1.+ray.y,5.);
    return mix(diffuse,spec,sheen*(0.42*wet*grain+pool*up));
}

fn swell(q: vec2f) -> vec3f {
    var sum = vec3f(0.);
    for(var i=0u;i<3u;i++) {
        let wave = p.waves[i];
        let phase = dot(wave.xy,q)+wave.w;
        sum += vec3f(wave.xy*cos(phase),sin(phase))*wave.z;
    }
    return sum;
}

fn wind_slopes(q:vec2f, footprint:f32) -> vec2f {
    let t = p.scatter.w;
    let wind = p.motion.zw;
    let gust = smoothstep(0.24,0.86,noise(q*0.48-t*wind*0.25));
    let advected = q - current(q)*sin(t*0.7) - t*wind*0.21;
    let uv = advected*vec2f(5.,12.);
    let low = vec2f(noise(uv),noise(uv+34.3))-0.5;
    let fine = vec2f(noise(uv*3.7+2.3),noise(uv*3.7+78.8))-0.5;
    let amp = 0.048*min(length(wind),3.)*(0.34+gust);
    return (low*(1.-smoothstep(0.018,0.13,footprint))+fine*0.49*(1.-smoothstep(0.005,0.041,footprint)))*amp;
}

fn scene_reflection(point:vec3f,r:vec3f,sky_light:vec3f) -> vec4f {
    let dims=vec2f(textureDimensions(scene));
    var stride=0.052;
    var distance=0.04;
    for(var i=0u; i<17u; i++){
        let probe=point+r*distance;
        let clip=p.projection*vec4f(probe,1.);
        let uv=project(clip);
        if clip.w<=0. || any(abs(uv-0.5)>=vec2f(0.5)) {break;}
        let z=textureLoad(depths,vec2i(uv*dims),0);
        if z<clip.z/clip.w {
            let hit=position(uv,z);
            if hit.y>p.eye.w && length(probe-hit)<stride*1.65 {
                let edge=min(uv,1.-uv);
                let confidence=smoothstep(0.,0.07,min(edge.x,edge.y));
                return vec4f(mix(sky_light,textureSampleLevel(scene,linear,uv,0.).rgb,confidence),confidence);
            }
        }
        distance+=stride;
        stride*=1.29;
    }
    return vec4f(sky_light,0.);
}

@fragment fn fs(input:Vertex) -> @location(0) vec4f {
    let frag=input.position;
    let dims = vec2f(textureDimensions(scene));
    let uv = frag.xy/dims;
    let z = textureLoad(depths, vec2i(frag.xy), 0);
    let eye = p.eye.xyz;
    let ray = normalize(position(uv,0.5)-eye);
    let bed = position(uv,z);
    let up = smoothstep(0.65,0.95,abs(normalize(cross(dpdx(bed),dpdy(bed))).y));
    let flat = eye + ray * ((p.eye.w - eye.y)/min(-0.0001,ray.y));
    let footprint = length(fwidth(flat.xz));
    if input.drop>0. {
        if dot(input.uv,input.uv)>1. || frag.z>z {discard;}
        return display(mix(vec3f(0.22,0.15,0.08),p.sunlight.rgb*3.,smoothstep(-0.45,0.8,input.uv.y)));
    }
    let base = textureLoad(scene,vec2i(frag.xy),0).rgb;
    if masked(flat.xz) {return display(base);}
    let field_uv = (flat.xz-p.region.xy)/max(0.01,p.region.z)+0.5;
    let active_cell = p.region.w>0. && all(abs(field_uv-0.5)<vec2f(0.5));
    var interaction = vec4f(0.);
    var ripple = vec2f(0.);
    if active_cell {
        interaction = textureSampleLevel(waves,linear,field_uv,0.);
        let dx = vec2f(1./p.region.w,0.);
        ripple = vec2f(textureSampleLevel(waves,linear,field_uv-dx,0.).x-textureSampleLevel(waves,linear,field_uv+dx,0.).x,
            textureSampleLevel(waves,linear,field_uv-dx.yx,0.).x-textureSampleLevel(waves,linear,field_uv+dx.yx,0.).x)*p.region.w/(2.*p.region.z);
    }
    let swell_wave = swell(flat.xz)*(1.-smoothstep(0.035,0.38,footprint));
    let level = p.eye.w + swell_wave.z + interaction.x;
    if z < 1. && bed.y >= level {
        if bed.y > p.shore.x + 0.07 {return display(base);}
        if up < 0.01 {return display(base*mix(0.56,1.,smoothstep(0.,0.09,bed.y-level)));}
        return display(mud(bed,base,ray,up));
    }
    if ray.y >= -0.0001 { return display(environment(ray)); }
    let point = eye + ray * ((level - eye.y)/ray.y);
    let depth = select(max(level-bed.y,0.),10.,z >= 1.);
    let slope = -swell_wave.xy + clamp(ripple,vec2f(-0.2),vec2f(0.2)) + wind_slopes(point.xz,footprint);
    let n = normalize(vec3f(slope.x,1.,slope.y));
    let r = reflect(ray,n);
    let refl_uv = project(p.mirror * vec4f(flat,1.)) + n.xz * (0.035 + 0.43*smoothstep(0.,0.65,depth));
    let sample = textureSampleLevel(mirror,linear,refl_uv,0.);
    let border = min(refl_uv,1.-refl_uv);
    // The reflected radiance dies off quickly outside the grazing lobe
    // in water with suspended sediment.
    let sky_light = environment(r)*mix(vec3f(0.92),vec3f(0.44,0.355,0.25),smoothstep(0.09,0.45,-ray.y));
    var reflected=sky_light;
    var coverage=0.;
    if p.absorption.w==1. {
        let fade=smoothstep(0.,0.02,min(border.x,border.y));
        coverage=sample.a*fade;
        reflected=sky_light*(1.-coverage)+sample.rgb*fade;
    } else if p.absorption.w==2. {
        let hit_reflection=scene_reflection(point,r,sky_light);
        reflected=hit_reflection.rgb;
        coverage=hit_reflection.a;
    }
    let refracted = refract(ray,n,0.7502);
    let path = depth / max(-refracted.y,0.1);
    let bent = clamp(project(p.projection * vec4f(point + refracted*path,1.)), vec2f(0.),vec2f(0.99999));
    let hit = position(bent,textureLoad(depths,vec2i(bent*dims),0));
    let below = select(base,textureSampleLevel(scene,linear,bent,0.).rgb, hit.y < p.eye.w);
    let transmitted = mix(p.scatter.rgb,below*vec3f(1.08,0.79,0.56),exp(-path*p.absorption.rgb));
    let fresnel = 0.02037 + 0.97963 * pow(clamp(1.+dot(n,ray),0.,1.),5.);
    let half_dir = normalize(p.sun.xyz-ray);
    // Resolve broad facets, then integrate the variance lost below a pixel.
    // The visible sun is in the HDR sky. This narrower lobe represents the
    // glints from facets close to a specular alignment.
    let rough = smoothstep(0.009,0.18,footprint);
    let glint_uv = (flat.xz-p.motion.zw*p.scatter.w*0.18)*vec2f(17.,44.);
    let facet = vec2f(noise(glint_uv),noise(glint_uv+13.71))-0.5;
    let error = (half_dir.xz - n.xz - facet*vec2f(0.065,0.24)) / vec2f(0.014+rough*0.012,0.031+rough*0.016);
    let spec = exp(-dot(error,error)) * p.sun.w*14.*smoothstep(0.015,0.11,-ray.y)*smoothstep(0.,0.04,p.sun.y);
    var water = mix(transmitted,reflected + p.sunlight.rgb * spec * (1.-coverage), fresnel);
    if interaction.z > 0.02 {
        water = mix(water,vec3f(0.75,0.65,0.49),interaction.z*smoothstep(0.25,0.79,noise(point.xz*132.)));
    }
    if depth < 0.055 {
        if up<0.45 {water = mix(base*0.48,water,smoothstep(0.,0.05,depth));}
        let scum = smoothstep(0.66,0.94,noise(point.xz*14.)*0.6+noise(point.xz*110.)*0.4);
        water = mix(water,vec3f(0.32,0.213,0.105),0.39*scum*(1.-smoothstep(0.,0.045,depth)));
        water = mix(mud(bed,base,ray,up)*mix(0.49,1.,up),water,smoothstep(0.,0.034,depth));
    }
    return display(water);
}
