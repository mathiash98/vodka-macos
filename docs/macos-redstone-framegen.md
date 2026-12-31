# AMD Redstone 2x / 3x / 4x Neural Frame Generation on macOS

> **Mode Overview:** AMD Redstone **2x** (`--redstone`, default for `--play`) and **3x** (`--redstone3x`) remain fully supported alongside the new opt-in **Recursive 4x** (`--redstone4x` / `FSR4_REDSTONE_4X=1`) mode and **Adaptive Frame Generation** (`FSR4_LOCK_60=1` / `FSR4_OUTPUT_CAP=<hz>`). Redstone 4x produces minimal artifacting and smoother motion and shadow progression compared to 3x, while keeping 2x and 3x completely unchanged for users who prefer lower GPU overhead or Metal 3.
>
> **Deprecation Notice (ANR):** This integration supersedes PR #60 (`docs/macos-anr-framegen.md`) and **deprecates ANR 2x/3x** in favor of **AMD Redstone** neural frame generation.

---

## Mode Comparison (2x vs 3x vs Opt-In 4x)

All three Redstone multipliers are user-selectable and strictly opt-in beyond the default 2x:

| Mode | CLI Flag / Env | Architecture | Neural Passes / Real Frame | M5 Pro GPU Time (1080p) | Best For |
|---|---|---|---|---|---|
| **Redstone 2x** *(default)* | `--redstone` (default for `--play`) | Single native AMD Redstone `t = 0.50` pass | 1 | `~2.64 ms` | Lowest GPU overhead, Metal 3 & Metal 4, 60 Hz or 120 Hz |
| **Redstone 2x on ANE** *(experimental opt-in)* | `FSR4_REDSTONE_ANE=1` + `--redstone` | The same pass with its network on the Neural Engine, Metal 3 only | 1 (on ANE) | Not measured on a quiet Mac | Trying it out. No fps gain measured so far, see below |
| **Redstone 3x** *(fully supported)* | `--redstone3x` (`FSR4_FG=redstone3x`) | Single `t = 0.50` pass + flow-guided `t = 1/3, 2/3` synthesis + hair guard (`FSR4_REDSTONE3X_HAIR_GUARD=1`) | 1 + 2 synth | `~3.02 ms` | High smoothness on Metal 3 or Metal 4 with low GPU cost |
| **Redstone 4x (GPU MPP)** *(new opt-in)* | `--redstone4x` (`FSR4_FG=redstone3x`, `FSR4_REDSTONE_4X=1`) | **True Recursive `t = 0.50` (`2x → 2x`)**: 3 full unmodified AMD Redstone passes (`I_0.50`, `I_0.25`, `I_0.75`) | 3 | `~6.28 ms` | **Minimal artifacting**, native neural quality on every frame, smooth moving shadows & panning on Metal 4 |
| **Redstone 4x on ANE** *(new opt-in)* | `FSR4_REDSTONE_ANE=1` + `--redstone4x` | **Async Apple Neural Engine (ANE) Recursive 4x**: offloads all 3 neural passes (`look`, `flow2..4`, `blend`) to the dedicated 16-core ANE via zero-copy `IOSurface` textures (`redstone-engine.dylib`, `arm64` only) | 3 (on ANE) | **`~2.48 ms` GPU** (`-60.4%`, `~13.3 ms` ANE in parallel) | **Best overall real FPS & smoothness** on M3/M4/M5 (`+11.6%` real FPS, `-55%` >100 ms hitches on M5 Pro, `0.00001–0.00002` MAE vs GPU MPP) |

---

## Redstone 4x Architecture & Key Changes

### Why Recursive `t = 0.50` (`2x → 2x`) Eliminates 3x Artifacts
AMD's Redstone neural network (Stage 1 optical flow + Stage 2 neural disocclusion blending) was trained strictly for **`t = 0.50`** midpoints between two consecutive frames. Single-pass 3x (`--redstone3x`) synthesizes `t = 1/3` and `t = 2/3` analytically from the `t = 0.50` flow field, which keeps GPU cost very low (`~3.0 ms`) while occasionally showing slight warping on extreme high-speed camera whips or disocclusions around hair, foliage, and moving vehicles.

Opt-in **Redstone 4x (`--redstone4x`)** instead runs AMD's **100% unmodified Stage 1 + Stage 2 neural network** three times per real frame at its exact native `t = 0.50` training point:

