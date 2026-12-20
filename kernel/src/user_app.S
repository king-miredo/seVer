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

    # Data page base 0x4000_1000 holds the draw list and app state:
    #   0x0C0: content label (filled by the kernel)
    #   0x0C8: key character (filled by the kernel as space)
    #   0x0D0: mouse client X, 0x0D4: mouse client Y
    #   0x0D8: previous mouse buttons
    #   0x0E0: 16-byte window event buffer
    #   0x0F0: "key: X\n" echo buffer (7 bytes)
    #   0x100: "mouse: XXXX,YYYY\n" echo buffer (17 bytes)
    li   s1, 0x40001000
    li   t0, 98
    sw   t0, 0xD0(s1)
    li   t0, 29
    sw   t0, 0xD4(s1)
    sw   zero, 0xD8(s1)

loop:
    # Drain ready window events.
event_loop:
    mv   a0, s0
    addi a1, s1, 0xE0
    li   a2, 16
    li   a7, 7
    ecall
    beq  a0, zero, draw_frame
    li   t0, 1
    beq  a0, t0, got_event
    j    fail

got_event:
    lw   t0, 0xE0(s1)            # event type
    li   t1, 1
    beq  t0, t1, exit_ok         # CLOSE
    li   t1, 2
    beq  t0, t1, handle_key      # KEY
    li   t1, 3
    beq  t0, t1, handle_mouse    # MOUSE
    j    event_loop

exit_ok:
    li   a0, 0
    li   a7, 1                   # EXIT(0)
    ecall
exit_zero:
    j    exit_zero

handle_key:
    lw   t0, 0xE4(s1)            # key event word
    slli t1, t0, 16
    srli t1, t1, 16              # character in bits 0-15
    beqz t1, event_loop
    srli t2, t0, 24
    andi t2, t2, 1               # RELEASED flag
    bnez t2, event_loop
    sb   t1, 0xC8(s1)            # show the character in the window

    # Build "key: X\n" and echo it to the console.
    li   t2, 0x3a79656b          # "key:" little-endian
    sw   t2, 0xF0(s1)
    li   t2, 0x20
    sb   t2, 0xF4(s1)
    sb   t1, 0xF5(s1)
    li   t2, 10
    sb   t2, 0xF6(s1)
    addi a0, s1, 0xF0
    li   a1, 7
    li   a7, 2                   # CONSOLE_WRITE
    ecall
    j    event_loop

handle_mouse:
    lw   t0, 0xE4(s1)            # signed client X
    lw   t1, 0xE8(s1)            # signed client Y
    lw   t2, 0xEC(s1)            # button bits

    # Clamp X to 0..194 and Y to 0..58 for the cursor block.
    bge  t0, zero, mouse_x_low_ok
    li   t0, 0
mouse_x_low_ok:
    li   t3, 194
    ble  t0, t3, mouse_x_high_ok
    mv   t0, t3
mouse_x_high_ok:
    bge  t1, zero, mouse_y_low_ok
    li   t1, 0
mouse_y_low_ok:
    li   t3, 58
    ble  t1, t3, mouse_y_high_ok
    mv   t1, t3
mouse_y_high_ok:
    sw   t0, 0xD0(s1)
    sw   t1, 0xD4(s1)

    # Echo a new left press to the console with its client position.
    lw   t3, 0xD8(s1)            # previous buttons
    sw   t2, 0xD8(s1)
    andi t4, t2, 1
    beqz t4, event_loop
    andi t4, t3, 1
    bnez t4, event_loop

    # Build "mouse: " at 0x100.
    li   t3, 0x73756f6d          # "mous" little-endian
    sw   t3, 0x100(s1)
    li   t3, 0x65                # 'e'
    sb   t3, 0x104(s1)
    li   t3, 0x3a                # ':'
    sb   t3, 0x105(s1)
    li   t3, 0x20                # ' '
    sb   t3, 0x106(s1)
    lw   a0, 0xD0(s1)
    addi a1, s1, 0x107
    jal  ra, write_hex
    li   t3, 0x2c                # ','
    sb   t3, 0x10B(s1)
    lw   a0, 0xD4(s1)
    addi a1, s1, 0x10C
    jal  ra, write_hex
    li   t3, 10
    sb   t3, 0x110(s1)
    addi a0, s1, 0x100
    li   a1, 17
    li   a7, 2                   # CONSOLE_WRITE
    ecall
    j    event_loop

# Write the low 16 bits of a0 as 4 hex digits at a1 and advance a1.
write_hex:
    li   t5, 12
    li   t6, 4
write_hex_loop:
    srl  t4, a0, t5
    andi t4, t4, 0xf
    li   t3, 10
    blt  t4, t3, write_hex_digit
    addi t4, t4, 87              # 'a' - 10
    j    write_hex_store
write_hex_digit:
    addi t4, t4, 48              # '0'
write_hex_store:
    sb   t4, 0(a1)
    addi a1, a1, 1
    addi t5, t5, -4
    addi t6, t6, -1
    bnez t6, write_hex_loop
    ret

draw_frame:
    # Build a draw list at 0x4000_1000 for this window's surface.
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

    # TEXT 20,16, gray 15, label at offset 0xC0, length 5, scale 1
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
    li   t0, 0xc0
    sw   t0, 92(s1)
    li   t0, 5
    sw   t0, 96(s1)
    li   t0, 1
    sw   t0, 100(s1)

    # FILL cursor 12+mx, 44+my, 2x2 with gray 0
    li   t0, 1
    sw   t0, 104(s1)
    li   t0, 7
    sw   t0, 108(s1)
    lw   t0, 0xD0(s1)
    addi t0, t0, 12
    sw   t0, 112(s1)
    lw   t0, 0xD4(s1)
    addi t0, t0, 44
    sw   t0, 116(s1)
    li   t0, 2
    sw   t0, 120(s1)
    sw   t0, 124(s1)
    sw   zero, 128(s1)

    # TEXT 160,16, gray 15, key char at offset 0xC8, length 1, scale 1
    li   t0, 4
    sw   t0, 132(s1)
    li   t0, 8
    sw   t0, 136(s1)
    li   t0, 160
    sw   t0, 140(s1)
    li   t0, 16
    sw   t0, 144(s1)
    li   t0, 15
    sw   t0, 148(s1)
    li   t0, 0xc8
    sw   t0, 152(s1)
    li   t0, 1
    sw   t0, 156(s1)
    li   t0, 1
    sw   t0, 160(s1)

    # END
    li   t0, 7
    sw   t0, 164(s1)
    li   t0, 2
    sw   t0, 168(s1)

    # draw_submit(0x4000_1000, 0xCC)
    mv   a0, s1
    li   a1, 0xcc
    li   a7, 3
    ecall
    bne  a0, zero, fail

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
