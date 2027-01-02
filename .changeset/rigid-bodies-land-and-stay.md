---
"leptoskit_game": major
---

# Rigid bodies land, stack, sleep, and stop on meshes

Dynamic rigid bodies now collide with `MeshCollider` terrain and walls via the SAH triangle BVH instead of falling through. Contact detection builds multi-point clipped manifolds for boxes, capsules, and `CompoundCollider` multi-shape bodies (with exact 3×3 inertia tensors and center-of-mass calculation), solved with warm-starting, 2D Coulomb friction cones, and split-impulse stabilization so stacks stand without collapsing and pushed objects stay grounded without gaining energy.

Resting islands automatically sleep within a second of settling and wake on external impulses, moving contacts, or support removal. Fast bodies use swept continuous collision detection with binary time-of-impact refinement so small, high-speed objects stop cleanly against thin walls and meshes without tunneling.