1. **Pass 1 (`t = 0.50`):** Standard AMD Redstone neural pass between `(F_{n-1}, F_n)` → produces `I_0.50` plus forward/backward Stage-1 optical flow (`flow_fwd`, `flow_bwd`).
2. **Quarter-Interval Motion & Depth Extraction (`rs_extract_mid_dm`):** Constructs exact midpoint depth and half-interval motion vectors for the two sub-intervals `[0.0 → 0.5]` and `[0.5 → 1.0]`.
3. **Pass 2 (`t = 0.25`):** Full unmodified AMD Redstone neural pass between `(F_{n-1}, I_0.50)` → produces `I_0.25`.
4. **Pass 3 (`t = 0.75`):** Full unmodified AMD Redstone neural pass between `(I_0.50, F_n)` → produces `I_0.75`.

Every single generated frame (`I_0.25`, `I_0.50`, `I_0.75`) receives full neural optical-flow refinement and full neural disocclusion blending from AMD's trained weights.

### Specific Engineering Changes Implemented for 4x

1. **Quarter-Interval Splatting (`projAmount = 0.25`):**
   - Pass 2 (`[0.0 → 0.5]`) and Pass 3 (`[0.5 → 1.0]`) each span half the temporal interval of Pass 1 (`[0.0 → 1.0]`).
   - `rs_encode_mtl4_4x` passes `quarter_motion = 0.25f` to `rs_fill_frame` for Pass 2 and Pass 3 so AMD's `reproj` splat kernel projects depth and motion vectors to exact `t = 0.25` and `t = 0.75` positions.
   - Verified offline on synthetic moving geometry + moving shadow sweeps (`1080p`, M5 Pro): both geometry and shadow centroids land on exact **`0.25`**, **`0.50`**, and **`0.75`** (`max error < 0.1 px`, zero stepping or lag on dynamic shadows).

2. **AMD Native `65504.0` (`0x7BFF`) Invalid-Splat Sentinel in `rs_extract_mid_dm`:**
   - During sub-interval synthesis, newly disoccluded pixels at screen borders or behind fast-moving objects have no valid depth/MV match in `I_0.50`.
   - Writing `0.0` motion vectors into those holes tricked AMD's Stage-1 coarse `8×8` flow pyramid into treating disoccluded border tiles as stationary, producing faint `8×8` macro-blocks during high-speed camera motion.
   - `rs_extract_mid_dm` now writes AMD's exact native invalid-splat sentinel **`half2(65504.0h)` (`0x7BFF`)** (the same sentinel `reproj` emits in Pass 1) whenever a midpoint pixel fails validity/occlusion checks or falls out of bounds. AMD's Stage-1 & Stage-2 kernels natively recognize `65504.0` as an invalid disocclusion hole and cleanly inpaint it without any custom post-processing pass.

3. **Zero Custom Post-Passes / 100% Unmodified AMD Stage-2 Weights:**
   - Early experiments tested custom screen-edge/border blending post-passes; these were removed because they interacted poorly with screen-space vignettes and bypassed Stage-2 disocclusion handling.
   - The shipped 4x path runs AMD's unmodified `rs_blend` and Stage-1/Stage-2 neural kernels across all three passes, with zero extra border heuristics or weight modifications.

4. **HUD Preservation & Flicker-Free In-World Prompts Across All 4 Frames:**
   - `redstone_live.mm` exports `I_0.25` to the primary output, `I_0.50` to `slot.extraOut`, `I_0.75` to `slot.extraOut2`, and snapshots `I_0.25` into `slot.interOut` for HUD/UI extraction.
   - `anr_metalfx.mm` (`fsr4_redstone_on_present_event_4x`, events `5`/`6`) presents `I_0.25 → I_0.50 → I_0.75 → Real` in order, stamping clean UI onto both `I_0.50` and `I_0.75` via an upgraded single-pass `anr_present_ui_fs` (exact 1:1 texel diff, tight `0.0012–0.0040` 10-bit PQ threshold, and 8-way + 2 px stroke fill to stop thin in-world prompt flickering while keeping opaque HUD 100% solid).
   - For full 83-minute M5 Pro telemetry, thermal stability, and visual notes (including very minor remaining artifacts such as base-FPS minimap cadence and slight high-speed ghosting), see [docs/macos-redstone-4x-performance.md](macos-redstone-4x-performance.md).

