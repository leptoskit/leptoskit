---
"leptoskit_rpc_codegen": minor
---

# Resume a write after browser approval

Generated commands for writes with `cli = true` and `confirm` now show a review link and exit with code 7. After the account owner approves, repeat the same command with `--approval <ID>`. Scripts can read the review URL, ID and lifetime from the `--json` error.

Wire-enabled CLIs now use the published `leptoskit_wire` 0.5 series. Confirmed writes always use JSON.
