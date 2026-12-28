# USTM-1 Chat

A C desktop app for seVer. It runs the USTM-1 155,472-parameter language
model in the VM and replies in a terminal window.

The engine, weights, tokenizer and license come from the `ustm1-pure-c`
package (`c_engine/`, `native/` and `LICENSE` are copied as they are).
`softfloat.c` holds the single-precision float routines that the RV32IM build
needs, and `ustm_math.c` holds `expf`, `sqrtf` and `strncmp`.

## Build and run

```sh
make -C programs/c/ustm-chat
./target/release/sver app install --folder tmp/ustm-vol programs/c/ustm-chat
./target/release/sver --folder tmp/ustm-vol --run ustm-chat kernel/target/riscv32i-unknown-none-elf/release/kernel
```

The app needs the 256 KiB user area. The weights are about 100 KiB of read-only
data, and the model state is about 64 KiB.

## Controls

- Type a message in the terminal line and press Enter to get a reply.
- `/reset` clears the conversation.
- `/greedy` toggles greedy decoding (deterministic).
- `/quit` exits. Closing the window also exits.

The window updates when the reply is complete. One token takes about 0.7
seconds in the VM, so a reply can take several seconds. seVer shows kernel app
windows only when the guest sleeps, so the reply does not stream on screen
while the model runs.
