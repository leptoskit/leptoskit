@group(0) @binding(2) var scene: texture_2d<f32>;
@group(0) @binding(3) var depths: texture_depth_2d;
@group(0) @binding(4) var mirror: texture_2d<f32>;
@group(0) @binding(6) var waves: texture_2d<f32>;
@group(0) @binding(7) var lattice: texture_2d<f32>;
@group(0) @binding(8) var repeating: sampler;

struct Vertex {
    @builtin(position) position:vec4f,
    @location(0) uv:vec2f,
    @location(1) @interpolate(flat) drop:f32,
    @location(2) @interpolate(flat) sky_flux:vec3f,
}

@vertex fn vs(@builtin(vertex_index) vertex:u32) -> Vertex {
    // This is one horizontal plane. Evaluate the hemispherical integral
    // here and leave shadow visibility to the fragment shader.
    let sky_flux=sky_illuminance();
    let i=vertex%3u;
    let instance=vertex/3u;
    let uv=vec2f(f32(i & 1u)*4.-1., f32(i & 2u)*2.-1.);
    if instance==0u { return Vertex(vec4f(uv,0.,1.),uv,0.,sky_flux); }
    // A bead uses a single stretched billboard. Project a short
    // exposure along the actual tangent of its falling trajectory.
    let beads=u32(p.foam.w);
    let bead_index=instance-1u;
    if bead_index<beads {
        let bead=p.spray[bead_index];
        let clip=p.projection*vec4f(bead.shape.xyz,1.);
        let travel=p.projection*vec4f(bead.velocity.xyz,0.);
        let stretch=(travel.xy-clip.xy*travel.w/max(0.001,clip.w))*0.004;
        let axis=stretch/max(0.00001,length(stretch));
        let rows=transpose(p.projection);
        let radius=vec2f(length(rows[0].xyz),length(rows[1].xyz))*bead.shape.w;
        let offset=radius*uv+stretch*dot(uv,axis);
        return Vertex(clip+vec4f(offset,0.,0.),uv,0.5,sky_flux);
    }
    // 32 two-triangle sheets form the short crown. Eight ballistic
    // droplets carry on after the sheet falls back into the wave field.
    let sheet=bead_index-beads;
    let event=p.spray[beads+sheet/72u];
    let part=sheet%72u;
    let t=event.velocity.z;
    let radius=event.shape.z;
    let speed=min(2.5,abs(event.shape.w)*60.+0.23*length(event.velocity.xy));
    let drift=event.shape.xy+t*event.velocity.xy*0.25;
    let hidden=Vertex(vec4f(2.,2.,0.,1.),uv,1.,sky_flux);
    if part>=8u {
        let index=part-8u;
        let corner=array<u32,6>(0,1,2,2,1,3)[(index%2u)*3u+i];
        let segment=(index/2u+corner%2u)%32u;
        let crest=f32(corner/2u);
        let angle=f32(segment)*0.19634954;
        let variance=hash(vec2f(f32(segment),event.velocity.w));
        let peak=t*(0.86*speed-4.905*t);
        if peak<=0. {return hidden;}
        let lift=peak*(0.15+variance*0.71)*crest;
        let q=drift+vec2f(cos(angle),sin(angle))*(radius*0.74+t*speed*0.44+lift*0.38);
        let clip=p.projection*vec4f(q.x,p.eye.w+lift,q.y,1.);
        return Vertex(clip,vec2f(variance,crest),2.,sky_flux);
    }
    let fraction=f32(part)/8.;
    let theta=f32(part)*2.3999632;
    let dir=vec2f(cos(theta),sin(theta));
    let vertical=speed*(0.76+0.66*fraction);
    let h=t*(vertical-4.905*t);
    if h<=0. {return hidden;}
    let q=drift+dir*(radius*0.4+speed*t*(0.25+0.33*fraction));
    let clip=p.projection*vec4f(q.x,p.eye.w+h,q.y,1.);
    let fade=1.-smoothstep(0.055,0.16,t);
    let size=clamp(radius*0.021,0.0005,0.0025)*(0.38+hash(vec2f(f32(part),event.velocity.w)))*fade;
    let offset=vec2f(length(p.projection[0].xy),p.projection[1].y)*uv*size;
    return Vertex(clip+vec4f(offset,0.,0.),uv,1.,sky_flux);
}


