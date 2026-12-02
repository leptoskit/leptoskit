---
"leptoskit_cloud": minor
"leptoskit_cloud_app": minor
"leptoskit_cli": minor
---

# Rename an organisation or change your username

An organisation's owner can now give it a new slug, a new name, or both: `rename_organization` in the control plane, `lk cloud org rename <org> --slug <slug> --name <name>` on the command line, and, for your own organisation, the username on the console's account page, which opens in place with **Save** and **Cancel**.

```sh
lk cloud org rename ana --slug ana-lima
```

Everything the organisation has is found by its ID, so projects, environments, tokens, members, billing, logs and image repositories follow the new slug without moving. Deployed environments keep their addresses. The old slug is free for anyone at once and nothing redirects from it, so update `[cloud].organization` in any `leptoskit.toml` that names it, and use `--org` with the new one. A slug can't change while one of the organisation's deployments is in flight (`deployment_in_flight`), and a slug in use is refused (`slug_taken`). Only an owner may rename, and only when signed in as themselves: API tokens can't.
