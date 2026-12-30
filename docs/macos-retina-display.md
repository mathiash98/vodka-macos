# Retina Display Toggle on macOS

**Retina Display Toggle** (`--retina-display`) is an opt-in macOS Metal 4 & Metal 3 presentation path that delivers **native Retina display sharpness** and **decoupled wall-clock frame pacing** with **virtually zero performance cost (`~0.15 ms` GPU = 0 FPS impact)**.

It works seamlessly across **both non-ProMotion (60 Hz) and ProMotion (120 Hz) Apple displays**, as well as 1× and 2× external displays, in both SDR and standard HDR10, and across **Redstone 2x, 3x, 4x (GPU MPP & ANE), MetalFX 2x, and `--no-framegen`**.

---

## Why Use Retina Display Toggle?

By default, running at `1920x1080` on a Retina Mac (`3024x1964`, `3456x2234`, `2560x1664`, `4480x2520`, or `5120x2880`) lets macOS's WindowServer upscale the 1× `CAMetalLayer` swapchain using basic bilinear filtering:
- **Soft image & HUD:** Text, foliage, and fine edges look noticeably blurry compared to native panel resolution, while rendering the game itself at 4K/QHD costs substantial GPU frame time.
- **Presentation jitter:** On 120 Hz ProMotion panels (and when combining frame generation with display sync), relative `presentAfterMinimumDuration:` pacing can round across display ticks and stall D3DMetal's swapchain queue.

**Retina Display Toggle** solves both without raising the game's internal or FSR/MetalFX render resolution:
- The game continues rendering at its fast `1080p` (or configured `--output`) swapchain size.
- A native-resolution `CAMetalLayer` sublayer (`contentsScale = backingScaleFactor`, e.g. `2.0` on Retina Macs) sits directly over the game layer with exact centered aspect-ratio letterboxing (`16:9` centered in `16:10` / notched screens with pure black bars).
- Every completed frame is copied off D3DMetal's Metal 4 (or Metal 3) queue into a 12-slot private ring buffer and scaled directly into the Retina drawable on a dedicated `QOS_CLASS_USER_INTERACTIVE` presentation queue with bounded backpressure so a busy system can never stall the game's present thread.

---

## Architecture & Zero-Cost Performance

| Stage | What Happens | GPU Cost (1080p → Retina, M5 Pro) |
|---|---|---|
| **1. Non-Blocking Ring Copy** | Copies the finished Metal 4 / Metal 3 game drawable (or composites UI-preserved 3x/4x frame) into a 12-slot private texture ring using per-queue `MTLSharedEvent`s (`copyEvent`, `m3Event`, `aneEvent`). D3DMetal's swapchain and Redstone's `ExtraSlot3x` tickets recycle immediately on copy completion without waiting for display vsync or WindowServer. | `< 0.05 ms` |
| **2. Single-Pass Clamped Catmull-Rom Upscale** | Default `FSR4_RETINA_FILTER=catmull` collapses a 4×4 Catmull-Rom bicubic filter into **5 hardware bilinear taps** in a single fragment pass, followed by a local `2×2` min/max **anti-ringing clamp**. | `~0.15 ms` |
| **3. Decoupled `FG3Clock` `presentDrawable:atTime:`** | Presents each frame at an exact absolute `CACurrentMediaTime()` deadline on a dedicated serial `QOS_CLASS_USER_INTERACTIVE` queue, preventing tick-rounding judder and stale frame buildup. | CPU-only (`~0 ms` GPU) |

### Why Clamped 5-Tap Catmull-Rom Is the Default Filter
- **Zero FPS regression:** Unlike raising `--output` to QHD/4K (which increases shading, RT, and post-processing cost across the whole frame) or running 2-pass `MTLFXSpatialScaler`, the single-pass 5-tap Catmull-Rom shader runs in `~0.15 ms`—effectively **0 FPS overhead**.
- **Anti-ringing wire & edge protection:** Unclamped bicubic or aggressive spatial sharpeners create dark/bright halos and pixelation on thin 1 px overhead power lines against bright skies. Clamping the Catmull-Rom result to the local `2×2` texel neighborhood keeps HUD text, road markings, and silhouettes razor sharp while keeping thin wires completely smooth and artifact-free.
- **Zero double-scaling on 1× displays:** When the destination viewport is smaller than or equal to the game swapchain (`vpW <= src.width && vpH <= src.height`), upscaling is automatically bypassed (`needScale = false`) and frames blit cleanly 1:1.

