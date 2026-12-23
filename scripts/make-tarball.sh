#!/bin/sh
# Pack the tracked source files at HEAD into tmp/seVer-<commit>.tar.gz.
# Untracked and ignored files are left out. Prints the archive path.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

tmp="$root/tmp"
mkdir -p "$tmp"

rev=$(git rev-parse --short HEAD)
archive="$tmp/seVer-$rev.tar.gz"
rm -f "$archive"
git archive --format=tar.gz --prefix="seVer-$rev/" -o "$archive" HEAD

echo "$archive"
