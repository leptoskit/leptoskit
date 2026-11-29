---
"release": patch
---

# Roll a published release into LeptosKit Cloud production

`publish.yml` now builds the four cloud images at the released commit after the GitHub release is public, then dispatches `deploy-cloud-release.yml` at `main` with the tag, revision, and four bare `sha256:` digests. The dispatching job holds no production credential; it links the exact run GitHub returns, waits for that run to finish, and succeeds only on `success`, so a queued rollout is never reported as deployed.

The protected workflow runs only from `main`, in the `cloud-production` environment, and queues rather than cancelling a live rollout. Before the rollout step reads `OP_SERVICE_ACCOUNT_TOKEN`, it proves the tag is a release record on `main`, that the public release is the newest stable semver release, and that each digest names the canonical `linux/amd64` and `linux/arm64` GHCR manifest. The deploy job can run on an existing trusted Linux x64 runner labelled with the repository variable `LEPTOSKIT_DEPLOY_RUNNER`, and otherwise uses a hosted runner.
