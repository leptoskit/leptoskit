---
"leptoskit_game": major
---

# Continuous swept tool hit detection

`leptoskit_game` adds continuous swept hit detection (`sweep_first`, `sweep_all`, `sweep_first_with_material`, `sweep_all_with_material`, `ToolShape`, `SweepQuery`, `SweepHit`, and `SurfaceMaterial`) for tools, blades, shafts, heads, and projectiles moving between simulation poses or world-space endpoints.

- Supports point/tip (`ToolShape::Point`), segment/edge/capsule (`ToolShape::Segment`), and offset head (`ToolShape::Head`) geometries, subdividing fast rotational arcs so swings cannot tunnel through thin targets.
- Queries both primitive `Collider` shapes and `MeshCollider` triangle BVHs, returning the earliest normalized time of impact `t`, world-space contact point, outward unit normal, surface material, triangle index, and instantaneous impact velocity and speed including angular lever-arm velocity.
- Supports entity ignore lists, layer masks, optional sensor hits, and caller-provided material lookups.
