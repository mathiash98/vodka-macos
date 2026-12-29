# AMD Redstone 2x / 3x Neural Frame Generation on macOS (Replaces ANR)

> **Deprecation Notice (ANR):** This integration supersedes PR #60 (`docs/macos-anr-framegen.md`) and **deprecates ANR 2x/3x** in favor of **AMD Redstone 2x / 3x** neural frame generation with the opt-in silhouette hair guard (`FSR4_REDSTONE3X_HAIR_GUARD=1`) and display-tick pacing (`FSR4_ANR_PACING=120`).

---

## Why Redstone 2x / 3x Replaces ANR

Earlier macOS frame-generation experiments hooked ANR (an open optical-flow / neural FG add-on) into the MetalFX interpolator. While ANR proved 2x/3x presentation was possible under D3DMetal, it suffered from noticeable fast-pan ghosting, fine-detail shimmer, and HUD/menu smearing.

**AMD Redstone** (ported via the Metal 4 / SIMD execution engine from `TheHandsomeShr3k/HybridMac` and extended here with single-pass 3x synthesis, HUD-preserving 3x presentation, and a silhouette-halo guard) is strictly superior:

| Metric / Aspect | ANR 2x / 3x (Deprecated) | Redstone 2x / 3x + Hair Guard (This PR) |
|---|---|---|
| **3x Architecture** | Optical-flow warp + double synthesis | Single Redstone ML pass (`t=1/2`) + GPU flow-guided `t=1/3` & `t=2/3` synthesis (`rs_hook_synth_t`) |
| **HUD / Menu Integrity** | Smearing / double-HUD without heavy workarounds | Clean HUD preservation (`anr_present_ui_fs` + inter-frame UI snapshot) |
| **Fast-Pan Double-Silhouette Ghosting** | Visible around character hair/head | **`0.0%` ghosting** (`double-silhouette GPU test`: `50.0%` -> `0.0%`) |
| **Thin Pole / Background Bend Near Hair** | Visible warping (`~0.6–1.3 px+`) | **`0.02 px` / `0.24 px`** (`verify_pole_ab` at 144 px/frame vs `0.61 px` / `1.28 px` unguarded) |
| **Moving Shadows (`S1–S4`)** | Occasional stutter/halo | **Bit-for-bit identical** to unguarded Redstone (`verify_hg_shadows`) |
| **Hair Guard GPU Cost (1080p, M5 Pro)** | N/A | **`+0.07 ms`** (`3.02 ms` vs `2.94 ms` — 0 FPS cost) |
| **Live Open-World Stability (PS5 Pro preset)** | Hitches / visual instability | **`0` hitches `>250 ms`** across 176 s run; **`21.69` real FPS -> `~65.1` disp** (`25.48` real / `~76.4` disp in `4k–6k` draw scenes) |

### Why `FSR4_REDSTONE3X_V2` Was Explicitly Dropped
During development we also tested a full-res 5-tap Catmull-Rom + 11-texture synthesis variant (`rs_hook_synth_t_v2`). Although offline shadow bugs were resolved, live title runs showed a **`-2.2` to `-3.8` real FPS regression** (`+7 ms/frame` from 11-texture cache pressure). It has been removed from this patch so only the proven, zero-cost v1 + `FSR4_REDSTONE3X_HAIR_GUARD=1` path is shipped.

---

## Hardware Technicalities (Apple M5 vs M1–M4)

Redstone ships two execution backends inside the runtime bundle (`plan.json`):

1. **Apple M5 / Apple Family 10 (`net-m5.metal` + `weights-m5.bin`, Metal 4 / D3DMetal 4.0b4):**
   - Automatically selected on M5-series chips.
   - Uses Apple M5's Metal 4 neural/tensor acceleration (MPP) and unified command encoding (`MTL4ComputeCommandEncoder` + residency sets), executing the full 1080p Redstone pass + 3x synthesis + hair guard in **`~3.0 ms`**.
   - **Extensively tested and verified live on Apple M5 Pro** across Metal 4 (`D3DM_MTL4=1`).
2. **Apple M1 / M2 / M3 / M4 (`net-simd.metal` + `weights-simd.bin`, Metal 3 & Metal 4):**
   - Uses the general SIMD-group matrix fallback (`net-simd.metal`) and Metal 3 (`MTLComputeCommandEncoder`) or Metal 4 path.
   - Passes offline `verify_redstone3x` tests on both Metal 3 and Metal 4 with `0` NaNs and `0.0%` disocclusion errors.
   - **Needs community testing on M1–M4 hardware:** Real-world frame times, memory pressure, and optimal `FSR4_ANR_PACING` values on lower Apple Silicon tiers have not yet been benchmarked live. You can force a specific backend for debugging with `FSR4_REDSTONE_WAY=simd` or `FSR4_REDSTONE_WAY=m5`.

