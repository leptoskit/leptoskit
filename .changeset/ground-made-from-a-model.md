---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# Walk on a model

A `MeshCollider` makes the triangles of a model solid. People walk on it, their feet lie on it, and rays and spheres stop at it, so a muddy bank no longer has to be laid out in tilted boxes.

```rust
let ground = landing.pieces().filter(|piece| piece.node().starts_with("ground"));
let solid = TriangleMesh::new(ground)?;
world.spawn((Transform3d::default(), MeshCollider::new(Arc::new(solid))));
```

- **Choose what is solid** by node and by material with `Asset::pieces`.
- **Make it ahead of time.** `TriangleMesh::to_bytes` and `from_bytes` store it. Ground of 176,000 triangles takes 7 MB, and about a millisecond to read.
- **Know what was hit.** `PhysicsRaycastHit::triangle` says which triangle it was, and `hit.material(&world)` what it is made of, so mud can sound unlike wood. If you make a `PhysicsRaycastHit` yourself, it needs the new field.
- `ProceduralMaterial::named` gives a material a name, and `BoxTree` is the tree of boxes that casts and picking use, for triangles of your own.

A `RigidBody` still falls through a model. Put a `Collider` where things have to land.
