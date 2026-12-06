---
"leptoskit_cloud": minor
---

# An archive can no longer inflate past the byte limits

Unpacking a source archive counted the limits only against the file entries it yielded, so a hand-built archive could hide its size where no entry was counted: in a directory's declared payload, in a PAX record that overrides a header's size, in a GNU long-link header `tar` buffers whole, and in the decompressed stream itself, which a few kilobytes of compressed bytes could inflate to gigabytes of. The unpacker now bounds the whole decompressed stream to the limits plus what headers can add, counts directory and symlink payloads toward the per-file and total byte limits, reads entry sizes from PAX records when one overrides the header, and refuses a symlink target of 4,096 or more bytes instead of failing with the operating system's name-too-long error.
