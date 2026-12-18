---
"leptoskit_cli": minor
"leptoskit_config": minor
---

# Host signed CLI downloads with your Cloud app

Set `[cli.publish].provider` to `"cloud"` and pin your public key. Run `lk cli publish` to stage a release and `lk deploy` to verify it and serve downloads at `/assets/cli/index.html`. Local, S3 and GitHub releases also include the download page.
