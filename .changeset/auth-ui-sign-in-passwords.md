---
"leptoskit_auth_ui": minor
"leptoskit": minor
---

# Passwords and provider marks on SignIn

`SignIn` signs in with a password when the server takes them. "Sign in with a password" opens the address and password fields, which tell password managers what they hold. "Forgot your password?" emails a code, and the reset step takes the code and a new password, checked against the server's length rules before it's sent.

Provider buttons show the provider's mark: all 20 built-in providers have one, Google's and Microsoft's in their colours and the rest in the button's text colour, so they read in light and dark. Past three providers, the `Layout`'s automatic style shows a row of marks, each named for screen readers. A provider without a mark shows its name. Wallet buttons show the wallet app's own icon.
