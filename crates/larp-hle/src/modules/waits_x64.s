.globl vodka_x64_Sleep
vodka_x64_Sleep:
    mov rdx, [rsp]
    jmp vodka_arm_Sleep

.globl vodka_x64_timed_Sleep
vodka_x64_timed_Sleep:
    mov rdx, [rsp]
    jmp vodka_arm_timed_Sleep
