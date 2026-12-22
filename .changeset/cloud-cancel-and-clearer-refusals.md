---
"leptoskit_cli": minor
---

# Cancel a Cloud deployment, and read clearer refusals

`lk cloud cancel <number>` stops a deployment that is still queued or building, before it changes what the environment runs.

`lk cloud env update --process <name>` changes the scale of one of an environment's services. Without it, the app's scale changes, as before.

When Cloud refuses something, `lk` now prints the server's own sentence and the command to run next, with the organisation, project, environment and `--url` you typed already filled in.
