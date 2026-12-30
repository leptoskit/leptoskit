---
"leptoskit_auth_ui": patch
---

# Let a password manager answer "Confirm it's you"

While a step-up passkey ceremony runs, the "Confirm it's you" modal closes without dropping the waiting change so browser-extension passkey managers (such as 1Password) are no longer blocked behind the modal `<dialog>` backdrop and inert page. If the passkey fails or is cancelled, the dialog returns with any problem shown; on success, the waiting change runs as before.
