---
"leptoskit_cli": minor
"leptoskit_cloud": minor
---

# A project's logo from the app's own icon

When `lk cloud deploy` or `lk cloud launch` ships a project that has no logo, the CLI now uses the app's icon as its logo once the deployment is accepted, and says so on one line: `Used assets/icon.svg as the project's logo. Change it in the project's settings.` It looks at `app.icon` or `[app.icons]`, then `[app.icons.web].favicon`, then `icon.svg`, `logo.svg`, `favicon.svg`, `apple-touch-icon.png`, `icon.png`, `logo.png` and `favicon.png` in the app's folder and its assets and public folders. A PNG from 32 pixels or an SVG of any shape is drawn whole on a clear 256-pixel square.

It never replaces a logo, and after someone removes a project's logo deploys don't bring it back until someone sets one again. An icon outside the project, over 10 MB, or one that can't be drawn is skipped, with one line saying why when it's the one `leptoskit.toml` names; an SVG never reads other files while it's drawn. Nothing about the logo fails, slows or changes a deploy, and `--json` output is the same as before.

The control plane has a new mutation, `suggest_project_picture`, which needs the `Deploy` permission (so a `deploy` token may call it) and answers `SuggestedPicture { used, project }`, and projects remember when their logo was removed. An SVG app icon that isn't square is now centred in the generated icons instead of drawn from the top-left corner.
