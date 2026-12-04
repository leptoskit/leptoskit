# Google

Lets people sign in with their Google account, including Google Workspace accounts. Last checked against Google's documentation on 30 October 2026.

## Set it up

1. Run `leptoskit auth provider add google`. It adds this to `leptoskit.toml` and prints the steps below with your addresses filled in:

   ```toml
   [auth.providers.google]
   client_id_env = "GOOGLE_CLIENT_ID"
   client_secret_env = "GOOGLE_CLIENT_SECRET"
   ```

2. In the [Google Cloud console](https://console.cloud.google.com/apis/credentials), create an OAuth client ID of type "Web application".
3. Add your redirect URIs: `https://myapp.com/auth/callback/google` (your `[auth] origin` followed by `/auth/callback/google`), and for development `http://localhost:3000/auth/callback/google`.
4. Set `GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET` in your server's environment.
5. Turn on the `auth-providers` feature on your server's `leptoskit` dependency, and run `leptoskit auth doctor`.

## What sign-in gets

Google's OpenID Connect ID token: a stable ID for the person, their name and picture, and their email address with Google's `email_verified` flag. Google vouches for a Gmail address, and for a Google Workspace account's (its token carries `hd`), when it says it checked it, as [Google advises](https://developers.google.com/identity/gsi/web/guides/verify-google-id-token): that address joins the account confirmed. Any other address Google checked only once, when the account was made, so it waits on the connected account until the person confirms it with an emailed code. Either way, it never signs in to another account that has the same address; see [which addresses a provider vouches for](../../23-sign-in.md#which-addresses-a-provider-vouches-for). leptoskit asks for the `openid`, `email`, and `profile` scopes; set `scopes` in the table to change them.

## Platforms

It works on the web, and in iOS, macOS, and Android apps through the system browser, with the same redirect URIs: the browser comes back to your site, which sends it on to the app. See [Sign-in](../../23-sign-in.md#sign-in-with-other-sites) for each platform.
