---
"leptoskit_cli": minor
---

# Check every supported RPC client baseline

`lk rpc check --manifest rpc-clients.json` checks the current spec against every still-supported client protocol generation's frozen baseline, including the current generation, and enforces an explicit protocol minimum, staged deprecation, and retirement rules. Protocol generations stay independent of native app releases and code-push bundle versions. `--against` still checks one baseline.
