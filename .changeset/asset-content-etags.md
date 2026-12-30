---
"leptoskit_axum": minor
"leptoskit_codepush": minor
---

# Tell browsers a file changed by its contents

`static_files` and `dev_router` used a file's date to tell a browser that its copy was still good. After a rollback, or a deployment of an earlier build, the files are older, so a browser that had the newer ones was told to keep them, and ran a script that didn't match the server.

Every file now has an `ETag` made from its contents and those of its `.br` and `.gz` copies. An unchanged file still answers `304`, and a changed one is always sent, also to a browser that only knows a date from an earlier version. `Last-Modified` is no longer sent. A file is read when it is first asked for, and again only once it changes. A request that resumes a download with `If-Range` gets the whole file, so it can't join parts of two builds.

`leptoskit_codepush::hash_reader` hashes a file without holding it in memory.
