---
"leptoskit_cloud": patch
---

# A build worker's report is held to its bounds

A build worker's report at `finish` is now held to its bounds whole, whatever it sends: at most 1,000 migrations and 32 processes, every name, checksum, command word, argument, and path in it cut to 500 bytes, and a failed build's reason cut to 500 bytes the way a publish's is. Before, the build's steps were bounded but its migrations and processes were kept as reported, so a compromised or mistaken worker could leave hundreds of kilobytes of names in the job, the deployment, its events, and the migrations line it writes. The migrations line now keeps a line's worth of names, cut with an ellipsis like every other detail a deployment keeps, and the check that compares a build's migrations against the database's history no longer compares every name against every name. A report within the bounds is kept exactly as before.
