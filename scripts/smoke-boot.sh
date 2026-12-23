#!/bin/sh
# Boot the all-apps image under Xvfb, check the boot log, and save a screenshot.
# Run scripts/build-all-image.sh first (this script builds the image if missing).
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

image="$root/tmp/sver-all.img"
if [ ! -f "$image" ]; then
    "$root/scripts/build-all-image.sh" >/dev/null
fi

display=${SVER_DISPLAY:-:97}
log="$root/tmp/sver-boot.log"
shot="$root/tmp/sver-boot.png"
kernel="$root/kernel/target/riscv32i-unknown-none-elf/release/kernel"

if [ ! -f "$kernel" ]; then
    (cd kernel && cargo build --release)
fi

rm -f "$log" "$shot"

Xvfb "$display" -screen 0 1024x768x24 >/dev/null 2>&1 &
xvfb_pid=$!

sver_pid=
cleanup() {
    if [ -n "$sver_pid" ]; then
        kill "$sver_pid" 2>/dev/null || true
    fi
    kill "$xvfb_pid" 2>/dev/null || true
}
trap cleanup EXIT INT TERM

sleep 1

env -u WAYLAND_DISPLAY DISPLAY="$display" SDL_VIDEODRIVER=x11 \
    ./target/release/sver --image "$image" "$kernel" >"$log" 2>&1 &
sver_pid=$!

sleep 3

if ! kill -0 "$sver_pid" 2>/dev/null; then
    echo "boot check failed: sver exited" >&2
    cat "$log" >&2
    exit 1
fi

if ! grep -q "kernel: boot" "$log"; then
    echo "boot check failed: no kernel boot line" >&2
    cat "$log" >&2
    exit 1
fi

if grep -qiE "panic|failed|bad boot" "$log"; then
    echo "boot check failed: error in log" >&2
    cat "$log" >&2
    exit 1
fi

if command -v import >/dev/null 2>&1; then
    import -display "$display" -window root "$shot" 2>/dev/null || true
fi

echo "boot check ok"
echo "log: $log"
echo "screenshot: $shot"
