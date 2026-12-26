# ANR Neural Frame Generation (2× / 3×) on Apple Silicon macOS

Opt-in guide and technical report for running **Apex Neural Rendering (ANR `FG-V.B20`)** neural 2× and 3× frame generation with `vodka-macos` alongside **FSR 4.1.1** on macOS Metal 4 (and Metal 3 fallback).

## Credits

This integration is only possible thanks to the upstream work of:

- **Apex Compute** — [ANR (`apex-compute/ANR`)](https://github.com/apex-compute/ANR) (`FG-V.B20` neural multi-frame generation model, weights, and shader graph). None of this would be possible without their work.
- **`mfxswitch/omniscale`** (formerly `pikandchute/fsr4-native-macos`) — [`crossover-v4.8.3`](https://github.com/mfxswitch/omniscale) (commit `2f65640`), which provides the macOS MetalFX/Metal 4 hook, FSR 4.1.1 runtime, and the ANR V.B20 Metal + MPP execution bridge.

---

## How ANR 2× / 3× Frame Generation Works

When VODKA runs with MetalFX frame generation enabled (`--framegen`), D3DMetal translates `DLSSG` into Apple's `MTLFXFrameInterpolator` (Metal 3) or `_M4FXFrameInterpolatorEffect` (Metal 4). The `libfsr4hook.dylib` hook intercepts that interpolator call when `FSR4_FG` is set to `anr2x` or `anr3x`:

1. **Inline neural interpolation on the caller's command buffer:**
   - ANR `FG-V.B20` consumes the current and previous rendered frames, depth, and motion vectors directly on the caller's Metal 4 (`MTL4CommandBuffer`) or Metal 3 (`MTLCommandBuffer`) command buffer — no extra CPU sync or cross-queue stall.
   - Built-in histogram + gradient scene-cut detection (`anr_cut_luma` / `anr_cut_decide`) resets interpolation on camera cuts instead of blending across cuts.
2. **Single shared pass for 3× multi-frame generation (`FSR4_FG=anr3x`):**
   - Instead of running two independent optical-flow passes, ANR V.B20 executes one shared neural feature-pyramid pass (`pair`) and decodes two temporal phases from it:
     - **`t = 1/3`** written directly to VODKA's `OutputInterpolated` texture.
     - **`t = 2/3`** written to a per-slot private `extraOutput` texture.
3. **Metal-level 3rd-frame presentation:**
   - VODKA still issues its normal 2 D3D12 `Present()` calls per rendered frame (`t = 1/3`, then `t = 1` real).
   - Right after `t = 1/3` is presented, ANR's `CAMetalDrawable` / `MTL4CommandQueue` hook acquires a fresh `CAMetalDrawable` from the swapchain's `CAMetalLayer`, renders `t = 2/3`, and presents it with adaptive 1/3-interval pacing (`presentAfterMinimumDuration:stepSec`).
   - Because the 3rd frame is inserted in Metal below D3D12, macOS WindowServer displays **3×** the real frame rate while VODKA's in-game overlay still counts the 2 D3D12 presents (`2×`).

### Why VODKA Needed the HUD-Preservation Patch (`fsr4-anr-3x-ui-preserve.patch`)

VODKA passes `DLSSG.UI = NULL` and `DLSSG.HUDLess = NULL` to `MTLFXFrameInterpolator`, then composites the game's HUD and VODKA's own performance overlay / F10 menu onto the swapchain *after* interpolation (on both `t = 1/3` and `t = 1`).

With stock `crossover-v4.8.3`, ANR 3×'s `t = 2/3` presenter blitted its HUDLESS `extraOutput` straight to the second `CAMetalDrawable`, producing:

```text
[t = 1/3 WITH HUD/overlay] → [t = 2/3 HUDLESS] → [t = 1 WITH HUD/overlay]
```

This caused all HUD elements (minimap, compass, subtitles, VODKA overlay) to flicker off at ~20 Hz on every 3rd frame regardless of camera motion.

[`tools/macos/patches/fsr4-anr-3x-ui-preserve.patch`](../tools/macos/patches/fsr4-anr-3x-ui-preserve.patch) fixes this cleanly inside the hook (no Rust/VODKA renderer changes required, works on both Metal 4 and Metal 3):

1. **Per-slot `t = 1/3` HUDLESS snapshot (`anr_live.mm`):** When `want3x && !ui`, ANR copies `OutputInterpolated` (`t = 1/3` HUDLESS) into a per-slot private `interOutput` texture before retiring the frame slot, keeping it immutable across triple-buffered frames in flight.
2. **Readable swapchain drawable (`anr_metalfx.mm`):** In 3× mode, sets `CAMetalLayer.framebufferOnly = NO` so the just-presented `t = 1/3` drawable (`presented1`, containing both the game HUD and VODKA overlays) has `MTLTextureUsageShaderRead` (with a safe fallback to plain blit on the first 1–2 frames before recycled drawables pick up the flag).
3. **HUD-preserving `t = 2/3` fragment pass (`anr_helpers.metal` — `anr_present_ui_fs`):**
   - Samples `extra` (`t = 2/3` HUDLESS), `presented1` (`t = 1/3` with HUD + VODKA overlay), and `inter` (`t = 1/3` HUDLESS).
   - Pure 3D scene pixels match (`|presented1 - inter| ≈ 0`) and output `extra` untouched.
   - Any pixel touched by the HUD or VODKA overlay (`|presented1 - inter| > 0.004..0.014`) preserves `presented1`, with an opposite-neighbor interior fill (`max(min(L, R), min(U, D))`) that closes rare coincidence holes inside solid HUD boxes while adding **0 px halo** outside HUD edges.
4. **Immediate drawable release:** On Metal 4, an `MTLSharedEventListener` releases our reference to `d1Tex` as soon as the ~0.1 ms `t = 2/3` render pass finishes on the GPU so `CAMetalLayer` never stalls recycling drawables.

---

## Why M5 Users Benefit Most (and Non-M5 Compatibility)

- **M5 / M5 Pro / M5 Max (Apple10 GPU):**
  - ANR V.B20 ships Metal 4 MPP kernels (`kernels_mpp.metallib`) that run its neural convolutions on the M5's hardware **Neural Accelerators (NAX)**, and FSR 4.1.1 runs its `int8-mpp` backend on NAX as well.
  - Because neural upscaling and neural 3× frame generation offload matrix math to NAX instead of competing heavily with standard shader ALU, base frame rates stay remarkably close to native MetalFX 2× while delivering **3× displayed smoothness** with minimal CPU encode overhead (~0.45–0.55 ms).
- **M1 / M2 / M3 / M4 (non-M5 Apple Silicon):**
  - ANR 2× / 3× and the HUD-preservation patch **still work** on both Metal 4 and Metal 3 (`submitExtraMetal4` and `submitExtraMetal3` are both wired).
  - On non-M5 GPUs, ANR automatically falls back to standard Metal compute (`kernels.metallib`) and FSR 4.1.1 falls back to `simdgroup_matrix` compute. Visual quality is identical, but per-frame GPU cost is higher (~2–4 ms extra depending on chip and GPU core count).
  - Hardware DXR (`--series-x` / PS5 Pro overrides) requires **M3 or newer**; the PS5 Pro override profile peaked at ~10.8 GB GPU + ~15.0 GB process RAM, so 16–24 GB Macs should stick to Series X or Series S.

---

## Measured Gameplay Results (M5 Pro, 48 GB)

Both sessions below were real open-world gameplay runs at 1080p output (1280×720 Quality render scale, HDR10, FSR 4.1.1 Full-RG, 30 FPS game cap, VSync on, CrossArch + ARM64EC, D3DMetal 4.0b4) on the same M5 Pro 48 GB Mac:

| Metric | 113.0-min MetalFX 2× (Series X, Metal 3) | 66.5-min ANR 3× (PS5 Pro overrides, Metal 4) | Difference |
| :--- | :--- | :--- | :--- |
| **Graphics preset** | Series X | **PS5 Pro** (48 overrides) | Heavier GPU/RT load |
| **Metal backend** | Metal 3 (`D3DM_MTL4=0`) | **Metal 4** (`D3DM_MTL4=1`) | Native M5 MPP NAX |
| **Real FPS (median)** | `24.21` (`19.9` p10 → `29.6` p90) | `21.93` (`18.5` p10 → `30.0` p90) | `-2.28` real FPS (from PS5 Pro load) |
| **Displayed FPS (median)** | `48.4` (`39.7` p10 → `59.3` p90) | **`65.8`** (`55.6` p10 → **`90.0`** p90) | **`+17.4` FPS (+36%)** |
| **Hitches > 250 ms** | 19 (`10.1`/hr) | **6 (`5.4`/hr)** | **~46% fewer hitches** |

- **Visual artifacts:** Artifacts with ANR 3× are minimal and comparable to 2× frame generation, in contrast to other 3× approaches (Settle 3× / MVFG) which exhibit heavy trailing, ghosting, and box/halo artifacts around fast-moving vehicles and shadows.
- **Stability & memory (66.5-minute run):** 90,140 FSR 4 neural frames, **0 crashes**, **0 freezes**, clean exit; process RAM went `13.9 GB → 9.8 GB` (`15.0 GB` peak) and GPU card memory stayed `8.4 GB → 9.0 GB` (`10.8 GB` peak, `0` evictions, `10,723` compiled pipelines).
- **Series X & Series S headroom:** Performance is even higher on the stock **Series X** preset (a shorter Series X ANR 3× run measured **`24.77` real FPS → `74.3` displayed FPS**, matching MetalFX 2× real FPS while delivering +54% more displayed frames), and should be higher still on **Series S** — Series S ANR 2×/3× has not been tested yet and welcomes community testing.

---

## Step-by-Step Porting & Setup Guide

### 1. Prerequisites

- Working `vodka-macos` CrossArch + ARM64EC setup (`./start-macos.sh --setup-crossarch`) on macOS with D3DMetal 4.0b4+.
- Homebrew `spirv-cross` (needed once to compile the ANR V.B20 SPIR-V shaders into Metal libraries):
  ```sh
  brew install spirv-cross
  ```

### 2. Clone `omniscale` (`crossover-v4.8.3`) and Apply the VODKA UI Patch

Clone outside or alongside your `vodka-macos` directory (do not put caches inside the `vodka-macos` git tree):

```sh
git clone --branch crossover-v4.8.3 --depth 1 https://github.com/mfxswitch/omniscale.git "$HOME/fsr4-v4.8.3"
cd "$HOME/fsr4-v4.8.3"
git apply /path/to/vodka-macos/tools/macos/patches/fsr4-anr-3x-ui-preserve.patch
```

### 3. Download & Compile the ANR `FG-V.B20` Runtime

Download `anr-fg-V.B20-addon.zip` from [Apex Compute's ANR `FG-V.B20` release](https://github.com/apex-compute/ANR/releases/tag/FG-V.B20) and compile the Metal + M5 MPP runtime:

```sh
cd "$HOME/fsr4-v4.8.3"
curl -fL -o anr-fg-V.B20-addon.zip \
  https://github.com/apex-compute/ANR/releases/download/FG-V.B20/anr-fg-V.B20-addon.zip
python3 tools/anr/prepare_runtime_v2.py \
  --addon anr-fg-V.B20-addon.zip \
  --out out/anr_runtime_v20
```

Verify `out/anr_runtime_v20/` contains `manifest.json`, `kernels.metallib`, `kernels_mpp.metallib`, `program_{pq10,scrgb16,srgb8}.json`, and `weights_{pq10,scrgb16,srgb8}.bin`.

### 4. Launch VODKA with ANR 2× or 3×

Important notes:
- Set **`D3DM_MTL4=1`** for Metal 4 (enables M5 MPP NAX acceleration for both FSR 4.1.1 and ANR V.B20).
- Do **not** set `LARP_MACOS_FSR4_INLINE=1` on D3DMetal 4.0b4 — `patches/fsr4-inline-metal4.patch` rejects D3DMetal's Metal 4 scaler when a fence is attached, falling back to MetalFX. Leaving `LARP_MACOS_FSR4_INLINE` unset uses the unpatched `crossover-v4.8.3` hook directly on Metal 4.
- `tools/macos/translator.py` forwards `FSR4_FG`, `FSR4_ANR_RUNTIME`, `FSR4_ANR_MPP`, `FSR4_ANR_COLOR`, `FSR4_FG_SETTINGS`, and `FSR4_GLOBAL_MODE` opt-in, and automatically sets `FSR4_GLOBAL_MODE=fullRG` and `FSR4_FG_SETTINGS=none` when `FSR4_FG` is `anr`, `anr2x`, or `anr3x` (required because `build_runtime.py` compiles `libfsr4hook.dylib` with `-DFSR4_NATIVE_OVERRIDE=1`).

Example launch (Series X, 1080p Quality FSR 4.1.1 Full-RG + ANR 3×; change `FSR4_FG=anr3x` to `anr2x` for 2×, or omit `FSR4_FG` to return to stock MetalFX 2×):

```sh
cd /path/to/vodka-macos && \
D3DM_MTL4=1 \
FSR4_FG=anr3x \
FSR4_ANR_RUNTIME="$HOME/fsr4-v4.8.3/out/anr_runtime_v20" \
VODKA_FSR4=full-rg \
VODKA_FSR4_SRC="$HOME/fsr4-v4.8.3" \
LARP_METALFX_FG_OUTPUT_REAL=1 \
./start-macos.sh --play --selective --series-x --output 1080p --render-scale 0.6667 --fps 30 --vsync --framegen
```

*(First launch builds and caches `libfsr4hook.dylib` in `~/.cache/vodka-macos/fsr4-runtime-<hash>` in ~25 seconds.)*

### 5. Verify Activation

Check `fsr4-hook.log` in the play directory for:

```text
[anr-fg] ANR 3x selected; FG method replaced
[anr-fg] hooked encode _M4FXFrameInterpolatorEffect
[anr-fg] 3x presentation hook ready on CAMetalDrawable
[anr-fg] 3x Metal 4 queue hook ready on AGXG17XFamilyCommandQueue_mtlnext
[anr-fg] 3x disabled framebufferOnly on CAMetalLayer for HUD preservation WineMetalLayer
[anr-fg] 3x UI preservation ACTIVE (extra=1920x1080 fmt=90, inter=1, d1=1920x1080 fmt=90 usage=0x17, dst=1920x1080 fmt=90)
```
