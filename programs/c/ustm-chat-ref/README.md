# USTM-1 Chat Ref

The float reference build of USTM-1 Chat. It runs the same 155,472-parameter
model as the main app in `programs/c/ustm-chat/`, but with software float math.
It stays in the repo for output checks and is not installed by
`scripts/build-all-image.sh`.

## Build and run

```sh
make -C programs/c/ustm-chat-ref
./target/release/sver app install --folder tmp/ustm-ref-vol programs/c/ustm-chat-ref
./target/release/sver --folder tmp/ustm-ref-vol --run ustm-chat-ref kernel/target/riscv32i-unknown-none-elf/release/kernel
```

The app needs the 256 KiB user area. The weights are about 100 KiB of read-only
data, and the model state is about 64 KiB. The make target copies `LICENSE`
into the built app folder, and `sver app install` copies `LICENSE` when it is
present in the app root.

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
about 0.3 seconds in the VM.
