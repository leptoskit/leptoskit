---
"leptoskit_native": patch
---

# Encode each element's wire props in one pass

The binary wire encoder now writes each set prop and its presence bit together and fills in the header last, instead of checking every prop once to build the header and again to write it. The bytes are the same. Inside the native guest's interpreter, where encoding is 10% to 15% of the host's CPU work, a ticker frame costs 1.2% fewer host instructions, creating 1,000 cards 1.6%, updating them 1.1%, a jump to an unrelated scroll offset 1.0%, and mounting and scrolling the feed up to 0.7%.
