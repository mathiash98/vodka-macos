# AMD Redstone 4x Long-Run Performance & Visual Report (83.1 min, Apple M5 Pro)

This follow-up report documents an **83.1-minute continuous live gameplay run** of opt-in **AMD Redstone Recursive 4x** (`--redstone4x` / `FSR4_REDSTONE_4X=1`) on macOS Metal 4, along with the **in-world UI prompt flicker fix** (`anr_present_ui_fs`) added in this PR.

---

## Test Configuration

| Setting | Value |
|---|---|
| **Hardware / Power Mode** | Apple M5 Pro — **Automatic power mode** (default fans, not High Power Mode) |
| **Graphics Stack** | CrossArch + ARM64EC release host, Metal 4 (`D3DM_MTL4=1`), HDR10 (Darner `600 nits` peak / `200 nits` paper white) |
| **Upscaler** | FSR 4.1.1 Full Reduced Grid (`1280×720 → 1920×1080`, INT8-MPP `lossy2`, `73,010` consecutive frames) |
| **Frame Generation** | Opt-in **AMD Redstone Recursive 4x** (`way=m5`, 3 unmodified `t = 0.50` neural passes, `camShare=100%`) |
| **Display Path** | Retina Display Toggle (`1920×1080 → Retina 2920×1632`, `filter=catmull`, `presentAtTime=1`, `xdrCap=0`) |
| **In-Game Preset** | Heavy PS5 Pro-class settings (hardware RT, 30 real FPS cap, `LARP_ANTI_LAG=1`) |
| **Session Length** | **83.1 minutes** (`4,989 s` total; `66.2 min` / `3,973 s` active in-world with `>= 1,000` draws/frame) |

---

## Overall In-World Performance (`66.2 min` / `3,973 s`)

| Metric | Measured Result |
|---|---|
| **Real FPS (Average / Median)** | **`20.62` avg** / **`19.92` median** (cap `30.0`) |
| **Displayed FPS at 4x (Average / Median)** | **`~82.5` avg** / **`~79.7` median** |
| **Real FPS Tail (`p10` / `p5` / `1% low`)** | `15.98` / `15.10` / `13.83` (`~55–64` displayed at 4x) |
| **Average Draws / Frame** | `5,024` avg (`4,925` median, `9,451` p95, `12,779` max) |
| **CPU / Queue Overhead** | Prep `4.36 ms` avg, thin wait `2.44 ms`, graphics-wait-compute `2.65 ms`, FG encode/wait `1.10 ms` avg (`0.64 ms` median) |
| **Redstone Fallbacks / Crashes** | **`0`** fallbacks, **`0`** crashes across `73,010` frames |
| **In-World Frame Spikes (`66.2 min`)** | **`0` over 1 s**, **`1` over 500 ms**, **`5` over 250 ms**, `178` over 100 ms |

> Every `>250 ms` in-world spike (`520 ms`, `319 ms`, `312 ms`, `306 ms`) was a one-time lazy `graphics_depth` pipeline compile (only `19` PSO stalls across the entire 83-minute session, now cached for subsequent runs).

---

## Breakdown by Scene Density

| Scene Complexity (Draws / Frame) | Share of In-World Time | Real FPS Avg | Displayed 4x FPS | `p10` Real FPS | `>250 ms` Spikes |
|---|---|---|---|---|---|
| **1k–4k** (interiors / light scenes) | 37.0% (`24.5 min`) | `24.12` | **`~96.5`** | `19.41` | 4 |
| **4k–6k** (open road / water) | 27.2% (`18.0 min`) | `20.00` | **`~80.0`** | `17.51` | 0 |
| **6k–8k** (mid city) | 22.4% (`14.8 min`) | `17.91` | **`~71.6`** | `15.50` | 1 |
| **8k–10k** (dense city) | 10.6% (`7.0 min`) | `16.88` | **`~67.5`** | `14.32` | 0 |
| **10k+** (heavy downtown, up to `12.8k`) | 2.9% (`1.9 min`) | `16.35` | **`~65.4`** | `14.26` | 0 |

---

## Sustained Thermal & Memory Stability (83 Minutes, Automatic Power Mode)

Comparing identical scene complexity (**`5,000–7,000` draws/frame**) across early, mid, and late portions of the 83-minute run shows minimal thermal drift and zero memory-leak degradation:

| Window | In-World Samples (`5k–7k` draws) | Real FPS Avg | Real FPS Median | Displayed 4x FPS |
|---|---|---|---|---|
| **0–25 min** (Early) | `182 s` | `19.86` | `19.68` | `~79.4` |
| **25–55 min** (Mid) | `415 s` | `19.14` | `19.00` | `~76.6` |
| **55–83 min** (Late) | `268 s` | `18.44` | `18.31` | `~73.8` |

Even in **Automatic power mode**, sustained real FPS drifted by only **~7% (`~1.4` real FPS)** after more than an hour of continuous RT + Recursive 4x load, with zero `>250 ms` hitches in dense `8k–12.8k` draw scenes.

---

## Visual Quality, HUD Flicker Fix & Minor Remaining Artifacts

### Fixed in This PR: In-World UI Prompt Flicker & Translucent HUD Backing Stutter
During long-run testing, panning across bright sky or asphalt occasionally caused thin 1–2 px in-world prompts to flicker and froze the `t = 0.25` 3D background inside semi-transparent dark HUD backings across `I_0.50` / `I_0.75`.

**Root cause & single-pass fix (`src/anr/anr_helpers.metal` — `anr_present_ui_fs`):**
1. **Exact 1:1 texel diff + tight 10-bit PQ threshold (`0.0012–0.0040`):** The previous `0.004–0.014` linear-sampled threshold corresponded to up to ~15% luminance in 10-bit HDR10 PQ, dropping subtle prompt strokes whenever they crossed matching backgrounds. Switching to exact `tex.read(gid)` (when dimensions match 1:1) with a `0.0012–0.0040` threshold eliminates coincidence dropouts.
2. **8-way + 2 px stroke interior fill:** Extends opposite-neighbor interior fill to diagonals and 2-texel spans so thin in-world icons and letters stay solid while keeping a `0 px` outer halo.
3. **Dark translucent backing alpha recovery:** Where HUD uniformly darkens the background (`d = (1 - a) * i`), recovers exact transmission `(1 - a)` and applies `e * (1 - a)` onto `I_0.50` / `I_0.75` so the 3D scene moves smoothly at 80+ FPS behind translucent prompt pills and compass bars.
4. **Zero extra overhead:** Fused directly into the existing `anr_present_ui_fs` pass (`0` extra textures, `0` extra VRAM, `0` extra GPU passes).

### Very Minor Remaining Artifacts
Overall image quality is remarkably clean and stable; the only remaining visual artifacts observed across 83 minutes are **very minor**:
- **Minimap / top compass update rate:** Because the title draws its separate 2D UI plane once per real game frame (~20 Hz), rotating minimap content and scrolling compass ticks step at base real FPS while the 3D world glides at 4x (~80 Hz). This matches standard post-FG HUD compositing on Windows DLSS/FSR FG and keeps all HUD text and minimap perimeter icons 100% sharp without icon warping.
- **Minor ghosting at very high vehicle speeds:** Occasional slight disocclusion/ghosting can still appear briefly at very high driving speeds or rapid camera whips when base real FPS drops into the mid-teens, though substantially reduced compared to 3x and free of severe warping or border-box artifacts.
