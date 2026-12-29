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
- `/greedy` toggles greedy decoding.
- `/quit` exits. Closing the window also exits.
- Esc stops the current reply. The text already shown stays.

The intro text says what USTM-1 is and lists the commands. Tokens stream into
the terminal as the model makes them. A strip at the bottom of the window
shows a moving block and `Generating - Esc stops` while a reply runs; the
strip is empty when idle. The app checks window events between tokens, so
Close and Esc act between tokens. On the development host one token takes
about 0.3 seconds in the VM. The fixed-point copy in `programs/c/ustm-chat-fp/`
takes about 0.04 seconds per token.
