---
"leptoskit_cli": minor
---

# Give every pull request a preview

`lk cloud preview setup` writes a GitHub workflow that runs each pull request's version of the app at an address of its own on LeptosKit Cloud:

```sh
lk cloud preview setup --from staging
```

One comment on the pull request has the address, a code to scan with a phone, and a link to the app without the change. It is kept up to date with each commit. The preview is removed when the pull request closes.

`lk cloud preview deploy` and `lk cloud preview remove` do the same from a computer or another CI.
