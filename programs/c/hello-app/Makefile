# Build a C desktop app for seVer. The output in dist/apps/hello-app/ is a
# built app folder: manifest and ELF32 RISC-V executable.
# Fedora: sudo dnf install gcc-riscv32-linux-gnu binutils-riscv32-linux-gnu
# make has a built-in CC=cc, so replace only that default.
CROSS ?= riscv32-linux-gnu
ifeq ($(origin CC),default)
CC := $(CROSS)-gcc
endif

CFLAGS := -march=rv32im -mabi=ilp32 -mcmodel=medlow -msmall-data-limit=0 \
          -Os -ffreestanding -fno-pic -fno-builtin -fno-tree-loop-distribute-patterns \
          -ffunction-sections -fdata-sections -Wall -Wextra -Werror
CPPFLAGS := -I../app/include
LDFLAGS := -nostdlib -static -no-pie -T ../../../apps/app.ld \
           -Wl,--gc-sections -Wl,--no-warn-rwx-segments

# Do not link libgcc: the host copy is built for rv32imac and uses compressed
# instructions that the seVer VM does not run. The app must stay in RV32IM.
SOURCES := ../app/app_crt0.S ../app/app_support.c main.c
HEADERS := ../app/include/sver.h $(wildcard ../app/include/sver_*.h)
DIST := dist/apps/hello-app

all: $(DIST)/hello.elf $(DIST)/manifest

$(DIST)/hello.elf: $(SOURCES) $(HEADERS)
	mkdir -p $(DIST)
	$(CC) $(CFLAGS) $(CPPFLAGS) $(LDFLAGS) -o $@ $(SOURCES)

$(DIST)/manifest: manifest
	mkdir -p $(DIST)
	cp $< $@

.PHONY: clean
clean:
	rm -rf dist