---

## Display Compatibility (Non-ProMotion 60 Hz & ProMotion 120 Hz)

Retina Display Toggle dynamically queries the window's actual `NSScreen` (`backingScaleFactor`, `maximumFramesPerSecond`, and `maximumExtendedDynamicRangeColorComponentValue`) on the main thread and adapts automatically—even if you move the window between displays or resize it:

| Apple / External Display | Scale (`contentsScale`) | Refresh Rate | HDR / SDR Behavior | Recommended Options |
|---|---|---|---|---|
| **MacBook Air (M1–M4, 13" / 15")** *(non-ProMotion)* | `2.0x` Retina | **60 Hz** | SDR passthrough (`edr=0`) | `--retina-display` (optionally `FSR4_LOCK_60=1` with 3x/4x FG) |
| **MacBook Pro 13" (M1 / M2)** *(non-ProMotion)* | `2.0x` Retina | **60 Hz** | SDR passthrough (`edr=0`) | `--retina-display` (optionally `FSR4_LOCK_60=1` with 3x/4x FG) |
| **iMac 24" (4.5K Retina)** *(non-ProMotion)* | `2.0x` Retina | **60 Hz** | SDR passthrough (`edr=0`) | `--retina-display` |
| **Apple Studio Display (5K Retina)** *(non-ProMotion)* | `2.0x` Retina | **60 Hz** | SDR passthrough (`edr=0`) | `--retina-display` |
| **MacBook Pro 14" / 16" XDR** *(ProMotion)* | `2.0x` Retina | **120 Hz** | Standard Darner HDR10 passthrough (`FSR4_HDR_XDR_CAP=0`) or SDR | `--retina-display` (pairs cleanly with 2x, 3x, 4x, or `--no-framegen`) |
| **Pro Display XDR** *(non-ProMotion)* | `2.0x` Retina | **60 Hz** | Standard Darner HDR10 passthrough (`FSR4_HDR_XDR_CAP=0`) | `--retina-display` |
| **External 4K/5K HiDPI Monitor (60–144 Hz)** | `2.0x` Retina | **60–144 Hz** | Mirrors game layer `colorspace` & `EDRMetadata` | `--retina-display` |
| **External 1080p/1440p 1× Monitor (60–144 Hz)** | `1.0x` | **60–144 Hz** | Mirrors game layer `colorspace` & `EDRMetadata`; skips upscale when 1:1 | `--retina-display` |

### Normal HDR10 Preserved by Default
- `FSR4_HDR_XDR_CAP` defaults to **`0`** (disabled), so your normal HDR10 / Darner tone-mapping pipeline passes straight through unchanged without brightness-dependent clipping.
- The sublayer mirrors the game layer's exact `pixelFormat`, `colorspace`, `wantsExtendedDynamicRangeContent`, and `EDRMetadata`.
- Users who specifically want dynamic PQ10 peak clamping matched to macOS's live XDR headroom can still opt in manually with `FSR4_HDR_XDR_CAP=1`.

---

## Usage

Retina Display Toggle is **strictly opt-in** (off by default unless `--retina-display` or `FSR4_RETINA_UPSCALE=1` is specified).

### Quick Start