### Performance Context (PS5 Pro vs Series X / Series S)
All live gameplay measurements below were captured on an **Apple M5 Pro** using heavy **PS5 Pro preset settings** (`1280x720 -> 1920x1080`, Ultra reflections, Ultra BVH, High GI/shadows/water, 30 FPS cap, `LARP_ANTI_LAG=1`, `LARP_MACOS_TLAS_REFIT=0`):
- **Overall (176 s):** `21.69` real FPS (**~65.1 displayed**), min `15.66`, max `30.08`, **`0` hitches `>250 ms`**
- **Open / water scenes (`4k–6k` draws):** `25.48` real FPS (**~76.4 displayed**)
- **Mid city (`6k–8k` draws):** `21.72` real FPS (**~65.2 displayed**)
- **Dense city (`8k–11k` draws):** `19.54` real FPS (**~58.6 displayed**)

Because PS5 Pro settings are significantly heavier than **Xbox Series X** and **Xbox Series S** presets, Series X and Series S runs will achieve higher base FPS and smoother frame pacing (exact gains depend on your Mac's GPU tier and RAM).

---

## Setup

There is nothing to do. Redstone at 2x is the default for `--play`, and the
first launch sets it up together with [FSR 4](macos.md#fsr-4). That takes about a
minute. If it fails, the game starts with MetalFX. To set it up now, or again:

```bash
./start-macos.sh --setup-redstone
```

It downloads two things from their makers, and checks both: AMD's
`amd_fidelityfx_framegeneration_vk.dll` from FidelityFX SDK 2.4.0 (37 MB, read
and never run) and the source of `fsr4-native-macos` at `crossover-v4.8.3`
(30 MB). Then it converts the network, builds the hook and compares its pictures with
known ones. Xcode's command line tools are needed. Nothing of AMD's is part of
VODKA. To use files you already have, add `--dll FILE` and `--source CLONE`.

Then play:

```bash
./start-macos.sh --play --series-x                 # FSR 4 and Redstone 2x
./start-macos.sh --play --series-x --redstone3x    # 3x
./start-macos.sh --play --series-x --fsr4 off      # Redstone with MetalFX upscaling
./start-macos.sh --play --series-x --no-framegen   # no generated frames
```

Without
`--series-x` it plays the Series S version. `fsr4-hook.log` says
`FIRST FRAME GENERATED` when Redstone makes the frames. When it cannot, it gives
the reason and MetalFX makes them.

The 3x numbers above were measured with Metal 4 (`D3DM_MTL4=1`),
`FSR4_ANR_PACING=120`, `--fps 30` and `--vsync`. Metal 3 is VODKA's default.

### Environment Variables Reference
| Variable | Values | Description |
|---|---|---|
| `FSR4_FG` | `redstone`, `redstone3x`, `metalfx` *(deprecated: `anr`, `anr3x`)* | Selects the active frame generator. `redstone` = 2x, `redstone3x` = 3x. |
| `FSR4_REDSTONE3X_HAIR_GUARD` | `0`, `1` (default with `--redstone3x`) | Opt-in silhouette-halo guard inside `rs_hook_synth_t` eliminating hair/head ghosting and thin-pole warping during fast camera pans (`+0.07 ms`). |
| `FSR4_ANR_PACING` | `0` (default), `60`, `120`, ... | Target display refresh rate (Hz) for tick-aligned 3x frame presentation pacing (`120` recommended on ProMotion displays with `--fps 30`). |
| `FSR4_REDSTONE_ROOT` | Path (set by `--redstone`) | Directory containing `plan.json`, Metal kernels, and Redstone weights. |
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
- **[@TheHandsomeShr3k](https://github.com/TheHandsomeShr3k) / [HybridMac](https://github.com/TheHandsomeShr3k/HybridMac)** (GPL-3.0-or-later): Core Redstone Metal 4 / SIMD execution engine (`redstone_net.h`) and GPU 6-DOF RANSAC camera motion solver (`redstone_camera.h`).
- **[@pikandchute](https://github.com/pikandchute) / [fsr4-native-macos](https://github.com/pikandchute/fsr4-native-macos)** & **[@UzenUPoZiTiV4ik](https://github.com/UzenUPoZiTiV4ik)**: MetalFX temporal scaler/interpolator swizzling hooks, display pacer, and FSR 4.1.1 runtime build infrastructure.
- **HybridMac by bobaknabe**: the converter from AMD's file, in [`tools/macos/redstone`](../tools/macos/redstone/NOTICE), changed here for more output sizes.
- **AMD FidelityFX / Redstone**: Underlying neural frame interpolation architecture and model specification (user-supplied separately).
