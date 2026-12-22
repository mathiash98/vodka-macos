# Use the Win64 home space above the return address. Preserve all the
# caller's MXCSR settings except denormal input and output handling.
.globl vodka_x64_flush_denormals
vodka_x64_flush_denormals:
    stmxcsr [rsp + 8]
    or dword ptr [rsp + 8], 0x8040
    ldmxcsr [rsp + 8]
.globl vodka_x64_read_mxcsr
vodka_x64_read_mxcsr:
    stmxcsr [rsp + 8]
    mov eax, [rsp + 8]
    ret