```bash
# Default Series S / X play with Retina Display Toggle (auto-enables Metal 4)
./start-macos.sh --play --retina-display
./start-macos.sh --play --series-x --retina-display

# Combine with Redstone 3x or 4x (GPU MPP or ANE)
./start-macos.sh --play --series-x --redstone4x --retina-display
FSR4_REDSTONE_ANE=1 ./start-macos.sh --play --series-x --redstone4x --retina-display
./start-macos.sh --play --series-x --redstone3x --retina-display

# Combine with MetalFX 2x
./start-macos.sh --play --series-x --framegen --retina-display

# Ideal for 60 Hz non-ProMotion Macs (MacBook Air / iMac / Studio Display) with 3x/4x FG:
FSR4_LOCK_60=1 ./start-macos.sh --play --series-x --redstone4x --retina-display

# Works with frame generation OFF too (native Retina scaling + smooth pacing)
./start-macos.sh --play --series-x --no-framegen --retina-display

# Choose an alternate upscaling filter if desired (default: catmull)
FSR4_RETINA_FILTER=spatial ./start-macos.sh --play --series-x --retina-display
FSR4_RETINA_FILTER=linear  ./start-macos.sh --play --series-x --retina-display
```

> **Note:** If you previously installed Redstone before updating VODKA, run `./start-macos.sh --setup-redstone` once (or let `--play --retina-display` update it automatically) so `libfsr4hook.dylib` includes `fsr4-retina-display.patch`.

### Verifying It Is Active
Check `fsr4-hook.log` (or stderr) for the one-time activation line, which reports the exact source size, Retina drawable size, centered aspect viewport, active filter, and HDR status:

```text
[fsr4-pro] ACTIVE: 1920x1080 -> Retina 3024x1964 (vp=3024x1701, filter=catmull, spatial=0, presentAtTime=1, lockHz=0, xdrCap=0, edr=1, headroom=2.00, fmt=90)
```

---

## Environment Variables Reference

| Variable | Values | Default | Description |
|---|---|---|---|
| `FSR4_RETINA_UPSCALE` | `0`, `1` | `0` (`1` with `--retina-display`) | Enables the native Retina `CAMetalLayer` sublayer and upscaling filter. |
| `FSR4_RETINA_FILTER` | `catmull`, `spatial`, `linear` | `catmull` | Scaling filter: `catmull` = single-pass anti-ringing 5-tap Catmull-Rom (`~0.15 ms`, recommended); `spatial` = Apple `MTLFXSpatialScaler`; `linear` = hardware bilinear. |
| `FSR4_PRESENT_AT_TIME` | `0`, `1` | `0` (`1` with `--retina-display`) | Enables the decoupled `QOS_CLASS_USER_INTERACTIVE` `FG3Clock` `presentDrawable:atTime:` presentation queue. |
| `FSR4_LOCK_60` | `0`, `1` | `0` | Locks presentation grid to exact `60.0 Hz` (`16.6667 ms` ticks) — ideal for 60 Hz non-ProMotion displays or rock-solid 60 FPS on ProMotion. |
| `FSR4_OUTPUT_CAP` | `0`, `30..240` | `0` | Custom output refresh cap in Hz for `FG3Clock` (overrides `FSR4_LOCK_60` when set). |
| `FSR4_HDR_XDR_CAP` | `0`, `1` | `0` | Optional 10-bit PQ10 XDR headroom cap. Disabled (`0`) by default so standard Darner HDR10 passes through untouched. |

---

## Requirements & Technical Notes
- **Works on Metal 4 and Metal 3:** `--retina-display` defaults to Metal 4 (`D3DM_MTL4=1`) for optimal Redstone 2x/3x/4x performance, and also supports Metal 3 (`D3DM_MTL4=0`) via `MTLBlitCommandEncoder` copy + `encodeSignalEvent:` for MetalFX 2x, `--no-framegen`, and Redstone 2x.
- **Zero interference with helper windows:** Only swapchains `>= 640×360` are intercepted; small Wine / overlay helper windows are left untouched.
- **No double-pacing:** `--retina-display` sets `LARP_MACOS_PACING=0` so VODKA's own Wine-side pacer does not conflict with `FG3Clock`'s absolute `presentDrawable:atTime:` queue.
- **Resilient under heavy system load:** Uses separate per-queue `MTLSharedEvent`s (`copyEvent`, `m3Event`, `aneEvent`) so queues can never race on allocator retirement, bounds ring wait to `5 ms` for generated frames / `32 ms` for real frames, and sheds excess queued generated frames before calling `[CAMetalLayer nextDrawable]`.
