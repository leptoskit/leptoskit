---
"leptoskit_cloud": patch
---

# Unpacking a deep path no longer grows memory with its square

Unpacking a source archive used to record every ancestor of an entry's path as its own copy, so one entry with a very deep path allocated memory proportional to the square of the path's length before any limit was consulted. A tiny hostile archive could push the shared build worker past its memory limit, crash-looping it and stalling every queued build behind it. Ancestors are now recognised from the entries themselves, so the unpacker's memory for one entry stays proportional to the path's length, and no archive is accepted or refused that wasn't before.
