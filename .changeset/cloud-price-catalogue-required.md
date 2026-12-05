---
"leptoskit_cloud": minor
"leptoskit_cloud_app": minor
"leptoskit_cloud_platform": minor
---

# A control plane starts priced, or says so

A control plane with no price catalogue used to start anyway, and then nothing capped or limited an organisation: no plan limits, no spend cap, no sweeper suspension. The platform generator's generated deployments had this hole out of the box, because they mounted no catalogue.

Three things changed:

- `leptoskit-cloud-control serve` refuses to start without a price catalogue (`LEPTOSKIT_CLOUD_PRICE_CATALOGUE`). Only `serve --dev` can run without one, and only with `LEPTOSKIT_CLOUD_ALLOW_UNPRICED=true` written beside it: the control plane then prints a line saying it runs unpriced.
- An organisation whose plan the catalogue doesn't have — one whose plan was dropped since it moved onto it — is refused instead of unlimited: it makes no new project or domain, deploys nothing, its hosted pushes stop, and the sweeper puts what it runs to sleep, until its plan returns or it moves to a priced one. Its usage is still counted and shown. (A `--dev` control plane running unpriced by its operator's opt-in keeps letting everything through, as before.)
- The platform generator's `[control_plane]` gained `price_catalogue`: the operator's catalogue as JSON. Without it, the shipped catalogue is mounted read-only into the control plane and given to it as `LEPTOSKIT_CLOUD_PRICE_CATALOGUE`, so a generated deployment can no longer boot uncapped.
