---
"leptoskit_auth_ui": minor
"leptoskit": minor
---

# Connected accounts, wallets, and merging on Account

The `Account` page's Profile page now has everything Clerk's does, plus merging:

- **Connected accounts** list each provider the person signs in with ("Google", "Ada Lovelace · connected 18 November 2026"), with Disconnect, and a Connect button for each provider the server offers that isn't connected yet. Coming back from the provider, the page says whether it connected, was already connected, or why it failed. When a provider gave an address it doesn't vouch for, "Add ada@users.example" sends that address a code through Email addresses.
- **Merging.** When connecting a provider or a wallet, or adding an address, finds another account of the person's, the page offers to merge it in. The offer says when that account was made and what moves (addresses, connected accounts, wallets, passkeys). The person chooses whether its data comes too, with the app's preview ("Moves 12 posts."). The page asks for the other account's code or passkey when it has two-step verification.
- **Wallets**, when the server takes them: each linked Solana wallet with Private or Public and Can sign in, showing or hiding it on the profile, letting it sign in or not, and unlinking it. There is a Link button for each wallet app the browser offers.
- `Account::profile_details(render)` puts the app's own profile details, such as a name and picture, at the top of the page.

New `Element` parts `Choice` and `ChoiceSelected` take classes like the rest, and `Messages` gains the words for these sections.
