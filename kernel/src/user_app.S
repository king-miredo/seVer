    .section .rodata.user, "a"
    .globl sver_user_app_start
    .globl sver_user_app_end

# Mini window app. The kernel copies this code into each process's user code
# page and fills two strings in the process data page:
#   data page + 0x070: 5-byte content label ("App A" / "App B")
#   data page + 0x400: 8-byte title ("Window A" / "Window B")
# Syscall numbers match sver_abi::syscall.
sver_user_app_start:
    # window_create(220 x 110, title at 0x4000_1400, 8 bytes)
    li   a0, 0x006e00dc
    li   a1, 0x40001400
    li   a2, 8
    li   a7, 4
    ecall
    blt  a0, zero, fail
    mv   s0, a0

    # window_set_title(handle, title, 8) as a syscall check
    mv   a0, s0
    li   a1, 0x40001400
    li   a2, 8
    li   a7, 5
    ecall
    blt  a0, zero, fail

    # Build a draw list at 0x4000_1000 for this window's surface.
    li   s1, 0x40001000
    li   t0, 0x4c445653          # "SVDL"
    sw   t0, 0(s1)
    li   t0, 1                   # version
    sw   t0, 4(s1)
    sw   s0, 8(s1)               # target surface = window handle
    sw   zero, 12(s1)            # clip count 0

    # FILL 0,0,220,110 with gray 12
    li   t0, 1
    sw   t0, 16(s1)
    li   t0, 7
    sw   t0, 20(s1)
    sw   zero, 24(s1)
    sw   zero, 28(s1)
    li   t0, 220
    sw   t0, 32(s1)
    li   t0, 110
    sw   t0, 36(s1)
    li   t0, 12
    sw   t0, 40(s1)

    # FILL 12,12,196,24 with gray 3
    li   t0, 1
    sw   t0, 44(s1)
    li   t0, 7
    sw   t0, 48(s1)
    li   t0, 12
    sw   t0, 52(s1)
    li   t0, 12
    sw   t0, 56(s1)
    li   t0, 196
    sw   t0, 60(s1)
    li   t0, 24
    sw   t0, 64(s1)
    li   t0, 3
    sw   t0, 68(s1)

    # TEXT 20,16, gray 15, data offset 112, length 5, scale 1
    li   t0, 4
    sw   t0, 72(s1)
    li   t0, 8
    sw   t0, 76(s1)
    li   t0, 20
    sw   t0, 80(s1)
    li   t0, 16
    sw   t0, 84(s1)
    li   t0, 15
    sw   t0, 88(s1)
    li   t0, 112
    sw   t0, 92(s1)
    li   t0, 5
    sw   t0, 96(s1)
    li   t0, 1
    sw   t0, 100(s1)

    # END
    li   t0, 7
    sw   t0, 104(s1)
    li   t0, 2
    sw   t0, 108(s1)

    # draw_submit(0x4000_1000, 0x78)
    mv   a0, s1
    li   a1, 0x78
    li   a7, 3
    ecall
    bne  a0, zero, fail

loop:
    # Check for a close event.
    mv   a0, s0
    li   a7, 7
    ecall
    beq  a0, zero, frame
    li   t0, 1
    bne  a0, t0, fail
    li   a0, 0
    li   a7, 1                   # EXIT(0)
    ecall
exit_zero:
    j    exit_zero

frame:
    # Composite and present, then yield.
    mv   a0, s0
    li   a7, 6
    ecall
    blt  a0, zero, fail
    li   a7, 0                   # YIELD
    ecall
    j    loop

fail:
    li   a0, 1
    li   a7, 1                   # EXIT(1)
    ecall
exit_fail:
    j    exit_fail

sver_user_app_end:
