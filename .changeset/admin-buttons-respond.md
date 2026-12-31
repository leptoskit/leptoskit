---
"leptoskit_admin": patch
---

# The admin's buttons, search, and theme work again

In 0.5.0, 0.5.1, and 0.5.2 the admin's pages opened but didn't respond. The theme switch, the account menu, search, and every button did nothing. The browser half of the pages imports small JavaScript files from `pkg/snippets/`, and the admin didn't have them.

- **`leptoskit-admin` and `.embedded_client()`** left those files out without saying so. They're now built in.
- **`--client-dir` and `.client_dir(…)`** refused a client that has them, with "is not a regular file". They now accept it.

A client that lacks a file its JavaScript imports is now an error that names the file, when `leptoskit_admin` is built or when the admin starts.
