---
"leptoskit_admin": minor
"leptoskit_admin_pages": minor
"leptoskit_cli": minor
---

# See and resolve crashes in the admin and with `lk crashes`

The admin's Analytics area has a Crashes page. It lists the crashes your app reported, grouped by cause, the latest first. A crash's page shows its stack, its versions, and its newest reports, and there you can resolve, ignore, or delete it.

`lk crashes` shows the same in the terminal while `leptoskit dev` runs in your project:

```sh
lk crashes
lk crashes show <id>
lk crashes resolve <id> --version 1.4.1
```

`lk mcp` has a `crashes` tool, so your coding agent can read them. It can't change them.
