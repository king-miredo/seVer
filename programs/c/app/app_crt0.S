/* seVer desktop app startup: set the stack, clear .bss, call main, then exit
   through syscall 1 with the return value of main. The stack lives in .bss
   so the ELF loader maps the pages it uses. */

    .section .bss.stack, "aw", @nobits
    .align 4
stack_bottom:
    .space 262144
stack_top:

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
    call main
    li a7, 1
    ecall
3:
    j 3b
    .size _start, . - _start
