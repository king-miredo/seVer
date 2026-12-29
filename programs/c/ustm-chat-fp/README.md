# USTM-1 Chat FP

A copy of USTM-1 Chat for a speed experiment. It runs the same 155,472-parameter
model, but with fixed-point math instead of the software float routines for
most of the per-token work. The original `programs/c/ustm-chat/` stays as the
reference.

## Changes from the reference app

- Activations, KDA state and the linear/norm paths use signed Q15 in `int32_t`.
- MXFP4 matvec accumulates and scales in integer fixed point.
- Attention and KDA softmax, sigmoid and SwiGLU use integer `exp` with a small
  lookup table; `sqrtf` uses an integer square root.
- The GQA KV cache keeps the reference FP16 packing and converts to Q15 in the
  attention loop, so large values do not clip.
- `expf` and `sqrtf` in `ustm_math.c` are integer routines that work on
  IEEE-754 bits.
- The build uses `-O3`.

## Output

Greedy replies from the guest probe match the reference text for all four
reference prompts. Logits differ from the PyTorch reference by about 0.51 to
0.77 max error and 0.10 to 0.17 mean error (the original guest build is about
0.30 to 0.45 max and 0.07 to 0.09 mean). Sampled replies stay coherent as well.

## Build and run

```sh
make -C programs/c/ustm-chat-fp
./target/release/sver app install --folder tmp/ustm-vol programs/c/ustm-chat-fp
./target/release/sver --folder tmp/ustm-vol --run ustm-chat-fp kernel/target/riscv32i-unknown-none-elf/release/kernel
```

`scripts/build-all-image.sh` installs both Chat apps when the C cross compiler
is present. The app needs the 256 KiB user area; the fixed-point ELF uses about
248 KiB mapped.

## Controls

- Type a message in the terminal line and press Enter to get a reply.
- `/reset` clears the conversation.
- `/greedy` toggles greedy decoding.
- `/quit` exits. Closing the window also exits.
- Esc stops the current reply. The text already shown stays.

Tokens stream into the terminal as the model makes them. A strip at the bottom
of the window shows a moving block and `Generating - Esc stops` while a reply
runs. On the development host the greedy probe takes about 37 ms per token
(about 27 tokens/s); the reference app takes about 297 ms per token with the
same probe. Sampled generation takes about 44 ms per token.
