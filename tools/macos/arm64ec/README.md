# ARM64EC on CrossArch

Setup installs the ARM64EC release host under `target/macos/arm64ec/vodka.exe`.
The companion DLL runs large texture bands, descriptor layout decoding and
libdeflate zlib streams on ARM64. The host passes borrowed buffers
directly to the DLL and retains the existing texture walker for partial
blocks, thick layouts, mip tails and small bands. The shader cache format
is unchanged. See the [M5 Pro playtest](../../../docs/macos-guide.md#arm64ec-on-crossarch)
for the settings and frame timings from one session. Use the paired runs
below to measure the effect of the DLL on your Mac.

Regular play uses ARM64EC by default. Run `./start-macos.sh --play`
or double-click **Start VODKA.command**. Use `--play --no-arm64ec` to run
the x64 host without the DLL for one launch. For setup and
a standalone correctness check without launching the game, run

```sh
./start-macos.sh --setup-crossarch
tools/macos/arm64ec/check.sh
```

Setup looks for `arm64ec-w64-mingw32-clang` under `VODKA_LLVM_MINGW/bin`
or on `PATH` before offering to install [LLVM-MinGW](https://github.com/mstorsjo/llvm-mingw/releases/tag/20261202).
The host also needs the Rust `arm64ec-pc-windows-msvc` target and Microsoft
import libraries. Setup checks `VODKA_ARM64EC_SDK` first, then
`~/.cache/vodka-macos/tools/arm64ec-sdk` and WinMac's
`~/Library/Caches/winmac-macos-arm64/arm64ec-sdk`. Existing libraries are
read-only. With no SDK installed, setup offers to verify the packages in
[`sdk.json`](sdk.json) and extract the ARM64 libraries using msitools.

The check uses the same MetalSharp app and bundled GPTK as setup.

The check also loads the experimental descriptor exports and verifies
their output, retry mask and handling of invalid addresses. If you have
an older DLL, rebuild it with `tools/macos/arm64ec/build.sh` first.
The check exercises both implementations under the same Wine process,
including padded rows, block compression, corrupt streams and descriptor
runs. It uses a dedicated prefix under target and no game data.

To compare with the same executable, settings and original snapshot,
prepare the x64 host too. Both runs use that host to isolate the DLL.
Use a fresh pair name and exit fully between launches.

```sh
./start-macos.sh --setup-crossarch --no-arm64ec
./start-macos.sh --compare-runtime crossarch --thread-qos --vsync --output 1080p --run ec1
./start-macos.sh --compare-runtime crossarch --thread-qos --vsync --output 1080p --run ec1 --arm64ec
```

The candidate goes in crossarch-ec, with its own Wine prefix, cache,
copy of the save and DLL checksum. Warm both caches equally before
comparing the same route. Check visuals separately. Look for
`ARM64EC enabled` in the candidate log. A missing DLL stops startup.
Only the comparison launcher requires the explicit `--arm64ec` flag.

## Experimental native upload recording

The optional renderer DLL adds `vodka_record_uploads_v1`. For batches of
at least 16 uploads, a matching x64 host passes a borrowed command list
and a packet array to ARM64EC once. Native Rust plans the copies and
records them into that list. The host keeps the resources alive, orders
tile waits, submits the list and retires fences. The standard DLL lacks
this export, so recording stays in the host executable.

To build the experiment, use a Rust toolchain with the
`arm64ec-pc-windows-msvc` target, LLVM-MinGW with ARM64EC support and
Windows import libraries. The SDK directory must contain
`crt/lib/arm64ec`, `sdk/lib/um/arm64` and `sdk/lib/ucrt/arm64`.

```sh
VODKA_LLVM_MINGW=/path/to/llvm-mingw \
VODKA_ARM64EC_SDK=/path/to/arm64ec-sdk \
tools/macos/arm64ec/gpu.sh
```

The output is `target/macos/arm64ec/renderer/vodka_arm64ec.dll`.
The build leaves the installed DLL untouched. For a private hardware
check, put the experimental DLL next to a copy of the x64 GPU test
executable in an isolated CrossArch prefix. Run that executable with
`--ignored --exact host::native_upload::native_upload_readback`.
The test checks the bytes read back from the GPU after adjacent and
overlapping writes. A successful readback establishes copy correctness
for these cases. Use separate gameplay runs to measure frame times.

## Building the ARM64EC host separately

For a development build without replacing the installed host, use the same
SDK and toolchain as setup and Clang with the x86-64 Windows assembler target.
Set `WINE` and `VODKA_GPTK_LIB` to select your installed runtime and its shader compiler.

```sh
VODKA_LLVM_MINGW=/path/to/llvm-mingw \
VODKA_ARM64EC_SDK=/path/to/arm64ec-sdk \
sh tools/macos/build.sh --arm64ec
```

The executable is `target/arm64ec-pc-windows-msvc/release/vodka.exe`.
Set `VODKA_X64_CLANG` to select a different Clang binary. Run
`./start-macos.sh --setup-crossarch` to install the release for regular play.

The loader, renderer, shader translator and audio code compile for ARM64EC.
The title still runs as x64. Calls that depend on its live registers, stack
or return address enter short x64 routines assembled by Clang. The linker
generates the transitions into native Rust. Test-only callers live in
separate archive members. The regular x64 build uses the same assembly
templates directly through Rust.

Test development builds in a separate CrossArch prefix with a copied save.
The log should identify both the ARM64EC host and the active translator.
The separate batch DLL can still be loaded from beside this executable.
Keep its version fixed when comparing hosts. A shader comparison needs
the same input, device settings and `--pipelines` option on both sides.
Successful pipeline creation alone says nothing about driving frame times.
