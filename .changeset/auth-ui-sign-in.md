---
"leptoskit_auth_ui": minor
"leptoskit": minor
---

# Drop-in SignIn and SecondStep screens

`leptoskit_auth_ui::SignIn` is the sign-in screen, like Clerk's `<SignIn />`, drawn from leptoskit's components so it renders in the browser and natively:

- An email address, then the code emailed to it. The same steps sign up a new address. The code field offers the code from the email where the system can, and a rate limit counts down on the button ("Try again in 30 s").
- "Continue with …" for every provider the server set up, above or below the address as the `Layout` says, as buttons with words or, past three, a row. Coming back from a provider, the screen says how it ended, and offers a separate account when the provider's address belongs to another one.
- A passkey, from its button or the email field's suggestions, and a Solana wallet when wallets may sign in.
- The second step for an account with two-step verification, after any first step: the authenticator app, a backup code, or a passkey, offering only what the account has.
- The `Layout`'s logo and app name ("Sign in to Acme") and its footer links. `SignIn::redirect_to` names the page a provider sign-in comes back to, and `SignIn::signed_in` shows the app's own screen once someone is signed in.

`SecondStep` shows the second step on its own, for a page a provider sign-in comes back to that doesn't show `SignIn`. New `Element` parts `Providers` and `ProviderRow` take classes like the rest, the footer's links sit further apart, and `Messages` gains the sign-in words.
