# Build a C program for seVer.
# Fedora: sudo dnf install gcc-riscv32-linux-gnu binutils-riscv32-linux-gnu
# make has a built-in CC=cc, so replace only that default.
CROSS ?= riscv32-linux-gnu
ifeq ($(origin CC),default)
CC := $(CROSS)-gcc
endif
OBJCOPY ?= $(CROSS)-objcopy

CFLAGS := -march=rv32im -mabi=ilp32 -mcmodel=medlow -msmall-data-limit=0 \
          -Os -ffreestanding -fno-pic -fno-builtin -fno-tree-loop-distribute-patterns \
          -ffunction-sections -fdata-sections -Wall -Wextra -Werror
CPPFLAGS := -I../include
LDFLAGS := -nostdlib -static -no-pie -T ../../link.ld \
           -Wl,--gc-sections -Wl,--no-warn-rwx-segments

# Do not link libgcc: the host copy is built for rv32imac and uses compressed
# instructions that the seVer VM does not run. The program must stay in RV32IM.
SOURCES := ../crt0.S ../support.c main.c

# The RISC-V linker cannot write a binary file directly, so link an ELF
# first, then copy the loadable bytes into a flat binary.
hello.bin: hello.elf
	$(OBJCOPY) -O binary $< $@

hello.elf: $(SOURCES) $(wildcard ../include/*.h)
	$(CC) $(CFLAGS) $(CPPFLAGS) $(LDFLAGS) -o $@ $(SOURCES)

.PHONY: clean
clean:
	rm -f hello.bin hello.elf
