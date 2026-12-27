---
"leptoskit_cloud": minor
"leptoskit_cli": minor
---

# Move a Cloud project to another organisation

`lk cloud project transfer notes --to acme --confirm notes` moves a project, such as one of your own, to another organisation where you may make projects.

- Everything in it moves too: environments, secrets, databases and their backups, domains, notifications and history. What it runs keeps running at the same addresses, and nothing restarts.
- The new organisation's roles decide who can see it. The roles people had on the project and the API tokens bound to it stop working.
- What it uses from then on is on the new organisation's bill.
- It's refused while a deployment or backup is under way, and when the project doesn't fit the new organisation's plan. `--slug` gives it another slug when its own is taken there.
- The command also changes the link in the folder's `leptoskit.toml`.

Run the Cloud migrations before upgrading.
