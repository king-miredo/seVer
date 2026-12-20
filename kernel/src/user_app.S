    .section .rodata.user, "a"
    .globl sver_user_app_start
    .globl sver_user_app_end

# Mini window app. The kernel copies this code into each process's user code
# page and fills two strings in the process data page:
#   data page + 0x070: 5-byte content label ("App A" / "App B")
#   data page + 0x400: 8-byte title ("Window A" / "Window B")
# Syscall numbers match sver_abi::syscall.
sver_user_app_start:
    # Optional file self-test (process 0 only, when the host folder exists).
    # Data page: 0x500 flag, 0x510 path, 0x520 content, 0x530 ok, 0x540 fail,
    # 0x560 list buffer, 0x700 read buffer, 0x720 stat buffer.
    li   t0, 0x40001500
    lbu  t0, 0(t0)
    beqz t0, start_app

    # file_create("sver_test.txt", 13)
    li   a0, 0x40001510
    li   a1, 13
    li   a7, 14
    ecall
    bne  a0, zero, file_fail

    # fd = file_open(path, 13, FILE_OPEN_WRITE=1)
    li   a0, 0x40001510
    li   a1, 13
    li   a2, 1
    li   a7, 8
    ecall
    blt  a0, zero, file_fail
    mv   s2, a0

    # n = file_write(fd, "hello file\n", 11); expect 11
    mv   a0, s2
    li   a1, 0x40001520
    li   a2, 11
    li   a7, 10
    ecall
    li   t0, 11
    bne  a0, t0, file_fail

    # file_close(fd); expect 0
    mv   a0, s2
    li   a7, 11
    ecall
    bne  a0, zero, file_fail

    # fd = file_open(path, 13, FILE_OPEN_READ=0)
    li   a0, 0x40001510
    li   a1, 13
    li   a2, 0
    li   a7, 8
    ecall
    blt  a0, zero, file_fail
    mv   s2, a0

    # n = file_read(fd, read buffer, 16); expect 11
    mv   a0, s2
    li   a1, 0x40001700
    li   a2, 16
    li   a7, 9
    ecall
    li   t0, 11
    bne  a0, t0, file_fail

    # Compare the read bytes with "hello file\n".
    li   t0, 0x40001700
    li   t1, 0x40001520
    li   t2, 11
file_compare:
    beqz t2, file_compare_done
    lbu  t3, 0(t0)
    lbu  t4, 0(t1)
    bne  t3, t4, file_fail
    addi t0, t0, 1
    addi t1, t1, 1
    addi t2, t2, -1
    j    file_compare
file_compare_done:

    # file_close(fd)
    mv   a0, s2
    li   a7, 11
    ecall
    bne  a0, zero, file_fail

    # file_stat(path, 13, stat buffer); expect kind file and size 11
    li   a0, 0x40001510
    li   a1, 13
    li   a2, 0x40001720
    li   a7, 12
    ecall
    bne  a0, zero, file_fail
    li   t5, 0x40001720
    lw   t0, 0(t5)
    li   t1, 1                   # FILE_KIND_FILE
    bne  t0, t1, file_fail
    lw   t0, 4(t5)
    li   t1, 11
    bne  t0, t1, file_fail

    # file_list("", 0, list buffer, 400); expect a positive byte count
    li   a0, 0x40001510
    li   a1, 0
    li   a2, 0x40001560
    li   a3, 400
    li   a7, 13
    ecall
    blt  a0, zero, file_fail
    beqz a0, file_fail

    # file_delete(path, 13); expect 0
    li   a0, 0x40001510
    li   a1, 13
    li   a7, 15
    ecall
    bne  a0, zero, file_fail

    # file_open(path, 13, READ) must fail after delete
    li   a0, 0x40001510
    li   a1, 13
    li   a2, 0
    li   a7, 8
    ecall
    bge  a0, zero, file_fail

    # console_write("files: ok\n", 10)
    li   a0, 0x40001530
    li   a1, 10
    li   a7, 2
    ecall
    j    start_app

file_fail:
    # console_write("files: fail\n", 12), then EXIT(1)
    li   a0, 0x40001540
    li   a1, 12
    li   a7, 2
    ecall
    li   a0, 1
    li   a7, 1
    ecall
file_fail_stop:
    j    file_fail_stop

start_app:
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
