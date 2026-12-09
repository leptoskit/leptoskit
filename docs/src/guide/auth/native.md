# Sign-in in the native apps

The apps sign in through two [plugins](../../platforms/plugins.md), and your site vouches for them, so that their passkeys are your site's.

| Plugin     | What it does                                                      | iOS and macOS                | Android                       | Windows and Linux                |
| ---------- | ----------------------------------------------------------------- | ---------------------------- | ----------------------------- | -------------------------------- |
| `passkeys` | Makes and uses passkeys; Sign in with Apple                       | `ASAuthorization`            | Credential Manager; no Apple  | Unavailable                      |
| `web-auth` | Signs in with other sites in the system browser, never a web view | `ASWebAuthenticationSession` | Auth Tab, Chrome 137 or later | The default browser, on loopback |

`leptoskit new --auth` and `leptoskit generate auth` grant both. To make passkeys work in the apps, tell `[native]` who signs them, and serve what that generates from your site:

```toml
[native]
package_id = "com.example.notes" # the bundle ID and Android application ID
apple_team_id = "ABCDE12345" # the team that signs the iOS and macOS apps
android_certificates = [ # keytool -list -v prints these as SHA-256
	"AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89",
]
```

```rust
let app = backend::router()
	.merge(auth.router())
	.merge(sign_in::associations()?)          // the generated sign-in module's
	.layer(auth.layer());
```

With these, your site serves `/.well-known/apple-app-site-association` and `/.well-known/assetlinks.json`, made from the IDs above, so they can't fall out of step with the apps. `leptoskit::server::app_associations(&config.native)` does the same for a server written by hand. The sign-in service reads the same `[native]` table: it accepts passkeys from the Android app signed with those certificates, and Sign in with Apple ID tokens for that bundle ID.

On each platform:

- **iOS and macOS:** add the associated domain `webcredentials:myapp.com` (your site's host) to the app in Xcode, and the Sign in with Apple capability if you offer Apple. The generated Xcode projects don't add entitlements yet. Without the domain, passkey calls fail with `passkey_failed`; providers still work.
- **Android:** list the certificate of every key that signs the app: your upload key, and Google Play's app signing key if Play signs your releases. Provider sign-in needs Chrome 137 or later as the default browser; on another browser it ends with `Failed("unsupported")`, and people can still sign in with an emailed code or a passkey.
- **Linux:** the generated app signs in with providers in the default browser, which comes back to the app on a loopback address. There are no native passkeys: passkey calls answer `unsupported`.
- **Windows:** the generated runner can't host plugins yet, so sign-in answers `config`. A host that registers plugins itself can register `leptoskit_plugin_web_auth::desktop::WebAuth` on a worker thread, for providers in the default browser. There are no native passkeys there: passkey calls answer `unsupported`.
