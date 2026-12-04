---
"leptoskit_rpc": patch
---

# Finish a live mutation that changes no live query

A mutation sent over the live connection could stay pending for good although the server had saved it and answered. It happened on a connection that had not yet been sent any live update, when the mutation wrote nothing a live query reads, or was a repeat answered from its stored result. The server answered with the version the connection opened at, which the app had never been sent, so the app kept waiting for it. In the LeptosKit Cloud console, saving a new username or creating an organisation left the button on "Saving…" or "Creating…" until the page was reloaded.

The server now sends the app that version when it answers such a call, so the mutation finishes at once and its screen moves on.
