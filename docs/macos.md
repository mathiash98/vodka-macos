# VODKA on Apple silicon

This fork builds VODKA for Windows ARM64EC and runs the x64 game through
Wine and D3DMetal. On macOS 27 or later, the default launcher selects
[CrossArch](macos-guide.md#crossarch-on-apple-silicon) with ARM64EC and offers to install ARM64
MetalSharp Wine with bundled GPTK. Earlier macOS versions use Rosetta 2.
See the [runtime measurements](macos-guide.md#gameplay-results-on-one-m5-pro)
and [port comparison](macos-comparison.md).

## Verified on 2026-12-12

On an M5 Pro with Wine 11.0, Rosetta 2 and D3DMetal 4.0b3, the release
CLI printed its configuration and inspected the synthetic probe executable.
The native Metal and translated D3D12 readbacks passed. All 108 replacement
HLSL files produced DXIL containers. The core and shader library tests
passed on macOS (161) and under Wine (160), with seven ignored on each.
One extra native test covers the unavailable Windows DLL validator.
Those counts are from the initial CLI build. The later optimized macdev
build ran the stand-in under Wine. The loader rewrote five stores and one
zeroing loop. The test verified nine written pages, clzero and rdpru.
Eleven Rosetta tests, two shader hash tests and a live pad parser test passed.

The M5 Pro reported ray tracing and MetalFX frame interpolation support.
D3DMetal reported DXR 1.1. Build 1.0.2.1 reached the account-picker UI in
Series S mode. A 60.82 s startup sample had 1,825 successful presents,
zero generated frames and zero DXR builds. Exclude it from gameplay results.

## Running a local title

Start with [the macOS launcher](../README.md#install-and-play). Use
`./start-macos.sh --setup-crossarch "/path/to/game"` to select the game
and build without playing. Append `--no-arm64ec` to build the x64 host without the DLL.
`./start-macos.sh --play --check` checks runtime files without installing
anything. For x64 Wine use `--setup` to build and `--check` to validate paths.
The launcher accepts a folder or a renamed executable for the known
1.0.2.1 build. It does not move game files. The direct wrapper below
is intended for development with Wine and the graphics libraries already
configured. Only the launcher reads the saved paths.

### Play options

Double-click **Start VODKA.command** or run `./start-macos.sh` for automatic
selection. The CrossArch preset uses ARM64EC, 720p input, 1080p output,
hardware DXR, MetalFX 2× and full prewarming. Play starts uncapped with
VSync off. Check the runtime with
`./start-macos.sh --play --probe` without opening the game. After a
shader translator update the first prewarm can take longer while the cache
is rebuilt. Keep the existing cache.

The shader scan and pipeline preload are separate. Once the game window
appears, watch the pipeline counter. A loading screen reporting 30 FPS
can still be drawing just one image per frame. For a one-off launch with
selective prewarming, use `./start-macos.sh --play --selective`.
It keeps the same save and graphics settings. First-use stalls may increase.

To distinguish a warm shader cache from reusable pipeline binaries, look
for `startup cache reuse` in the play log. For example, one full 1080p
launch on an M5 Pro with CrossArch and D3DMetal 4.0b4 reported 25,937
shader hits, zero shader misses and 102,235 pipelines with no blob from
the host. VODKA could reuse shader translations but had to request the
pipeline objects again. Metal may still cache work internally. Selective
loading limits the startup list without deleting the cache or draw history.

- During play, the launcher prevents idle display and system sleep until
  Wine exits. Manual lock and sleep still work. Set `VODKA_KEEP_AWAKE=0`
  to disable the assertion.
- On supported builds, **Pause → Game → Exit Game** uses the normal shutdown
  path. Set `LARP_EXIT_GAME=0` to leave the menu unchanged.
- See [DualSense effects](dualsense-effects.md) for controller settings.
  Use `LARP_DS_TRIGGERS=0` to disable the adaptive triggers.
- To test texture streaming with fewer Wine memory calls, run
  `LARP_STREAMED_DISCARD=0 ./start-macos.sh --play`. This keeps committed
  pages resident longer and can increase memory pressure. Omit the variable
  to return to normal page disposal.

#### Reporting a freeze or crackling audio

CrossArch prints the path of the current `play-*.log` at launch. For a
freeze, the last minute of that log is useful even if no crash file exists.
Include the first Metal error, `relay still waiting for GPU fence`, any
`relay pending submission` and `relay pending list` entries and the final
`card wait` message. The list names identify submitted work. The GPU
may have stopped earlier. Please redact personal paths and identifiers
and keep saves, game files and recordings private.

If the sound is distorted on the correct output device, compare the same
scene with `LARP_AUDIO_TIMING=1 ./start-macos.sh --play` and then add
`LARP_AUDIO_ASYNC=0` to test synchronous decoding. On the x64 host
(`--no-arm64ec`), try `LARP_XMA_SIMD=0 LARP_DSP_SIMD=0` separately to
disable the x86 SIMD kernels. Those kernels are already absent on ARM64EC.
Report whether music, dialogue and effects are all affected. Timing counters
can identify late blocks but cannot prove that the decoded samples are correct.
On CrossArch include the `vodkaaudio:` lines too, and the sample rate that
Audio MIDI Setup shows for the output device.

#### Photo Mode and graphics options

Photo Mode saves PNGs in `Pictures/VODKA`. Set `LARP_PHOTO_DIR` to an
absolute folder to choose another destination. If that folder is unavailable,
the game tries Pictures and then the data directory's screenshots folder.
The Metal renderer also has fixes for airborne rain particles and small
blue flashes on skin. These apply only to the affected shaders. Allow time
for shader translation and pipeline preparation after updating. Keep the
existing cache and draw history.

Set these options before launch. Omit them to use the usual settings.
For example, from a configured main checkout or ZIP, run
`LARP_ANISOTROPY=16 LARP_PHOTO_DIR="$HOME/Pictures/Game" ./start-macos.sh --play`.
In a built development branch, use
`./start-macos.sh --compare-runtime crossarch --thread-qos --output 1080p --vsync --play --arm64ec --prewarm`
with the same environment variables.

| Option | Effect |
| --- | --- |
| `LARP_ANISOTROPY=2` through `16` | Raise anisotropic filtering on eligible dynamic samplers. Higher values can increase GPU load. |
| `LARP_MACOS_STREAMING=1` | Prepare batches of four or more pending textures on the existing workers and prefer recently freed blocks of the same committed size. |
| `LARP_MACOS_FAST_WAIT=1` | Check GPU fence completion before sleeping and recheck missed wakes sooner. The alternative `spin` also yields and polls for up to 150 µs and can cost CPU time. |
| `LARP_BARRIER_PRUNE=1` | Experiment with narrower outgoing graphics barriers, adjacent transition fusion and buffer-specific readback waits. Leave off if you see corruption or GPU faults. |
| `LARP_MACOS_HDR_COMPOSITE=1` | Allow a combined HUD and scene draw on an active HDR10 output with 2× frame generation. Use `LARP_HDR=1` to request HDR. At 720p and 1080p the default compact mode can convert a compatible HUD once for both frames. |

Keep barrier pruning off for regular play. In a CrossArch test with
D3DMetal 4 beta 4, Metal 4, FSR 4 and 16× filtering, Metal reported GPU
hangs during world loading with pruning enabled. A repeat with pruning
disabled loaded without those errors. System load varied between runs,
so the cause remains unconfirmed. Both runs had stalls during travel.

Change one performance option at a time when comparing runs. The switches
are forwarded for explicit play and its prewarm. Isolated translator probes
and paired comparison runs ignore them.

#### Custom output and frame rate

```sh
./start-macos.sh --play --series-x --output 2560x1600 --fps uncapped
./start-macos.sh --play --series-s --output 3440x1440 --render-scale 0.5 --fps 45
./start-macos.sh --play --output auto --vsync
```

An exact size or `auto` starts at native scale. The built-in resolution
patches set the camera aspect and UI for sizes outside the game’s mode list.
The supported range is 640–7680 pixels wide and 360–4320 high. The
render-target heap allows up to 14.4 million output pixels. On very wide or
tall screens the HUD may use less supersampling to stay within that budget.
A large picture can still exhaust available memory. Check F9 for the actual
input and output if the game declines a custom mode.

Use `--render-scale native` or a ratio from `0.33` to `1` for each axis.
The upscaler may round the input to a supported size. The named Series S
sizes `720p`, `1080p`, `qhd` and `4k` still request 720p rendering unless
you supply a scale. Series X starts at native scale.

`--fps 0` and `--fps uncapped` turn off the play limiter. An integer from
1 to 1000 requests a game-frame limit before interpolation. VSync is
independent. The display, frame generator and the game’s own cinematic
timing can still limit presentation. In CrossArch play, F10 can change the
cap and reset it to the launch value without editing your saved settings.
Restart to change the output size. Rush Hour keeps its separate presets.

#### Series X at native 1080p

Run `./start-macos.sh --play --series-x` on main or from a ZIP. Add
`--selective` for a shorter startup. The preset uses CrossArch with ARM64EC,
hardware ray tracing and 1:1 anti-aliasing. It requests 1920×1080
for both rendering and display and generates frames with AMD Redstone at 2×.
Add `--no-framegen` to turn generated frames off, or
`--fps 30 --vsync` to restore the earlier pacing.
Story play uses the F10 upscaler choice, including an installed FSR 4 model.
At native scale the input and output have identical dimensions. Use
`--fsr4 off` to choose MetalFX for one session. Series X has its own cache
and shares your usual story saves. Benchmarks keep their fixed backend.

For 16:10, run `./start-macos.sh --play --series-x --1440p`. This requests
2304×1440 for both rendering and output. Add `--framegen` to either Series X
size to request MetalFX 2× or use `--mvfg` for motion-vector interpolation
from the first pair of frames. The two options are mutually exclusive.
Direct MVFG is for story play only. A generated frame does not advance the game.
60 displayed FPS requires 30 real FPS and successful interpolation.

On a development branch with the ARM64EC host and DLL already installed, use

```sh
./start-macos.sh --compare-runtime crossarch --thread-qos --output 1080p --vsync --play --arm64ec --series-x --prewarm
```

For a performance check, add `--no-framegen` to the play command. Verify `input=1920x1080 output=1920x1080`,
`host ray tracing: on`, active DXR builds and `generated=0` in the play log.
Compare the same route after warm-up, excluding menus and loading. Check
frame times during movement and collect separate images to check quality.

#### Settle frame generation

`--settle` is an experimental 2× generator from
[WinMac](https://github.com/sahib453/WinMac) (GPL-3.0-or-later), written again
for D3D12. It checks the motion of every generated pixel against both real
frames and uses whatever fits better: the title's motion, no motion or an
optical flow between the frames. WinMac made it to reduce tearing in the shadow
under a moving car, at poles and at overhead wires.

```sh
./start-macos.sh --play --settle
./start-macos.sh --play --series-x --settle
```

It needs CrossArch and an 8-bit SDR picture between 1280×720 and 3840×2160.
Anything else, including HDR, uses MVFG instead. MetalFX remains the default.
`LARP_MACOS_SETTLE=1` selects it for other launchers.

#### Experimental Mac ports

These options are off by default. Add one to the environment before the
play command and unset it to revert. They leave shader and driver cache
keys unchanged.

* `LARP_MACOS_FIRST_USE=1` records the first frame, build cost and long waits
  for graphics pipelines. Subsequent launches prioritize recurring stalls
  within existing worker and idle limits. The bounded local
  `first-use-v1-x.txt` and `first-use-v1-s.txt` files sit beside the
  pipeline history. Removing them while the game is closed resets learning.
  Inspired by [PengVIn smart precompilation](https://seed.pipapo.org/z2K8fticzSEZb5PF9YDFk2GHY3V3b).
* `LARP_MACOS_SHARED_PSO=1` reuses matching final graphics and mesh pipeline
  objects on one device. Look for `shared_render_psos` in cache reports.
  Binding plans and on-disk keys stay separate. Inspired by
  [Samuel Santana's MacBox work](https://github.com/srt54558/macbox-gdk/commit/c74b437).
* `LARP_MACOS_NATIVE_PREWARM=1` builds an ARM64 helper during full prewarm.
  It finds, decompresses, validates and deduplicates shader containers.
  Wine still translates to DXIL and builds the driver pipelines. An
  interrupted stream falls back to local discovery. Inspired by
  [dartersfloss's WinMac offline work](https://github.com/sahib453/WinMac/commit/d8f412c).

**Direct Metal 4 FSR 4** is a separate Series S experiment. The upstream
hook already passes through the caller's command buffer. This build requires
a compatible Metal 4 buffer and matching device. It logs the active route
in `fsr4-hook.log` and falls back to MetalFX on an incompatible buffer or
external fence. It uses a separate install receipt. Only run the install
command with a trusted clean [2f65640 checkout](https://github.com/pikandchute/fsr4-native-macos/commit/2f65640).
It executes that checkout's build code in a private copy. Inspired by
[sahib453's WinMac work](https://github.com/sahib453/WinMac/commit/9946df3).

```sh
python3 tools/macos/fsr4.py --install --inline-metal4 --source /path/to/fsr4-native-macos
LARP_MACOS_FSR4_INLINE=1 ./start-macos.sh --play --fsr4 full-rg
```

#### Switch audio outputs during play

Live switching is the default for CrossArch play and benchmarks with
MetalSharp Wine v17. The first interactive setup asks
before downloading an 84 MB [pinned Wine source archive](https://github.com/metalsharp/MetalSharp-Wine/tree/dd674e68b19fa02d8c8fdc4d0da47112602b225c).
It checks the archive digest, generates the audio headers with Wine’s
own IDL compiler and builds a private ARM64 CoreAudio driver. The signed
Wine app and the original prefix stay untouched. The launcher enables
the driver after a silent probe passes. If you decline, VODKA remembers
that choice in this checkout. To retry, close the game and run
`./start-macos.sh --setup-audio` in Terminal. Unattended launches reuse
the installed driver and never prompt for a download.

Start normally. Select **Control Center → Sound → AirPods** or pick the
Mac speakers. The driver checks the default every half second and moves
shared playback when the new device is ready. Allow a brief interruption.
It leaves microphones, exclusive streams and other explicitly selected
outputs alone. A failed handoff keeps the old output active and retries.
Look for `vodkaaudio: switched render device` in the game log.

The driver wakes the game from the device's own playback position and keeps
20 ms of audio in reserve. Wine's timer keeps none, so each late write left a
short gap on devices that take less than 10 ms at a time, such as the Mac
speakers at 88.2 kHz. When the game is later than the reserve allows, the gap
fades out and in and the reserve grows by 5 ms, up to 40 ms. The game log
then says `vodkaaudio: output ran dry` with the number of gaps and the longest
one, at most every ten seconds. Without that line the driver never ran out of
audio, except perhaps in the last ten seconds. It says nothing about silence
that the game itself sent.

If the device or driver fails the startup check, the launcher warns and
uses standard Wine audio. After an update that changes the driver, `--play`
in Terminal offers to rebuild it. Until then, launches use standard Wine
audio. Use `LARP_MACOS_AUDIO_FOLLOW_DEFAULT=0` for a
single launch with the standard driver, or `=1` to require the private
driver and stop on a failed check. Run `python3 tools/macos/audio_follow.py --probe`
to check the installation without starting the game.

For an offline build, supply the matching source tarball with
`./start-macos.sh --setup-audio --archive PATH`. Developers with a matching
Wine source and build directory can still use `tools/macos/audio_follow.py
--build --source PATH --headers PATH` and request the driver with
`LARP_MACOS_AUDIO_FOLLOW_DEFAULT=1`. Adapted from
[soulsded’s MacBox work](https://github.com/srt54558/macbox-gdk/commit/79e1cb7).

#### Replaying a gameplay benchmark

For the scripted route, run `./start-macos.sh --benchmark --rush-hour`.
VODKA adapts the Rush Hour controller from PengVIn revision `786830e6`
(`rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b`). It checks the supported title
build and script handlers before starting. Keep NativeAim enabled and
use a free-roam save with control of the player. The game loads the
starting location, sets the clock to 17:45 and requests sunny weather.
Allow time for streaming, vehicle creation and an eight-second warmup.
There are 150 measured seconds and a two-second cooldown.

Add `--series-s` for an uncapped 1280×720 to 1920×1080 MetalFX run with
hardware ray tracing and no generated frames. This preset requires the
updated CrossArch executable. The report checks the console profile,
MetalFX input and output, applied frame cap (zero), VSync, generated
frame count and actual DXR builds. Compare runs within one preset.

Rush Hour steers toward fixed waypoints, adjusts velocity and clears
blocking ambient vehicles. It checks both vehicle entries before driving.
If the character misses a seat, the run ends without a score. Treat the test as a
repeatable workload and verify improvements separately in ordinary play.
The launcher rejects interrupted runs. When a sample reports `world=false`,
`inactive_reason` identifies the first pause, menu or player check that
failed. The controller keeps driving after a hitch. The result records gaps
over 150 ms between script ticks and notes impacts, route errors over 10 m,
system pauses and a missed high-speed target under `disturbances`. The timer keeps running.
Keep a paused or disturbed route as a standalone measurement. A gap by itself still
counts toward frame times and freeze totals.

Completed runs write `result.json`
and `frames.csv` under `~/.cache/vodka-macos/benchmarks/.rush-hour/`.
To reuse a frozen save, append `--name` with the name of a recorded route.
The original recording and your regular save stay separate.

To compare streaming under load, set `LARP_DSTORAGE_WORKERS` to 4, 8 or
12 for a benchmark. Four is the default. Set `LARP_THIN_THREADS` to 4–8
to control command list translation separately. Change one setting at a
time. To test how the submitter helps the translation workers, use
`LARP_THIN_STEAL_SMALLEST=surplus` with Rush Hour. This lets the submitter
take its lightest queued recording when its batch has more work than the
idle workers can take. The default waits until all workers are busy.
The launcher keeps this switch out of normal play.

For a separate test of asset decompression, use
`LARP_INFLATE=libdeflate ./start-macos.sh --benchmark --rush-hour`.
This uses the ARM64EC decoder when available. The default is `zlib`
(zlib-rs). Look for `zlib streams inflated with libdeflate` in the
game log to confirm decoder selection. Cached assets can skip decoding.
The benchmark records overrides in `result.json` under `experiments`.

The Series X Rush Hour benchmark takes any output size that normal play does,
for example `--output 3440x1440` (21:9) or `--output 5120x1440` (32:9). It
renders at that size unless you add `--render-scale`. For 1080p upscaled to 4K:
`./start-macos.sh --benchmark --rush-hour --output 4k --render-scale 0.5`.
Only compare runs with the same output size and render scale.

For a 16:10 comparison, run `./start-macos.sh --benchmark --rush-hour --1440p`
twice with the same starting save. Let the first pass warm the cache.
Add `--framegen` for a separate MetalFX 2× test. The `fps` field measures
real frames. The `presentation` section reports successful real and generated
presentations in whole sampling windows within the route. With frame
generation enabled, `--no-vsync` selects refresh pacing. A wrong render size,
GPU fault or fallback from MetalFX disqualifies the run.

Use the [short benchmark](macos-guide.md#replay-a-short-benchmark) with
CrossArch and ARM64EC. A new route gets its own starting save and keeps
that copy unchanged. Each launch copies the starting save again and reuses
the Series X shader cache. The benchmark uses selective prewarm. Let one
unscored run warm the cache after a shader change. Repeat the test with
the same settings and comparable thermal pressure.

Recording captures the final pad state, including keyboard controls mapped
to the pad. Native mouse motion is disabled for this mode. Loading, the
picker and the three-second settling period are outside the measurement.
The first in-game frame must use MetalFX at 1:1. Controller events are
timed in microseconds relative to the beginning of the route. Replay
sends these readings inside the game. Use the window close button to stop
a test early. An incomplete recording never replaces an existing route.

All recorded controls replay, including setup buttons. The FPS window
starts at the first pedal input for a drive or left stick movement for a run
(25% threshold) and ends with the recording. The report in each run folder
contains the excluded lead-in, scored duration, per-second native frame counts,
p95, p99, longest interval, counts strictly over 250 and 1000 ms, and
position, clock and weather samples twice a second. A missing frame log,
an idle vehicle or an unexpected player state invalidates the score.
`comparable` flags motion, distance, weather or clock drift against the
recording. The launcher also samples host pressure and looks for known
compiler, test and game processes every half second. A match during
movement, unavailable process sampling or GPU profiling makes a run
standalone. A match alone cannot explain a stall. A short run cannot
establish an hourly freeze rate.

Use `result.json` → `draws` → `bands` to compare similar loads. Each
1,000-draw range includes a sample count, mean, median and p95 frame
time. For 30 native FPS the frame budget is 33.33 ms. The **ms per
1,000 draws** figure is 1,000 times total frame time divided by total
draws over whole frames with positive draw counts. It has the same
numeric value as microseconds per draw. This includes waits, compute,
ray tracing and streaming, so even an unchanged renderer can score
better by submitting more cheap draws. Compare frame times on a matched
route and check freezes before judging a change.

`frames.csv` lists each in-window Present, seconds since the first
movement input, its original interval in ms and its draw count. Ratios
are blank for intervals starting before the window and for missing or
zero draw counts. These frames still count toward FPS and any in-window
stalls still count toward freezes.

For drives or runs longer than 10 seconds, `opening` reports the same
timings for the first 10 seconds when that interval has enough movement
and complete data. On replay, `opening_max_drift_m` measures the largest
position difference from the recording at overlapping pose samples in
that interval. The split helps identify an early change before traffic
diverts you. The complete route still determines `comparable`.

The benchmark prints the peak macOS memory footprint of the VODKA process
during gameplay when it can identify a single running game. The value in
`result.json` under `host.peaks.game_footprint_bytes` excludes startup and
shutdown. The footprint can include compressed pages and graphics allocations.
Adding the GPU memory reading to it would double count shared memory.
Compare it with system memory pressure and swap activity around slow frames.

With macmon already installed at `/opt/homebrew/bin/macmon`, use
`VODKA_BENCHMARK_CLOCKS=1 ./start-macos.sh --benchmark` to measure GPU
frequency and activity, CPU and GPU power and temperature once per second.
The optional sampler needs no administrator privileges. `game.clocks.jsonl`
holds the readings and `result.json` → `clocks` summarizes samples inside
the movement window. Compare the same build, warm shader cache and driving
segment. A lower clock under sustained load and higher thermal pressure
suggest throttling. Temperature by itself cannot establish the cause.

`LARP_CARD_TIMES=1 ./start-macos.sh --benchmark` collects a separate
GPU profile for diagnosis. Leave that option off for FPS comparisons.

Use `VODKA_BENCHMARK_VISUALS=1 ./start-macos.sh --benchmark` for a visual
check. On replay it saves full-resolution PNGs under the run's private
`visuals/` folder, including one every 150 frames in the world. These
readbacks affect frame timing, so the report marks the run as standalone.
Leave the switch unset for scored runs. Recording a route never enables
screenshots through this option.

For a motion check, also set `VODKA_BENCHMARK_MOTION=1` and create an
empty file named `now` in that run's `visuals/` folder during the drive.
The game consumes the file and saves 24 consecutive frames. The motion
switch alone leaves captures off.

To test the Metal shader experiment, build the current branch and set
`LARP_MACOS_FAST_RCP=1` for a benchmark. It permits approximate reciprocals
for eligible `1.0 / x` operations. Position, depth and special-value checks
keep their strict arithmetic. Normal play ignores the benchmark override.
Warm each shader cache separately and check water, reflections, foliage
and fine edges before comparing frame times.

For a separate Rush Hour experiment, set `LARP_MACOS_LATE_SRV=1`.
This delays reads of material parameters until the branches that use
them. It keeps the original offsets, channel masks and arithmetic.
Compare warm runs at the same render resolution. Watch for missing or
flickering surfaces as the camera moves. Normal play ignores the switch.

#### Experiments for frame stalls and audio dropouts

All options below default to off. Set one variable at a time in front of
the play command. The CrossArch preset on main or in a ZIP uses
`./start-macos.sh --play`. For a built development branch, use the longer
command below. Keep the same save, route, output size, upscaler and frame
generation settings when comparing runs.

```sh
VODKA_HOST_PRESSURE=1 ./start-macos.sh --compare-runtime crossarch --thread-qos --output 1080p --vsync --play --arm64ec --prewarm
```

| Option | What to check |
| --- | --- |
| `LARP_MACOS_NATIVE_F16=1` | Try native half-precision arithmetic for eligible scalar and packed Metal shaders. Check skin, reflections, lighting and particles. Fused operations, NaNs and small values can differ. The separate `LARP_F16_NATIVE` switch controls conversion from 32-bit results. |
| `LARP_MACOS_NATIVE_F16=extended` | Also try native round-to-nearest conversion, saturation, min/max and selected unary operations with fast floating-point translation. Explicit round-toward-zero instructions keep the existing path. Overflow and NaN handling may differ. This mode has a separate shader cache key. Warm it before comparing. |
| `LARP_MACOS_PAGE_READS=1` | Keep independent bounds checks for raw shader resource reads that may span a 64 KiB copy boundary. This can also split dynamic reads whose alignment cannot be proven, increasing GPU work. |
| `LARP_MACOS_AUDIO_STEADY=1` | If Wine wakes a spatial audio writer with a full buffer, retry at 1 ms intervals for up to 40 ms. Other failures return immediately. Look for `macOS spatial audio buffer recovery` and compare recovered and expired counts. |
| `LARP_HOST_QUERIES` | `0` answers the game's occlusion queries as visible without running them on the GPU, `1` runs them. By default they run, except with `D3DM_MTL4=1`, where they can hang the GPU. |
| `LARP_ANTI_LAG=1` | Adaptive pre-input Anti-Lag (ported from `TheHandsomeShr3k/HybridMac` `5ab8757c`, adapted for D3DMetal GPU completion fences). Holds the title just-in-time before `gameinput::current_reading()` so controller/mouse input is sampled right before the GPU is ready instead of sitting behind ~2 queued frames, with an adaptive reserve keeping GPU starvation below ~1%. Set `LARP_ANTI_LAG=2` for measure-only latency telemetry without holding. Automatically enables `LARP_INPUT_FRESH=1` unless `LARP_INPUT_FRESH=0` is set explicitly. |
| `LARP_INPUT_FRESH=1` | Wakes `gameinput`'s polling thread on demand inside `current_reading()` (up to 2 ms wait) instead of waiting on the 8 ms sleep interval. Opt-in standalone or automatically enabled with `LARP_ANTI_LAG=1`. |
| `LARP_MACOS_FG_COLOR_GUARD=1` | Reduce midpoint color trails with the two neighboring real frames before drawing the HUD. Requires MetalFX 2× frame generation, a compatible 8-bit SDR pair and a single HUD in the combined presentation pass. The older `LARP_METALFX_FG_GUARD=1` compute path takes precedence. |
| `VODKA_HOST_PRESSURE=1` | Sample thermal pressure, memory pressure, compressed memory, compression and swap counters once a second during explicit translator play. Does not run in probes, paired comparisons or offline prewarm. |

For an experimental comparison with `extended`, set `LARP_MACOS_NATIVE_F16=widen`.
This also widens selected half values to float using native shader instructions.
Check fine lighting gradients and water reflections on a warm run.

The shader source update changes the translation fingerprint. The half-precision
modes select distinct cache keys. Prewarm each configuration and repeat a
warm launch before measuring it. Keep the draw history.
The audio and frame generation switches do not change title shader keys.

These additional experiments are for `--benchmark` only. Set one variable
at a time before the command and omit it on the control run.

| Option | What to check |
| --- | --- |
| `LARP_MACOS_FOLIAGE=1` | Use the experimental PengVIn foliage shader. Check that the log says `shader replaced` for `e30970f1727063fd`. Compare distant trees and transitions while driving. Both descriptor heap sizes have separate compiled variants. Warm the affected pipelines first. |
| `LARP_MACOS_FOLIAGE_V2=1` | Also set `LARP_MACOS_FOLIAGE=1` on both runs. V2 shares uniform reads across lanes and relaxes floating-point arithmetic while retaining the original tile selection and three-word tail load. Check for `experimental\foliage-v2` in the log, then inspect tree orientation, seams and distant foliage in motion. |
| `LARP_TEXTURE_AT_CACHE=1` | Cache placed-texture lookups per thread. Check for stale textures as the city streams in. Compare memory footprint and worker waits. |
| `LARP_PIXEL_WAVE_SKIP=1` | Try skipping eligible pixel material work behind uniform guards. Check material edges and reflections at the same camera angle. |
| `LARP_WATER_TAPS=1` | Try the water temporal resolve optimization. Compare ripples, reflections and trails while driving past water. |
| `LARP_SUN_TILE_PACK=1` | Try the sun tile optimization. Compare shadows and lighting transitions at the same time of day. |
| `LARP_MACOS_VIEW_SCAN=1` | Try parallel interval searches on two Metal compute shaders. The shader queries the bound view size before any speculative reads. Check geometry, the first world frame and the entire launch log for GPU errors. |
| `LARP_MACOS_SPLIT_UNORM=1` | Try a corrected reciprocal product for 2-, 8- and 10-bit normalized vertex attributes. Check material colors and gradients. Adapted from [WinMac c497761](https://github.com/sahib453/WinMac/commit/c497761). |
| `LARP_SHADER_PROFILES='*=wideloads'` | Apply the wide-load profile to all translated shaders. Inline rules such as `hash=profile` can target one shader. A changed profile needs its own warm run. |
| `LARP_MACOS_EC_RECORDS=1` | Use ARM64EC for batches of eight or more live descriptor records and for transient table hashes. Requires a matching ARM64EC DLL. Run `tools/macos/arm64ec/check.sh` first. The shader cache is unchanged. |
| `LARP_NO_LIVE_QUADS=1` | Change how pixel shaders handle discarded lanes. Check foliage edges and fine texture detail in motion after warming the shader cache. |
| `VODKA_BATCH_READBACKS=1` | With `LARP_BARRIER_PRUNE=1`, keep texture and buffer copies together when a submission writes both. Check exposure, trails and water while moving. Copy completion stays attached to the original submission. |
| `LARP_MESH_DECLARED_PRUNE=1` | Relink eligible mesh outputs to match the paired pixel shader's declared inputs. Check clothing and distant objects. |
| `LARP_MACOS_MESH_DEPTH=1` | Try removing generic mesh outputs only when there is no pixel stage. Check shadow maps, clipping and object silhouettes. |
| `LARP_MACOS_MESH_PACK=1` | Reorder declarations to reduce Metal alignment padding even below 32 KiB. Register assignments stay fixed. This changes the shader cache key. |
| `LARP_MACOS_SAT_MUL=1` | Try removing zero guards on products used only by saturation outside strict math. This changes the shader cache key. Check dark edges, water and highlights. |
| `LARP_MACOS_MASK32=1` | Benchmark a 32-bit equivalent of split 64-bit prefix masks used in particle lighting. Warm the new shader cache before timing. |
| `LARP_MACOS_WAVE_PAIR=1` | In benchmarks, assign the two halves of a 64-thread compute group with a wave vote. This changes the shader cache key. Warm the cache first and check lighting, particles and motion. |
| `LARP_MACOS_RT_VERTEX_COPY=1` | With `LARP_MACOS_RT_SPECIALIZE=1`, copy one vertex per GPU thread for supported static ray-tracing meshes. Check for `per_vertex=true` and four ready pipelines in the benchmark log. Unsupported meshes keep the generic path. The title shader cache is unchanged. |
| `LARP_ONE_QUEUE=1` | Send compute work to the graphics queue. Verify the log says `host queues: one`. Check frame time as well as waits, since the queues can no longer overlap. |
| `LARP_MACOS_GI_PROBES=1` | Reuse the selected lighting probe and skip the ranking calculation for guaranteed nonzero keys in empty slots. Both lighting passes must load their matching variants. Warm the changed replacement cache and inspect reflections and indirect lighting in motion. |
| `LARP_SUBMIT_AHEAD=1` | Submit title lists on the layer worker. Confirm the submit-ahead log and keep GPU timing off. Compare frame times and check for missing or delayed draws. |
| `LARP_HEAP_DIRECT=1` | Request mapped heap writes. Check the in-place byte count and fallback copies. |
| `LARP_HEAP_DIRECT=parallel` | Compare mapped writes on macOS against `=1` with the same settings. Overlapping 64 KiB regions keep announcement order. Independent regions can copy concurrently. Verify the in-place byte count, frame times, geometry and shadows. Leave off for regular play. |
| `LARP_OBJECT_DIRECT=1` | Request mapped buffer object writes. Check the in-place byte count and look for stale geometry in motion. |

The host sampler writes `play-….host.jsonl` beside the log printed by the
launcher. Keep both files together. Run the following with the printed log
path and a UTC time inside gameplay.

```sh
python3 tools/macos/hitch_report.py "$log" --start "$utc" --seconds 60
```

The report shows peaks in the selected window. For each of the five
longest logged hitches, it shows the thermal and memory levels at the
end of the enclosing sample interval and swap deltas in MiB. Intervals
longer than two seconds are excluded from that comparison. Thermal levels
start at 0 (nominal), with 2 indicating heavy pressure. Memory pressure
uses 1 for normal, 2 for warning and 4 for critical. Compressed memory is
in bytes. Missing readings stay unknown. These readings cover the entire
Mac and cannot identify which process caused a stall.

**Wine address queue backoff for runtime builders.** A low-priority Wine
thread holding an address queue lock can be starved by higher-priority
waiters. The optional [source patch](../tools/macos/patches/ntdll-wait-backoff.patch)
limits active spinning, then lets waiting threads sleep. Use a separate
[MetalSharp v17.0 source checkout](https://github.com/metalsharp/MetalSharp-Wine/blob/v17.0/docs/BUILDING.md)
with its pinned Wine submodule. Before building and signing that runtime,
run these commands from VODKA with `WINE_SOURCE` set to its `src/wine`.

```sh
tools/macos/prepare-wine-backoff.sh --check "$WINE_SOURCE"
tools/macos/prepare-wine-backoff.sh --apply "$WINE_SOURCE"
```

After building, point `VODKA_ARM_WINE` at the separate app and run
`./start-macos.sh --play --probe` on main before using it. Omit the
override to use the original app. The helper changes only the specified
source. It does not replace an installed DLL. A wineserver-only build
cannot change this code in ntdll.

These experiments draw on [WinMac’s shader work](https://github.com/sahib453/WinMac/commit/63ebb66),
[Wine queue patch](https://github.com/sahib453/WinMac/pull/326),
[thermal monitor](https://github.com/sahib453/WinMac/commit/71fd842) and
[memory report](https://github.com/sahib453/WinMac/pull/320), the MacBox
[page-boundary fix](https://github.com/srt54558/macbox-gdk/commit/1ccdf8a)
and [presentation guard](https://github.com/srt54558/macbox-gdk/pull/357),
and [Candice’s spatial audio recovery](https://codeberg.org/nnmrts/candice/commit/cb5d1b9dd9182d9ce41c8a04030526af03a0ca3e).

#### FSR 4

FSR 4 is the default Mac upscaler for `--play`. The first launch downloads the
source of [fsr4-native-macos](https://github.com/pikandchute/fsr4-native-macos)
at the pinned revision `2f65640` (30 MB) and runs its build script, which takes
about half a minute. If that fails, MetalFX does the upscaling.
`./start-macos.sh --setup-redstone` tries again.

**F10 → Graphics → Upscaler** switches between **FSR 4** and **MetalFX**.
Restart VODKA to apply.
FSR 4 uses the Full Reduced Grid profile. Selecting it leaves the frame
generator unchanged.
Both upscalers use the same NGX interface, so low-level logs can still mention
DLSS. The menu saves `macos_upscaler = default` (FSR 4) or `metalfx` in the
title's `settings.ini`. Before December 29, 2026 `default` meant MetalFX, so
choose MetalFX again if you want to keep it. The menu cannot select or execute
source code. VODKA checks the installed hook digest and stages a private
D3DMetal copy. A missing or changed install falls back to MetalFX at startup.

For a single launch, `./start-macos.sh --play --fsr4 off` forces MetalFX.
To try other profiles, use
`./start-macos.sh --play --fsr4 full-rg --fsr4-src /path/to/fsr4-native-macos`.
This also runs the checkout's builder on a cache miss. Modes are `full`,
`lossy`, `full-rg`, `lite` and `lite-rg`. The Lite modes need separately
imported weights. Explicit overrides lock the menu for that run.

Rendering errors and hangs have been reported. Check the private play
directory's `fsr4-hook.log` for actual replacement or fallback. The
standard `--probe` only checks the base runtime.

#### AMD Redstone frame generation

`--play` and `--play --series-x` use Redstone at 2x. The first launch sets it up.
It works at 16:9, 16:10 and ultrawide sizes, with FSR 4 or MetalFX upscaling.
MetalFX makes the frames at other sizes. `--redstone3x` asks for 3x,
`--framegen` for MetalFX on Series X, and `--no-framegen` for none. See [the guide](macos-redstone-framegen.md).

### Switch Pro controller

The USB Switch Pro appeared in Apple's GameController framework even
when all four Wine XInput slots were empty. The launcher samples the
first Switch Pro at 8 ms intervals. A 40-byte state file is scoped to
one run. A sequence number guards partial reads, disconnects release
input immediately, and 500 ms without updates releases stale input.
XInput or SDL remains available when the native pad is absent. Set
`VODKA_SWITCH_PAD=0` to disable the helper. The helper exits with Wine.
To compare the native and Wine paths, run `./start-macos.sh --pad-test`
and, in a configured developer environment, the XInput diagnostic.

```sh
mkdir -p target/macos
x86_64-w64-mingw32-gcc -O2 tools/macos/pad-probe.c -lxinput -o target/macos/pad-probe.exe
sh -c '. tools/macos/env.sh; "$WINE" "$ROOT/target/macos/pad-probe.exe" 15' tools/macos/check.sh
```

### Prewarming and Rosetta diagnostics

For the standard Rosetta path, close the game and run
`sh ./start-macos.sh --prewarm` to compile and launch.
The command uses the saved installation or the normal path picker. You can
also pass a game path after `--prewarm`. The launcher runs
`prepare-shaders --pipelines` with the same D3DMetal cache as gameplay,
then automatically launches with `LARP_LAZY_PIPELINES=0` for this run.
The scanner reads raw DXBC containers and packed SGD5 records
in files up to 2 GiB, including the saved shader containers from past runs.
It deduplicates containers before translation. Check the final prepared,
cached, pipeline and skipped counts. A driver pipeline built offline can
use a placeholder vertex or pixel stage. The game can still encounter
a new combination of shader stages and render state.

At startup VODKA replays all recorded pipeline creations and queues new
ones as the game creates them. An empty cache has no history to replay.
The driver can release unused pipelines under memory limits. A failed
compiler command stops the launch. Individual unsupported shaders appear
in the skipped count and allow startup to continue. Use `./start-macos.sh --quick-start`
afterward to return to selective loading on Rosetta.

If Rosetta reports `unexpectedly need to EmulateForward`, check the startup
lines for `host: Wine` and `code replaced for Rosetta`. The loader enables
its compatibility workarounds automatically when it detects Rosetta.
With the tested 1.0.2.1 executable, the main image reported 1,200 stores
and six zeroing loops replaced. Other modules can report zero. A line
about denormal floats also appears on successful starts. For a diagnostic
run with the workarounds explicitly enabled, use

```sh
LARP_PATCH_MASKED=1 LARP_PATCH_ZERO_LOOPS=1 LARP_PATCH_CLZERO=1 sh ./start-macos.sh --quick-start
```

If the error persists, report the exact error text, those startup lines,
Mac chip, macOS version, Wine version and D3DMetal version. Remove user
paths, URLs and tokens before sharing excerpts.

### Direct development wrapper

The launcher defaults to Metal 3 with hardware DXR. On this M5 Pro,
Metal 4 repeatedly stopped presenting after GPU faults in gameplay.
Use `D3DM_MTL4=1` for controlled tests. Both paths have stalled in gameplay.

The CrossArch launcher used Metal 4 until December 23, 2026 and now also
defaults to Metal 3. In Rush Hour on the M5 Pro (Series S, 720p to 1080p,
hardware RT, no frame generation, two scored runs each) Metal 3 averaged
30.2 FPS against 29.4, with a 95th percentile of 41 ms against 47 and 36
frames over 50 ms against 143. Set `D3DM_MTL4=1` to go back.
`LARP_MACOS_FSR4_INLINE=1` still selects Metal 4, which it requires.

Use an absolute path to your own executable. Keep the original files in
their own directory outside the checkout. For quicker incremental builds,
set `VODKA_PROFILE=macdev` before running the wrapper.

```sh
tools/macos/vodka.sh run "$TITLE" --execute --console series-s
```

The wrapper defaults to Series S, a resizable window, 1920×1080 output,
1280×720 internal resolution (scale 0.66666667),
uncapped game frames, hardware DXR and 2× generation. Set `LARP_DISPLAY_MODE=borderless` for fullscreen. The DLSS settings select
GPTK's NGX bridge to MetalFX. The zero-byte nvngx_dlssg.dll beside the
executable is a discovery marker. The actual implementation comes from
the Wine distribution. Set `LARP_FRAME_GENERATION=off` for a real-frame
control or `LARP_UPSCALER_SCALE=1.0` for a 1080p input at 1080p
output. Confirm the actual render size in the interpolator creation log.
The upscaler scale environment variable accepts numbers only.

If MetalFX interpolation fails eight evaluations in a row, VODKA
switches to the motion-vector generator adapted from larp-macos
c97f36cc. The fallback compiles its compute programs on a background
thread when frame generation starts. During 2× generation, motion
preparation also clears the scatter targets, saving a dispatch and a
barrier. Motion samples for depth edges are fetched after the depth
test. A single dispatch fills motion gaps in independent 64×64 tiles.
Each group stores its six smaller pyramid levels in threadgroup memory.
This avoids six texture view creations per generated frame and saves
2.34 MiB of texture data at 720p or 5.27 MiB at 1080p before allocation
padding. If the driver rejects this shader or `LARP_MVFG_TILED=0` is set,
VODKA allocates the full pyramid and runs the original 12 dispatches.

During motion preparation, each 8×8 threadgroup shares a 12×12 depth
tile. The two-texel border covers the edge test. The shader clamps reads
to the active render size and uses 576 bytes of threadgroup memory.
Look for `depth_tile=true` in the MVFG compilation log. If this shader
fails to compile, the original direct depth reads remain available.
Set `LARP_MVFG_DEPTH_TILE=0` to force them.

For SDR pictures with inverted depth and the default motion rules, MVFG
compiles a version of the final shader that omits HDR conversion and
unused rule branches. It still uses both frames' render sizes and motion
scales. Look for `MVFG: resolving SDR frames` in the log. HDR, other
depth conventions, custom motion rules and compilation failures use the
general shader. Set `LARP_MVFG_SDR_RESOLVE=0` to compare the general path.

The presenter alternates between two color textures and holds the
previous depth and motion pool entry through the next GPU fence. This
removes three copies per frame. A reset, a new picture allocation or a
change in the input descriptors starts a fresh history. Only the real
picture is presented on that frame. Use
`LARP_MVFG_FALLBACK=0` to test the MetalFX interpolator alone. A log
saying the interpolator was created is insufficient to verify output.
Check the generated present counter and the active generator.

If the interpolator is created but evaluation repeatedly fails with
`0xbad00000`, try `LARP_METALFX_FG_OUTPUT_REAL=1 ./start-macos.sh --play`.
[PR #26](https://github.com/mathiash98/vodka-macos/pull/26) found that
some Metal 3 configurations require a separate real output texture. It
costs one additional full-resolution surface. CrossArch play turns it on
with the default Metal 3 path and leaves it off with `D3DM_MTL4=1`. Set it
to `0` to turn it off. Check the first accepted
evaluation and the generated present count. A later GPU timeout requires
separate investigation.

To check both output maps using synthetic frames and a pixel readback, run

```sh
D3DM_MTL4=0 VODKA_TEST_NGX=1 tools/macos/test-wine.sh -p larp-gpu --lib -- dlssfg::metalfx_test --include-ignored --test-threads=1 --nocapture
```

`VODKA_TEST_NGX=1` places the NGX marker files beside the staged test
executable. Set `WINE` to the CrossOver root that `setup.py` prepares under
`~/.cache/vodka-macos/cx-*`. The CrossOver bundle's own root resolves its
older D3DMetal, which has no enhanced barriers.

The presenter retains the scene and HUD until the GPU finishes their copies.
The first successful interpolation logs the backend and whether composition
shared the interpolation command list. `LARP_MACOS_INLINE_FG=1` opts in to
that shared list for 2× MetalFX and MVFG. The real frame still uses the
normal pacer. This experiment has also seen a Metal 4 GPU hang.

The Mac launcher combines the scene and HUD in one draw for each
picture with either MetalFX or the MVFG fallback. On an eligible 1080p pair this skips
two 8,294,400-byte scene copies into the swap chain. The presenter keeps
the original HUD sampling and holds its private textures and descriptor
tables through GPU completion. MVFG has a separate immutable table for
each alternating color texture so the pacer can select the current real frame.
This path requires 2× output, a single overlay, a matching window size and
an SDR RGBA8 scene. HDR, unsupported layouts and failed pipeline creation keep the separate
presentation path. Use `LARP_MACOS_COMPOSITE=0 sh ./start-macos.sh --quick-start` for
the separate copy and blend as a baseline. Compare the same gameplay
route and check both the HUD and the generated present count.

At 720p and 1080p output, the launcher selects `LARP_MACOS_COMPOSITE=compact`.
When the game draws a shader-readable 3840×2160 RGBA8 HUD, the presenter
samples that plane once for both pictures. The game still renders the
HUD at 4K. F9 is drawn separately.

- At 720p, each sample lands on the middle texel of a 3×3 block. The
  saved RGBA8 plane uses 3,686,400 bytes before allocation alignment.
- At 1080p, sampling blends four texels. The presenter keeps the result
  in RGBA32 float to preserve all channels through compositing. This
  uses the same 33,177,600 bytes as the 4K copy before alignment.

Check for `sampled_hud=true` in the game log. Unsupported planes or a
failed sampling pass allocation keep the full copy. To force the full
copy while retaining single-draw composition, set `LARP_MACOS_COMPOSITE=1`.

On an M5 Pro with 48 GB and D3DMetal 4.0b3, both Metal modes produced
byte-identical 720p picture pairs in the [GPU test](#local-checks). With
a full-screen pattern of hard edges and partial transparency, the median
time for saving the HUD and composing both pictures fell from 0.435 to
0.195 ms in Metal 3 and from 0.429 to 0.185 ms in Metal 4. In gameplay,
the frame generation pool reported 70 MiB with the sampled HUD and 98 MiB
with the full copy.

At 1080p, both pictures also matched byte for byte on the same Mac.
With a mostly transparent HUD the median time for saving the HUD and
composing both pictures fell from 0.256 to 0.193 ms in Metal 3 and
from 0.248 to 0.185 ms in Metal 4. With translucent edges across the
entire HUD, the corresponding times were 0.506 to 0.442 ms and 0.495
to 0.429 ms. These measurements cover only the presentation work in
the GPU test.

The following Series S runs used native 720p, hardware RT, F9, MVFG 2×,
Metal 3 and the extended lighting views described below. Each
started from a copy of the same save and 3,560 previously drawn pipeline
keys. The character ran in circles with the camera turning.

| Game cap | Seconds | Game FPS | Successful presents/s | Game FPS P5 | Intervals >100 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| 40 | 63.08 | 30.17 | 60.34 | 28.67 | 0 |
| 30 | 85.70 | 29.46 | 58.93 | 27.60 | 0 |

Both runs generated one extra picture per game frame. The 40 FPS cap
shows available throughput. The slower intervals in both runs still
missed the 30 FPS target. These figures describe the combined settings
and cannot isolate the effect of the HUD change.

#### Packed lighting views

On Apple silicon, the macOS launcher automatically tests packed lighting
views in the selected Metal mode before enabling them. Metal 3 remains
the default. Selecting Metal 4 with `D3DM_MTL4=1` runs the same check
under Metal 4. A successful Metal 3 test cannot enable Metal 4 views.
If lighting, reflections or exposure look wrong, restore the regular
capability check with `LARP_MACOS_LIGHTING_VIEWS=0 ./start-macos.sh --quick-start`.

The game writes packed lighting as R32_UINT and samples it as RGB9E5.
An extra view of the same texture can avoid a trip through a staging buffer.
D3DMetal 4.0b3 on the M5 Pro reports no general relaxed format casting
support. The launcher first tests the exact pair in a
separate Wine process using the selected Metal mode. It writes and samples
256 pixels covering all 32 shared exponents, with and without the render
target flag. The probe adds startup time and needs the MinGW compiler
and the verified shader compiler from setup. Run it separately with
`LARP_MACOS_LIGHTING_VIEWS=extended sh tools/macos/probe.sh --lighting`
if Wine and GPTK are on the default
paths or set in the environment.

The automatic check also tests a lower mip level in a
four-level texture, all four slices of a volume and all six faces of a
cube. The expanded check compares 2,176 sampled pixels in total. This
mode also covers four-level 2D textures, single-level volumes and
single-level square six-layer textures, all with only the unordered
access flag. The first successful automatic check saves a fingerprint
in `$LARP_MACOS_HOME/lighting.sha256`. A change to the Mac model, chip,
macOS build, Wine version, graphics libraries, Metal settings or check
itself triggers a fresh test. The launcher only caches a complete pass.
Use `LARP_MACOS_LIGHTING_VIEWS=extended` to force a fresh check for this
launch. Use `LARP_MACOS_LIGHTING_VIEWS=1` to test only single-layer,
single-level 2D textures with unordered access and an optional render
target flag. Both explicit modes bypass the cache.

[Apple's texture view rules](https://developer.apple.com/documentation/metal/mtltexture/maketextureview%28pixelformat%3A%29)
allow reinterpretation of compatible 32-bit color formats. The Wine check
also tests the translation through D3DMetal. If it fails or times out the
launcher keeps the normal capability check. Both modes require a single sample,
committed storage and no title-specified casting list. The existing placement
and shape checks still apply. If resource creation fails, VODKA retries
without the cast list.
The probe cannot cover every game scene or driver.

The macOS frame-rate log gives cumulative `staged_alias_copies`,
`cast_views` and `castable_made` counts. Divide the change in the first
count by the number of native frames between samples to compare copies
per frame. The other two count descriptor slots and textures created.

These Series S runs on the M5 Pro used D3DMetal 4.0b3, native 720p,
F9, hardware ray tracing and MVFG 2×. Each started from a copy of the
same save, warm shader cache and 3,568-entry draw history. The character
ran in circles with the camera turning. The first two runs used a 40 FPS
cap to measure headroom. The third used the normal 30 FPS cap and reused
the successful check.

| Lighting | Cap | Seconds | Copies/frame | Native FPS | Native P5 | Successful presents/s | Hitches >100 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Regular | 40 | 78.24 | 69.89 | 28.27 | 26.93 | 56.54 | 1 |
| Automatic | 40 | 78.31 | 0 | 30.18 | 27.48 | 60.35 | 0 |
| Automatic | 30 | 92.12 | 0 | 29.56 | 27.48 | 59.12 | 0 |

The regular run included a 335 ms hitch during a depth pipeline wait.
The automatic run at the same cap averaged 5,387 draws per frame versus
5,617 in the regular run. Traffic and camera paths vary between runs, so
the FPS difference cannot all be attributed to the lighting change.
The slower intervals still missed the 30 FPS target.

#### Local lights and conservative rasterization

The game bins local lights by drawing light proxies at tile resolution,
one pixel per 32×32 screen tile, with conservative rasterization on.
Metal has none, and D3DMetal ignores the pipeline flag. A proxy that
touches a tile without covering its center would drop the light from
the whole tile. The light then goes dark in screen-aligned blocks that
move with the camera. On macOS, try `LARP_CONSERVATIVE=3 ./start-macos.sh --quick-start` to
sample corners and edge midpoints as well as the center. A value of
`5` uses quarter-pixel steps. Both modes approximate coverage by
repeating eligible draws on hosts without conservative rasterization.

Only flagged pixel passes without color or depth attachments qualify.
Light binning uses idempotent writes. Other UAV writes could produce
different results when repeated, and the extra draws can cost GPU time.
The default is off (`1`).

#### Frame pacing

For 2× output on macOS, the presenter estimates the delay before the real
picture using the last two frame intervals. A single stall leaves the next
pair's timing close to the previous cadence. Sustained changes adjust the
estimate. Set `LARP_MACOS_PACING=0` to compare the original smoothing.
Every 120 complete generated–real–generated sequences, the log reports
`macOS 2x Present spacing`. The mean and worst errors measure how far the
real Present returned from the midpoint of the two generated returns, in
microseconds. Lower values indicate more even spacing. A stall can still
delay the next game frame and raise the measured error.

`LARP_LAZY_PIPELINES=1` defers unused graphics pipelines. Cold runs can
stutter when new materials first appear.

For a repeatable camera turn, point `LARP_INPUT_LIVE` to a Windows path
and append `stick r 0.4 0` and `+3s stick r 0 0` on separate lines.
The file is read from its initial end. With `LARP_CAPTURE` set to a
Windows directory, creating a file named `now` there requests a PNG.
Leave captures off for timing. Keep the game window visible.

For Apple's separate [Metal Performance HUD](https://developer.apple.com/documentation/xcode/customizing-metal-performance-hud),
set `MTL_HUD_ENABLED=1`. The launcher requests FPS, GPU time and frame
interval in the top right, at 0.13 scale and 0.7 opacity. Triple-click the
HUD to adjust it live. To include the graph at launch, set
`MTL_HUD_ELEMENTS=fps,gputime,frameinterval,frameintervalgraph`.
Custom settings take precedence and `MTL_HUD_CONFIG_FILE` bypasses the
layout defaults. Interval logging still uses `MTL_HUD_LOG_ENABLED=1`.

On Mac, Option+Return toggles borderless fullscreen. The game keeps its
aspect ratio and uses black bars where needed. Resizing or tiling the
window fits the client area to `LARP_RESOLUTION` (or the swap chain
size if unset). Option plus the left or right arrow fits the
window into half of the current display's work area. Up fits the whole
work area and down centers the original output size or scales it down
to fit. These controls change presentation only. For example, a native
1080p game remains 1920×1080 in F9 even on a 3024×1964 display.

Use `./start-macos.sh --play --output auto` to request the main panel’s
native pixels at launch. If the display has no native mode flag, the
launcher uses the current mode’s pixels. With the Rosetta launcher,
`--output auto` or `LARP_RESOLUTION=auto` uses the same detection.
If the display exceeds the heap or dimension limits, auto reports a
smaller output with the same aspect. Explicit sizes are never reduced
by the launcher. An explicit numeric `LARP_RESOLUTION` takes priority
over auto on Rosetta.
Moving the window keeps the selected output until the next launch.

Set `LARP_PERF_OVERLAY=1` to start with the full F9 statistics panel.
With `LARP_CAPTURE_OVERLAY=1`, diagnostic PNGs include the panel.
`LARP_CAPTURE_SCENE=1` takes precedence and omits all HUD elements.
Capturing a frame can cause a hitch and interrupt interpolation.

### Story dialogue and audio stutter

The decoder fills available XMA output blocks before working ahead on
future frames. Decode-ahead resumes once the ring is full.
To compare the earlier order, use `LARP_XMA_REFILL_FIRST=0`. This affects
XMA voices only. The title also uses Opus.

For [audio stutter reports](https://github.com/mathiash98/vodka-macos/issues/3),
check whether the music breaks up only during pipeline loading or also in
the world. Use the same save, output device and preset. Quit between tests.
With CrossArch, start with timing counters and then change one setting at a time.

```sh
LARP_AUDIO_TIMING=1 ./start-macos.sh --play
LARP_AUDIO_TIMING=1 LARP_PIPELINE_WORKERS=6 ./start-macos.sh --play
LARP_AUDIO_TIMING=1 LARP_MACOS_STEREO=1 ./start-macos.sh --play
```

The second command requests six pipeline workers. Check the original count
in `host pipeline workers: started` first. Fewer workers may leave more CPU
time for audio, but can extend loading and change gameplay compilation.
Full prewarming stays enabled. The third command requests stereo on the
current endpoint. If that fails, the usual initialization runs. Neither
changes macOS sound settings. Omit these overrides to restore the defaults.

The launcher prints the path to the CrossArch play log. For the standard
Rosetta path, replace `--play` with `--quick-start` and record the terminal
output instead.

Look for `audio timing` about every five seconds during gameplay. Include
the lines before and after the noise, the output device, and the approximate
time you heard it. The report contains counters only. It records no sound.

For a short summary, choose a start time just before the dialogue in your
log. Use the timestamp's time zone, for example `Z` for UTC.

```sh
python3 tools/macos/rates.py game.log --start 2026-12-13T15:41:50Z --seconds 30 --audio
```

Only complete audio intervals within the selected frame samples are
shown. Each row counts frames longer than 100 ms ending in that interval.
The summary also flags an audio output initialization during a long frame,
even in older logs without timing counters. Timing overlap alone cannot
identify the cause of a stutter.

- Opus and DSP maxima include queue time in microseconds. The
  `over_block` counts use one 256-sample mixer interval at 48 kHz
  (5.33 ms) as a reference. Jobs can span different numbers of blocks.
  `dsp_overlap` counts new blocks submitted with previous work still
  outstanding on the same stream.
- `xma_empty` counts reads leaving a ring empty while the decoder still
  had input. `xma_bad` counts decoding errors. `xma_peak` is the largest
  absolute PCM sample in blocks written during the interval. Older logs
  without peak measurements show `n/a`. Pass and
  rest times are maxima in microseconds. The decoder requests a 2 ms rest.
- These counters cannot confirm an output underrun in Wine or Core Audio.
  With the CrossArch audio driver, look for `vodkaaudio: output ran dry`.
  `LARP_AUDIO_BUFFER_MS` only controls XMA decode-ahead. Leave it unchanged
  for this comparison. Both test options are off by default.

For unattended tests, `LARP_MACOS_MUTE=1` mutes the default Wine audio
session for this process while keeping the audio clock active. Launch stops
if the session cannot be muted. The system output volume stays unchanged.

Record stdout and stderr together. After verifying active gameplay, pass
the UTC timestamp where that interval starts to the rate reporter.

```sh
python3 tools/macos/rates.py "$LOG" --start "$START_UTC" --seconds 60 --target-fps 30
```

Use `--target-fps 30` for 30 game FPS and 60 successful presents per second,
or `--target-fps 25` for 25 and 50. The report sums the durations of samples
below each threshold and gives the longest stretch of consecutive misses.
It compares unrounded rates, so a sample at 29.99 counts as below 30.
Samples last about a second and can hide individual slow frames. Check the
hitch counts too. Successful presents measure submissions to the swap chain.
The log does not measure when a frame reaches the display.

For a running route with camera movement, add `--draw-range 4000 8000`.
The report keeps the full interval and all its hitches, then shows how
much time fell below, inside and above the range. It also reports the
longest stretch outside the range and the rates for in-range samples.
Each draw count is an average over about a second. A camera pointed at
the ground can inflate FPS, so check the view and compare coverage on
the same route before attributing a gain to a change.

Add `--queues` to see how long both host queues were empty per game frame.
The next line shows how much of that time the submission thread spent
working. A large overlap points to command preparation or copy-back.
A small overlap leaves gaps to investigate in the title or other threads.
The GPU wait counter measures a separate interval and can overlap other
work. These fence timings estimate queue occupancy. Use a Metal trace
to measure GPU execution. Older logs may only report the empty time.

### Startup timings

Use `python3 tools/macos/rates.py "$LOG" --startup`.
Times start at the Wine host banner, after launcher setup and any offline
prewarm. Only observed milestones appear. An automatic Player A confirmation
can precede more loading. First successful interpolation tells you when
frame generation worked, which can precede player control. These are elapsed
times and include overlapping work such as streaming and shader compilation.
If the game has disabled camera look at the first successful interpolation,
the reporter also checks for an unlock within the next 30 seconds. It ignores
earlier unlocks during loading. Camera input can resume at a different time
from character movement.

On an M5 Pro with 48 GB, two Series S launches used copies of the same save,
the same 3,560-entry draw history and automatic Player A confirmation.
Keeping the intro took 57.00 s to first interpolation and 64.37 s to camera
unlock. With `./start-macos.sh --quick-start`, those times were 44.78 s and
52.07 s. The intro accounted for about 12 seconds in that comparison.
Allow additional time for a first build or a cold shader cache.

With hardware ray tracing and selective compilation, quick start can
queue optional pipeline predictions while the world loads. The report
lists these separately from the initial wait. The total includes any
recovered draws queued from local history.
The driver may still be compiling some of them when the count appears.
Use `LARP_MACOS_OVERLAP_PREWARM=0 ./start-macos.sh --quick-start` to
keep the intro skip and Player A confirmation with the old scheduling.

In a later quick-start comparison on the same Mac, both runs used
1280×720 rendering, 1920×1080 output, a 30 FPS cap, F9, a copied save
and the same 3,560-entry draw history. With overlap disabled the pipeline
wait took 2.74 s and camera look unlocked at 48.30 s. With overlap enabled
the wait took 1.61 s and camera look unlocked at 46.78 s. The second
schedule queued 432 predictions at the barrier and 1,152 during streaming.
These are single runs per setting. Loading time varies between runs.

To compare VODKA's translated shader caches, two more quick starts
used the same build, copied save, asset caches and 3,568-entry
draw history on this Mac. Both used Series S at native 720p, hardware
ray tracing, F9 and a 40 FPS cap.

| Elapsed time or duration | Empty shader cache | Warm shader cache |
|---|---:|---:|
| Player A confirmed | 17.14 s | 16.56 s |
| Time spent waiting for pipelines | 117.25 s | 0.965 s |
| Camera look unlocked | 167.91 s | 47.08 s |

The pipeline wait is part of the total. Both runs queued all 80 recovered
draws during streaming. These timings come from one run per cache state.
The cold run had one pipeline outstanding for at least 35 seconds.
Keep the shader cache between launches to avoid repeating translation.

The translator now reuses its analysis of which values are identical
across lanes when it retries the same shader with the same control flow.
On this Mac, translating 11 ray-tracing resolve shaders serially in a
native test averaged 34.19 s before and 18.05 s after the change. Both
runs of each build produced byte-identical DXIL for all 11 shaders.
The game translates several shaders in parallel, so these timings
cannot be subtracted directly from launch time.

This translator update changes the cache key. Allow extra time on the
first launch. Repeating the native 720p test above after the update gave
the following results using a fresh translated shader cache and then a
copy of the resulting cache. Other caches and the starting draw history
were the same. These are individual runs, and cold starts vary.

| Elapsed time or duration | Empty shader cache | Warm shader cache |
|---|---:|---:|
| Player A confirmed | 16.35 s | 16.50 s |
| Time spent waiting for pipelines | 62.63 s | 0.96 s |
| Camera look unlocked | 110.94 s | 46.62 s |

To see how much work continues after the account picker, run this after
setup. The first command builds a separate diagnostics binary, launches
the game and writes the log. Close the game before reading the report.

```sh
VODKA_PROFILE=diag LARP_PERF_OVERLAY=1 \
  LARP_LOG=info,larp_hle::modules::dstorage=debug \
  ./start-macos.sh --quick-start >target/macos-startup.log 2>&1
python3 tools/macos/rates.py target/macos-startup.log --startup
```

The reporter includes DirectStorage batches logged before the first successful
interpolation. With the default four storage workers, two consecutive 5.1 s
windows after the picker covered 50,208 requests for 2,967.2 MB of
destination space with no failures.
Destination size includes decompressed data. Disk reads can be smaller,
and the game can reuse that memory. The last partial window can be missing.
Use a regular build for FPS comparisons because diagnostics adds overhead.

In another diagnostic run, Player A was confirmed at 17.29 s. Five full
storage windows from 17.36 s to 42.82 s covered 77,057 requests for
4,476.5 MB of destination space, including 4,060.4 MB for zlib requests.
The first interpolation succeeded at 46.11 s and camera control returned
at 53.43 s. Loading continues after the picker, and those byte counts
alone cannot tell us how much time was spent waiting for storage.

With the same diagnostics binary, copied save and pipeline history, camera
look unlocked at 54.66 s with four storage workers, 54.22 s with eight and
54.10 s with twelve. A single run per setting cannot establish a reliable
speedup. These worker counts apply to asset streaming, independently of
the pipeline compiler.

### Series S output size comparison

On a 48 GB M5 Pro with a 20-core GPU, these windowed runs used Metal 3,
hardware ray tracing, MVFG 2×, F9 and the Metal HUD. The 40 FPS game cap
left room to measure performance above 30. Each run started from a copy
of the same save and a 3,560-entry draw history, with the character running
in circles while the camera turned. Traffic and draw counts varied.

| Render → output | Seconds | Game FPS | Successful presents/s | Game FPS P5 | Intervals >100 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1280×720 → 1920×1080 | 65.09 | 26.72 | 53.43 | 25.65 | 0 |
| 1280×720 → 1280×720 | 55.00 | 28.74 | 57.49 | 27.35 | 0 |
| 1280×720 → 1280×720 | 63.06 | 28.38 | 56.77 | 26.55 | 1 |

The 173 ms hitch on the repeat coincided with a first-use graphics
pipeline wait. Native 720p reduces output detail and keeps the same
internal resolution. Try it with
`LARP_PERF_OVERLAY=1 ./start-macos.sh --quick-start --output 720p`.
The default remains 1080p output. These short samples don't establish
sustained performance in other locations.

### Sharper picture without an upscaler

The title's output can be larger than the display: with
`LARP_RESOLUTION=2560x1440` and borderless fullscreen the picture is
downsampled to a 1080p display. The `scene_scale` option (F10 Advanced tab,
`LARP_SCENE_SCALE`, or the settings file) sets the size the scene is drawn at
before the title's own temporal AA, as a part of the output (stock 2/3). It
needs no upscaler, is off by default and only patches the known title build.
For example, `LARP_SCENE_SCALE=0.58` at 2560x1440 draws the scene at
1484x835. Raising `LARP_KEPT_MIPS_MB` keeps sharper texture levels resident
and costs memory: the runs below used 8192; 2048 to 3072 is a starting point
on 24 GB.

Measured on an M4 Max with a 1080p display and `LARP_KEPT_MIPS_MB=8192`
(scale below 2/3 shrinks the largest render size with it):

| Profile | Output | Scene scale | Game FPS | Notes |
| --- | --- | ---: | ---: | --- |
| Series X | 1440p | 2/3 (stock) | about 20 | 9 min |
| Series X | 1080p | 1.0 | about 19 | 3 min, softer than 1440p output |
| Series X | 1440p | 0.58 (1484x835) | about 22 | 6 min, largest render size left at 2/3 |
| Series X | 1440p | 0.5 (1280x720) | about 25 | 5 min, visibly soft |
| Series S | 1440p | 0.58 (1484x835) | about 25 | 43 min, 0 GPU errors |

### Profiling GPU work between MetalFX passes

With the game in motion, record a short Metal System Trace for its process.
These commands assume one running VODKA instance, Xcode and a configured
checkout. Keep the recording local. Capturing can cause severe hitches.
Use a separate run without tracing to measure gameplay FPS.

```sh
pid=$(pgrep -x vodka.exe)
trace=$(mktemp -d target/metal-trace.XXXXXX)
xcrun xctrace record --template 'Metal System Trace' --attach "$pid" \
  --time-limit 6s --output "$trace/game.trace"
xcrun xctrace export --input "$trace/game.trace" \
  --xpath "/trace-toc/run[@number='1']/data/table[@schema='metal-gpu-intervals']" \
  --output "$trace/gpu.xml"
python3 tools/macos/metal_intervals.py "$trace/gpu.xml" --pid "$pid" --blits
```

The reporter uses consecutive MetalFX temporal preprocessing passes as
boundaries. It requires the `MetalFX_Temporal_BBR_PreProcessing` label.
These intervals measure GPU work between passes. They cannot establish
display cadence. The first and last partial intervals are excluded.
Render includes vertex and fragment work. Concurrent intervals within
each category count once. Categories can overlap, so avoid summing them.
Rows marked “alone” count only the time with no other category active
for the game. Removing work can also change the scheduling of other passes.

The optional `--blits` report checks for
[resource copies between GPU passes](https://developer.apple.com/documentation/xcode/gaining-performance-insights-with-metal-performance-hud).
It counts each numbered blit once in the interval where it first ran.
“Between passes” counts a single blit immediately preceded and followed
by numbered compute or render commands in the same Metal command buffer.
“Between compute” counts the subset with compute on both sides. GPU
execution can overlap or run out of order, so the report uses command
indices. It cannot identify resource dependencies or say whether moving
a copy is safe. One blit command can include multiple D3D12 copies.

On the M5 Pro at native 720p, a windowed Series S trace with hardware RT,
MVFG 2×, F9 and a turning camera yielded 169 intervals. Median interval
length was 35.75 ms. Game GPU work occupied a median 34.98 ms, already
above the 33.33 ms budget. The two intervals over 100 ms coincide with
profiling and are included. These are encoder categories from Instruments,
so compute includes more than just ray tracing.

| GPU work | Median active ms | Median ms alone |
| --- | ---: | ---: |
| Compute | 22.51 | 20.82 |
| Render | 11.25 | 9.62 |
| Blit | 3.01 | 1.80 |
| MetalFX temporal passes | 0.68 | 0.29 |

With extended lighting views, a separate 172-interval trace on that Mac
had a median GPU active time of 33.68 ms. Median blit time was 1.46 ms
(0.71 ms alone), compute 22.46 ms, render 10.20 ms and MetalFX 0.66 ms.
This includes two intervals over 100 ms. Use runs without Instruments
for hitch counts because recording itself can interrupt the game.

At native 1920×1080, a separate Series X trace on the same M5 Pro used a
25 FPS cap, Metal 3, hardware RT, MVFG 2×, F9 and extended lighting views.
Across 116 complete intervals, including two over 100 ms, median GPU
activity was 50.92 ms. The 25 FPS budget is 40 ms. Compute occupied
34.59 ms (33.20 ms alone), render 14.32 ms, blits 2.13 ms and MetalFX
temporal passes 1.56 ms. Blits ran alone for a median 1.12 ms.
The trace had a median 83.5 blit commands per interval, including 24
between passes and 19.5 between compute commands. These counts do
not measure the cost of switching encoders. Pipeline warmup can help with first-use stalls
but leaves that sustained GPU workload in place.

In separate 63–65 s runs without Instruments, the stock shaders delivered
28.51 game FPS. Using a single traversal call in opaque triangle queries
gave 28.73 FPS. Adding parallel material bin counts gave 28.50 FPS.
These results overlap earlier runs with stock shaders, so the runtime
keeps the existing shaders.

### Series X at native 1080p

On the M5 Pro, two windowed runs used the same copied save, running
in circles while turning the camera. Both had F9, hardware RT, MVFG 2×,
Metal 3 and a 25 FPS cap. The second run reused the first run's shader
cache. Draw counts varied, so this comparison cannot isolate a cache effect.

| Duration | Game FPS | Game FPS P5 | Successful presents/s | Game frames over 100 ms | Metal HUD intervals over 100 ms |
|---|---:|---:|---:|---:|---:|
| 95.65 s | 18.17 | 15.84 | 36.34 | 2 | 1 of 3,349 |
| 75.90 s | 19.10 | 18.04 | 38.21 | 0 | 0 of 2,828 |

The two slow game frames took 105 and 123 ms. Both logged zero pipeline
wait. D3DMetal reported nine pipeline compilation failures in each launch
and treated those pipelines as no-ops. Visual impact is unverified.
Both runs generated one picture per game frame. No full rate sample
reached the 25 FPS target.

#### Optional pacing for 120 Hz displays

If movement looks uneven on a 120 Hz Mac display, try

```sh
LARP_MACOS_PACING=refresh LARP_PERF_OVERLAY=1 ./start-macos.sh --quick-start --console series-x --render-mode native --fps 25
```

This mode uses the [DXGI sync interval](https://learn.microsoft.com/en-us/windows/win32/api/dxgi/nf-dxgi-idxgiswapchain-present)
to request two display refreshes for the generated picture and three
for the real picture. It applies only to MVFG 2× when the estimated
game frame time is at least 46 ms and Wine reports a 120 Hz display for
the game window. The presenter checks the display at most once a second.
Five refreshes take 41.67 ms, so the 46 ms cutoff leaves room to return
to regular pacing as rendering approaches 25 FPS. An explicit
`LARP_VSYNC` setting disables this option. If the driver rejects the
intervals, the presenter falls back to regular pacing. Omit
`LARP_MACOS_PACING` to restore the default.

A 138.52 s Series X run on the same M5 Pro rotated four settings in
four-second blocks during movement. The table uses complete
[Metal HUD](https://developer.apple.com/documentation/xcode/monitoring-your-metal-apps-graphics-performance)
batches within each block, excluding the first 600 ms after each switch.
Variation is the mean absolute difference between each interval and
its block average. The game FPS column uses complete rate samples.

| Refreshes requested (generated / real) | Game FPS | HUD intervals | P5–P95 (ms) | Variation (ms) |
|---|---:|---:|---:|---:|
| Default | 18.42 | 750 | 16.67–41.67 | 10.34 |
| 2 / 2 | 18.66 | 721 | 16.67–41.67 | 10.22 |
| 2 / 3 | 18.70 | 646 | 25.00–33.33 | 3.28 |
| 3 / 2 | 18.50 | 677 | 16.67–41.67 | 10.09 |

The 2 / 3 request improved spacing in this trial. Scene complexity
varied across blocks. The small FPS differences do not establish a
rendering speedup. Input latency was not measured.

With the 46 ms cutoff enabled, a separate 88.47 s run averaged
18.63 game FPS and 37.26 successful presents/s. Across 3,211 Metal HUD
intervals, P5 was 25.00 ms, P95 was 33.33 ms and the longest was
58.33 ms. No game frame exceeded 100 ms. This run still missed the
25 FPS target and had the same nine driver compilation failures.

### Reading gameplay measurements

The gameplay reporter uses full consecutive intervals and elapsed time. Only
plain S_OK presents contribute to the real and generated counts. Recorded
builds measure CPU command recording. Confirm hardware activity and display
timing independently in a GPU capture and Metal System Trace.
Render FPS P5 and P95 describe the roughly one-second rate samples.
Hitch counts use individual game-frame intervals and overlap. A frame
longer than 500 ms also counts toward the 250 and 100 ms totals.
Older logs without those counters omit the hitch line. The reporter
rejects known Metal queue faults and device loss before or during the
sample, since Present can return success after the GPU stops executing work.
Use a separate log per launch. Check `macOS frame interpolation succeeded`
for the actual backend.

To check the spacing of pictures as well as throughput, enable
[Apple's Metal HUD logging](https://developer.apple.com/documentation/xcode/monitoring-your-metal-apps-graphics-performance)
and keep stderr in the log. In a second terminal, run `date -u +%FT%TZ`
when gameplay begins. Set `START_UTC` in the first terminal to that time
after closing the game and before running the reporter.

```sh
mkdir -p target
MTL_HUD_ENABLED=1 MTL_HUD_LOG_ENABLED=1 MTL_HUD_ALIGNMENT=topright \
  LARP_PERF_OVERLAY=1 ./start-macos.sh --quick-start --output 720p --fps 30 \
  >target/macos-spacing.log 2>&1
```

```sh
python3 tools/macos/rates.py target/macos-spacing.log --start "$START_UTC" --seconds 60 --target-fps 30
```

For Series X at native 1080p, replace `--output 720p --fps 30` with
`--console series-x --render-mode native --fps 25` and use
`--target-fps 25` in the report. Verify `input=1920x1080 output=1920x1080`
in the first frame log. The timing target is 40 ms per game frame and
20 ms between pictures with 2× generation.

The Metal HUD line reports percentiles of individual present intervals
in milliseconds. With generated frames and a 30 FPS game target, the
report also gives the average absolute difference from 16.67 ms per
picture. Alternating 8.33 and 25 ms can average 60 pictures per second
while missing that spacing by about 8.33 ms each time.

The HUD logs batches that can have gaps or overlap. The reporter uses log order
between accepted game samples and skips the first batch to avoid including
earlier activity. These are sampled Metal intervals. They don't identify
which picture was generated or give an exact count of displayed frames.
The maximum and count over 100 ms include gaps with zero GPU time.
Check those against a Metal System Trace. The separate game hitch
counters measure how long the game took between frames.

The same rate lines include draw counts and per-frame averages in
milliseconds. They cover submission preparation, CPU waits for the GPU,
deferred command lists, frame events and pipelines, and time in the frame
generation call. These measurements overlap across threads. The GPU wait
field measures blocked CPU time. Setting `LARP_HITCH_MS=0` disables these
timers and the log shows `timing_enabled=false`.

To check queue use, compare `compute_lists` with `frames` on each line.
It counts command lists sent to the second host queue during that interval.
An enabled compute queue can still receive zero lists. The game's original
five recording threads (`LARP_SUBRENDER_WORKERS=5`) leave its async compute
switch alone. The eight-thread patch disables that switch to fit the game's
context slots. `LARP_ASYNC_COMPUTE` controls the host queue type independently.

`queues_empty_avg_ms` estimates time per frame with neither queue occupied.
`both_queued_avg_ms` counts time when both queues had outstanding work and
neither was waiting on the other. `graphics_wait_compute_avg_ms` and
`compute_wait_graphics_avg_ms` measure the two wait directions. These use
the same fence samples as F9. A backlog can keep both queues occupied even
when the GPU executes one at a time.

To test direct uploads on Apple silicon, run
`LARP_HEAP_DIRECT=1 LARP_OBJECT_DIRECT=1 ./start-macos.sh --quick-start`.
Each switch works independently and defaults to off. The first requests
a CPU-mapped graphics heap and the second requests mapped buffer objects.
Both use the same shared storage properties as VODKA's other mapped Mac
buffers. If allocation or mapping fails, the usual upload path remains
available. Writes that could race work in flight still go through the queue.
The log reports MB written in place and MB queued per frame. This avoids
an extra transfer for eligible data. The game and renderer still keep
separate copies, so the F9 title memory figure need not shrink.
In a 65-second moving-camera run on the M5 Pro, both switches together
wrote 40.9 MB per game frame in place. Submission preparation averaged
2.78 ms versus 3.60 ms with normal uploads. The two runs differed in draw
count and averaged 26.02 and 26.72 game FPS respectively. This test
showed no FPS gain.

To compare CPU scheduling on the same save and route, try
`LARP_MACOS_FRAME_PRIORITY=1 ./start-macos.sh --quick-start`. This requests Wine's
`THREAD_PRIORITY_HIGHEST` for the GPU completion relay and the presentation
timer thread. The log records whether Wine accepted each request. macOS
chooses the cores. The default keeps the existing priorities. Compiler
workers and audio threads keep their priorities in both runs.

The command-list scheduler uses the [upstream 0.7 changes](https://github.com/skuza-oss/vodka/commit/ad61e45734ef790fe2de3f16e425eb566e48fc2d)
for deferred translation. A submitter waiting for a complete list is
notified at close, before buffer recycling. Calls that need an intermediate
result still receive progress notifications. Graphics and compute lists
use separate pools when asynchronous compute is active. Queues now
register their first pending fence wait, and delayed signals keep the
fence alive until completion.

With `--play`, set `LARP_MACOS_DIRECT_RECORDS=1` to test reading descriptor
records one at a time on CrossArch. Each 32-byte record still checks for a
concurrent writer and retries if needed. This avoids building a temporary
list of counters. It does not change the shader cache. Leave it unset for
the default batched reads. Compare the same warm route with tracing off.

Use `LARP_THIN_TRACE_MS=3` to log submissions that take at least 3 ms.
With `--play`, both the priority and trace settings pass through to the
game. Probes and paired translator comparisons ignore them. In
`hitch_report.py`, `thin_wait` covers the whole call, including translation
the caller performs itself. When complete submission records are available,
`logged_submissions` breaks down only calls meeting the threshold. It sums
the caller's timers and divides by native frames in the selected window.
`inline` covers translation on that thread and `sleep` covers time waiting
for a worker. The last worker's timeline overlaps that wait.

If a single chunk dominates the wait, add `LARP_THIN_COMMAND_MS=50`
to identify individual commands taking at least 50 ms. This reads the
clock for every translated command, so disable it for FPS comparisons.
The report ranks command types by their longest individual logged call.
The reported frame is the current frame at completion. Commands on
separate workers can overlap each other and the caller's wait.
For named list workers, `slow_worker_overlap` estimates the wall time covered
by logged commands and the portion with two or more workers active. It uses
completion timestamps and durations for commands ending inside the window.
It excludes inline work and cannot distinguish CPU work from a shared wait.

To test the cost of changing worker priorities under Wine, set
`LARP_THIN_PRIORITY=normal-unthrottled`. This keeps the same power request
but skips the default per-recording priority boosts. Leave thread placement
to macOS. Disable tracing for both timed runs.

For separate scheduling comparisons, `LARP_THIN_EARLY_PRIORITY=1` lets workers
pick up work blocking the current submission between chunks, and
`LARP_THIN_LARGEST_FIRST=1` prioritizes recordings with more outstanding
chunks. Both are on by default. Neither changes the GPU submission order.
Wine list and pipeline workers reserve 64 MiB of stack address space per
thread by default. `LARP_WORKER_STACK_MB=0` restores Rust's default.

## Local checks

With the verified Microsoft compiler installed by setup, this headless
test renders a bar moving eight pixels per frame on D3DMetal. It checks
the four-pixel midpoint on two successive frames by reading the output
back from the GPU. It also checks that input slots still held by a list
are never recycled. The tiled comparison checks both the filled motion
field and the output image against the original passes at an odd size,
native 720p and 1080p, and 720p input with 1080p output. The SDR comparison
holds the tiled pass constant and checks fractional motion and a
translucent background.
The output and motion field matched byte for byte at all four sizes on
an M5 Pro with D3DMetal 4.0b3 in both Metal modes.

Median milliseconds per interpolation across six batches of five, from
submission through fence completion, on that Mac were as follows.
These timings exclude gameplay and display.

| Render → output | Metal 3 general → SDR | Metal 4 general → SDR |
| --- | ---: | ---: |
| 1280×720 → 1280×720 | 0.470 → 0.416 | 0.532 → 0.458 |
| 1280×720 → 1920×1080 | 0.704 → 0.553 | 0.701 → 0.550 |
| 1920×1080 → 1920×1080 | 1.065 → 0.937 | 1.079 → 0.947 |

The depth tile test varies motion on opposite sides of a depth edge.
It compares the dilated vectors, filled motion field and generated image.
All bytes matched the direct reads on the same Mac in both Metal modes,
including a 193×99 case with partial groups and non-inverted depth.
With the SDR resolve enabled, median submission-to-fence times across
16 batches of five interpolations were as follows, in milliseconds.

| Render → output | Metal 3 direct → tiled depth | Metal 4 direct → tiled depth |
| --- | ---: | ---: |
| 1280×720 → 1280×720 | 0.411 → 0.401 | 0.398 → 0.382 |
| 1280×720 → 1920×1080 | 0.552 → 0.530 | 0.561 → 0.537 |
| 1920×1080 → 1920×1080 | 0.927 → 0.895 | 0.941 → 0.910 |

```sh
D3DM_MTL4=0 VODKA_TEST_FXC=1 tools/macos/test-wine.sh -p larp-gpu --lib -- mvfg::tests dlssfg::tests --include-ignored --test-threads=1 --nocapture
```

To check the 2× presentation path, run the following with `D3DM_MTL4=0`
and again with `1`. The single-draw comparison with separate blending
allows one code value of rounding per channel at 1080p. The separate
HUD sampling test compares both pictures with a full 4K HUD copy and
requires an exact match in every channel at 720p and 1080p. The timing covers
submission through fence completion for batches of 16 picture pairs.
It excludes interpolation, the swap chain and display timing.

```sh
D3DM_MTL4=0 VODKA_TEST_FXC=1 tools/macos/test-wine.sh -p larp-gpu --lib -- dlssfg::present_test --include-ignored --nocapture --test-threads=1
```

Run from the checkout root. The first build compiles the replacement HLSL
and links a release binary. Initializing a fresh prefix can take a minute.

```sh
tools/macos/probe.sh
tools/macos/smoke.sh
tools/macos/vodka.sh config
tools/macos/vodka.sh inspect "$PWD/target/macos/probe.exe"
tools/macos/test-wine.sh -p larp-core -p larp-shader --lib
```

- The probe first verifies a native Metal blit on the Mac, then enumerates
  the first DXGI adapter and creates a D3D12 device under Wine. It submits
  a 4 KiB copy, polls the queue fence for up to ten seconds and checks the
  returned bytes. D3DMetal reports AMD Compatibility Mode on this Mac.
  Wine on Darwin skips PC vendor tuning, discrete VRAM size heuristics,
  NVIDIA cache trimming and Proton pipeline configuration.
- The CLI wrapper builds `target/x86_64-pc-windows-gnullvm/release/vodka.exe`.
  Absolute Mac paths passed as separate arguments become Wine Z: paths.
  The existing Rust package name is `larp`. The wrapper uses x86-64-v3
  and enables Rosetta AVX reporting.
- The test wrapper forwards Cargo test options. Tests and the Windows
  probe use a separate prefix from CLI runs. The corresponding native
  check is `PATH="$HOME/.cargo/bin:$PATH" cargo test --locked -p larp-core -p larp-shader --lib`.
  The optional Microsoft DXIL validator requires Windows or Wine.

## Dependencies and state

Use rustup with the pinned toolchain and gnullvm target, Xcode command line
tools, Homebrew LLVM, lld and mingw-w64, Rosetta, and a Wine tree with the
full D3DMetal 4.0b3 or later redistributable. The scripts select `WINE`
(an absolute path to bin/wine), then `target/wine-cx/bin/wine`, then the
sibling zzoko-larp-macos GPTK4 tree. For a CrossOver layout the scripts
use the signed wineloader directly with the selected tree's GPTK libraries.
They don't configure or reuse an existing CrossOver bottle.

The default runtime home is `~/.cache/vodka-macos`. Keep it outside the
checkout. Preserve `data/` when clearing caches. Set `LARP_MACOS_HOME` to
an absolute Mac path to relocate the whole directory. `WINEPREFIX` and
`LARP_TEST_WINEPREFIX` override the CLI and test prefixes individually.
Explicit `LARP_CACHE_DIR`, `LARP_DATA_DIR` and `LARP_SHADER_REPLACE` values
must be Windows paths. By default the wrapper separates caches by
D3DMetal version. VODKA also keys pipeline blobs by the Wine host and
the framework version supplied by the wrapper.

The compiler drivers, DXC bridge, Rosetta fixture, shader fixes, live
input and MetalFX integration are adapted from the GPL-3.0
larp-macos tree at c97f36cc. No Wine or Apple binaries are vendored.

## Metal validation

Consult [Metal ray tracing](https://developer.apple.com/documentation/metal/accelerating-ray-tracing-using-metal)
and [MetalFX interpolation](https://developer.apple.com/documentation/metalfx/mtlfxframeinterpolator)
for native controls. Use the [Metal device and command APIs](https://developer.apple.com/documentation/metal)
and [Apple's feature tables and shading language specification](https://developer.apple.com/metal/resources/)
when checking capabilities. The probe queries unified memory and the
recommended working set on the physical Mac. That working set is advisory.
The [Simulator guidance](https://developer.apple.com/documentation/metal/developing-metal-apps-that-run-in-simulator)
applies to simulated device platforms. Use the target Mac for graphics
correctness and performance measurements.

[WWDC23 session 10125](https://developer.apple.com/videos/play/wwdc2023/10125/)
covers resource bindings, residency and synchronization. The native probe
uses directly encoded buffers with default hazard tracking and waits for
completion before CPU access. Bindless resource lifetimes, queue ordering
and translated rendering still need separate tests.

Keep native Mac integrations in `tools/macos` or a dedicated backend module.
For [Apple GPU storage modes](https://developer.apple.com/documentation/metal/choosing-a-resource-storage-mode-for-apple-gpus),
use shared buffers for data the CPU updates and the GPU consumes. Keep
GPU-only scratch private where possible. Before removing a snapshot, check
whether the game can overwrite its source before the last GPU read. Follow
[Apple's synchronization guidance](https://developer.apple.com/documentation/metal/synchronizing-cpu-and-gpu-work)
and verify ownership through completion on the target Mac.

### GPU stalls during driving

The Mac launcher enables two ray-tracing checks backported from
[VODKA v0.7.0](https://github.com/skuza-oss/vodka/commit/ad61e45734ef790fe2de3f16e425eb566e48fc2d).
The same patch corrects invalid synchronization scopes on texture barriers.
The launcher keeps hardware ray tracing enabled.

For a crash comparison, run `LARP_RT_MISS=faulting sh ./start-macos.sh --quick-start`.
This option follows the shadow tests in larp-macos. It runs the miss path
for RaytraceShadows_Mixed, RaytraceShadows_Shared and LaserLightShadowRaytracing.
Shadows can look blocky or disappear. Other ray queries, including reflections,
are unchanged. This is an experimental workaround. The three shaders have
not been established as the cause of every hang.

For a narrower test, set `LARP_RT_MISS` to one or more of
`0873f80dd84a3c5c`, `51ada146938b49a2` and `32ed072b9f845048` separated by
commas. Set it to `0` or leave it unset for full tracing. The log shows
`macOS shadow fallback` at load time and `shadow-miss` in the selected
shader paths. Use the same save, route and Metal version for comparison.

- `LARP_DROP_UNBUILT_RT=1` skips a dispatch that needs an unbuilt acceleration
  structure. A lighting effect can be absent until the structure is ready.
- `LARP_GUARD_RT_DISPATCH=1` bounds indirect work for the known ray-traced
  lighting programs on the GPU. It preserves the original argument buffer.

Set one switch to `0` at a time for comparisons with the same save, route
and cache. For [issue #2](https://github.com/mathiash98/vodka-macos/issues/2),
record the first Metal error and the lines around `relay still waiting for
GPU fence`. The Mac watchdog checks the actual fence on every wake. If
the event is missing or registration fails, it checks after 4 ms and
gradually backs off to 250 ms. A late event for an older submission
cannot reset the deadline. `GPU fence reached despite event timeout`
reports completed work that the waiter found on a timed check. A single
such line can also mean the GPU completed just as the wait expired.

The Mac launcher
sets `LARP_CARD_WAIT_BOUND_S=15` to leave time for suspension before the
title can fail at 20 seconds. Set it to `30` to restore the previous
timeout. This trades away recovery from waits of 15 to 30 seconds.
A wait alone cannot identify the shader or command that stalled. The Mac
watchdog checks the fence before using synchronous readbacks, including
when an earlier event arrives late. Device removal cannot count as successful
completion. Once Metal reports `SubmissionsIgnored`, rising fence values and
presentation counts alone no longer establish that the picture is updating.

On macOS, a refit can change the size of a compacted acceleration
structure. With dedicated buffers, VODKA clones the full refitted
structure when the only size available predates the refit. This can
use more GPU memory. Static geometry can still be compacted. A stall
report now includes completed and submitted upload and tile fence
values alongside the graphics and compute fences.

If the screen freezes while the fences keep advancing, check the log for
`swap chain Present returned success after the GPU wait bound`. The
launcher reports this on both the normal and frame generation paths.
To request a suspend-save and exit after **two consecutive** slow
successful calls, set `LARP_MACOS_PRESENT_WATCHDOG=1`. Each call must
last at least `LARP_CARD_WAIT_BOUND_S` and the gap between them must be
shorter than that bound. A fast call, an error or a longer gap resets
the count. The option stays off by default because display changes can
also block presentation. It cannot detect a call that never returns.
`LARP_CARD_WAIT=report` keeps this diagnostic log-only. A zero bound
or `LARP_CARD_WAIT=off` disables the check.

### Saving on a GPU failure

When a reported GPU failure would end the process on macOS, VODKA
requests the game's normal suspend callbacks once and waits up to
three seconds. Only the game can choose to save its progress. Look
for `game save committed` and the expected save container in the log.
A completed callback alone doesn't confirm a new checkpoint. A blocked
game thread or a sudden process crash can prevent a final save.
The previous committed version stays valid until a new version commits.

## Wine server and compilation

Run `tools/macos/build-wineserver.sh` once for a local CrossOver 26.3
server. It uses the local Wine sources from WinMac and the srt54558
MacBox view-tree patch. Set `WINE_SOURCE` and `VIEW_TREE_PATCH` for other
local paths. The server and its NLS table stay in ignored build output.
The patch adds an address index to mapped views, following [the upstream
Wine change](https://github.com/wine-mirror/wine/commit/3217449b1f719c8f7a73a6de768df536495ddcbf).
Set `VODKA_VIEW_TREE=1` to start it before the signed CrossOver loader in the
default prefix on Wine 11.0-8726-g2e2f5fca349. A server already running
for this prefix stays in use until it exits. By default the launcher uses
the stock server. This does not patch ntdll or replace Wine's fault
handler. VODKA uses page guards, MEM_WRITE_WATCH, GetWriteWatch and the
loader's Rosetta rewrites. MacBox's Unix watch switch does not apply here.

### Loading crashes and live memory mappings

On macOS, VODKA keeps adjacent physical memory mappings from separate
requests in separate views. Merging them temporarily unmapped live pages
that another game thread could still be reading. This follows
[zzoko’s loading workaround](https://github.com/zzoko/larp-macos/blob/b7a7bef/macos/patches/0010-view-join-off-loading-crash.patch).
Contiguous pages in a single request still share a view. Empty placeholders
can still merge. Other platforms retain the original behaviour.

The log should show `joining live views (LARP_VIEW_JOIN) macos=true enabled=false`.
For an A/B comparison only, `LARP_VIEW_JOIN=1 ./start-macos.sh --quick-start` restores
the old behaviour. This option is independent of `VODKA_VIEW_TREE`, which
controls the Wine server's lookup cost. Separate views can increase that cost.

The same save and warm cache hit a read at address `0x38` during loading
with joins enabled and reached gameplay on the first retry with joins
disabled. This is a candidate fix. Repeated loads and longer gameplay
sessions are needed to establish reliability.

### Pipeline compilation and rendering

On macOS, the startup workers park between the menu and the second batch
of render pipelines. The title can wake the pool again while it waits at
the loading barrier. By default the pool uses the available core count,
up to 24 workers. The memory budget reserves about 8 GiB and allows one
worker per 2 GiB left. Gameplay uses 30% of that pool rounded down,
with a minimum of one worker. An 8-core Mac with 16 GiB gets 4 workers
while loading and 1 in play. An 18-core Mac with 48 GiB gets 18 and 5.
The runtime can throttle compilation further under memory pressure.

`LARP_PIPELINE_WORKERS` overrides the loading pool and
`LARP_IN_WORLD_PIPELINE_WORKERS` overrides the gameplay limit within
that pool. Set `LARP_LAZY_PIPELINES=0` to
replay the full graphics pipeline list. The default uses selective startup.

A first windowed test on D3DMetal 4.0b3 at 1920×1080 created the MetalFX
interpolator with 1920×1080 input, recorded DXR builds and produced
interleaved generated and real presents. Mesh outputs exceeded Metal's
32 KiB limit and a Metal 4 queue reported a GPU address fault. The
follow-up uses `D3DM_MTL4=0`, still with DXR enabled, plus mesh output
reordering and a barrier after clearing the luminance histogram. A short
peak of 30/60 while pipelines are missing cannot establish stable gameplay.

The windowed macdev run with the updated Capri profile and Metal 3
reached the nighttime shop. The pool made 3,213 startup pipelines in
about 88 seconds including the quiet interval. The later render-phase
wait began with 291 jobs and took 3.35 seconds. These queue sizes differ
from earlier runs, so those timings cannot isolate the worker speedup.

From 21:34:16 UTC on 2026-12-12, a 60.53 s in-world sample at 1920×1080
with a short camera turn recorded 1,263 real presents (20.87 FPS),
46,207 DXR builds and zero generated frames. MetalFX evaluation failed
eight times with 0xbad00000 and the fallback presented real frames only.
The scene was too dark, with some 33,792-byte mesh outputs still rejected.
This sample predates the worker wakeup fix. Repeat it after fixing these
errors before using it to compare renderer performance.

## Corrupted frames after a camera change

In the same run, the captured game frame contained repeated fragments of
the scene with intact subtitles and phone UI. The error was present before
window presentation with interpolation already off. The affected Metal 3
configuration reproduced a failure in the indirect draw budget reset.
Run `D3DM_MTL4=0 tools/macos/probe.sh` to seed two sets of ten counters,
clear one by immediate writes and the other by a copy, then compare both
with zeros after a fence. On this M5 Pro, D3DMetal 4.0b3 left nonzero
words with WriteBufferImmediate. CopyBufferRegion cleared all ten.

The Mac path now copies 40 zero bytes from immutable upload memory before
the first clamp in each recording. It uses the existing mapped budget if
the upload allocation fails. Texture UAV dimension queries used to
reconstruct descriptors also specify mip zero on Metal, following
larp-macos sections 4.25 and 4.27. The test covers the reset independently
of the title. Check a fresh launch across several camera changes and
watch for missing geometry, shadow tiles and retained fragments.

## Shader descriptor layout

For [issue #5](https://github.com/mathiash98/vodka-macos/issues/5),
`LARP_RGB32_RAW=1` enables an experimental workaround for missing Y and Z
components in three-channel 32-bit typed buffer reads on D3DMetal. It
exposes these views as raw bytes and translates the two known tile bounds
reads in `9991e29feaa26e3e` to use the same layout. This changes descriptors
for all such views but rewrites only that shader. Leave it unset for normal
play. Other consumers and Series X gameplay still need verification.

The Metal device here accepted a 2,097,152-entry view heap. Several
supplied replacements hardcode the layout of the 1,000,000-entry heap.
In particular, the raw graphics heap view was read through slot 606,783
while the host bound it at 1,703,935. The slot comes after the null
descriptor at the end of the title's region. Single and staged views
reserve 131,072 and 262,144 slots respectively.

The macOS build retains the portable replacements and builds a second
set in `target/shader-replace/wide/`. The staged source copies include
the HLSL headers. After the device probe, the loader and manifest use
the matching set. Each set has 108 DXIL containers. Check both the
`host view heaps` size and the path in the `shader replaced` lines.
The two sets must have matching shader keys, view and interface files.


## Nighttime gameplay after the descriptor fix

Two successive windowed starts reached the salon, first on a separate
copy of the imported Capri save and then on the newer local profile.
The reference run used Metal 3, hardware DXR, 1280×720 upscaled to
1920×1080, stock CrossOver server, `LARP_INFLATE=zlib` and
`LARP_INFLATE_CACHE_MB=0`. These are the launcher defaults. Other
combinations repeatedly crashed in the title while streaming. The
server and decompression changes were tested together so the cause of
those crashes remains unconfirmed. Later loads on these settings also
failed intermittently. The settings are a tested starting point, not a
fix for the crashes. For separate comparisons use
`VODKA_VIEW_TREE=1`, `LARP_INFLATE=libdeflate` or an explicit nonzero
inflate cache budget in MiB.

After several further loading crashes, a fresh DirectStorage cache and
`LARP_DSTORAGE_WORKERS=1` reached gameplay with Switch Pro input before
the memory mapping fix. The cache and worker count
changed together, so this single run cannot establish which helped.
Existing caches and saves are left in place. A 60.45 s gameplay interval
in that run recorded 1,351 real and 1,342 generated successful presents
(22.35 game FPS, 44.55 total presents/s) and 26,143 recorded DXR builds.

In the first run, a 60.90 s sample outside the salon recorded 1,038 real
and 1,030 generated successful presents, 17.04 game FPS and 33.96 total
presents/s. The layer recorded 44,514 DXR builds. MetalFX interpolation
returned 0xbad00000. MVFG supplied the generated pictures. The street,
pavement and shop were visible after camera turns. Metal still rejected
some 33,792-byte mesh pipelines against the 32,768-byte limit.

On the regular profile, a separate 60.48 s sample on the bench
outside the salon recorded 1,361 real and 1,357 generated successful
presents (22.50 game FPS, 44.94 total presents/s) and 54,226 recorded
DXR builds. The stationary bench and moving street samples have different
workloads. Neither met the 30/60 target. These rates count successful
API calls, without measuring display scanout. The captures show the
game's rendered frames, so interpolation artifacts need a separate check.


### Puddles, vehicles and character detail

The Mac renderer now relinks oversized mesh and pixel shader pairs using
[the mesh linker](../crates/larp-shader/src/emit/mesh_link.rs) adapted from `larp-macos` c97f36cc.
It keeps the attributes the pixel shader reads and checks resource bindings
before using the linked pair. Two `PS_PuddleDetect` pipelines went from
33,792 to 30,720 bytes. A deferred shading pair went from 34,816 to
32,768 bytes. All three fit Metal's 32 KiB limit.

The launcher uses four DirectStorage workers and waits for unfinished
geometry pipelines. First use can still cause a hitch. The first drive
saw a 144 ms vehicle pipeline stall and a 1,169 ms pedestrian pipeline
stall. `LARP_WAIT_PIPELINES=0 ./start-macos.sh --quick-start` allows late geometry to
skip draws again. Set `LARP_DSTORAGE_WORKERS=1` to compare streaming.

The test used the indexed Wine server, Series S settings, hardware DXR
and motion-vector frame generation. A 60.44 s interval recorded 20.45
game FPS and 40.84 total presents/s. No oversized meshes or missing
pipeline draws were reported during this run. Vehicle visibility and
NPC detail still need checks across more scenes.

### First-use stalls on a drive

The default macOS launcher learns from each installation. During loading
it queues previously drawn pipelines, compute work, bake and culling passes.
The background writer normally saves draw history every 20 seconds. On
macOS, a graphics pipeline wait of at least 50 ms outside bulk compilation
requests a save on the next one-second sweep. Several waits can share one
write. This helps the next launch prewarm the same pipeline if you exit
soon after a hitch. Closing before that write can still lose recent keys.
This cache is separate from game saves.

At the render-phase barrier, the launcher ranks unseen combinations by how often
their mesh, vertex and pixel shaders appear in that player's draw history.
New bytecode can also match a previously drawn shader by entry point and
graphics state. The same operation with a different eight-digit hexadecimal
suffix gets a weaker history signal when its graphics state matches.
The loader scans each distinct shader once for its name. During prediction
it also remembers the hashes of up to 4,096 render states. Shader pairs
can reuse a hash only when the full render-state descriptions match.
The loader hashes additional states directly and drops the table after
ranking.
An unnamed shader still uses bytecode history. This ranking only changes
the order of prewarming. Each pipeline keeps its own full cache key.
Depth-tested geometry with color outputs gets a 50% score bonus because
these pipelines accounted for the longest first-use waits in the Mac trace.
An unseen variant still needs a match in local history.
Startup initially queues up to 24 predictions per loading worker.
The game waits for this batch and the required pipelines. A cold cache
may have no history yet. Both launch modes start with the same list of
up to 64 additional predictions per loading worker.

- Regular launches can admit extra predictions on spare workers during
  the first 2.5 seconds of the render-phase wait. A slow driver can extend
  the wait because admitted jobs finish before the game continues.
- With `--quick-start` and hardware RT, the progress thread instead checks
  for free slots in the lower-priority gameplay pool during asset streaming.
  It stops admitting these extra jobs after eight seconds, when it observes
  ray-tracing builds or when the plan runs out. It pauses for active
  pipeline waits and low memory. The usual first-draw checks still apply.
  Some render states appear only after play starts. During streaming,
  quick start checks the local creation list for previously drawn states
  missing from startup. It reuses mesh and pixel shaders already loaded
  together in a previously drawn state. For single-target depth-tested
  geometry it can also reuse a pair loaded for a different single-target
  depth-tested state, even if that state was never drawn. The recovered
  state must match the earlier draw's full key. To compare candidates
  with stall keys from a previous run, set `LARP_MACOS_TRACE_REPLAY=1`.
  The scan runs once on the progress thread and checks a 250 ms time
  budget every 256 records. A first visit can still stall.
  With extended overlap, `LARP_MACOS_CACHED_DRAWS=1` also checks the
  local creation log for previously drawn six-target depth-tested geometry
  missing from the live pipeline list. One lower-priority reader looks up
  the original mesh and pixel containers by hash, keeps up to 16 MiB of
  selected shader bytes and checks the full pipeline key again. It checks
  a three-second deadline between records. The progress thread never waits
  for this scan. Live pairs take priority and disk matches use only the
  remaining recovery slots. Check `from_disk` in the recovery log and
  `replayed` in the streaming log. Neither count confirms a faster draw.
  With extended loading overlap, Series X automatically recovers previously
  drawn depth pipelines. A background thread reads the local stall history
  while the title loads. It can recover a missing draw even when there are
  no speculative predictions. This changes the order of pipeline creation
  and leaves shaders, pipeline keys and existing caches intact. Series S
  retains its own prediction policy and keeps disk recovery opt-in.

  For comparisons on either console, `LARP_MACOS_HITCH_REPLAY=0` disables
  disk recovery of stalls and `LARP_MACOS_HITCH_REPLAY=1` limits it to missing
  single-target depth-tested draws. This works independently of the
  six-target switch. Up to two of the eight recovery slots per worker
  go to exact disk matches before live pairs. Recorded stalls go first,
  with one slot per worker reserved for other recent draws when available.
  Among those draws, the state created just before a recorded stall
  takes priority. A frame can wait on both even when only one wait
  reached this mode’s 500 ms recording threshold. The optional six-target
  scan and depth recovery share one bounded reader. A late result is skipped.
  With `LARP_MACOS_TRACE_REPLAY=1`, check the full keys and
  `ready` at the end of queue admission. A pending pipeline can still
  finish before first use, so compare gameplay draw waits too.

  The Series X default also works on Series S with
  `LARP_MACOS_HITCH_REPLAY=depth`. Some shader pairs are in the creation log only with
  a different graphics state. The same background reader tries the
  most frequent single-target depth state from at least two distinct
  recorded stalls against the last 16,384 mesh/pixel pairs. It accepts
  only exact previous draw keys, rechecks each resolved pipeline and
  spends at most one slot per worker on those reconstructed states.
  Successful one- and three-target depth draws that wait at least
  250 ms leave long-term hints. Six-target mesh/pixel draws also qualify
  after a successful wait of at least 250 ms and require the full original
  graphics state. If a frame takes over 250 ms, successful waits of at least
  50 ms that ended during that frame can also qualify. Workers can wait
  in parallel, so only the measured frame interval triggers this rule.
  A separate local list keeps the latest 128 distinct qualifying pipelines
  and successful one- and three-target waits of at least 100 ms.
  On Series S with depth recovery enabled, this list also tracks successful
  depth waits of at least 50 ms that finished in a frame over 100 ms.
  These shorter frames leave the long-term history unchanged. Recovery
  can run even when startup has no speculative jobs.
  The reader prioritizes recent waits that
  also appear in the long-term stall history. Within each group it prefers
  the most recent wait, regardless of when the material was created.
  If space is tight, a measured recent wait takes priority over
  neighbouring draws with no measured delay. This keeps the same
  two-slot budget per worker.

  On a warm launch the render phases can finish before the disk reader.
  In depth and history modes the reader may finish during the first second of
  streaming, still within its original three-second limit. Ordinary ranked
  jobs continue while the progress thread checks once every 250 ms. The
  reader never holds up the game. Check `draw reader finished` for timing,
  then `from_disk` for the number of matches actually admitted to recovery.

  Depth replay still takes at most two of eight recovery slots per worker.
  Neighbouring materials get up to one slot per two workers when
  recent measured stalls leave room. Exact three- and six-target records
  normally share two slots. When more appear in both local histories,
  those confirmed waits can use up to one slot per two workers, rounded
  up, within the same budget.
  Vertex/pixel pairs require a recorded stall, an exact prior draw and
  the original graphics state, including the input layout. They never
  supply a state to another shader pair. Series X retains its own
  prediction policy.

  The experimental `LARP_MACOS_HITCH_REPLAY=history` keeps the depth
  selection first and uses up to two more slots per worker for older
  verified stalls. At least four of the eight slots remain available for
  live pairs or optional six-target draws. Both modes use the same cache.
  This can recover a repeat encounter. A new pipeline can still block
  its first draw. The renderer never skips a draw to meet a deadline.

  Separately, `LARP_MACOS_SHARE_STATES=1` lets pipelines on the same
  thread share immutable graphics state when the recorded state bytes
  match exactly. Each thread indexes up to 128 states of at most 1 KiB
  each using weak references. Shader selection stays separate. Both
  options are off by default and available with `--play`.

  Before speculative streaming work, the loader prioritizes up to eight
  recovered depth-tested pipelines per loading worker. The streaming
  log includes these jobs in `admitted` and reports their count separately
  as `replayed`. If the ranked list runs out early, each worker can take
  up to eight more predictions.
  Each of those predictions needs
  both previously drawn pixel shader bytecode and a pixel entry point
  previously used with that graphics state.
  After those matches, each worker can take up to two more depth-tested
  pipelines for new material variants. Both stages must share a variation
  tag. With the same graphics state, the game must have drawn that tag on
  another shader pair and used the proposed pair of operations with a
  different tag. Both proposed tagged operations must be new to the draw
  history. All these extra jobs require at least 8 GiB each of available
  physical memory and commit headroom.
  They never increase the in-game prediction budget.

To try more predictions during quick start, use

```sh
LARP_MACOS_OVERLAP_PREWARM=extended ./start-macos.sh --quick-start
```

This option requires selective loading and hardware RT. It gives the
streaming phase up to 12 seconds and reserves up to 128 more candidates
per loading worker, including recovered draws and the pixel shader and
material matches above.
Within the 64 ranked predictions per worker after the initial batch,
extended quick start moves up to six variants per worker forward. Both
shader entry points must have appeared in draws with that graphics state,
their variation tags must differ, and at least one shader binary must be
new to this installation's draw history. This changes only the order.
It uses the same worker pool and requires at least
8 GiB of both available physical memory and commit headroom for streaming
predictions. The first recorded ray-tracing builds close this window even
if the FPS logger has already reset its counters. Jobs already running
can finish later. The initial batch and the in-game prediction budget
stay the same. Additional compilation can delay loading. Leave the
variable unset for the regular schedule.

On Series S, extended mode can use one of those 128 slots per worker
for variants of single-target geometry that previously stalled for at
least 500 ms. The cache writer saves the exact pipeline keys in
`macos-hitch-pipelines.txt`. A later launch must find a matching draw,
graphics state and shader family before it can prioritize an unseen
variant. Prior draws still go first. An installation without recorded
stalls uses the existing order.

On Series X, extended mode can use up to 16 of those 128 extra slots
per worker for shader pairs that the usual ranking missed. A geometry
shader family previously drawn without color targets can acquire color
outputs in a different console profile. The predictor requires depth
testing and matching eight-digit variation tags on the geometry and
pixel stages. The first eight slots per worker favor distinct pairs.
The other eight allow up to two more states per pair when earlier
colorless draws support the depth bias, clamp, slope, cull mode and
depth format. Every draw still requires its exact pipeline.

An offline replay on an 18-worker Mac used 3,568 known keys and 38 later
Series X keys. The original 144 predictions supplied five extra exact
matches. With the additional variants, 288 predictions supplied 16,
bringing the total with the regular ranking to 20 of 38. This measures
cache coverage only. Live runs can have fewer eligible variants.

In a replay with 3,560 known keys and 21 later Series X keys, the
144 candidates on an 18-worker Mac included one exact match that had
scored zero. In a native 1080p movement test with extended lighting
views, extended warmup reached camera control in 52.91 s and averaged
19.12 game FPS and 38.24 successful presents/s over 70.66 s. No interval
exceeded 100 ms during that window. Three shadow pipelines that stalled
in an earlier regular run also ran without logged stalls on a later
regular launch. Driver caching may account for some of the improvement.
That later launch reached camera control in 51.79 s. Two pauses over
1.4 s occurred inside command-list translation without a recorded
pipeline wait, so additional warmup cannot yet be credited with fixing them.

In a replay of one installation's 2,922 known draws followed by 638 new
pipeline keys, the 18-worker plan matched 40 later keys in the first
batch, 92 in the first 88 slots per worker and 142 in the first 216
slots per worker by score alone. The quick-start reserve matched seven
more keys beyond the first 92. In another replay with 3,560 known keys,
the new material rule picked a pedestrian decal pipeline outside the
first 216 slots per worker. Its first draw had waited 167 ms during a
183 ms frame. The time and memory limits can stop submissions earlier,
and a match alone cannot tell us whether a hitch was avoided.

With that 3,560-key history, the diagnostics build on an M5 Pro reached
the eight-second limit before the reserve. With extended warmup it selected
the decal pipeline as reserve entry 151. A separate regular quick-start
run queued 1,322 predictions during streaming and had no frame over
100 ms during 84 seconds of movement. The draw history did not include
that decal in this run, so the benefit on its first draw remains unproven.

With the 2,922-key history on the M5 Pro, the regular and extended launches
queued 1,151 and 1,611 predictions respectively during streaming. Camera
look unlocked at 47.14 s and 52.47 s. Neither run had a gameplay interval
over 100 ms in about 53 seconds of movement, but both encountered fewer
than five new draw keys.

With a shorter 1,400-key history, regular quick start unlocked the
camera at 47.59 s. Two extended runs took 52.90 s and 49.69 s.
Each run encountered over 260 new keys in about 46 seconds of movement.
The regular run had one 120.7 ms interval with a 108 ms graphics pipeline
wait. Neither extended run crossed 100 ms, but the stalled key was missing
from the offline prediction list. Driver caches and routes can vary, so
these runs do not establish that extra warmup prevented that hitch.

With selective loading and at least 23 GiB of reported RAM, the Mac port
keeps translated DXIL in memory between batches while both physical and
commit headroom are at least 6 GiB. At a queue drain, more than 512 MiB
of translations or insufficient headroom triggers the usual disk check
and release. This saves repeated reads during loading. Set `LARP_SHED_DXIL=1`
to request cleanup at each drain, or `0` to retain translations unconditionally.

During play the scheduler favors variants related to newly seen draws.
It allows one optional job after 60 consecutive frames of at most 36 ms
and another every 15 smooth frames. A slow frame resets that counter.
Optional jobs require an empty compiler queue and at least 4 GiB of
reported physical and commit headroom. The existing workers run below
normal priority during play. macOS decides core placement. A driver call
already in progress can still overlap a draw. Requested geometry keeps
its normal wait so vehicles and characters can render on their first draw.

When a deferred list binds a new graphics pipeline, recording can queue
it on those workers before replay reaches its first draw. This lets several
new materials on one list compile concurrently. A draw takes priority over
queued binds. Recording alone never adds a pipeline to the next launch's
draw history. The rate log counts these jobs in `binds_queued`. To isolate
this behavior, compare `LARP_MACOS_BIND_AHEAD=0` and `1` with lazy loading
and `LARP_WAIT_PIPELINES=1` enabled in both runs.

For a comparison, use two copies of the same cache and save. Set
`LARP_MACOS_PREWARM=0` on one launch to disable prediction and idle work.
Keep `LARP_WAIT_PIPELINES=1` for both. Compare `predicted`, loading time,
frame intervals, pipeline waits and missing draws on the same route.
Several threads can wait on one pipeline, so their times overlap.
