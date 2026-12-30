# USTM-1 Chat

A C desktop app for seVer. It runs the USTM-1 155,472-parameter language model
in a terminal window. This is the fixed-point main build.

The engine, weights, tokenizer and license come from the `ustm1-pure-c`
package (`c_engine/`, `native/` and `LICENSE`). The fixed-point changes are in
`c_engine/calcseek_engine.c` and `calcseek_engine.h`; see `NOTICE` for the
upstream and the changes. `softfloat.c` holds the single-precision float
routines that the RV32IM build needs, and `ustm_math.c` holds integer `expf`,
`sqrtf` and `strncmp`. The float reference build stays in
`programs/c/ustm-chat-ref/` for output checks.

## Build and run

```sh
make -C programs/c/ustm-chat
./target/release/sver app install --folder tmp/ustm-vol programs/c/ustm-chat
./target/release/sver --folder tmp/ustm-vol --run ustm-chat kernel/target/riscv32i-unknown-none-elf/release/kernel
```

The app needs the 256 KiB user area; the fixed-point ELF uses about 248 KiB
mapped. The make target copies `LICENSE` and `NOTICE` into the built app
folder. `sver app install` also copies `LICENSE` and `NOTICE` from the app
root into `apps/<id>/`.

## Controls

- Type a message after the `User: ` prompt and press Enter to get a reply.
- `/help` lists the commands.
- `/cls` clears the screen.
- `/retry` replaces the last turn and tries its message again. The model context returns to the state before that turn, so the context count does not drop twice. The random state keeps advancing, so a sampled reply can change. A greedy reply stays the same.
- `/reset` clears the conversation.
- `/greedy` toggles greedy decoding.
- `/quit` exits. Closing the window also exits.
- Esc stops the current reply. The text already shown stays.
- Drag an edge or corner of the window to resize it. The terminal wraps and the status bar stays at the bottom. The minimum client size is 380x200.

Tokens stream into the terminal as the model makes them. A strip at the bottom
of the window shows the remaining context and a `Ready` mark. While a reply
runs, it shows a moving block, `Thinking - Esc stops` and the remaining
context. The app checks window events between tokens, so Close and Esc act
between tokens. On the development host the greedy probe takes about 37 ms per
token (about 27 tokens/s); the reference app takes about 297 ms per token with
the same probe. Sampled generation takes about 44 ms per token.
