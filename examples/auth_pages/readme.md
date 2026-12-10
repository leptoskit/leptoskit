# auth_pages

Compiles and headlessly renders the exact auth screens and route templates emitted by `leptoskit generate auth` (both mounted `leptoskit::auth_ui` routes and ejected `--idp` screens), ensuring the CLI's code generator stays in sync with `leptoskit_auth` and `leptoskit_auth_ui`.

## What it covers

- Sign-in (including `--idp` OAuth continuation), account, security, devices, connected apps, developer apps, consent, and device authorization routes.
- Both mounted (`leptoskit::auth_ui`) and ejected template modules pulled directly from `crates/leptoskit_cli/src/auth_pages/templates/`.

## Run the tests

```bash
cargo test -p auth_pages_example
```

See the [Sign-in guide](https://leptoskit.dev/docs/guide/23-sign-in.html) for using `leptoskit generate auth` in an app.
