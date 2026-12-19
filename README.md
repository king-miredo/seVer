# seVer

A small 1-bit virtual computer. See `DESIGN.md` for the design and `seVer-design-doc` for the working notes.

## Layout

- `vm/` - `sver-vm` crate: the virtual machine core (RV32I CPU, bus, RAM, console, halt device).
- `runner/` - `sver-runner` crate: the host binary `sver`.
- `programs/hello/` - a `no_std` Rust test program for the VM.

## Pass 1

The VM runs RV32I code from a flat binary loaded at `0x8000_0000`.

Memory map:

| Address | Device |
| --- | --- |
| `0x8000_0000` | RAM (16 MB by default) |
| `0x1000_0000` | Console: a store writes the low byte to stdout |
| `0x1000_0004` | Halt: a store stops the machine; the low byte is the exit code |

Build the runner and run the tests:

```sh
cargo test
```

Build the hello program (run from its folder so its `.cargo/config.toml` applies).
The linker script and `--oformat=binary` make a flat binary, not an ELF file:

```sh
cd programs/hello
cargo build --release
cd ../..
```

Run it:

```sh
cargo run -p sver-runner -- programs/hello/target/riscv32i-unknown-none-elf/release/hello
```

Runner options:

```sh
sver [--ram <bytes>] [--max-steps <n>] <program.bin>
```

`--ram` takes a byte count with an optional `K` or `M` suffix (for example `1M`).
