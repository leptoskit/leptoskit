---
"leptoskit": minor
"leptoskit_bridge_ffi": minor
"leptoskit_cli": patch
"leptoskit_native": minor
"leptoskit_web": minor
---

# Say which language a screen is in

`Element::language` names the language of an element and everything inside it, so a screen reader speaks Arabic with an Arabic voice instead of an English one. Set it on the outermost element, beside the direction:

```rust
View().language(l10n.locale()).direction(l10n.locale().direction())
```

On the web it is HTML's `lang` attribute, and the outermost element's is also the `lang` of a server-rendered page. VoiceOver and TalkBack get it in generated iOS and Android apps. Words in another language can name their own.
