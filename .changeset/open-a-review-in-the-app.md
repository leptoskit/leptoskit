---
"leptoskit_cli": minor
"leptoskit_codepush": minor
"leptoskit_plugin_dev_client": minor
"leptoskit_review": minor
---

# Open a review in the LeptosKit app from a link

With `lk review --phone`, the review's page has **Open in the app** on a phone. One press goes from the browser to the LeptosKit app, which runs the native app before and after the change. So one code is enough: scan it with the phone's camera, look around in the browser, and go on in the app.

The link is `leptoskit://open?url=<address>`, and any page can have one. The LeptosKit app names the computer it leads to, and waits for a press on **Open**. Build the app again from `examples/dev_client` to have it.
