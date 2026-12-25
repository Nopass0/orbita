/* A freestanding Linux console program, linked by GNU ld. The only output is
   the fixed caption plus an optional command-line argument. */
.section .rodata
caption: .ascii "Hello from Linux"
.set length, . - caption
newline: .ascii "\n"

.section .text
.global _start
.type _start, @function
_start:
    mov $length, %edx
    lea caption(%rip), %rsi
    call print
    cmpq $2, (%rsp)
    jb finish
    mov 16(%rsp), %rsi
    xor %edx, %edx
count:
    cmpb $0, (%rsi,%rdx)
    je ready
    inc %edx
    jmp count
ready:
    call print
finish:
    mov $1, %edx
    lea newline(%rip), %rsi
    call print
    mov $23, %edi
    mov $60, %eax
    syscall
print:
    mov $1, %edi
    mov $1, %eax
    syscall
    ret
.size _start, . - _start
.section .note.GNU-stack,"",@progbits
