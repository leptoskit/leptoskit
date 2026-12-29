// One 1/60 s step of the linearised free-surface wave equation.
// State = displacement, displacement per tick, foam, negative suspended silt (1 for solid).
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var dest: texture_storage_2d<rgba16float,write>;
@group(0) @binding(3) var bed: texture_2d<f32>;
@group(0) @binding(4) var<uniform> impulses: Impulses;

fn face(cell:vec2i, center:vec4f) -> vec4f {
    let state = textureLoad(source,cell,0);
    // Ghost height equal to ours makes the normal derivative vanish.
    return select(state,center,state.w>0.5);
}

// Second differences of velocity along each axis. At the last wet cell
// reflect into the water instead of reaching through a thin wall.
fn curvature(cell:vec2i, dir:vec2i, center:vec4f, opposite:f32) -> f32 {
    let next=textureLoad(source,cell+dir,0);
    if next.w>0.5 {return opposite-center.y;}
    return face(cell+2*dir,next).y-2.*next.y+center.y;
}

@compute @workgroup_size(8,8)
fn step(@builtin(global_invocation_id) id:vec3u) {
    let cell = vec2i(id.xy);
    let side = f32(textureDimensions(source).x);
    let dx = p.region.z/side;
    let q = (vec2f(id.xy)+0.5-side*0.5)*dx + p.region.xy;
    let depth = p.eye.w - textureLoad(bed,cell,0).x;
    let flow = current_and_clearance(q);
    var v = flow.xy;
    let open_water = smoothstep(0.,min(2.5*dx,0.6),flow.z);
    var solid = depth <= 0. || masked(q);
    var force = 0.;
    for(var i=0u;i<u32(p.shore.z);i++) {
        let post = p.obstacles[i];
        let delta = q-post.xy;
        solid = solid || dot(delta,delta)<post.z*post.z;
        // Alternating eddies shed into the current on the downstream side.
        let axis = p.motion.xy / max(0.001,length(p.motion.xy));
        let x = dot(delta,axis);
        let y = dot(delta,vec2f(-axis.y,axis.x));
        let width = max(dx,post.z);
        let field = vec2f(x-width*1.6,abs(y)-width*0.9)/width;
        force += 0.00065*min(1.,length(v)*3.)*exp(-dot(field,field))*sin(p.scatter.w+sign(y)*1.57);
    }
    if solid {
        textureStore(dest,cell,vec4f(0.,0.,0.,1.));
        return;
    }
    var foam = 0.;
    var sediment = 0.;
    // The blade tips carry opposite circulation. The inner core turns
    // faster than the outer water, winding entrained bubbles into an arc.
    for(var i=0u;i<u32(p.gust.w);i++){
        let stroke=p.strokes[i];
        let t=stroke.velocity.z;
        let speed=length(stroke.velocity.xy);
        let axis=stroke.velocity.xy/speed;
        let lateral=vec2f(-axis.y,axis.x);
        let radius=max(3.*dx,stroke.shape.z);
        let decay=exp(-1.1*t);
        let centre=stroke.shape.xy+p.motion.xy*t+axis*min(1.5,speed)*0.24*(1.-decay);
        let delta=(q-centre)/radius;
        if dot(delta,delta)>25. {continue;}
        let side=select(-1.,1.,dot(delta,lateral)>0.);
        let d=delta-side*lateral*(1.+0.22*t);
        let r2=dot(d,d);
        let strength=min(1.,speed*0.67)*decay;
        let core=1./(0.44+r2);
        let tangent=side*vec2f(-d.y,d.x);
        v+=tangent*core*strength;
        let angle=side*core*min(1.5,speed)*(1.-decay)/radius;
        let spoke=axis*cos(angle)+lateral*sin(angle);
        let crest=max(0.,dot(d,spoke))*exp(-2.7*(r2-0.58)*(r2-0.58));
        foam+=0.11*strength*crest*crest;
        // Only the rising arm traps bubbles. The opposite arm must
        // still pull down or repeated strokes raise the whole creek.
        // Within one radius the disks cannot overlap. The dipole is odd
        // on each ring and the radial term integrates to zero over area:
        // integral from 0 to 1 of (1-u)^2 (1-4u) du = 0 for u = r^2.
        let rim=max(1.-r2,0.);
        let lift=0.0045*dot(d,spoke)-0.0024*(1.-4.*r2);
        force+=strength*rim*rim*lift;
    }
    for(var i=0u;i<u32(impulses.info.x);i++) {
        let impact = impulses.list[i];
        let delta = q-impact.shape.xy;
        let radius = max(dx*3.,impact.shape.z);
        let norm2 = dot(delta,delta)/(radius*radius);
        if norm2 < 9. {
            let along = dot(delta,impact.velocity.xy)/(radius*(1.+length(impact.velocity.xy)));
            // A plunge displaces water in lobes around the entry. The angled
            // impulse and returning drops interrupt the expanding wavefront.
            let entry = smoothstep(0.006,0.022,abs(impact.shape.w));
            let heading=impact.velocity.xy+vec2f(0.031,0.017);
            let axis=heading/max(length(heading),0.001);
            let across = dot(delta,vec2f(-axis.y,axis.x))/radius;
            let skew = clamp(0.63*across + 1.15*along*across,-0.8,0.8);
            let profile=norm2*(1.+entry*skew*0.75);
            // Spread sub-grid contacts without turning a raindrop into a paddle.
            let weight = exp(-profile*1.6)*(impact.shape.z/radius);
            // Positive centre and opposite rim avoid introducing a permanent
            // step in the mean height. The dipole points along the wake.
            // Part of a fast entry goes into the crown and returns as
            // many smaller fronts instead of a single coherent wave.
            force += weight*impact.shape.w*(1.-1.6*profile+along*2.5)*(1.-0.63*entry);
            foam += weight*abs(impact.shape.w)*6.;
            // Entries kick fine material off a reachable bed. Rain and
            // pressure from a passing hull cannot disturb deep sediment.
            sediment += max(-impact.shape.w-0.006,0.)*86.*exp(-0.61*norm2)
                      * smoothstep(0.03,0.09,impact.shape.z)*(1.-smoothstep(0.24,0.61,depth));
        }
    }
    let prev = textureLoad(source,cell,0);
    let right=face(cell+vec2i(1,0),prev);
    let left=face(cell-vec2i(1,0),prev);
    let front=face(cell+vec2i(0,1),prev);
    let back=face(cell-vec2i(0,1),prev);
    let neighbours=right.xy+left.xy+front.xy+back.xy;
    // Start newly uncovered cells at the mean of their fluid neighbours.
    // The old solid cells have zero height and velocity.
    var center=prev.xy;
    if prev.w>0.5 {
        let solids=vec4f(right.w,left.w,front.w,back.w)>vec4f(0.5);
        center=neighbours/max(1.,dot(select(vec4f(1.),vec4f(0.),solids),vec4f(1.)));
    }
    // Nine-point height stencil reduces the directional speed difference
    // between axial and diagonal waves. Use the four corners at 1/6 weight.
    let diagonal=face(cell+vec2i(1,1),prev).x+face(cell+vec2i(-1,1),prev).x
                 +face(cell+vec2i(1,-1),prev).x+face(cell-vec2i(1,1),prev).x;
    let lap=neighbours-4.*center;
    let pressure=(4.*lap.x+diagonal-4.*center.x)/6.;
    let opposite=curvature(cell,vec2i(1,0),prev,left.y)+curvature(cell,vec2i(-1,0),prev,right.y)
                +curvature(cell,vec2i(0,1),prev,back.y)+curvature(cell,vec2i(0,-1),prev,front.y);
    // Upwind transport with a positive centre weight at every flow speed.
    let stride=v/(60.*dx);
    let w=abs(stride)/max(1.,abs(stride.x)+abs(stride.y));
    let upstream=select(vec2f(right.w,front.w),vec2f(left.w,back.w),stride>vec2f(0.));
    let carried=prev.w+dot(w,upstream-prev.w);
    let silt=clamp(0.992*carried-sediment,-1.,0.);
    // c² = g h. Cap (c dt/dx)² for the fixed time step.
    // Resolve the varying speed on the sloping bed even where the
    // deep-water cap would turn every disturbance into a perfect circle.
    let shoal=1.-smoothstep(0.06,0.36,depth);
    let current=dot(q-v*p.gust.z,vec2f(19.2,13.4));
    let cross_current=dot(q,vec2f(-10.7,23.3));
    let shear=min(1.,length(v)*5.)*sin(current)*sin(cross_current);
    let limit=0.4*(1.-shoal*(0.36+0.24*shear));
    let courant2 = min(limit,9.81*min(depth,0.18)/(3600.*dx*dx));
    let edge = min(vec2f(cell),side-1.-vec2f(cell));
    let sponge = smoothstep(0.,12.,min(edge.x,edge.y));
    // Fourth-order viscosity penalises grid-scale motion much more than
    // the wake. Each axis contributes up to 4². Even at the maximum
    // pressure eigenvalue, 0.4*16/3 + 2*0.022*32 < 2*(1+0.915).
    let viscosity=0.022*(opposite-2.*lap.y);
    let change=select(courant2*pressure-viscosity,0.,prev.w>0.5);
    let drag=mix(0.94,0.9985,open_water)-shoal*0.025;
    let speed = clamp(drag*center.y + change + open_water*force,-0.045,0.045)*sponge;
    let height = clamp(center.x+speed,-0.16,0.16)*sponge;
    let upstream_foam=select(vec2f(right.z,front.z),vec2f(left.z,back.z),stride>vec2f(0.));
    let froth=prev.z+dot(w,upstream_foam-prev.z);
    let bubbles = clamp(froth*0.962+foam+max(abs(speed)-0.012,0.)*4.,0.,1.);
    textureStore(dest,cell,vec4f(height,speed,bubbles,silt*sponge));
}
