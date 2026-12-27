---
"leptoskit_relay": minor
"leptoskit_review": minor
"leptoskit_cli": minor
---

# Give a review a link that opens anywhere

`lk review --share` gives a guided review a public address, also when it runs on a computer nobody can reach, such as an agent's container. The page, the version before, and the version after each get a name at a relay. The link stays the same the next time you review that branch or pull request.

```sh
export LEPTOSKIT_RELAY=https://reviews.example.com LEPTOSKIT_RELAY_TOKEN=…
lk review --share
```

`lk review relay https://reviews.example.com` runs a relay on a server of yours, behind anything that ends TLS for the domain and the names right under it.

The new `leptoskit_relay` crate has both sides. The computer calls the relay, and one WebSocket carries every request back to it, with streaming bodies and WebSockets.

In the review, tapping an element now puts the cursor in the comment. Before, what you typed still went to the app.
