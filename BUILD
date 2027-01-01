# Building seVer

This file tells you how to build seVer and run it with a populated image:
the ten Rust stock apps, the C apps, the classic theme and the shell as the
boot app.

## Requirements

- Linux. Fedora and Debian/Ubuntu steps are given below.
- Rust and Cargo (stable) with the kernel target:

  ```sh
  rustup target add riscv32i-unknown-none-elf
  ```

- SDL3 development files and `pkg-config`:

  ```sh
  # Fedora
  sudo dnf install SDL3-devel pkg-config
  # Debian/Ubuntu
  sudo apt install libsdl3-dev pkg-config
  ```

- A host C compiler and `make` (the runner build scripts and the C apps use
  them).
- The RISC-V C cross compiler, only for the C apps (see "C cross compiler"
  below). On Fedora:

  ```sh
  sudo dnf install gcc-riscv32-linux-gnu binutils-riscv32-linux-gnu
  ```

## Build the default image

From the top folder:

```sh
./scripts/build-all-image.sh
```

The script builds:

- the runner `./target/release/sver`,
- the kernel
  `kernel/target/riscv32i-unknown-none-elf/release/kernel`,
- the ten Rust stock apps,
- the C apps USTM-1 Chat and Archaic,
- the classic theme.

It writes the folder volume `tmp/sver-all-vol` and the image
`tmp/sver-all.img`, sets `boot` to `shell`, and prints the image path. If the
C cross compiler is missing, it prints a note, skips the C apps and still
makes the image.

To also include the other C example apps (`hello-app`, `theme-app`,
`net-app`, `tls-app`, `mem-app`, `malloc-app` and the `ustm-chat-ref`
reference build):

```sh
for app in hello-app theme-app net-app tls-app mem-app malloc-app ustm-chat-ref; do
    make -C programs/c/$app CROSS=riscv32-linux-gnu
    ./target/release/sver app install --folder tmp/sver-all-vol programs/c/$app
done
rm -f tmp/sver-all.img
./target/release/sver image mkimage tmp/sver-all.img
./target/release/sver image import tmp/sver-all.img tmp/sver-all-vol
```

Use the same `CROSS` value for `make` and the image script if your toolchain
has a different prefix (see below). Build the extra C apps after
`build-all-image.sh`, because the script makes a new volume and image.

## Run

```sh
./target/release/sver --image tmp/sver-all.img \
    kernel/target/riscv32i-unknown-none-elf/release/kernel
```

The kernel starts the shell. Use the `seVer` menu or F1 to start other apps.
The first start of an app that asks for `network` (Archaic and C Net) shows
an Allow/Deny prompt. Archaic also needs WRP on the host; see
`programs/c/archaic/README.md`. Close the window to stop seVer.

You can boot from the folder volume instead of the image:

```sh
./target/release/sver --folder tmp/sver-all-vol \
    kernel/target/riscv32i-unknown-none-elf/release/kernel
```

## C cross compiler on Debian/Ubuntu

Debian and Ubuntu do not ship `gcc-riscv32-linux-gnu`. The C Makefiles take
the toolchain prefix from `CROSS` (default `riscv32-linux-gnu`), so another
GCC that can emit RV32IM works.

1. Debian/Ubuntu bare-metal GCC:

   ```sh
   sudo apt install gcc-riscv64-unknown-elf binutils-riscv64-unknown-elf
   CROSS=riscv64-unknown-elf ./scripts/build-all-image.sh
   ```

   The package name has `riscv64`, but it is a bare-metal compiler for both
   32-bit and 64-bit RISC-V. The Makefiles pass `-march=rv32im -mabi=ilp32`
   and `-nostdlib`, so it builds 32-bit RV32IM code with no C library and no
   loader. For the other C apps use
   `make -C programs/c/<app> CROSS=riscv64-unknown-elf`.

2. A RISC-V GCC with another prefix, for example a prebuilt
   `riscv64-unknown-elf` or `riscv-none-elf` toolchain, or a build of
   `riscv-gnu-toolchain` configured with `--with-arch=rv32im --with-abi=ilp32`:

   ```sh
   CROSS=<prefix> ./scripts/build-all-image.sh
   ```

   `CROSS` is the part before `-gcc` (for example `riscv-none-elf`).

3. Without a cross compiler: `./scripts/build-all-image.sh` still makes the
   image with the Rust apps only. To get the C apps, build the guest side on a
   machine that has the compiler and copy `tmp/sver-all.img` and
   `kernel/target/riscv32i-unknown-none-elf/release/kernel` to this machine.
   The kernel and the image must come from the same source version. The
   runner itself builds on this machine with
   `cargo build --release -p sver-runner`.
