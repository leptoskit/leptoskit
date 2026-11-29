---
"leptoskit_3d": patch
---

# Leaving a scene cancels the frame it asked for

A `Scene3d` canvas asks the browser for one display frame at a time, and asks for no more once the scene is idle. A view that unmounted while its frame was still pending released the closure that frame would call but left the frame scheduled, so the next display frame called a closure that no longer existed and the page threw. The attachment now cancels its pending frame before releasing the closure. Closing a view, navigating away, or replacing a scene no longer raises an exception, and a canvas still keeps at most one frame pending.
