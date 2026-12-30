---
"leptoskit_notifications": patch
"leptoskit_cli": patch
---

# An example that sends one push through Apple

`cargo run -p leptoskit_notifications --features service --example send_apple_push -- apple …` sends one push to one iPhone, with the same code the notifications service uses, and prints Apple's status and `apns-id`. It reads the key, its ID, and the team ID from files, and never prints them.