fn position(uv: vec2f, z: f32) -> vec3f {
    let world = p.inverse * vec4f(uv * vec2f(2.,-2.) + vec2f(-1.,1.), z, 1.);
    return world.xyz / world.w;
}

fn project(clip: vec4f) -> vec2f {
    return clip.xy / clip.w * vec2f(0.5,-0.5) + 0.5;
}

fn display(c: vec3f) -> vec4f { return vec4f(c,1.); }

// Whether the picture is mixed with the ones before it, in over_time.wgsl.
// Its alpha then says how much of them no longer holds: that share more
// than 1 on the surface, and anything less than 1 for what flies.
override SMOOTHS=false;
// Ripples, reflections and bubbles each go their own way, so no motion is
// right for them all. The surface is smooth by itself and does well with
// little of the past, bubbles with even less.
const RIPPLES_CHANGE=0.9;
const BUBBLES_CHANGE=0.95;

// A drop is elsewhere in the next frame.
fn airborne(light:vec3f, opacity:f32) -> vec4f {
    return vec4f(select(light,light*opacity,SMOOTHS),opacity);
}

fn hash(pos: vec2f) -> f32 {
    let q=pos-512.*floor(pos*(1./512.)+0.5);
    let r = fract(vec3f(q.xyx)*vec3f(0.1031,0.1030,0.0973));
    let t = r + dot(r,r.yzx+33.33);
    return fract((t.x+t.y)*t.z);
}

fn noise(q: vec2f) -> f32 {
    let k = floor(q);
    let t = fract(q);
    let u = t*t*(3.-2.*t);
    return textureSampleLevel(lattice,repeating,(k+u+0.5)*(1./512.),0.).x;
}

// A wet wall draws a thin curved film up out of the water. Integrate
// its width over a pixel so it disappears continuously with distance.
fn contact(wall:vec3f, normal:vec3f, ray:vec3f, h:f32, pixel:f32, bed:vec3f, waveslope:vec2f)->vec3f {
    if h>0.0035+pixel || pixel>0.025 {return wall;}
    let outwards=select(normal,-normal,dot(ray,normal)>0.);
    // The water climbs higher when a ripple runs into the wall. Sample
    // the short waves here only for the few pixels the film can cover.
    let slope=waveslope+wind_slopes(bed.xz,pixel,p.motion.xy);
    let fine=(noise(bed.xz*24.-p.flecks.xy)-0.5)*min(1.,length(p.motion.zw)*1.2);
    let bend=clamp(dot(slope,outwards.xz)*13.+fine,-1.,1.);
    let radius=max(0.0002,pixel*0.5);
    let height=0.00235+0.00115*bend;
    let cover=clamp((min(h+radius,height)-max(h-radius,0.))/(2.*radius),0.,1.);
    let film=normalize(vec3f(outwards.x,0.74+0.32*bend,outwards.z));
    let direction=reflect(ray,film);
    let sky=outdoor_light(direction,0.1)*p.sky_tint.rgb;
    // A curved film reflects the bright sky over only part of a pixel.
    // Resolve it near the eye and retain a glint towards the sun.
    let resolved=smoothstep(0.4,2.1,height/radius);
    let exposure=smoothstep(0.01,0.32,direction.y);
    let glint=pow(max(0.,dot(direction,p.sun.xyz)),96.);
    let beam=direct_light(bed,outwards)*glint;
    // Under directional light most of the rim stays dark except
    // where it reflects the sun. An overcast sky fills the whole arc.
    let ambient=dot(sky,vec3f(1.));
    let fill=ambient/max(0.0001,ambient+dot(p.sunlight.rgb,vec3f(0.21))*p.sun.w);
    let coat=sky*(0.02+0.16*resolved*fill)+beam*0.14;
    return mix(wall,wall*0.56+coat,cover*resolved*exposure);
}

fn coated(point:vec3f,base:vec3f,ray:vec3f,normal:vec3f)->vec3f {
    // Only moving objects that registered a WetSurface get this coat.
    var film=0.;
    for(var i=0u;i<u32(p.sunlight.w);i++){
        let zone=p.wet[i];
        if length(point.xz-zone.xy)<zone.z {
            film=max(film,1.-smoothstep(-0.016,0.021,point.y-zone.w));
        }
    }
    if film==0. {return base;}
    let shine=pow(max(0.,dot(reflect(ray,normal),p.sun.xyz)),32.);
    let fresnel=pow(1.-abs(dot(normal,ray)),4.);
    return mix(base,base*0.49 + outdoor_light(reflect(ray,normal),0.18)*(0.016+0.10*fresnel)
                     +direct_light(point,normal)*shine*0.06,film);
}

