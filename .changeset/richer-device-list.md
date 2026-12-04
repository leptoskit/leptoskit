---
"leptoskit_auth": minor
"leptoskit_config": minor
"leptoskit_cli": patch
"leptoskit_cloud": patch
---

# Say which browser each device is, and roughly where

The list of signed-in devices now tells devices apart the way people do. Each `Device` gains:

- `browser` and `browser_version`, such as "Edge" and "131.0.2903.86". Browsers built on Chrome, such as Edge, Opera, Samsung Internet, Vivaldi, and Electron apps, are named as themselves rather than as Chrome.
- `os`: iOS, iPadOS, Android, ChromeOS, Windows, macOS, or Linux.
- `kind`: a `DeviceKind` of `Desktop`, `Phone`, `Tablet`, `App` for a native app or extension that signed in with tokens, or `Unknown`.
- `ip_address`: where it was last used from.
- `place`: that address's city and country, when something says.

A session notes a new address, with its place, and a browser's new version at most once a minute, alongside its last use, and a token refresh notes them too. A place the new address has no answer for clears the old one, so a city never names an address it wasn't seen at.

The "where you're signed in" screen from `leptoskit generate auth` names each one like "Chrome 131 on macOS" and shows where it was last used, such as "Lagos, NG · 203.0.113.9".

Where a request came from comes from the edge network in front of the server: `[auth] location_headers = "cloudflare"`, `"vercel"`, or `"cloudfront"` reads the city and country headers each one sets, and `AuthBuilder::locate(EdgeHeaders::…)` does the same in code. Any other source, such as a GeoIP database, plugs in through the `Locate` trait or a closure. Only the city and the country are kept.

The `auth` pack's `sessions` table gains the private `user_agent`, `ip_address`, `city`, and `country` columns, so apps generate a migration with `lk db migration create`. Sessions from before it fill these in the next time they're used. LeptosKit Cloud's migrations are included.
