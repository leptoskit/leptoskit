# android_push

Asks Google, once a week, whether an Android app with no Firebase project still gets pushes while it is closed. `.github/workflows/android-push.yml` runs it on a schedule and by hand, never on a pull request.

LeptosKit's own notifications service sends, through its own Web Push code; Google delivers; and an app on an emulator receives with LeptosKit's notifications plugin, the same code that ships in apps. The steps, in order:

1. An app registers with no Firebase project, and Google takes a push to its address.
2. A push arrives after the app is swiped away.
3. A push arrives after the app's process is killed.
4. Tapping the notification opens the right screen.

## When it fails

The run's summary names the step that broke, and the Google Play services version it broke on. A failure in a step means that Play services changed, or that LeptosKit's Web Push code or its plugin did: run it again by hand, then compare the version with the last run that passed. When the summary is missing, the emulator or the build failed first, and the run says nothing about Google.

A new address that Google refuses is not a failure by itself. Google refuses some for up to about ten seconds, so a 404 or 410 for an address that has never taken a push is tried again after 2, 4, 8, 16 and 30 seconds, as the notifications service does.

## What it can't tell you

- An emulator image has the Play services it was published with, and phones update theirs sooner. Move `IMAGE` in the workflow up when Google publishes a newer one.
- It says nothing about real phones, phones without Google Play, or how fast pushes arrive.

## Running it yourself

`setup/android_push/run.sh`, on Linux with KVM or an Apple silicon Mac. It needs a JDK, Rust, and an Android SDK in `ANDROID_HOME` that has the emulator image. Set `SERIAL` to use a phone or an emulator that is already running.
