// llvm-mingw exposes the x64 ABI macros on ARM64EC. Keep that ABI for
// Windows types, but let libdeflate choose instructions for the actual CPU.
#ifndef __arm64ec__
#error This DLL requires an ARM64EC target
#endif
#include <windows.h>
#undef __x86_64__
#define __aarch64__ 1
