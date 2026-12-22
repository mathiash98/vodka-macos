    .globl larp_test_site_5120
larp_test_site_5120:
    push rbx
    sub rsp, 0x20
    mov rbx, rsp
    jmp larp_light_at_5120
    .globl larp_test_resume_5120
larp_test_resume_5120:
    cmp rbx, rsp
    jne 2f
    add rsp, 0x20
    pop rbx
    ret
2:
    ud2
    .globl larp_test_site_3f
larp_test_site_3f:
    push rbx
    push rdi
    push rbp
    push r12
    sub rsp, 0x28
    mov rbp, rsp
    mov rbx, r8
    mov rdi, r9
    mov r12, r9
    jmp larp_light_at_3f
    .globl larp_test_resume_3f
larp_test_resume_3f:
    cmp rbp, rsp
    jne 2f
    cmp rdi, r12
    jne 2f
    add rsp, 0x28
    pop r12
    pop rbp
    pop rdi
    pop rbx
    ret
2:
    ud2
