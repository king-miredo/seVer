# Build Archaic, the WRP client browser, as a seVer C desktop app.
# The portable core files are copied from upstream Archaic. g_sver.c,
# n_sver.c, sver_libc.c and sver_compat.c are the seVer port files.
# Fedora: sudo dnf install gcc-riscv32-linux-gnu binutils-riscv32-linux-gnu
# make has a built-in CC=cc, so replace only that default.
CROSS ?= riscv32-linux-gnu
ifeq ($(origin CC),default)
CC := $(CROSS)-gcc
endif

CFLAGS := -march=rv32im -mabi=ilp32 -mcmodel=medlow -msmall-data-limit=0 \
          -Os -std=gnu99 -ffreestanding -fno-pic -fno-builtin \
          -fno-tree-loop-distribute-patterns -ffunction-sections -fdata-sections \
          -Wall -Wextra -Wno-old-style-definition -Wno-strict-prototypes \
          -Wno-unused-parameter
CPPFLAGS := -Iinclude -I../app/include -I.
LDFLAGS := -nostdlib -static -no-pie -T ../../../apps/app.ld \
           -Wl,--gc-sections -Wl,--no-warn-rwx-segments

SOURCES := archaic_crt0.S ../app/app_support.c sver_libc.c sver_compat.c \
           g_sver.c n_sver.c main.c page.c html.c http.c gif.c pic.c
HEADERS := ../app/include/sver.h $(wildcard ../app/include/sver_*.h) \
           include/stdio.h include/stdlib.h include/time.h \
           archaic.h page.h font6x13.h candle.h
DIST := dist/apps/archaic

all: $(DIST)/archaic.elf $(DIST)/manifest $(DIST)/icon.svi $(DIST)/LICENSE $(DIST)/NOTICE

$(DIST)/archaic.elf: $(SOURCES) $(HEADERS)
	mkdir -p $(DIST)
	$(CC) $(CFLAGS) $(CPPFLAGS) $(LDFLAGS) -o $@ $(SOURCES)

$(DIST)/manifest: manifest
	mkdir -p $(DIST)
	cp $< $@

$(DIST)/icon.svi: icon.svi
	mkdir -p $(DIST)
	cp $< $@

$(DIST)/LICENSE: LICENSE
	mkdir -p $(DIST)
	cp $< $@

$(DIST)/NOTICE: NOTICE
	mkdir -p $(DIST)
	cp $< $@

.PHONY: clean
clean:
	rm -rf dist
