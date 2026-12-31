#!/bin/sh
# Check the 4M instruction budget: run each stock app alone at --clockspeed 4M
# for about 5 seconds with --stats. Frame apps (balls and breakout) pass at
# 59.8 fps or more and a mean frame time of 16.7 ms or less. The other stock
# apps draw only when something changes, so the script checks that they run
# cleanly and show a frame.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

tmp="$root/tmp"
vol="$tmp/budget-vol"
kernel="$root/kernel/target/riscv32i-unknown-none-elf/release/kernel"
seconds=${SVER_BUDGET_SECONDS:-5}
clockspeed=${SVER_BUDGET_CLOCKSPEED:-4M}
frame_apps="balls breakout"
other_apps="editor files controls settings shell monitor draw theme-edit"

mkdir -p "$tmp"
rm -rf "$vol"
mkdir -p "$vol"

cargo build --release -p sver-runner
(cd kernel && cargo build --release)

for app in $frame_apps $other_apps; do
    ./target/release/sver app build "apps/$app"
done
for app in $frame_apps $other_apps; do
    ./target/release/sver app install --folder "$vol" "apps/$app"
done

failed=0

# Use the dummy display driver. The guest code and the kernel are the same as
# with X11, and X11 adds host CPU load and timing noise to the frame numbers.
run_app() {
    app=$1
    shift
    log="$tmp/budget-$app.log"
    rm -f "$log"
    env -u WAYLAND_DISPLAY -u DISPLAY SDL_VIDEODRIVER=dummy \
        ./target/release/sver --folder "$vol" --clockspeed "$clockspeed" \
        --time-limit "$seconds" --stats "$@" --run "$app" "$kernel" \
        >"$log" 2>&1
}

for app in $frame_apps; do
    # Ignore app startup, so the frame numbers show steady pacing.
    if ! run_app "$app" --warmup 0.5; then
        echo "FAIL $app: run failed (see $tmp/budget-$app.log)"
        failed=1
        continue
    fi
    line=$(grep '^  frames ' "$tmp/budget-$app.log" | tail -n 1 || true)
    numbers=$(printf '%s\n' "$line" | sed -nE \
        's/^  frames +([0-9]+) +\(([0-9.]+) ms mean, ([0-9.]+)\/s\)$/\1 \2 \3/p')
    if [ -z "$numbers" ]; then
        echo "FAIL $app: no frame rate in stats: $line"
        failed=1
        continue
    fi
    set -- $numbers
    frames=$1
    mean=$2
    fps=$3
    if awk -v fps="$fps" -v mean="$mean" \
        'BEGIN { exit !(fps >= 59.8 && mean <= 16.7) }'; then
        echo "ok   $app: $frames frames, $mean ms mean, $fps/s at $clockspeed"
    else
        echo "FAIL $app: $frames frames, $mean ms mean, $fps/s (need 59.8/s and 16.7 ms or less)"
        failed=1
    fi
done

for app in $other_apps; do
    if ! run_app "$app"; then
        echo "FAIL $app: run failed (see $tmp/budget-$app.log)"
        failed=1
        continue
    fi
    frames=$(grep '^  frames ' "$tmp/budget-$app.log" | tail -n 1 | awk '{print $2}' || true)
    if [ "${frames:-0}" -lt 1 ]; then
        echo "FAIL $app: no frame shown"
        failed=1
    else
        echo "ok   $app: $frames frames in $seconds s (no frame loop)"
    fi
done

if [ "$failed" -ne 0 ]; then
    echo "budget check failed" >&2
    exit 1
fi
echo "budget check ok"
