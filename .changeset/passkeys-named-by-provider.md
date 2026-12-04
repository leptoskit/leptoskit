---
"leptoskit_auth": minor
---

# Name new passkeys after their provider

A passkey added without a name is now called after the passkey provider that saved it, such as "1Password", "Apple Passwords", or "Google Password Manager", read from the AAGUID in its attestation. When the device doesn't say, the name is still "Passkey on" the device, as before. `leptoskit_auth::passkey_provider` looks up a name for an AAGUID. The names are a snapshot of the community passkey provider list, taken on 4 December 2026; nothing is fetched at run time.
