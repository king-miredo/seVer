/* Archaic startup for seVer: set the stack, clear .bss, then call
   main(1, argv) with the program name. The stack lives in .bss so the ELF
   loader maps the pages it uses. */

    .section .bss.stack, "aw", @nobits
    .align 4
stack_bottom:
    .space 262144
stack_top:

    .section .rodata
archaic_name:
    .asciz "archaic"
    .align 2
archaic_argv:
    .word archaic_name
    .word 0

    .section .text.entry, "ax", @progbits
    .globl _start
    .type _start, @function
_start:
    la sp, stack_top
    la t0, __bss_start
    la t1, __bss_end
1:
    bgeu t0, t1, 2f
    sw zero, 0(t0)
    addi t0, t0, 4
    j 1b

2:
    li a0, 1
    la a1, archaic_argv
    call main
    li a7, 1
    ecall
3:
    j 3b
    .size _start, . - _start
