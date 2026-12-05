---
"leptoskit_cloud": patch
---

# A failed release keeps no secret value in its reason

When a release ends without applying, the reason its worker reported is kept for the tenant to read on the deployment's page. If that reason quoted a secret's value the release had leased — a worker echoing what a process printed does exactly that — the value is now replaced, the same way a publish's report and failure reason already are, before anything is stored. The rest of the reason is kept, and no table the platform serves carries the value.
