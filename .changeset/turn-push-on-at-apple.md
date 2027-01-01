---
"leptoskit_cli": minor
---

# Turn push on at Apple from the command line

An iPhone app that signs by hand had to get the Push Notifications capability in Apple's developer account by hand. Turning it on there makes the app's provisioning profile invalid, so the next release could fail to sign.

`lk publish apple-push` now does both steps: it turns the capability on for the app's bundle ID and creates the profile that replaces the old one.

```sh
lk publish apple-push --out ~/keys/demo-push.mobileprovision          # lists the changes
lk publish apple-push --out ~/keys/demo-push.mobileprovision --apply  # makes them
```

- Without `--apply` it only reads from Apple, and lists each change and every profile that becomes invalid.
- It deletes nothing at Apple and never overwrites a file. The new profile's file is refused inside the project's repository.
- A second run finds push on and the new profile active, and changes nothing.

The push setup guide, under "Turn push on at Apple", has the order that keeps releases working while the profile is replaced.
