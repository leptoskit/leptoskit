---
"leptoskit_native": minor
---

# Read a wire node in place

`WireNode::read_wire(&mut self, bytes)` reads a node the guest sent into an existing node, replacing everything it held, as `WireNode::from_wire` reads a new one. A wire node is large, and a host that decodes one for every changed node each frame can now decode into a spare node and swap it into place instead of moving each decoded node through several `Result`s.
