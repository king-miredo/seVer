# Build a C desktop app example for sliders, pickers and theme previews.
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

SOURCES := ../app/app_crt0.S ../app/app_support.c main.c
HEADERS := ../app/include/sver.h $(wildcard ../app/include/sver_*.h)
DIST := dist/apps/theme-app

all: $(DIST)/theme.elf $(DIST)/manifest

$(DIST)/theme.elf: $(SOURCES) $(HEADERS)
	mkdir -p $(DIST)
	$(CC) $(CFLAGS) $(CPPFLAGS) $(LDFLAGS) -o $@ $(SOURCES)

$(DIST)/manifest: manifest
	mkdir -p $(DIST)
	cp $< $@

.PHONY: clean
clean:
	rm -rf dist
