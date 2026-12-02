---
"leptoskit_admin": minor
"leptoskit_cli": minor
---

# The admin is its own `leptoskit-admin` binary

`lk` no longer carries the admin, or the analytics service it reads, so it builds faster for everyone who doesn't run one. Install the admin on the machine that does, at the version of your `lk`:

```sh
cargo install leptoskit_admin --version <lk --version> --locked
```

`lk admin` runs `leptoskit-admin` with the same arguments and points its deployment worker at that `lk`, so `lk admin serve …` works as before once it's installed. Until then, `lk admin` prints the install command. Run `leptoskit-admin serve` directly with `--lk <path>` or `LEPTOSKIT_CLI`, or let it find `lk` on the `PATH`.