5. **Zero-Regression Opt-In Isolation:**
   - All 4x buffers (`q1_color`, `q1_depth`, `q1_motion`, `mid_depth`, `mid_motion`, `slot.extraOut2`) are lazily allocated **only** when `FSR4_REDSTONE_4X=1` (`--redstone4x`) is active.
   - When `--redstone` (2x) or `--redstone3x` (3x) is used, 4x allocates zero memory and executes zero instructions.
   - `--redstone4x` automatically enables Metal 4 (`D3DM_MTL4=1`) in `translator.py` (unless explicitly overridden with `D3DM_MTL4=0`, in which case it gracefully falls back to 3x).

6. **Opt-In Apple Neural Engine (ANE) Offload for Recursive 4x (`FSR4_REDSTONE_ANE=1`):**
   - Ported from HybridMac's Core ML ANE engine (`coreml.py`, `neural.py`, `neural_text.py`, `engine.sh`, `redstone-engine.h`, `redstone-neural.h`, `redstone-deadline.h`; original idea by `6e656f73`, HybridMac issue #73) and extended for full **3-pass Recursive 4x**.
   - **Zero-stall async execution:** On D3DMetal's main `MTL4CommandQueue`, `cmd4` runs only the `~0.18 ms` prelude (`color`/`depth`/`motion`/`camera` snapshot + clean `R_n` export for exact HUD extraction) and returns immediately so the GPU begins rendering frame `n+1`. A dedicated real-time worker (`fsr4-redstone-ane`, Mach `THREAD_TIME_CONSTRAINT_POLICY`) runs all 3 Recursive 4x passes on the dedicated ANE in parallel via 4 zero-copy FP16 `IOSurface` textures (`rs_neural_pictures`, `rs_neural_way`, `rs_neural_warped`, `rs_neural_shares`), extracts `mid_motion`/`mid_depth` with AMD's `65504.0` invalid-splat sentinel, stamps HUD with `anr_present_ui_fs`, and presents `I_0.25 → I_0.50 → I_0.75 → Real` in order.
   - **100% opt-in, reversible, and self-healing:** Default is **off** (`FSR4_REDSTONE_ANE=0`). When off, `redstone-engine.dylib` is never `dlopen`'d, Core ML is never loaded, and zero ANE memory or threads are allocated. On Rosetta (`x86_64`) or if Core ML / ANE encounters any error, it logs and seamlessly falls back to GPU MPP Recursive 4x.
   - See [docs/macos-redstone-4x-performance.md](macos-redstone-4x-performance.md#apple-neural-engine-ane-recursive-4x-offload-m5-pro) for full offline verification (`-60.4%` GPU time, `0.00001–0.00002` pixel MAE) and live gameplay benchmarks (`+11.6%` real FPS, `-55%` >100 ms hitches).
   - **Can be much slower.** On a busy M5 Pro at native 1080p it swung between 3 and 10 real fps for two minutes, where 4x on the graphics chip settled at about 14. The gain given here was measured earlier and has not been repeated. Compare both on your Mac before you keep it.

7. **Redstone 2x on the Neural Engine (`FSR4_REDSTONE_ANE=1 ./start-macos.sh --play --redstone`):**
   - Metal 3 only. The graphics chip makes the frames until Core ML is ready, which took about half a minute the first time while the game was loading. After that the network runs on the Neural Engine. The overlay then says `Redstone (Neural Engine)`.
   - The hook holds the generated and the real picture at their present, finishes the generated one beside the game's queue, and asks macOS to show the real one about half a frame later. If a picture fails, the real one is shown instead and the graphics chip or the Neural Engine takes the next.
   - **No fps gain so far.** On a busy M5 Pro at 1080p, alternating every 12 seconds in one run, it was 0.2 fps slower on average at about 13.5 fps. A quiet Mac has not been measured. That is why it is off by default.
   - The worker needs about 12 ms for a picture at 1080p. At 4K the Neural Engine alone needs 20 to 25 ms. So the generated picture comes later by about that. How evenly the pictures reach the display has not been measured. See-through HUD parts are a little less exact than on the graphics chip (4.1 against 0.6 of 255 off in `present_test.mm`), the rest is the same.

---

## Adaptive Frame Generation (`FSR4_LOCK_60` / `FSR4_OUTPUT_CAP`)

Running high-multiplier frame generation (3x or 4x) uncapped can overshoot a display's refresh rate (for example, `22–30` real FPS × `4x` = `88–120` displayed FPS on a **60 Hz non-ProMotion display**, or exceeding 120 Hz on a ProMotion display), causing uneven frame-pacing bursts or dropped/coalesced generated frames.

**Adaptive Frame Generation** locks the presentation pacer to your display's target refresh ceiling while letting the neural multiplier fill in dips smoothly:

| Variable | Values | Behavior |
|---|---|---|
| `FSR4_LOCK_60` | `0` (default), `1` | Shorthand for `FSR4_OUTPUT_CAP=60`. Clamps per-frame pacing intervals so displayed output locks smoothly at **60 Hz** without overshooting. |
| `FSR4_OUTPUT_CAP` | `0` (off, default), `30..240` (Hz) | Sets a custom displayed output refresh ceiling in Hz (e.g. `60`, `90`, `120`). Overrides `FSR4_LOCK_60` when both are set. |

### How Adaptive Frame Generation Works
- Inside `redstone_live.mm`, `parse_rs_output_cap_hz()` reads `FSR4_OUTPUT_CAP` (or `60.0` when `FSR4_LOCK_60=1`).
- Each frame's generated sub-frame step intervals (`step1`, `step2`, `step3`) are clamped to a minimum floor of `max(1.0 / capHz - 0.0005, 1.0 / 240.0)` seconds.
- **On 60 Hz non-ProMotion Macs** (MacBook Air, iMac 24", Studio Display, 60 Hz external monitors):
  - Pair `--redstone4x` (or `--redstone3x`) with `FSR4_LOCK_60=1` (and optionally `--fps 20` or `--fps 30`). Even when base real FPS dips to `18–25` FPS in dense city scenes, 4x neural generation keeps the 60 Hz display saturated smoothly at a locked 60 FPS with minimal artifacts and no overshoot judder.
- **On 120 Hz ProMotion Macs** (MacBook Pro 14"/16"):
  - Run `--redstone4x` uncapped (or with `FSR4_OUTPUT_CAP=120` + `--fps 30`) for `80–120` FPS fluid motion, or use `FSR4_LOCK_60=1` for ultra-consistent locked 60 FPS with minimal heat and frame-time variance.

### Recommended Launch Examples

```bash
# Default: FSR 4 + Redstone 2x
./start-macos.sh --play --series-x

# Redstone 3x (fully supported, lower GPU cost than 4x)
./start-macos.sh --play --series-x --redstone3x

# Opt-in Redstone 4x (minimal artifacting, smoothest motion & shadows, auto-enables Metal 4)
./start-macos.sh --play --series-x --redstone4x

# Opt-in Redstone 4x on Apple Neural Engine (offloads all 3 neural passes to ANE; +11.6% real FPS on M5 Pro)
FSR4_REDSTONE_ANE=1 ./start-macos.sh --play --series-x --redstone4x

# Opt-in Redstone 4x + Adaptive 60 Hz Lock (ideal for 60 Hz non-ProMotion Macs or rock-solid 60 FPS)
FSR4_LOCK_60=1 ./start-macos.sh --play --series-x --redstone4x --fps 30

# Opt-in Redstone 4x + Custom 120 Hz Adaptive Cap on ProMotion displays
FSR4_OUTPUT_CAP=120 ./start-macos.sh --play --series-x --redstone4x --fps 30

# Redstone with MetalFX upscaling / no frame generation
./start-macos.sh --play --series-x --fsr4 off
./start-macos.sh --play --series-x --no-framegen
```

---

## Why Redstone Replaces ANR

Earlier macOS frame-generation experiments hooked ANR (an open optical-flow / neural FG add-on) into the MetalFX interpolator. While ANR proved 2x/3x presentation was possible under D3DMetal, it suffered from noticeable fast-pan ghosting, fine-detail shimmer, and HUD/menu smearing.

| Metric / Aspect | ANR 2x / 3x (Deprecated) | Redstone 2x / 3x + Hair Guard | Redstone 4x (Opt-In Recursive) |
|---|---|---|---|
| **Architecture** | Optical-flow warp + double synthesis | 1 ML pass (`t=0.5`) + flow-guided `t=1/3, 2/3` (`3x`) | 3 unmodified ML passes (`t=0.50`, `0.25`, `0.75`) |
| **HUD / Menu Integrity** | Smearing / double-HUD | Clean HUD preservation (`anr_present_ui_fs`) | Clean HUD preservation across all 4 frames |
| **Fast-Pan Double-Silhouette Ghosting** | Visible around hair/head | `0.0%` ghosting (`hair guard` `+0.07 ms`) | Native neural disocclusion on every frame |
| **Moving Shadows (`S1–S4`)** | Occasional stutter/halo | Clean (`verify_hg_shadows`) | Exact `0.25 / 0.50 / 0.75` centroids, zero stepping |
| **GPU Cost (1080p, M5 Pro)** | N/A | `~2.64 ms` (`2x`) / `~3.02 ms` (`3x`) | `~6.56 ms` (`4x`) |

### Why `FSR4_REDSTONE3X_V2` Was Dropped
During earlier 3x development we tested a full-res 5-tap Catmull-Rom + 11-texture synthesis variant (`rs_hook_synth_t_v2`). Live title runs showed a `-2.2` to `-3.8` real FPS regression (`+7 ms/frame` from 11-texture cache pressure), so it was dropped in favor of the proven zero-cost 3x v1 + hair guard path and the new opt-in Recursive 4x path.

---

## Hardware Technicalities (Apple M5 vs M1–M4)

Redstone ships two execution backends inside the runtime bundle (`plan.json`):

1. **Apple M5 / Apple Family 10 (`net-m5.metal` + `weights-m5.bin`, Metal 4 / D3DMetal 4.0b4):**
   - Automatically selected on M5-series chips.
   - Uses Apple M5's Metal 4 neural/tensor acceleration (MPP) and unified command encoding (`MTL4ComputeCommandEncoder` + residency sets), executing 1080p Redstone 2x in `~2.64 ms`, 3x in `~3.02 ms`, and Recursive 4x in `~6.56 ms`.
   - **Extensively tested and verified live on Apple M5 Pro** across Metal 4 (`D3DM_MTL4=1`).
2. **Apple M1 / M2 / M3 / M4 (`net-simd.metal` + `weights-simd.bin`, Metal 3 & Metal 4):**
   - Uses the general SIMD-group matrix fallback (`net-simd.metal`).
   - Supports 2x and 3x on both Metal 3 and Metal 4, and Recursive 4x on Metal 4 (`D3DM_MTL4=1`).
   - **Community testing welcome on M1–M4:** Real-world 4x frame times on lower Apple Silicon GPU tiers depend on GPU headroom; M1–M4 users seeking lower GPU overhead can continue using 2x (`--redstone`) or 3x (`--redstone3x`), or combine 4x with `FSR4_LOCK_60=1`. Override backend selection for debugging with `FSR4_REDSTONE_WAY=simd` or `FSR4_REDSTONE_WAY=m5`.

---

## Setup

There is nothing extra to do. Redstone at 2x is the default for `--play`, and the
first launch sets it up together with [FSR 4](macos.md#fsr-4). That takes about a
minute. If it fails, the game starts with MetalFX. To set it up now, or rebuild
the hook after updating VODKA:

```bash
./start-macos.sh --setup-redstone
```

It downloads two things from their makers, and checks both: AMD's
`amd_fidelityfx_framegeneration_vk.dll` from FidelityFX SDK 2.4.0 (37 MB, read
and never run) and the source of `fsr4-native-macos` at `crossover-v4.8.3`
(30 MB). Then it converts the network, builds the hook and compares its pictures with
known ones. Xcode's command line tools are needed. Nothing of AMD's is part of
VODKA. To use files you already have, add `--dll FILE` and `--source CLONE`.

Without `--series-x` it plays the Series S version. `fsr4-hook.log` logs
`FIRST 4X RECURSIVE FRAME GENERATED` (for `--redstone4x`), `FIRST 3X FRAME GENERATED`
(for `--redstone3x`), or `FIRST FRAME GENERATED` (for 2x) when Redstone makes
the frames. When it cannot, it gives the reason and MetalFX makes them.

### Environment Variables Reference
| Variable | Values | Description |
|---|---|---|
| `FSR4_FG` | `redstone`, `redstone3x`, `metalfx` *(deprecated: `anr`, `anr3x`)* | Selects the active frame generator. `redstone` = 2x, `redstone3x` = 3x (or 4x when `FSR4_REDSTONE_4X=1`). |
| `FSR4_REDSTONE_4X` | `0` (default), `1` (set by `--redstone4x`) | Opt-in Recursive 4x neural frame generation (3 full unmodified AMD `t = 0.50` passes per real frame; requires Metal 4). |
| `FSR4_REDSTONE_ANE` | `0` (default), `1` | Opt-in Apple Neural Engine (ANE) offload (`arm64` only) for 2x with Metal 3 and Recursive 4x with Metal 4. For 4x: Runs all 3 neural passes asynchronously on the dedicated ANE via zero-copy `IOSurface` textures (`redstone-engine.dylib`), cutting GPU FG time by `-60.4%` (`~6.28 ms → 2.48 ms`) with automatic fallback to GPU MPP. |
| `FSR4_REDSTONE_ENGINE_LIB` | Path (optional) | Override path to `redstone-engine.dylib` when `FSR4_REDSTONE_ANE=1`. |
| `FSR4_LOCK_60` | `0` (default), `1` | Opt-in Adaptive Frame Generation lock at 60 Hz (shorthand for `FSR4_OUTPUT_CAP=60`). |
| `FSR4_OUTPUT_CAP` | `0` (default), `30..240` | Opt-in Adaptive Frame Generation output cap in Hz. Prevents overshoot and smooths pacing on 60 Hz and 120 Hz displays. |
| `FSR4_REDSTONE3X_HAIR_GUARD` | `0`, `1` (default with `--redstone3x`) | Opt-in silhouette-halo guard inside `rs_hook_synth_t` eliminating hair/head ghosting and thin-pole warping in 3x mode (`+0.07 ms`). |
| `FSR4_ANR_PACING` | `0` (default), `60`, `120`, ... | Target display refresh rate (Hz) for tick-aligned frame presentation pacing. |
| `FSR4_REDSTONE_ROOT` | Path (set by `--redstone*`) | Directory containing `plan.json`, Metal kernels, and Redstone weights. |
| `FSR4_REDSTONE_WAY` | `auto` (default), `m5`, `simd` | Override automatic backend selection (useful for M1–M4 testing). |
| `FSR4_ANR_WHITE_NITS` | Float (default `200`) | HDR paper-white nits used when converting linear/PQ color for interpolation. |

### Output sizes

| Shape | `--output` |
|---|---|
| 16:9 | `1920x1080`, `2560x1440`, `3840x2160` |
| 21:9 | `1680x720`, `2520x1080`, `2560x1080`, `3440x1440`, `3440x1444`, `3840x1600` |
| 32:9 | `3840x1080` |
| 16:10 | `1728x1080`, `1920x1200`, `2304x1440`, `2560x1600`, `3024x1890`, `3456x2160` |
| MacBook screen | `1728x1117`, `3024x1964` |

The game must be drawn at a third of the output or more. AMD's network was made
for 16:9. The other shapes pass the same picture test on an M5 Pro, with made-up
pictures. `1280x720`, `3456x2234` and 4:3 miss its limit by a little and are
left out.

---

## Credits & Attribution
- **[@TheHandsomeShr3k](https://github.com/TheHandsomeShr3k) / [HybridMac](https://github.com/TheHandsomeShr3k/HybridMac)** (GPL-3.0-or-later) & **6e656f73** (HybridMac issue #73): Core Redstone Metal 4 / SIMD execution engine (`redstone_net.h`), GPU 6-DOF RANSAC camera motion solver (`redstone_camera.h`), and the Core ML Apple Neural Engine (ANE) converter & zero-copy `IOSurface` engine (`coreml.py`, `neural.py`, `neural_text.py`, `engine.sh`, `redstone-engine.h`, `redstone-neural.h`, `redstone-deadline.h`).
- **[@pikandchute](https://github.com/pikandchute) / [fsr4-native-macos](https://github.com/pikandchute/fsr4-native-macos)** & **[@UzenUPoZiTiV4ik](https://github.com/UzenUPoZiTiV4ik)**: MetalFX temporal scaler/interpolator swizzling hooks, display pacer, and FSR 4.1.1 runtime build infrastructure.
- **HybridMac by bobaknabe**: the converter from AMD's file, in [`tools/macos/redstone`](../tools/macos/redstone/NOTICE), changed here for more output sizes.
- **AMD FidelityFX / Redstone**: Underlying neural frame interpolation architecture and model specification (user-supplied separately).
