/* seVer C startup: set the stack, clear .bss, call main, halt. */

    .section .bss.stack, "aw", @nobits
    .align 4
stack_bottom:
    .space 16384
stack_top:

    .section .text.entry, "ax", @progbits
    .globl _start
    .type _start, @function
_start:
    la sp, stack_top

    /* Clear .bss: from __bss_start up to (not including) __bss_end. */
    la t0, __bss_start
    la t1, __bss_end
1:
    bgeu t0, t1, 2f
    sb zero, 0(t0)
    addi t0, t0, 1
    j 1b

2:
    call main
    call sver_halt
3:
    j 3b
    .size _start, . - _start
