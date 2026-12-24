---
"leptoskit_cli": minor
"leptoskit_cloud": minor
"leptoskit_cloud_app": minor
---

# Open a shared review by signing in

The link that `lk review --share` prints has a key in it, so it opens the review for whoever reads it. Now the address without the key works too. It has people sign in to LeptosKit Cloud, and opens for the person who shares the review and for everyone who may deploy the project. So it can go on a public pull request:

```text
https://r-….example.com          the guided review
https://r-….example.com/before   the app without the change
https://r-….example.com/after    the app with it
https://r-….example.com/code.svg a code to scan, for a comment
```

The console's new page `/review` asks before it opens one. Behind it are two operations, `open_review` and `admit_reviewer`. A relay of your own knows nobody, so its reviews still open only with the key.
