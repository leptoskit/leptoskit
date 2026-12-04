# Another leptoskit app

Lets people sign in with another leptoskit app that is [its own provider](../../25-sign-in-with-your-app.md): "Sign in with MyApp". Nothing is registered there. This app names itself by the URL of a metadata document it serves, and the other app reads that document to learn its name and where to send people back ([Client ID Metadata Documents](https://datatracker.ietf.org/doc/draft-ietf-oauth-client-id-metadata-document/)).

## Set it up

1. Run `leptoskit auth provider add myapp --app https://myapp.com`. It adds:

   ```toml
   [auth.providers.myapp]
   kind = "leptoskit"
   issuer = "https://myapp.com"
   ```

   Add `name = "MyApp"` for its button.
2. In the other app's `leptoskit.toml`, let apps sign in by URL:

   ```toml
   [auth.idp]
   client_documents = true
   ```

3. Set `[auth] origin` here. The document is at `https://this-app.example/auth/client/myapp`, which is also this app's client ID there, and the other app fetches it only over `https`. In development, both apps on `localhost` work over `http`.
4. Turn on the `auth-providers` feature, and run `leptoskit auth doctor`.

## What sign-in gets

The other app asks each person once whether to let this one in, naming it as the document does and showing the host it's served from. This app is a public client there, with PKCE, and asks for `openid email profile`, or the `scopes` you set, plus `offline_access` with `store_tokens`. If the other app doesn't read documents, starting a sign-in fails with an error that says so, before anyone is sent anywhere.

By default its addresses aren't believed, as with any [OpenID Connect provider](oidc.md). A leptoskit app says an address is verified only once its owner confirmed it, so if you run both apps, `email_trust = "verified"` lets those addresses join accounts already confirmed.

To sign in as an app registered there instead, with a client ID and secret, for example so that it's one of the other app's first-party apps and can read its `roles`, use [`kind = "oidc"`](oidc.md) with the same issuer.

## Platforms

It works on the web, and in iOS, macOS, and Android apps through the system browser, as every provider does: the browser comes back to your site, which sends it on to the app. See [Sign-in](../../23-sign-in.md#sign-in-with-other-sites) for each platform.
