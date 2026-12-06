---
"leptoskit_cloud_app": minor
---

# A project overview and an environment switch in the console

`/<org>/<project>` is a project's overview: its name, region and environments. A row of pills switches between environments, production first, then staging, then previews with the newest first. Each environment also has a card with what it's for and each process's size, copies and sleep. The card says when its scale was changed in the console since the last release's `leptoskit.toml`. Project cards on `/<org>` now link to the overview.

`/<org>/<project>/<env>` is an environment's page, in a frame that later sections share (`[env]/_layout.rs`). The frame names the project and has the environment switch, which keeps the page when it changes environment. The page shows what the environment's cluster last reported: its address, each process's state and restarts, and when it reported. An environment with nothing shipped says so and gives the command that ships to it. Its scale card sits beside that. An address that names no project or environment the person can see is a 404.

The console reads `projects::project` and `projects::environment_status` for these pages, keyed by the route alone. The top bar names the project and the environment, and the rail marks the current project.
