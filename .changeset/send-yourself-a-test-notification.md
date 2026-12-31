---
"leptoskit_cli": minor
"leptoskit_cloud": minor
---

# Send yourself a test notification

`lk cloud notifications test` sends a test notification to your own devices in an app on LeptosKit Cloud. If none of them gets it, the command stops at the step that failed and says what to do:

```text
ok      LeptosKit Cloud serves this app's notifications
ok      You have an account in the app
ok      The notifications service took the test
failed  You have a device with notifications on
        you have no device with notifications on in this app: open it on the device, sign in, turn notifications on there, and run this again
```

It finds your account in the app by an address you have confirmed on LeptosKit Cloud and in the app, and can't send to anyone else. The text is fixed and shows nothing from your app. An API token can't send one.
