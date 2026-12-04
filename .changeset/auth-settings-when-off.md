---
"leptoskit_auth": patch
"leptoskit_auth_ui": patch
---

# Password and wallet settings answer when they're off

`GET /auth/password/config` and `GET /auth/wallets/config` now answer even when `sign_in_methods` leaves passwords or wallets out, and say they're off, so the drop-in `Account` asks without a 404 in the browser's console. `Auth::password_settings` and `Auth::wallet_settings` say the same. A row's actions in `Account` now go under its words once the words would be narrower than 180px, rather than squeezing them.
