#!/bin/sh
# Build the runner, kernel and built-in apps, then make tmp/sver-all.img with
# boot set to the shell. Prints the image path.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

tmp="$root/tmp"
image="$tmp/sver-all.img"
vol="$tmp/sver-all-vol"

mkdir -p "$tmp"
rm -rf "$vol" "$image"
mkdir -p "$vol"

cargo build --release -p sver-runner
(cd kernel && cargo build --release)

for app in editor files controls settings shell balls monitor breakout; do
    ./target/release/sver app build "apps/$app"
done

for app in editor files controls settings shell balls monitor breakout; do
    ./target/release/sver app install --folder "$vol" "apps/$app"
done

cross="${CROSS:-riscv32-linux-gnu}"
if command -v "$cross-gcc" >/dev/null 2>&1; then
    make -C programs/c/ustm-chat CROSS="$cross"
    ./target/release/sver app install --folder "$vol" programs/c/ustm-chat
    make -C programs/c/ustm-chat-fp CROSS="$cross"
    ./target/release/sver app install --folder "$vol" programs/c/ustm-chat-fp
    make -C programs/c/archaic CROSS="$cross"
    ./target/release/sver app install --folder "$vol" programs/c/archaic
else
    echo "note: $cross-gcc not found; skipping C apps (ustm-chat, ustm-chat-fp, archaic)" >&2
fi

if [ -d themes ]; then
    cp -R themes "$vol/themes"
fi

printf 'shell\n' > "$vol/boot"
./target/release/sver image mkimage "$image"
./target/release/sver image import "$image" "$vol"

echo "$image"
