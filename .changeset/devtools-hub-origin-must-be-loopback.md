---
"leptoskit_cli": patch
---

# Devtools tools only call a loopback http hub

The devtools MCP tools and `lk debug` find the hub through `.leptoskit/devtools.json`. A file naming any other origin is now refused before anything is sent: only plain http on the machine's loopback, without a path, query, fragment or credentials — the shape `leptoskit dev` itself writes. The tools also no longer follow redirects, so a `devtools.json` committed to a cloned repository can no longer point those requests somewhere else.
