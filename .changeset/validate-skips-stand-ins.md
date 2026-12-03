---
"leptoskit_native": patch
---

# Leave stand-ins out of a tree's validation walk

Validating an element tree leaves memo stand-ins out of its walk as it reaches them, instead of queuing each and skipping it later. A scrolled list's children are nearly all stand-ins, so its walk no longer grows a queue for them. With one codegen unit, the native benchmark's screen guest spends 1.1% fewer host instructions per drag step.
