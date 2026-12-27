---
"leptoskit_cli": minor
---

# Put a guided review on its pull request

`lk review --comment` writes the review's address on the pull request, with a code to scan and links to the app before and after the change:

```sh
lk review --pr 42 --comment
```

There is one comment. It is brought up to date when the review starts again, and says so when it stops. Whoever opens the links signs in first, so nothing in the comment lets anyone in by itself.
