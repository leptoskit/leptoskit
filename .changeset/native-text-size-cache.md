---
"leptoskit_native": patch
---

# Keep enough text sizes for a long list

Every native surface keeps the sizes its platform measured, by text, style and width, so a label showing a text another label measured is not measured again. It kept 1,024 sizes, fewer than a list of 1,000 cards with a title and a subtitle shows, so rebuilding that list with the same rows measured every row again. It now keeps up to 4,096, and grows its tables as it fills them instead of reserving the room up front, so a screen with a few labels keeps a few sizes.

On Linux, the arena's `mount` scenario (1,000 cards created, updated and cleared five times) runs 24% fewer instructions, and creating the cards takes 35–40 ms instead of 51 ms under Xvfb. Measuring text through JNI on Android costs more than through Pango, so a list rebuilt there saves more.
