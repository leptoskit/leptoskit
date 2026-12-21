---
"leptoskit_cli": patch
---

# Check the native app identity before recording release evidence

`lk release evidence` verifies the generated iOS bundle identifier and version placeholders. Android builds can use the literal `.kitdebug` suffix in the debug build type while keeping the approved release application ID.
