    pushfq
    sub rsp, 0x20
    call qword ptr [rip + {orig}]
    vmulss xmm0, xmm0, dword ptr [rip + {scale}]
    add rsp, 0x20
    popfq
    ret
