---
"leptoskit_cli": minor
---

# Plan a release from a reviewed Git tree

Use `lk release plan --request-sha256` with `--merged-commit` to plan from a request approved before the merge commit existed. The planner checks the request bytes, checked-out commit and Git tree before comparing the candidate with the shipped build.
