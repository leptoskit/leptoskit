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

@compute @workgroup_size(8,8)
fn step(@builtin(global_invocation_id) id:vec3u) {
    let cell = vec2i(id.xy);
    let side = f32(textureDimensions(source).x);
    let dx = p.region.z/side;
    let q = (vec2f(id.xy)+0.5-side*0.5)*dx + p.region.xy;
    let depth = p.eye.w - textureLoad(bed,cell,0).x;
    let flow = current_and_clearance(q);
    let v = flow.xy;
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
        force += 0.00065*min(1.,length(v)*3.)*exp(-dot(field,field))*sin(p.scatter.w*9.+sign(y)*1.57);
    }
    if solid {
        textureStore(dest,cell,vec4f(0.,0.,0.,1.));
        return;
    }
    var foam = 0.;
    var sediment = 0.;
    for(var i=0u;i<u32(impulses.info.x);i++) {
        let impact = impulses.list[i];
        let delta = q-impact.shape.xy;
        let radius = max(dx*3.,impact.shape.z);
        let norm2 = dot(delta,delta)/(radius*radius);
        if norm2 < 9. {
            let along = dot(delta,impact.velocity.xy)/(radius*(1.+length(impact.velocity.xy)));
            // Spread sub-grid contacts without turning a raindrop into a paddle.
            let weight = exp(-norm2*1.6)*(impact.shape.z/radius);
            // Positive centre and opposite rim avoid introducing a permanent
            // step in the mean height. The dipole points along the wake.
            force += weight*impact.shape.w*(1.-1.6*norm2+along*2.5);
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
    let lap=select(neighbours-4.*center,vec2f(0.),prev.w>0.5);
    // Upwind transport with a positive centre weight at every flow speed.
    let stride=v/(60.*dx);
    let w=abs(stride)/max(1.,abs(stride.x)+abs(stride.y));
    let upstream=select(vec2f(right.w,front.w),vec2f(left.w,back.w),stride>vec2f(0.));
    let carried=prev.w+dot(w,upstream-prev.w);
    let silt=clamp(0.992*carried-sediment,-1.,0.);
    // c² = g h. Keep (c dt/dx)² below the 2D five-point CFL limit 1/2.
    let courant2 = min(0.4,9.81*min(depth,0.18)/(3600.*dx*dx));
    let edge = min(vec2f(cell),side-1.-vec2f(cell));
    let sponge = smoothstep(0.,12.,min(edge.x,edge.y));
    // Velocity diffusion damps short waves preferentially. The maximum
    // five-point eigenvalue is 8. The stability bound with viscosity is
    // 8*(courant2 + 2*0.04) < 2*(1 + drag), even beside the hull.
    let drag=mix(0.94,0.993,open_water);
    let speed = clamp(drag*center.y + courant2*lap.x + 0.04*lap.y + open_water*force,-0.045,0.045)*sponge;
    let height = clamp(center.x+speed,-0.16,0.16)*sponge;
    let bubbles = clamp(prev.z*0.962+foam+max(abs(speed)-0.012,0.)*4.,0.,1.);
    textureStore(dest,cell,vec4f(height,speed,bubbles,silt*sponge));
}
