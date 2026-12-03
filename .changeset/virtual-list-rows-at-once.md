---
"leptoskit_virtual": patch
---

# `VirtualList` adds its rows in one call

`VirtualList` added each row to its content with its own `child` call, moving the content element in and out of every call and growing its child list one row at a time. It now hands all of the window's rows to one `children` call, which reserves the list once. A drag scroll step of the native benchmark's 10,000-item feed takes 1.7% fewer CPU instructions.
