---
"leptoskit_cloud": minor
"leptoskit_cloud_app": minor
---

# Make and remove previews with a deploy token

`prepare_preview` makes a preview environment, or finds it, and gives it the variables and secrets of another environment that it doesn't have. It never copies production's, or what signs in to the app stores. `remove_preview` deletes a preview. Both need what a deployment needs, so a CI token with the `deploy` scope can run previews. Deleting any other environment still needs the `admin` scope.

The control plane also serves a code to scan for each environment, at `/_leptoskit/codes/<hostname>.svg`, so that a comment on a pull request can show one.
