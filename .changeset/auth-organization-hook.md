---
"leptoskit_auth": minor
---

# Keep an app's own rows in step with organizations

`OnOrganization`, registered with `AuthBuilder::on_organization`, hears every change auth makes to an organization or who's in it, in the transaction that makes it: `OrganizationChange::Create`, `Update`, `Delete`, `Invite`, `Join` (with what let them in, as `Joining`: an invitation, a domain, a request, single sign-on, or a directory), `Role`, and `Leave` (`Leaving`: they left, were removed, or their directory turned them off), and who made it. The app's rows follow in the same transaction, or it refuses with `AuthError::organization_refused`, which rolls back the change and tells the person why. Deleting an account that was alone in an organization tells it too.

`AuthError::OrganizationRefused` now holds a `Cow<'static, str>`, so its reason can be the app's own.
