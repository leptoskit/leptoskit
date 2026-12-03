---
"leptoskit_wasm": patch
---

# Build patched elements in place and reuse patch lists

The host now fills each element it builds from the guest's tree where it will stay, in the patch list or under its parent, rather than building it and moving it there several times, and keeps its patch lists from one frame to the next. On the native benchmark's screen every scenario costs about 3% fewer host instructions on the compiled engine and 1.5% to 2% fewer interpreted: jumping through the feed 2.9% (1.5% interpreted), dragging 2.7% (1.4%), flinging 2.7% (1.6%), a ticker frame 2.9% (1.5%), and creating 1,000 cards 3.0% (2.0%).
