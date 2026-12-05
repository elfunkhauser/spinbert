#!/bin/sh
# Read-only macOS event counts. No device names, identifiers or payloads are printed.
set -eu
/usr/bin/log show --last "${1:-5m}" --style json --info --debug \
  --predicate 'process == "training-desktop" AND (subsystem CONTAINS "bluetooth" OR subsystem CONTAINS "TCC")' |
python3 -c '
import collections, json, sys
try:
    rows = json.load(sys.stdin)
except json.JSONDecodeError:
    sys.exit("Native logs unavailable; run outside a restricted sandbox.")
counts = collections.Counter((r.get("subsystem", ""), r.get("category", ""), r.get("messageType", "")) for r in rows)
print("subsystem\tcategory\tlevel\tcount")
for key, count in sorted(counts.items()):
    print(*key, count, sep="\t")
'
