# macOS Opt-In Performance & Visual-Fix Pack

This guide documents the opt-in shader, ray-tracing, and graphics-fix switches ported from the community ecosystem to `vodka-macos`, along with setup steps, verified bug fixes, and **experiments that were tested and intentionally dropped** so future contributors do not repeat known traps.

All switches are **100% opt-in and OFF by default** (zero behavior or shader-cache change unless explicitly enabled).

---

## 1. Performance Optimizations (Shader, RT & Compiler)

| Switch | Source / Credit | What It Does | Cache Impact |
|---|---|---|---|
| `LARP_HALVES_LOCAL_FOR=known` | `TheHandsomeShr3k/HybridMac` / WinMac (`98853f5`) | Lowers 27 M5-verified Wave64 compute shaders to local Wave32 execution on Apple Silicon. | Re-translates only those 27 shaders |
| `LARP_LDS_WAITS=1` | `TheHandsomeShr3k/HybridMac` / WinMac (`2a6c75c`) | Elides redundant LDS barriers around commutative no-return atomics when no UAV writes depend on the barrier. | Shader-keyed (warms once) |
| `LARP_GUARDED_SELECTS=1` | `larp-shader` (`opt/guards.rs`, `opt/meet.rs`) | Simplifies guarded select chains in translated DXIL bitcode. | Shader-keyed (warms once) |
| `LARP_RAY_BIN_OPT=1` | `Nerr/larp-nerr` (`a93be125`) | Pass 30 ray-bin optimization reducing ALU/control-flow overhead in ray-query shaders. | Shader-keyed (warms once) |
| `LARP_MACOS_AGX_FAST_VALU=1` | `sahib453/WinMac` PR #577 | Apple AGX-friendly DAZ/FTZ float lowering and static exponent-interval tracking. | Shader-keyed (warms once) |
| `LARP_MACOS_DEAD_BARRIERS=1` | `sahib453/WinMac` | Elides dead split-wave LDS exchange barriers via dedicated slot arrays. | Shader-keyed (warms once) |
| `LARP_TWIN_STRIPS=1`, `LARP_CLAMP_HOIST=1`, `LARP_JOIN_EDGES=1` | `larp-shader` (`bitcode/opt.rs`) | Opt-in bitcode cleanup passes (clamp hoisting, strip merging, CFG edge joining). | Shader-keyed (warms once) |
| `LARP_TEMPO_RT=1` | `sethwololo/tempo` (GPL-3.0) | Enables the Tempo RT shader rule pack: reflection denoiser variance fix (`FEW_RAYS`), corner/light history stabilization, glass hit cells, irradiance cache cells, and young-light rules. Individual sub-switches (`LARP_RT_LIGHT_HISTORY`, `LARP_RT_HIT_LIGHT`, `LARP_RT_REFLECTION_HISTORY`, `LARP_RT_CACHE_CELLS`, `LARP_RT_YOUNG_LIGHT`) can override any piece back to `title`. | Re-translates only matched RT shaders |
| `LARP_TEMPO_PACK=1` | `sethwololo/tempo` (GPL-3.0) | Shadow-atlas packing shader rule + sparse descriptor-table bitmask walk (`WALK_PLAN`) in `draw.rs`. | Re-translates only matched shadow shaders |
| `LARP_TEQUILA_SHADERS=1` | Community Tequila shader-replace pack | Points `--play` to `target/shader-replace-tequila` if built/installed locally (falls back safely if absent). | Uses separate replacement folder |

---

## 2. Visual Glitches & Rendering Bugs Fixed (Opt-In)

