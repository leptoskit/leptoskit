---
"leptoskit_web": minor
---

# Web style scopes are classes

An element's style scope is now a class (`class="… lk-<hash>"`), and its rules select `.lk-<hash>`. `data-lk-style` stays on every styled element as a bare marker. A browser that adopts a sheet of new attribute rules restyles every element with that attribute, while new class rules restyle only the elements with those classes. A scrolled list adds a sheet for the rows that scroll in, so it restyled the whole screen on every step: in the web arena's autoscroll, style time is down 32% and total time 6%.
