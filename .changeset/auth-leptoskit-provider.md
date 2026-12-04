---
"leptoskit_auth": minor
"leptoskit_config": minor
"leptoskit_cli": minor
---

# Sign in with another leptoskit app by its address

`kind = "leptoskit"`, or `Provider::leptoskit`, signs in with another leptoskit app from its `issuer` alone: "Sign in with MyApp", with no client ID and nothing registered there. This app serves a metadata document about itself at `/auth/client/{id}` (`Auth::client_document`), and sends that document's URL as its client ID. The other app, with `[auth.idp] client_documents = true`, reads the document and asks each person once whether to let this app in. This app needs an `https` `[auth] origin`, or `http` on `localhost` while the other app is there too. Without `client_documents` there, starting a sign-in fails with an error that says so.

`leptoskit auth provider add myapp --app https://myapp.com` writes the table, and `leptoskit auth doctor` says where the document is and what the other app needs.
