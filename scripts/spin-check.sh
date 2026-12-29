#!/bin/sh
# Redraw check with a busy guest: boot the Editor and a small app that spins
# forever (never sleeps in wfi), drag the Editor title bar, and check that the
# screen updates. The next step 14 regression check. Scratch output goes in
# tmp/; the app source is in tmp/spin-app and the volume in tmp/spin-vol.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

kernel="$root/kernel/target/riscv32i-unknown-none-elf/release/kernel"
display=${SVER_DISPLAY:-:97}
log="$root/tmp/spin-run.log"
before="$root/tmp/spin-before.png"
after="$root/tmp/spin-after.png"

cargo build --release -p sver-runner
if [ ! -f "$kernel" ]; then
    (cd kernel && cargo build --release)
fi

./target/release/sver app build apps/editor >/dev/null
rm -rf "$root/tmp/spin-app"
./target/release/sver app new "$root/tmp/spin-app" --sdk "$root/sdk" >/dev/null
cat > "$root/tmp/spin-app/src/main.rs" <<'EOF'
#![no_std]
#![no_main]

use sver_sdk::abi::draw::gray;
use sver_sdk::abi::syscall;
use sver_sdk::{DrawList, LIST_WORDS, StaticCell, Window, entry};

entry!();

static LIST_BUF: StaticCell<[u32; LIST_WORDS]> = StaticCell::new([0; LIST_WORDS]);

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let window = match Window::create(200, 80, b"Spin") {
        Ok(window) => window,
        Err(_) => syscall::exit(1),
    };
    let mut list = DrawList::new(unsafe { &mut *LIST_BUF.get() });
    list.begin(window.handle());
    list.fill(0, 0, 200, 80, gray(2));
    list.text(8, 8, gray(15), b"Busy spinning", 1);
    if list.submit().is_err() {
        syscall::exit(1);
    }
    if window.present().is_err() {
        syscall::exit(1);
    }
    // Stay busy forever: never wait for an event, so the guest never sleeps.
    let mut counter: u32 = 0;
    loop {
        counter = counter.wrapping_add(1);
        core::hint::black_box(counter);
    }
}
EOF
./target/release/sver app build "$root/tmp/spin-app" >/dev/null

rm -rf "$root/tmp/spin-vol"
mkdir -p "$root/tmp/spin-vol"
./target/release/sver app install --folder "$root/tmp/spin-vol" apps/editor >/dev/null
./target/release/sver app install --folder "$root/tmp/spin-vol" "$root/tmp/spin-app" >/dev/null
printf 'editor\nspin-app\n' > "$root/tmp/spin-vol/boot"

rm -f "$log" "$before" "$after"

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
    ./target/release/sver --folder "$root/tmp/spin-vol" --time-limit 30 "$kernel" \
    >"$log" 2>&1 &
sver_pid=$!

sleep 2
if ! kill -0 "$sver_pid" 2>/dev/null; then
    echo "spin check failed: sver exited" >&2
    cat "$log" >&2
    exit 1
fi

import -display "$display" -window root "$before" 2>/dev/null

# The seVer window is centered at (192, 204) on the 1024x768 Xvfb screen.
# The Editor title bar is on screen row 246..262; the Spin window covers its
# left part, so drag the free part at x 500.
DISPLAY="$display" xdotool mousemove 500 254
sleep 0.1
DISPLAY="$display" xdotool mousedown 1
sleep 0.1
DISPLAY="$display" xdotool mousemove 520 262
sleep 0.1
DISPLAY="$display" xdotool mousemove 550 274
sleep 0.2
DISPLAY="$display" xdotool mouseup 1
sleep 0.5

import -display "$display" -window root "$after" 2>/dev/null

changed=$(compare -metric AE "$before" "$after" null: 2>&1 || true)
count=${changed%% *}
echo "changed pixels: $count"
if [ "$count" = "0" ]; then
    echo "spin check failed: the drag did not update the screen" >&2
    exit 1
fi

echo "spin check ok"
echo "log: $log"
echo "screens: $before $after"
