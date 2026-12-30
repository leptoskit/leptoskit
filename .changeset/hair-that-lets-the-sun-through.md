---
"leptoskit_3d": minor
---

# Hair can let the sun through by its alpha

A pale beard or grey curls got near-black dots in the sun. Hair is cut out of cards at a low alpha, so every strand cast a full shadow on the ones behind it, even where it was mostly clear.

Now a material can say that its shadow is as thin as its alpha:

```json
{
	"name": "Beard",
	"alphaMode": "MASK",
	"alphaCutoff": 0.12,
	"extras": { "shadow_by_alpha": true }
}
```

In Blender this is a custom property of the material. In code it is `ProceduralMaterial::shadow_by_alpha()`. Where the alpha is 0.3, 0.7 of the sun gets through. The hair itself is drawn as before.

Materials that don't ask for it, such as leaves and nets, look exactly as they did. The shadow is made of fine dots that `AntiAliasing::OverTime` smooths away, so use the two together.
