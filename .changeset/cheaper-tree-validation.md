---
"leptoskit_native": patch
---

# Checking a native screen's tree costs less per element

A native guest checks every element of every frame against the control and accessibility rules before it renders. The rules for particular kinds, such as inputs, media, and radios, now sit behind one test, so a plain `View` or `Text` meets only the rules that apply to any element. The rules and the errors they report are unchanged. In the native screen benchmark this cuts guest fuel by 3–4% for a ticker frame, creating 1,000 cards, and a scroll step, and host CPU instructions by 0.4%.
