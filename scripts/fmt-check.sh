#!/bin/sh
# Check workspace formatting without dumping the full rustfmt diff.
# The full diff goes to tmp/fmt-check.log; this prints a short summary.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

log="$root/tmp/fmt-check.log"
mkdir -p "$root/tmp"
rm -f "$log"

status=0
cargo fmt --all -- --check --color never >"$log" 2>&1 || status=$?

if [ "$status" -eq 0 ]; then
    rm -f "$log"
    echo "format check ok"
    exit 0
fi

if grep -q '^Diff in ' "$log"; then
    hunks=$(grep -c '^Diff in ' "$log")
    files=$(grep '^Diff in ' "$log" \
        | sed -E 's/^Diff in ([^:]+):[0-9]+:$/\1/' \
        | sed "s|^$root/||" \
        | sort -u \
        | wc -l \
        | tr -d ' ')
    echo "format check failed: $hunks diff sections in $files files" >&2
    grep '^Diff in ' "$log" \
        | sed -E 's/^Diff in ([^:]+):[0-9]+:$/\1/' \
        | sed "s|^$root/||" \
        | sort \
        | uniq -c \
        | sort -nr \
        | head -n 10
    echo "full diff: $log" >&2
else
    echo "format check failed (exit $status)" >&2
    if [ -s "$log" ]; then
        echo "first log lines:" >&2
        head -n 20 "$log" >&2
    fi
    echo "full log: $log" >&2
fi
exit "$status"
