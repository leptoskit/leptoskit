# The Cloud's Apple push key

LeptosKit Cloud can keep one Apple push key for an organisation, and push that organisation's own apps with it. This page is how the owner's key gets there. What the control plane does with it is in [hosted notifications](cloud-notifications.md#an-organisations-apple-push-key-as-built).

- Workflow: [`set-apple-push-key.yml`](../../.github/workflows/set-apple-push-key.yml), started by hand.
- Script: [`set_apple_push_key.sh`](../../setup/scripts/set_apple_push_key.sh). Test, with a stub `op` and a stub `curl`: [`test_set_apple_push_key.sh`](../../setup/scripts/tests/test_set_apple_push_key.sh).
- References: [`deploy/cloud/apple-push-key.monosecret.toml`](../../deploy/cloud/apple-push-key.monosecret.toml).

The job reads the three values from 1Password in one batch and sends them in the body of one request. It prints whether the Cloud took them and nothing else, not even the key's ID. It never retries a failed read, because the 1Password account is rate-limited and shared.

## Set it up once

1. **A 1Password service account** that can read the one vault the manifest names, and nothing else. The account in `cloud-production` can't read it, and shouldn't: a release doesn't need this key.
2. **A Cloud API token** for the organisation, with the `shared_keys` scope and no other: `lk cloud token create push-key --scope shared_keys`. Only an owner or an admin can make one, and it can do nothing but set, remove and name the key. Revoke it after the run if the key won't change again soon.
3. **A GitHub environment** named `cloud-push-key` that admits `main` only, with:

| Kind     | Name                           | Value                       |
| -------- | ------------------------------ | --------------------------- |
| Secret   | `OP_SERVICE_ACCOUNT_TOKEN`     | the service account's token |
| Secret   | `LEPTOSKIT_CLOUD_TOKEN`        | the API token               |
| Variable | `LEPTOSKIT_CLOUD_ORGANIZATION` | the organisation's slug     |

Then run **set the Cloud's Apple push key** from the Actions tab. The Cloud has to be running a release with this feature.

## Replace the key

Create the new key at Apple first and leave the old one working. Put the new key and its ID in 1Password, run the workflow, and check a push with `lk cloud notifications test`. Then revoke the old key at Apple. Revoking first stops every push to Apple devices until the workflow has run.

## When it fails

| It says                                              | Do this                                                                                         |
| ---------------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| something `is not set`                               | Add it to the `cloud-push-key` environment. Nothing was read.                                   |
| an error from `monosecret`                           | Don't run it again at once. Check the service account's access and its rate limit first.        |
| `HTTP 401` or `403`                                  | The API token has expired, belongs to another organisation, or lacks the `shared_keys` scope.   |
| `invalid_key`, `invalid_key_id` or `invalid_team_id` | The field in 1Password isn't what Apple issued. The key may be with or without its line breaks. |
| `the Cloud didn't answer`                            | Run it again. Setting the same key twice is safe.                                               |