fn footprints(bed: vec3f, base: vec3f, ray: vec3f, up: f32) -> vec3f {
    if p.shore.y==0. {return base;}
    let grain = noise(bed.xz*15.)*0.4 + noise(bed.xz*92.)*0.6;
    var pool = 0.;
    for(var i=0u; i<u32(p.shore.y); i++) {
        let foot = p.pools[i];
        let q = (bed.xz-foot.xy)/foot.z;
        let width = 0.19 + 0.035*sin(q.y*8.) - 0.065*exp(-100.*q.y*q.y);
        let radius = length(q/vec2f(width,0.49)) + 0.08*grain;
        pool = max(pool, (1.-smoothstep(0.88,1.,radius))*(1.-smoothstep(35.,90.,foot.w)));
    }
    let spec = outdoor_light(reflect(ray,vec3f(0.,1.,0.)),0.065);
    let sheen = 0.025 + 0.65*pow(1.+ray.y,5.);
    return mix(base,spec,sheen*pool*up);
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

// The meniscus turns the reflection up against a post. Short capillary
// waves decay over the next few centimetres.
fn post_slope(q:vec2f, footprint:f32) -> vec2f {
    var slope=vec2f(0.);
    if footprint>0.018 {return slope;}
    for(var i=0u;i<u32(p.shore.z);i++) {
        let o=p.obstacles[i];
        let d=q-o.xy;
        if dot(d,d)>(o.z+0.24)*(o.z+0.24) {continue;}
        let radius=max(0.0001,length(d));
        let width=max(0.,radius-o.z);
        let phase=width*195.-p.scatter.w+noise(q*25.)*1.3;
        let drift=min(1.,length(p.motion.xy)*5.+length(p.motion.zw)*0.14);
        let ripple=0.30*cos(phase)*drift*exp(-width*10.);
        slope+=d/radius*(0.39*exp(-width*290.)+ripple);
    }
    return slope*(1.-smoothstep(0.003,0.018,footprint));
}

fn wind_slopes(q:vec2f, footprint:f32, flow:vec2f) -> vec2f {
    if footprint>=0.13 {return vec2f(0.);}
    let wind = p.motion.zw;
    let gust = smoothstep(0.24,0.86,noise(q*0.48-p.gust.xy));
    let uv = (q - flow*p.gust.z)*vec2f(5.,12.);
    let low_uv=uv-p.breeze.xy;
    let high_uv=uv*3.7-p.breeze.zw;
    let low = vec2f(noise(low_uv),noise(low_uv+34.3))-0.5;
    let fine = vec2f(noise(high_uv+2.3),noise(high_uv+78.8))-0.5;
    let amp = 0.048*min(length(wind),3.)*(0.34+gust);
    return (low*(1.-smoothstep(0.018,0.13,footprint))+fine*0.49*(1.-smoothstep(0.005,0.041,footprint)))*amp;
}

// The simulation transports entrained air. Resolve its broken rims only
// where a pixel can see them. Keep the cluster and bubble scales integral
// multiples of the current's scroll rate so wrapping cannot shift the film.
fn bubble_rims(q:vec2f, pixel:f32) -> f32 {
    let id=floor(q);
    let size=hash(id+7.);
    let radius=0.07+0.28*size*size;
    let offset=(vec2f(hash(id),hash(id+22.6))-0.5)*(0.92-2.*radius);
    let d=fract(q)-0.5-offset;
    let width=max(0.03,0.52*pixel);
    let arc=1.-smoothstep(0.,width,abs(length(d)-radius));
    let sunward=p.sun.xz/max(0.001,length(p.sun.xz));
    let glint=length(d-sunward*radius*0.78);
    let spot=1.-smoothstep(0.,0.75*radius+width,glint);
    let rim=(0.14*arc+spot)*min(1.,0.085/width);
    // Below three pixels the top reflection and the rim merge.
    let dot_size=max(radius,pixel);
    let dot_light=0.28*(1.-smoothstep(0.,dot_size,length(d)));
    let resolved=mix(dot_light,rim,smoothstep(2.,4.,2.*radius/max(pixel,0.0001)));
    return mix(resolved,0.024,smoothstep(0.2,0.75,pixel));
}

// Trace the bubble pattern a short way back through the two tip
// vortices. The field already transports the density and its envelope.
fn trail(q:vec2f) -> vec2f {
    var pos=q;
    for(var i=0u;i<u32(p.gust.w);i++) {
        let eddy=blade_eddy(q,p.strokes[i]);
        if eddy.strength==0. {continue;}
        let d=eddy.d;
        let edge=(1.-smoothstep(1.,6.,dot(d,d)))*smoothstep(0.,0.65,eddy.across);
        let angle=-eddy.angle*0.38*edge;
        pos+=eddy.radius*(d*(cos(angle)-1.)+vec2f(-d.y,d.x)*sin(angle));
    }
    return pos*22.-p.flecks.xy;
}

fn wake_foam(q:vec2f, pixel:f32, air:f32) -> f32 {
    let drift_uv=trail(q);
    let cluster=noise(drift_uv)*0.64+noise(drift_uv*3.)*0.36;
    let coverage=smoothstep(0.43,0.62,cluster+min(0.14,air*0.51));
    let density=smoothstep(0.024,0.139,air)*coverage;
    if density<0.001 {return 0.;}
    let large=bubble_rims(drift_uv*4.,pixel*88.);
    let small=bubble_rims(drift_uv*9.+5.4,pixel*198.);
    let lace=1.-smoothstep(0.0,0.061,abs(cluster-0.59));
    return density*min(1.,large+small*0.82+0.20*lace);
}

fn scene_reflection(point:vec3f,r:vec3f) -> vec4f {
    let dims=vec2f(textureDimensions(scene));
    var stride=0.052;
    var distance=0.04;
    var prev_dist=0.0;
    for(var i=0u; i<26u; i++){
        let probe=point+r*distance;
        let clip=p.projection*vec4f(probe,1.);
        let uv=project(clip);
        if clip.w<=0. || any(abs(uv-0.5)>=vec2f(0.5)) {break;}
        let z=textureLoad(depths,vec2i(uv*dims),0);
        if z<1. && z<clip.z/clip.w {
            // Refine the crossing with two bisection steps so distant banks
            // hit accurately without thickening thin foreground silhouettes.
            var lo=prev_dist;
            var hi=distance;
            var best_uv=uv;
            var best_z=z;
            var best_probe=probe;
            for(var step=0u; step<2u; step++){
                let mid=0.5*(lo+hi);
                let mp=point+r*mid;
                let mc=p.projection*vec4f(mp,1.);
                let muv=project(mc);
                if mc.w>0. && all(abs(muv-0.5)<vec2f(0.5)) {
                    let mz=textureLoad(depths,vec2i(muv*dims),0);
                    if mz<1. && mz<mc.z/mc.w {
                        hi=mid;
                        best_uv=muv;
                        best_z=mz;
                        best_probe=mp;
                    } else {
                        lo=mid;
                    }
                } else {
                    lo=mid;
                }
            }
            let hit=position(best_uv,best_z);
            if hit.y>p.eye.w && length(best_probe-hit)<stride*1.65 {
                let edge=min(best_uv,1.-best_uv);
                let confidence=smoothstep(0.,0.07,min(edge.x,edge.y));
                let sample=textureSampleLevel(scene,linear,best_uv,0.).rgb;
                // Undo the hit pixel's own atmospheric leg rather than the water
                // point's, preventing channel clipping on near-bank edges.
                let hit_air=any_air_before(hit,best_uv*dims);
                let un_aired=max(sample-hit_air.rgb,vec3f(0.))/max(hit_air.a,0.02);
                return vec4f(un_aired*confidence,confidence);
            }
        }
        prev_dist=distance;
        distance+=stride;
        stride*=1.28;
    }
    return vec4f(0.);
}

// The mirror and the screen-space trace are mutually exclusive. A
// constant at each entry point lets the driver drop the other path.
@fragment fn fs(input:Vertex) -> @location(0) vec4f {
    return surface(input,true);
}

@fragment fn fs_screen(input:Vertex) -> @location(0) vec4f {
    return surface(input,false);
}

fn surface(input:Vertex, planar:bool) -> vec4f {
    let frag=input.position;
    let dims = vec2f(textureDimensions(scene));
    let uv = frag.xy/dims;
    let z = textureLoad(depths, vec2i(frag.xy), 0);
    let eye = p.eye.xyz;
    let ray = normalize(position(uv,0.5)-eye);
    let bed = position(uv,z);
    let normal=normalize(cross(dpdx(bed),dpdy(bed)));
    // Across a silhouette the two neighbours can be metres apart. Their
    // cross product describes the gap, not a horizontal patch of ground.
    let jump=max(length(dpdx(bed)),length(dpdy(bed)));
    let pixel=fwidth(bed.y);
    let continuous=jump<length(bed-eye)*0.016;
    let up=select(0.,smoothstep(0.7,0.96,abs(normal.y)),continuous);
    let flat = eye + ray * ((p.eye.w - eye.y)/min(-0.0001,ray.y));
    let footprint = length(fwidth(flat.xz));
    if input.drop>0. {
        if frag.z>z {discard;}
        let illumination=diffuse_light(position(uv,frag.z),input.sky_flux);
        if input.drop>1. {
            let rim=smoothstep(0.78,1.,input.uv.y);
            let spark=pow(input.uv.x,4.)*rim;
            let film=outdoor_light(reflect(ray,vec3f(0.,1.,0.)),0.15);
            let opacity=0.15+0.27*input.uv.x+0.41*rim;
            return airborne(mix(p.scatter.rgb*illumination,film,0.42)+p.foam.rgb*illumination*(0.28*rim+4.*spark),opacity);
        }
        if dot(input.uv,input.uv)>1. {discard;}
        let rim=smoothstep(0.2,1.,dot(input.uv,input.uv));
        if input.drop<1. {
            let gleam=smoothstep(0.05,0.82,input.uv.y);
            let light=outdoor_light(reflect(ray,vec3f(0.,1.,0.)),0.12);
            return airborne(light*(0.3+gleam*2.)+p.foam.rgb*illumination*gleam,0.32+0.24*rim+0.36*gleam);
        }
        let flash=smoothstep(0.48,0.9,input.uv.y);
        return airborne(mix(p.scatter.rgb,p.foam.rgb,0.16+0.84*flash)*illumination,0.16+0.21*rim+0.33*flash);
    }
    let scene_pixel = textureLoad(scene,vec2i(frag.xy),0);
    if ray.y>=-0.0001 && z>=1. {return background_light(ray,scene_pixel);}
    let base = scene_pixel.rgb;
    let wave_bound=1.67*p.waves[0].z+0.16;
    if z<1. && bed.y>max(p.eye.w+wave_bound,p.shore.x+0.07) {
        if p.sunlight.w==0. || up>=0.35 {return display(base);}
        return display(coated(bed,base,ray,normal));
    }
    // The dry inside of a hull has no meniscus, including above the still waterline.
    if masked(flat.xz) {return display(base);}
    let field_uv = (flat.xz-p.region.xy)/max(0.01,p.region.z)+0.5;
    let active_cell = p.region.w>0. && all(abs(field_uv-0.5)<vec2f(0.5));
    var interaction = vec4f(0.);
    var ripple = vec2f(0.);
    var variance = 0.;
    if active_cell {
        interaction = textureSampleLevel(waves,linear,field_uv,0.);
        // Sample across at least one cell. Widen the derivative in
        // world units when several cells project into the same pixel.
        let cell = p.region.z/p.region.w;
        let span = max(cell,footprint*0.85);
        let dx = vec2f(span/p.region.z,0.);
        let gradient = vec2f(textureSampleLevel(waves,linear,field_uv-dx,0.).x-textureSampleLevel(waves,linear,field_uv+dx,0.).x,
            textureSampleLevel(waves,linear,field_uv-dx.yx,0.).x-textureSampleLevel(waves,linear,field_uv+dx.yx,0.).x)/(2.*span);
        let fade = smoothstep(0.65,3.5,footprint/cell);
        ripple = gradient*(1.-fade);
        // Estimate unresolved slope from both the change in height and
        // the resolved gradient. Broaden the sun lobe by that variance.
        let rate=interaction.y/cell;
        variance=min(0.0025,0.25*fade*(dot(gradient,gradient)+rate*rate));
    }
    let swell_wave = swell(flat.xz)*(1.-smoothstep(0.035,0.38,footprint));
    let level = p.eye.w + swell_wave.z + interaction.x;
    if z < 1. && bed.y >= level {
        if !continuous {return display(base);}
        if up<0.35 {
            let wall=coated(bed,base,ray,normal);
            return display(contact(wall,normal,ray,bed.y-level,pixel,bed,ripple-swell_wave.xy));
        }
        if bed.y>p.shore.x+0.07 {return display(base);}
        return display(footprints(bed,base,ray,up));
    }
    if ray.y >= -0.0001 { return background_light(ray,scene_pixel); }
    let point = eye + ray * ((level - eye.y)/ray.y);
    let depth = select(max(level-bed.y,0.),10.,z >= 1.);
    // Steep crests are rougher and break into short faces.
    let slope2=dot(ripple,ripple);
    let chop=smoothstep(0.00012,0.004,slope2);
    var drift=vec3f(p.motion.xy,0.6);
    if footprint<0.13 {drift=current_and_clearance(flat.xz);}
    let wavelet=wind_slopes(point.xz,footprint,drift.xy);
    let capillary=post_slope(flat.xz,footprint);
    // Preserve the front face of a resolved crest. Suppress the
    // staircase of sub-cell waves more strongly around still water.
    let limit=mix(450.,46.,smoothstep(0.004,0.019,abs(interaction.x)));
    let slope = -swell_wave.xy + ripple*inverseSqrt(1.+limit*slope2) + wavelet*(1.+1.2*chop) + capillary;
    // A reflection is pinned to its contact. Farther from the side,
    // small changes in slope move the reflected point through a longer
    // arc. Blend two wavelengths to avoid stretching a moving pattern.
    var crest_slope=vec2f(0.);
    if footprint<0.012 {
        let axis=normalize(p.waves[0].xy);
        let cross_axis=vec2f(-axis.y,axis.x);
        let q=vec2f(dot(point.xz,axis),dot(point.xz,cross_axis));
        let fine=noise(q*vec2f(23.,100.)-p.flecks.xy);
        let long=noise(q*vec2f(10.,57.)-p.breeze.xy);
        let width=smoothstep(0.,0.43,drift.z);
        let mask=smoothstep(0.,0.10,drift.z)*(1.-smoothstep(0.002,0.012,footprint));
        let energy=min(1.,length(p.motion.zw)*0.52+length(drift.xy)+chop);
        let crest=(mix(fine,long,0.26+width*0.49)-0.5)*mask*energy;
        crest_slope=cross_axis*crest*0.19;
    }
    let n = normalize(vec3f(slope.x+crest_slope.x,1.,slope.y+crest_slope.y));
    let r = reflect(ray,n);
    // A pixel covers more capillary waves at grazing angles.
    let missing=smoothstep(0.002,0.047,footprint);
    let wind_sigma=min(3.,length(p.motion.zw))*(0.014+0.023*missing);
    let sigma=sqrt(variance+wind_sigma*wind_sigma);
    let visible=sigma/max(0.025,-ray.y+sigma);
    let lift=1.12*sigma*visible;
    let tilted=normalize(r+vec3f(0.,lift,0.));
    let sky_light = reflected_sky(ray,tilted,0.04+sigma*2.);
    let air=any_air_before(point,frag.xy);
    // Meshes already include the air between the camera and the water.
    // Remove that leg from the live mirror and bed before combining them.
    // Beyond the visibility range, avoid amplifying half-float noise.
    let undo=1./max(air.a,0.02);
    var live=vec4f(0.);
    if planar {
        // Bend the mirror ray in world space. The fraction of its path
        // past the reflection point goes to zero at a wet contact.
        let width=smoothstep(0.,0.32,depth);
        let flat_ray=vec3f(ray.x,-ray.y,ray.z);
        let shift=mix(smoothstep(0.,0.07,depth),width,0.86);
        let reach=length(eye-flat)*(0.34*shift);
        let bent=project(p.mirror*vec4f(flat+(tilted-flat_ray)*reach,1.));
        // When the tilted ray leaves the mirror, return to its flat
        // reflection. A missing texel does not make the bank transparent.
        let border=min(bent,1.-bent);
        let mid=mix(vec2f(1.-uv.x,uv.y),bent,smoothstep(-0.008,0.012,min(border.x,border.y)));
        // Foreshortening hides facets turned away from the viewer.
        // Sample a wider arc towards the sky at grazing angles. Filter
        // coverage with radiance so an opaque bank stays opaque.
        let spread=width*sigma*(0.016+0.95*missing);
        var sample:vec4f;
        if spread>0.00065 {
            let up_screen=p.mirror[1].xy*vec2f(0.5,-0.5);
            let dy=up_screen*spread;
            sample=textureSampleLevel(mirror,linear,mid,0.)*0.36+
                textureSampleLevel(mirror,linear,mid-dy*0.12,0.)*0.21+
                textureSampleLevel(mirror,linear,mid+dy*0.46,0.)*0.23+
                textureSampleLevel(mirror,linear,mid+dy,0.)*0.20;
        } else if depth<0.09 {
            // In the shallows the slope barely displaces the reflection.
            // Reconstruct the quarter-height mirror across both axes.
            let texel=0.52*(1.-smoothstep(0.06,0.09,depth))/vec2f(textureDimensions(mirror));
            let a=vec2f(texel.x,texel.y*0.46);
            let b=vec2f(-texel.x*0.46,texel.y);
            sample=(textureSampleLevel(mirror,linear,mid+a,0.)+
                    textureSampleLevel(mirror,linear,mid-a,0.)+
                    textureSampleLevel(mirror,linear,mid+b,0.)+
                    textureSampleLevel(mirror,linear,mid-b,0.))*0.25;
        } else {
            sample=textureSampleLevel(mirror,linear,mid,0.);
        }
        live=sample;
    } else {
        live=scene_reflection(point,r);
    }
    let through=select(live.rgb,max(live.rgb-air.rgb*live.a,vec3f(0.))*undo,planar);
    let mirror_light=through+sky_light*(1.-live.a);
    let complete=complete_reflection(point,tilted,sky_light,vec4f(mirror_light,live.a));
    let reflected=complete.rgb;
    let coverage=complete.a;
    let refracted = refract(ray,n,0.7502);
    // The bed estimate assumes a horizontal plane. On a post or blade
    // the bent ray travels farther to reach the visible face. Estimate
    // that leg from its plane, bounded near silhouettes and tangencies.
    var path = depth / max(-refracted.y,0.1);
    let side=select(1.-up,0.,z>=1.);
    if side>0. {
        let distance=depth/max(-ray.y,0.05);
        let cosine=select(1.,abs(dot(ray,normal))/max(0.1,abs(dot(refracted,normal))),continuous);
        path=mix(path,max(path,distance*clamp(cosine,0.8,1.6)),side);
    }
    // The macroscopic surface receives the sun on its horizontal area.
    // Only the transmitted share crosses into the water. For isotropic
    // skylight the hemispherical Fresnel loss at an air-water interface is 6.6%.
    let sun=direct_light(point,vec3f(0.,1.,0.));
    let incident=sun*max(0.,p.sun.y);
    let illumination=(input.sky_flux+incident)*0.31830989;
    let submerged=(0.934*input.sky_flux+p.absorption.w*incident)*0.31830989;
    let silt_color=p.scatter.rgb*submerged;
    var transmitted=silt_color;
    // For an upright face, also attenuate the incident light over the
    // shortest path down. Only the return leg affects the screen lookup.
    let attenuation=(path+depth*side)*p.absorption.rgb;
    // Skip both dependent reads once all three channels transmit < 0.1%.
    if any(attenuation<vec3f(6.908)) {
        // A bent ray can miss the image. Cross-fade to the undistorted
        // bottom before the edge, instead of stretching one row across it.
        let bend = project(p.projection * vec4f(point + refracted*path,1.));
        let bent = clamp(bend,vec2f(0.),vec2f(0.99999));
        let edge=min(bend,1.-bend);
        let weight=smoothstep(0.,0.045,min(edge.x,edge.y));
        let hit = position(bent,textureLoad(depths,vec2i(bent*dims),0));
        // Reject the unrelated bright bed behind a narrow obstacle.
        // Blend continuously at the silhouette. A binary rejection
        // cuts a bright blade in two as its projected depth changes.
        let tolerance=0.035+depth*0.45;
        let reject=side*smoothstep(tolerance*0.4,tolerance,abs(hit.y-bed.y));
        let strength=weight*(1.-reject)*smoothstep(0.,0.012,level-hit.y);
        let below = mix(base,textureSampleLevel(scene,linear,bent,0.).rgb,strength);
        // A rising wave converges the transmitted bundle. Approximate
        // the local focusing from the resolved slope and its phase.
        let crest=dot(wavelet+capillary*0.52+crest_slope*0.32,p.sun.xz)+swell_wave.z;
        let caustic=clamp(crest*12.,-0.5,0.9);
        let direct=incident/max(vec3f(0.01),input.sky_flux+incident);
        let lit_bed=max(below-air.rgb,vec3f(0.))*undo*(1.+caustic*direct*up*smoothstep(0.,0.045,depth));
        transmitted=mix(silt_color,lit_bed*p.bed_tint.rgb,exp(-attenuation));
    }
    if interaction.w < -0.001 {
        // Approximate the plume as an 18 cm layer above the bed,
        // concentrated in its lower half. In the last few millimetres
        // there is too little water to scatter much light.
        let grain=noise(point.xz*22.-p.flecks.xy);
        let density=-interaction.w*(0.68+grain*0.64);
        let column=min(path,0.18);
        let opacity=1.-exp(-density*column*6.);
        let tint=p.sediment.rgb*submerged;
        let through=exp(-p.absorption.rgb*max(0.,path-0.075));
        transmitted=mix(transmitted,mix(silt_color,tint,through),opacity);
    }
    let fresnel = 0.02037 + 0.97963 * pow(clamp(1.+dot(n,ray),0.,1.),5.);
    let half_dir = normalize(p.sun.xyz-ray);
    // Resolve broad facets, then integrate the variance lost below a pixel.
    var spec=vec3f(0.);
    if all(abs(half_dir.xz-n.xz)<vec2f(0.142,0.32)) && coverage<1. {
        let rough = smoothstep(0.009,0.18,footprint);
        let glint_uv = flat.xz*vec2f(17.,44.)-p.flecks.zw;
        let facet = vec2f(noise(glint_uv),noise(glint_uv+13.71))-0.5;
        let width=vec2f(0.014+rough*0.012,0.031+rough*0.016);
        let filtered=sqrt(width*width+variance);
        let energy=width.x*width.y/(filtered.x*filtered.y);
        let error=(half_dir.xz - n.xz - facet*vec2f(0.065,0.24))/filtered;
        spec = sun*exp(-dot(error,error))*energy*14.*smoothstep(0.015,0.11,-ray.y)*smoothstep(0.,0.04,p.sun.y);
    }
    var water = mix(transmitted,reflected + spec * (1.-coverage), fresnel);
    // The long tail of the sun lobe remains visible outside the direct
    // glitter path. Weight it by visibility at the point of reflection.
    if dot(half_dir,n)>0.76 && p.sun.y>0. && footprint<0.055 {
        let h=normalize(half_dir-vec3f(wavelet.x,0.,wavelet.y)*1.6);
        let alpha2=max(0.0004,sigma*sigma*1.8);
        let nh=clamp(dot(h,n),0.,1.);
        let a=1.-(1.-alpha2)*nh*nh;
        let f=0.02037+0.97963*pow(1.-max(0.,dot(half_dir,p.sun.xyz)),5.);
        let d=alpha2/(3.14159*a*a);
        let weight=smoothstep(0.75,0.9,nh)*(1.-smoothstep(0.019,0.055,footprint));
        water+=sun*f*min(0.39,d/(4.*max(0.08,-ray.y)))*weight*0.29;
    }
    var change=RIPPLES_CHANGE;
    if interaction.z > 0.024 {
        water = mix(water,p.foam.rgb*illumination,wake_foam(point.xz,footprint,interaction.z));
        change=BUBBLES_CHANGE;
    }

    if depth < 0.055 {
        let scum = smoothstep(0.66,0.94,noise(point.xz*14.)*0.6+noise(point.xz*110.)*0.4);
        water = mix(water,p.scum.rgb*illumination,0.39*scum*(1.-smoothstep(0.,0.045,depth)));
        // Let the rough bed come through, retaining the reflection up
        // to the contact itself, even at a grazing angle.
        let film=mix(footprints(bed,max(base-air.rgb,vec3f(0.))*undo,ray,up),reflected,fresnel);
        water = mix(film,water,smoothstep(0.,0.007,depth));
    }
    // Clusters of tiny bubbles cling to the hull and collect where the
    // film slows against the bed. Resolve individual rims only up close.
    if footprint<0.006 && (drift.z<0.085 || depth<0.01) {
        let q=flat.xz;
        let gap=min(drift.z,depth*13.);
        let wash=noise(q*15.-p.gust.xy);
        let spray=noise(q*59.+p.gust.xy);
        let density=smoothstep(0.40,0.71,wash*0.56+spray*0.44-gap*5.);
        let uv=q*94.+vec2f(wash,spray)*0.56;
        let coverage=bubble_rims(uv,footprint*94.);
        let froth=density*coverage*(1.-smoothstep(0.003,0.006,footprint));
        water=mix(water,p.foam.rgb*illumination,0.49*froth);
    }
    return vec4f(water*air.a+air.rgb,1.+select(0.,change,SMOOTHS));
}
