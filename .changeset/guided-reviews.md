---
"leptoskit_review": minor
"leptoskit_cli": minor
"leptoskit_devtools_protocol": minor
"leptoskit_devtools": minor
---

# Guided reviews of a change with `lk review`

`lk review` runs your app before and after a change, side by side, and shows you around. Both versions are the app itself: tap through either one, and the other follows. The page lists what is different on the screen you have open and outlines it in both.

```sh
lk review --open       # this branch, with the edits you haven't committed
lk review --pr 42      # a pull request, without touching your files
lk review --expose     # also on your phone, with a code to scan
```

Press **Comment** and tap an element to say something about it. An agent gets your words with the element, the screen, and the line of code, through `lk review wait` or the new MCP tools `review_status`, `review_wait`, `review_act`, and `review_plan`. When it changes the code, the page in front of you loads the new build.

A tour says what changed and what to try, step by step. It is a small TOML or JSON file, or a code block marked `leptoskit-review` in a pull request's description.

The new `leptoskit_review` crate holds the tour, the conversation, and the comparison of two element trees. Apps report one more DevTools capability, `Annotations`, and draw labelled outlines when they get `Command::Annotate`.
