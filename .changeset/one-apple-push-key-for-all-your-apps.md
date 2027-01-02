---
"leptoskit_cli": minor
"leptoskit_cloud": minor
"leptoskit_notifications": patch
---

# One Apple push key for all your apps

An organization on LeptosKit Cloud can store its Apple push key once:

```sh
lk cloud notifications apple-key set --team-id DEF4567890 --key-id ABC1234567 < AuthKey_ABC1234567.p8
```

Each of its apps that sets `LEPTOSKIT_NOTIFICATIONS_APNS_TOPIC` and no key of its own is then pushed with it. An app that names another Apple team isn't, and no other organization ever is. The key is encrypted and can't be read back. Only an owner or an admin can set it. A script needs an API token with the new `shared_keys` scope, which does nothing else.

The notifications service now also accepts an APNs key that lost its line breaks, as a one-line secret field leaves it.
