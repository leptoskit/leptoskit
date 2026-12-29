#!/bin/bash
# Temporary: double taps on a phone. twice.sh <device> <lk>
D=$1; LK=$2; mkdir -p try-out
look() { "$LK" device snapshot --device "$D" 2>&1 < /dev/null; }
say() { echo "$(date +%T) $*"; }
for i in $(seq 8); do look > try-out/snap.txt; grep -q "Press me" try-out/snap.txt && break; say "no page yet"; head -20 try-out/snap.txt; sleep 10; done
cat try-out/snap.txt
for i in 1 2 3 4 5; do
	say "double-tap by name"; "$LK" device double-tap "Press me" --device "$D" < /dev/null 2>&1 | grep -v '^ *["{}\]]'; look | grep -E "clicks"
done
AT=$(look --json | grep -m1 "Press me"); say "$AT"
"$LK" device tap "Press me" --device "$D" --show < /dev/null 2>&1 | grep -E "tapped|clicks" | tee try-out/tap.txt
POINT=$(sed -nE 's/.* at ([0-9.]+,[0-9.]+).*/\1/p' try-out/tap.txt | head -1)
for i in 1 2 3; do
	say "double-tap at $POINT"; "$LK" device double-tap --at "$POINT" --device "$D" < /dev/null 2>&1 | grep -v '^ *["{}\]]'; look | grep -E "clicks"
done
say "a word"; "$LK" device double-tap Zebra --device "$D" --show < /dev/null 2>&1 | grep -v '^ *["{}\]]' | head -30
"$LK" device screenshot try-out/word.png --device "$D" < /dev/null
true
