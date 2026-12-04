---
"leptoskit_cloud": minor
"leptoskit_cloud_app": minor
"leptoskit_auth_ui": minor
---

# People can delete their Cloud account

The console's Security page now offers **Delete account**. The control plane deletes the person's own organisations along with the account, once those have no projects and no subscription that will charge again. It takes them out of organisations other people stay in, stopping their tokens and the invitations they sent there, and takes away their operator role.

Some things have to be dealt with first: being the only owner of a team others are in, an organisation that still has projects or a renewing subscription, or being this cloud's only operator. When any of these remain, nothing is deleted, and one sentence names all of them. Once the account is gone, the browser loads a fresh sign-in page.

`leptoskit_auth_ui`'s `Account` gains `on_deleted`, which says where to go once the account is gone. Its alerts and notices now wrap a long message inside their box instead of cutting it off.
