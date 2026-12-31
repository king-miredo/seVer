# Build USTM-1 Chat, the fixed-point main app for seVer.
# The output in dist/apps/ustm-chat/ is a built app folder:
# manifest and ELF32 RISC-V executable.
# Fedora: sudo dnf install gcc-riscv32-linux-gnu binutils-riscv32-linux-gnu
# make has a built-in CC=cc, so replace only that default.
CROSS ?= riscv32-linux-gnu
ifeq ($(origin CC),default)
CC := $(CROSS)-gcc
endif

CFLAGS := -march=rv32im -mabi=ilp32 -mcmodel=medlow -msmall-data-limit=0 \
          -O3 -ffreestanding -fno-pic -fno-builtin -fno-tree-loop-distribute-patterns \
          -ffunction-sections -fdata-sections -Wall -Wextra -Werror
CPPFLAGS := -I../app/include -Iinclude -Ic_engine -Inative
LDFLAGS := -nostdlib -static -no-pie -T ../../../apps/app.ld \
           -Wl,--gc-sections -Wl,--no-warn-rwx-segments

# No libgcc: the host copy uses compressed instructions that the VM does not
# run. softfloat.c supplies the float routines the compiler calls.
SOURCES := ../app/app_crt0.S ../app/app_support.c main.c ustm_math.c softfloat.c \
           c_engine/calcseek_engine.c native/calcseek_weights.c
HEADERS := ../app/include/sver.h $(wildcard ../app/include/sver_*.h) \
           include/math.h include/string.h c_engine/calcseek_engine.h \
           native/calcseek_weights.h
DIST := dist/apps/ustm-chat

all: $(DIST)/ustm.elf $(DIST)/manifest $(DIST)/icon.svi $(DIST)/LICENSE $(DIST)/NOTICE

$(DIST)/ustm.elf: $(SOURCES) $(HEADERS)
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
