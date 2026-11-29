---
"leptoskit_auth": patch
---

# Sign-in's IP limits count an IPv6 /64 as one address

The limits per IP address on sign-in, such as 20 emailed codes an hour and 120 sign-ins started a quarter of an hour, counted each IPv6 address on its own. A caller with one IPv6 network is given a whole `/64` of addresses, so using a different one for every request never reached a limit, and they could send, try and start far more than one address may. Each limit now counts a `/64` as one address, as the RPC guard and LeptosKit Cloud's rate limit already do. An IPv4 address still counts on its own, and the audit trail still records the exact address.