| Switch | Bug / Glitch Fixed | Source / Credit |
|---|---|---|
| `LARP_CONSERVATIVE_GRID=hybrid` + `LARP_CONSERVATIVE_GRID_LAYERS=8` | **Dark/flickering lamp cells at night on Apple Silicon:** The title sorts local lights into 32-pixel screen cells assuming hardware conservative rasterization. Apple GPUs only shade cells whose center is covered, leaving adjacent cells dark as the camera moves. `hybrid` inflates light-grid VS bounds (`light_vs.rs`) and spreads layered tiles cleanly across TBDR cores. | `TheHandsomeShr3k/HybridMac` / WinMac (PR #643) |
| `LARP_WIRE_FIX=1` *(or `3`)* | **Missing/dashed overhead power lines & thin rails:** Repeats opaque conservative-raster wire draws at sub-pixel diagonal offsets (`1` = 4 taps, `3` = 3x3 grid) so thin wires do not disappear between pixel centers on Metal. | `TheHandsomeShr3k/HybridMac` / WinMac |
| `LARP_WATER_REFLECT_FIX=1` | **Disappearing water reflections on Apple M5 / Family 10 under Ultra / Full Reflections:** Keeps the 3rd reflection quality-table switch (water) at the title's intended half-grid while opaque and glass surfaces stay on the full grid. | WinMac (`0fce871` / `812f4a9`) |
| `LARP_FIDELITY_RT=1` | **Horizon sunlit water black squares, sparse glass reflections, and noisy/trailing interior GI:** Guards idle LDS reads / WaveWide flow on transmission-volumetric water shaders (`20f067fa`), keeps 1..4-block tiles on the trace grid in `TemporalResolve1_Alpha` (`bbc8af0e`, adapted from `soranerai` VODKA #2259), and optionally loads the bindless temporal GI replacement (`experimental/fidelity-rt/34fb51b8a0312e82.compute.dxil`) when installed. | `808squigg/Fidelity` & `soranerai` |
| `LARP_LIGHT_LIMITS=1` | **Indirect-light NaN / blown-out temporal accumulation:** Enforces strict console float limits on ~15 temporal indirect-light accumulation shaders without penalizing all other shaders. | `TheHandsomeShr3k/HybridMac` / WinMac |
| `LARP_DEPTH16_BIAS=1` | **Shadow acne on 16-bit depth maps promoted to `D24_UNORM_S8_UINT`:** Scales depth bias cleanly for promoted 16-bit shadow targets on Metal. | Community macOS depth-bias fix |
| `LARP_HIT_RECORD_ENDS` *(default on; `0` disables)* | **Out-of-bounds ray-hit scene record reads:** Marks 64-byte ray-hit record views with explicit ends so past-the-end reads return console zeros. | LarpCity `#1150` (`gamingwithhomie`, idea: `ZakME (clubsandwich)`) |
| `LARP_FULL_SUN_SHADOWS=1` | **Checkerboard sun-shadow shimmer:** Substitutes the title's full-resolution per-pixel sun-shadow twin pipelines for half-rate checkerboard shadow dispatches. | `sahib453/WinMac` (`308c9bd`) / `sethwololo/tempo` |
| `LARP_TEMPO_REFLECT_RAYS=1` | **Sparse glass & grazing-angle reflections:** Lifts the 0.2 glass ray ceiling and grazing-angle skipping so glass and grazing surfaces trace 1 ray per 4 render pixels instead of 1 per 16. | `sethwololo/tempo` (`rtrays.rs`) |
| `LARP_SHARPER_TEXTURES=1`, `LARP_SUN_SHADOW_DISTANCE=2.0`, `LARP_SUN_SHADOW_SHARPNESS=4.0` | **Soft distant textures & low-range sun shadows:** Raises mip streaming scale (1.5x, disables fast-driving holdback), extends sun-shadow reach, and sharpens sun-shadow filtering at zero shader-cache cost. | Community retail image tweaks (Anachronic / CNF) |

---

## 3. Dropped Experiments (Documented for Future Reference)

These experiments were implemented, tested live on Apple M5 Pro, and **intentionally excluded** from this PR:

| Experiment | Why It Was Dropped | Measured Evidence |
|---|---|---|
| **`LARP_MACOS_TLAS_REFIT`** *(in-place trailing-null TLAS refit)* | **Causes bridge/overhead water reflections to flicker off to sky during camera pans.** In-place `PERFORM_UPDATE` assumes stable slot-to-BLAS mapping; as the camera pans and the title streams/reorders TLAS instance slots, Metal retains stale/degenerate bounding boxes for shifted large structures until the next full TLAS rebuild. | Dock/water (`4.5k–6.5k` draws): `24.75` real FPS (`=8`) vs **`24.73` real FPS (`=0`)** — only `0.02 FPS` difference. Heavy city (`6.5k–8.5k` draws): `23.36` vs `22.77` (`~0.6 FPS`), while min FPS actually **improved** with refit off (`5.59` -> `12.46`). |
| **`LARP_FAST_SIMULATION`** *(PengVIn distant simulation throttling)* | **Visible physics regressions on NPC vehicles.** Throttling distant/off-screen simulation causes NPC wheels to stop spinning and suspension physics to look broken. | Confirmed visually in live street/highway tests. |
| **`LARP_CHARGRAPH_FUSE`** *(character-graph shader fusion)* | **Startup hang instability** under D3DMetal / CrossArch before world load. | Disabled (`=0`) across all stable runs. |
| **`FSR4_REDSTONE3X_V2`** *(5-tap Catmull-Rom 11-texture 3x synthesis)* | **Severe GPU regression** from 11-texture cache pressure in real open-world scenes. | `-2.2` to `-3.8` real FPS (`+7 ms/frame`) vs v1 + `FSR4_REDSTONE3X_HAIR_GUARD=1`. |

---

## 4. Performance Context (PS5 Pro vs Series X / Series S & Mac Hardware)

All live tests were captured on an **Apple M5 Pro** (macOS, D3DMetal 4.0b4 / Metal 4) running heavy **PS5 Pro preset settings** (`1280x720 -> 1920x1080`, Ultra reflections, Ultra BVH, High GI/shadows/water, 30 FPS cap, with `LARP_MACOS_TLAS_REFIT=0`):
- **176 s open-world play (with Redstone 3x + Anti-Lag):** `21.69` avg real FPS (**~65.1 displayed**), min `15.66`, max `30.08`, **`0` hitches `>250 ms`**
- **Open / water (`4k–6k` draws):** `25.48` real FPS (**~76.4 displayed**)
- **Mid city (`6k–8k` draws):** `21.72` real FPS (**~65.2 displayed**)
- **Dense city (`8k–11k` draws):** `19.54` real FPS (**~58.6 displayed**)

Because PS5 Pro settings are considerably heavier than **Xbox Series X** and **Xbox Series S** presets, **Series X and Series S presets will run noticeably faster** with higher headroom. Exact FPS gains depend on Mac chip tier (M1/M2/M3/M4/M5), GPU core count, and unified memory capacity; M1–M4 users should test shader flags incrementally and allow the shader cache to warm on the first launch after changing shader-keyed flags.

---

## 5. Setup & Usage

1. **Rebuild the host binary** (`vodka.exe`, e.g. `./start-macos.sh --setup-crossarch`) so the new opt-in switches are compiled in.
2. **Warm the shader cache once** after enabling shader-keyed flags (`LARP_HALVES_LOCAL_FOR`, `LARP_LDS_WAITS`, `LARP_GUARDED_SELECTS`, `LARP_RAY_BIN_OPT`, `LARP_TEMPO_RT`, `LARP_TEMPO_PACK`, `LARP_FIDELITY_RT`, `LARP_LIGHT_LIMITS`, `LARP_MACOS_AGX_FAST_VALU`, `LARP_MACOS_DEAD_BARRIERS`). Only shaders touched by each flag are re-translated; subsequent launches hit the warm cache immediately.
3. **Launch with your chosen opt-in flags:**

```bash
LARP_HALVES_LOCAL_FOR=known \
LARP_LDS_WAITS=1 \
LARP_GUARDED_SELECTS=1 \
LARP_RAY_BIN_OPT=1 \
LARP_MACOS_AGX_FAST_VALU=1 \
LARP_MACOS_DEAD_BARRIERS=1 \
LARP_TWIN_STRIPS=1 \
LARP_CLAMP_HOIST=1 \
LARP_JOIN_EDGES=1 \
LARP_TEMPO_RT=1 \
LARP_TEMPO_PACK=1 \
LARP_FULL_SUN_SHADOWS=1 \
LARP_CONSERVATIVE_GRID=hybrid \
LARP_CONSERVATIVE_GRID_LAYERS=8 \
LARP_WIRE_FIX=1 \
LARP_SHARPER_TEXTURES=1 \
LARP_SUN_SHADOW_DISTANCE=2.0 \
LARP_SUN_SHADOW_SHARPNESS=4.0 \
./start-macos.sh --play --selective --series-x --output 1080p --render-scale 0.6667 --fps 30 --vsync --framegen
```

*(Optional additional visual fixes if needed on your chip/preset: add `LARP_WATER_REFLECT_FIX=1`, `LARP_FIDELITY_RT=1`, `LARP_LIGHT_LIMITS=1`, `LARP_DEPTH16_BIAS=1`, or `LARP_TEMPO_REFLECT_RAYS=1`. If you also install a local Tequila shader-replace pack under `target/shader-replace-tequila`, set `LARP_TEQUILA_SHADERS=1`.)*

---

## 6. Credits & Attribution (GPL-3.0-or-later)
- **[@TheHandsomeShr3k](https://github.com/TheHandsomeShr3k) / [HybridMac](https://github.com/TheHandsomeShr3k/HybridMac)** & **sahib453 / WinMac**: `LARP_HALVES_LOCAL_FOR=known`, `LARP_LDS_WAITS`, `LARP_MACOS_AGX_FAST_VALU`, `LARP_MACOS_DEAD_BARRIERS`, `LARP_FULL_SUN_SHADOWS`, `LARP_CONSERVATIVE_GRID` / `LARP_CONSERVATIVE_GRID_LAYERS`, `LARP_WIRE_FIX`, `LARP_WATER_REFLECT_FIX`, `LARP_LIGHT_LIMITS`.
- **sethwololo / Tempo**: `LARP_TEMPO_RT`, `LARP_TEMPO_PACK`, `LARP_TEMPO_REFLECT_RAYS`.
- **808squigg / Fidelity** & **soranerai** (VODKA #2259): `LARP_FIDELITY_RT` water transmission-volumetrics, sparse glass reflection, and temporal GI stabilization rules.
- **Nerr / larp-nerr** (`a93be125`): `LARP_RAY_BIN_OPT`.
- **gamingwithhomie** & **ZakME (clubsandwich)** (LarpCity `#1150`): `LARP_HIT_RECORD_ENDS`.
- **VODKA / LarpCity / Anachronic / CNF contributors**: `LARP_SHARPER_TEXTURES`, `LARP_SUN_SHADOW_DISTANCE`, `LARP_SUN_SHADOW_SHARPNESS`, `LARP_DEPTH16_BIAS`.
