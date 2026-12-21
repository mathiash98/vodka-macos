.macro larp_recording_jump
    mov rax, gs:[0x58]
    add rax, [rip + {tls_slot}]
    mov rax, [rax]
    add rax, [rip + {flag_at}]
    cmp byte ptr [rax], 0
    je 2f
    jmp qword ptr [r11]
2:
.endm

.macro larp_run
    lea rsi, [rbp + 0x30]
    lea rdi, [rsp + 0x20]
    mov ecx, 8
    rep movsq
    mov rcx, [rsp + 0x80]
    mov rdx, [rsp + 0x88]
    mov r8, [rsp + 0x90]
    mov r9, [rsp + 0x98]
    mov r10, [rsp + 0xA0]
    movaps xmm0, [rsp + 0xB0]
    movaps xmm1, [rsp + 0xC0]
    movaps xmm2, [rsp + 0xD0]
    movaps xmm3, [rsp + 0xE0]
    call qword ptr [rbx]
.endm

.globl larp_replay_thunk
    .def larp_replay_thunk; .scl 2; .type 32; .endef
    .seh_proc larp_replay_thunk
larp_replay_thunk:
    larp_recording_jump
    push rbp
    .seh_pushreg rbp
    mov rbp, rsp
    .seh_setframe rbp, 0
    push rbx
    .seh_pushreg rbx
    push rsi
    .seh_pushreg rsi
    push rdi
    .seh_pushreg rdi
    push r12
    .seh_pushreg r12
    sub rsp, 0x100
    .seh_stackalloc 0x100
    .seh_endprologue
    mov [rsp + 0x80], rcx
    mov [rsp + 0x88], rdx
    mov [rsp + 0x90], r8
    mov [rsp + 0x98], r9
    mov [rsp + 0xA0], r10
    movaps [rsp + 0xB0], xmm0
    movaps [rsp + 0xC0], xmm1
    movaps [rsp + 0xD0], xmm2
    movaps [rsp + 0xE0], xmm3
    mov rbx, r11
    call {begin}
    mov r12d, eax
3:
    test r12d, r12d
    jz 4f
    mov ecx, r12d
    call {pass}
    larp_run
    dec r12d
    jmp 3b
4:
    call {restore}
    larp_run
    mov [rsp + 0xA8], rax
    movaps [rsp + 0xF0], xmm0
    call {end}
    mov rax, [rsp + 0xA8]
    movaps xmm0, [rsp + 0xF0]
    add rsp, 0x100
    pop r12
    pop rdi
    pop rsi
    pop rbx
    pop rbp
    ret
    .seh_endproc

# A dirty setter runs just once, without changing DEPTH or the TLS bytes.
# Its nested setters can still replay. Keep the register arguments live and
# forward the eight stack arguments into the new Win64 call frame using
# volatile xmm4/5. The entry sits above those arguments, outside shadow space.
.globl larp_replay_dirty_thunk
    .def larp_replay_dirty_thunk; .scl 2; .type 32; .endef
    .seh_proc larp_replay_dirty_thunk
larp_replay_dirty_thunk:
    larp_recording_jump
    sub rsp, 0x68
    .seh_stackalloc 0x68
    .seh_endprologue
    mov [rsp + 0x60], r11
    movaps xmm4, [rsp + 0x90]
    movaps xmm5, [rsp + 0xA0]
    movaps [rsp + 0x20], xmm4
    movaps [rsp + 0x30], xmm5
    movaps xmm4, [rsp + 0xB0]
    movaps xmm5, [rsp + 0xC0]
    movaps [rsp + 0x40], xmm4
    movaps [rsp + 0x50], xmm5
    call qword ptr [r11]
    mov [rsp + 0x20], rax
    movaps [rsp + 0x30], xmm0
    mov rcx, [rsp + 0x60]
    call {end_dirty}
    mov rax, [rsp + 0x20]
    movaps xmm0, [rsp + 0x30]
    add rsp, 0x68
    ret
    .seh_endproc
