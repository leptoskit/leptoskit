---
"leptoskit_cloud": minor
"leptoskit_cloud_app": minor
"leptoskit_auth_ui": minor
---

# Logos for projects and organisations, and profile pictures

A project and an organisation can each have a logo in the LeptosKit Cloud console, and a person can have a profile picture. They show beside the name in the side rail, the list of organisations, the project cards, the members list, and the account button; without one, the first letter of the name shows instead, as before.

An organisation's owners change its logo under **Settings → General**, and a project's owners, admins, and developers change its logo on the project's settings page. Each person changes their own picture on their account page. Pick a PNG, JPEG, WebP, or SVG file: the console turns it into a square PNG 256 pixels across before it sends it, showing a logo whole and a photo's middle square.

The control plane keeps the pictures itself and refuses anything but a square PNG from 32 to 512 pixels a side and at most 256 KiB. `set_organization_picture`, `remove_organization_picture`, `set_project_picture`, and `remove_project_picture` change them, and `OrganizationSummary`, `ProjectSummary`, and `Member` carry a `picture` address when there is one. A person's picture belongs to their personal organisation, so it goes when that organisation stops being personal.

`OrganizationProfile` in `leptoskit_auth_ui` takes `logo(mark, field)` and `member_mark(mark)`, so an app that keeps logos itself can show its own mark in the header and the members list and its own field in place of the logo address.
