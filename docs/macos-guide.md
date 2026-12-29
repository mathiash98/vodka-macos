# macOS guide

The details behind the [README](../README.md): every option, setup path and
measurement. For developer settings and diagnostics, see [macos.md](macos.md).

## Commands and setup

### Common CrossArch commands

Run these from the VODKA folder. Close the game before changing setup.

| Task | Command |
| --- | --- |
| Set up, then play | `./start-macos.sh --play` |
| Set up without playing, or rebuild after a Git update | `./start-macos.sh --setup-crossarch` |
| Select a different game folder | `./start-macos.sh --setup-crossarch --choose` |
| Drag a path into Terminal if the picker fails | `./start-macos.sh --setup-crossarch --manual` |
| Test Wine, CrossArch and the GPU after setup | `./start-macos.sh --play --probe` |
| Try [Series X at native 1080p](macos.md#series-x-at-native-1080p) with hardware RT and Redstone 2× | `./start-macos.sh --play --series-x` |
| Play without generated frames | `./start-macos.sh --play --no-framegen` |
| Upscale with MetalFX instead of FSR 4 once | `./start-macos.sh --play --fsr4 off` |
| Set up FSR 4 and Redstone now, or again | `./start-macos.sh --setup-redstone` |
| Play [uncapped Series S](#series-s-memory-profiles) at 720p → 1080p with hardware RT and no frame generation | `./start-macos.sh --play --series-s --ram-profile auto` |
| Try Series S on a 16 GB Mac with a smaller GPU budget and frame generation off | `./start-macos.sh --play --low-memory` |
| Request 2560×1440 output from 1280×720 on Series S | `./start-macos.sh --play --qhd` |
| Match the main display within the GPU budget | `./start-macos.sh --play --output auto` |
| Use a custom 16:10 output at native resolution | `./start-macos.sh --play --series-x --output 2560x1600` |
| Use half resolution on each axis for ultrawide and request a 45 FPS limit | `./start-macos.sh --play --series-s --output 3440x1440 --render-scale 0.5 --fps 45` |
| Use a 40 FPS cap and borderless fullscreen | `./start-macos.sh --play --fps 40 --borderless` |
| Start sooner with selective shader loading | `./start-macos.sh --play --selective` |
| Use the x64 host without the native DLL once | `./start-macos.sh --play --no-arm64ec` |

**Custom display settings** apply to this launch. Use `--output WIDTHxHEIGHT`
or `--output auto` for native rendering. Set `--render-scale` from `0.33` to
`1` to change the internal resolution independently. Use `--fps uncapped`
(or `--fps 0`) or choose a whole number from 1 to 1000. This controls game
frames before interpolation. Use `--vsync` to sync to the display. See
[display limits and F10](macos.md#custom-output-and-frame-rate).
The benchmark keeps its own fixed settings.

**Already have MetalSharp Wine?** Put the complete signed
[ARM64 app](https://github.com/metalsharp/MetalSharp-Wine/releases/download/v17.0/MetalSharp-Wine-17.0-arm64.zip)
next to **Start VODKA.command**. Setup can also use
`target/macos/MetalSharp-Wine.app` or [a custom location](#crossarch-on-apple-silicon).
The launcher leaves your app and game files in place.

**Updating from MetalSharp Wine 15.0?** Normal play checks the version and
offers 17.0 before the game starts. Press **Return** to keep 15.0. It asks
once, then only shows a reminder. To update later, close the game and run
`./start-macos.sh --setup-crossarch`. The old app is kept. If you placed the
app yourself, 17.0 is installed separately and used from then on. An app set
with `VODKA_ARM_WINE` is always used as it is. Live audio switching needs 17.0. In a
Rush Hour run on an M5 Pro, 17.0 measured the same speed as 15.0 (30.0 and
30.1 FPS). Both include the same D3DMetal and CrossArch files.

### Switch to AirPods during a game

CrossArch follows **Control Center → Sound** by default during play and
benchmarks. Accept the Wine source download during setup to build the
private MetalSharp Wine v17 audio driver. Choose AirPods or the Mac speakers
while playing and allow a moment for playback to switch.

If you skipped setup, close the game and run `./start-macos.sh --setup-audio`
to retry. For a USB interface or other device that has trouble switching, launch
with `LARP_MACOS_AUDIO_FOLLOW_DEFAULT=0 ./start-macos.sh --play`.
See [audio setup and troubleshooting](macos.md#switch-audio-outputs-during-play).

### Run the scripted Rush Hour benchmark

With CrossArch set up, run **`./start-macos.sh --benchmark --rush-hour`**.
Leave the controls untouched. VODKA selects Player A and uses a private
copy of your save. The route starts on foot and includes city driving,
combat and a highway escape. The game closes after the test.

This experimental port of PengVIn's benchmark measures 150 seconds on
Series X with hardware ray tracing. It defaults to native 1920×1080 with
frame generation off. Add `--1440p` for native 2304×1440 (16:10) or
`--framegen` for MetalFX 2×. You can combine both options. The report
counts real and generated frames separately.

The default Series X benchmark keeps the 30 FPS limit and VSync.
macOS benchmarks turn off **Smooth frame pacing** so the extra delay
below the cap doesn’t affect scripted inputs. For regular play, you can
change this under **F10 → Graphics → Smoothness and response**.

For an **uncapped Series S** run, use
`./start-macos.sh --benchmark --rush-hour --series-s`. This preset renders
1280×720, upscales to 1920×1080 with MetalFX and keeps hardware RT on.
VSync and frame generation are off. The console line in the log shows
the selected profile even when the shared executable has a Series X build label.
Add `--fsr4 full-rg` to measure
[FSR 4](macos.md#fsr-4) instead of MetalFX.

Add `--name default` to reuse the frozen save from an existing recording.
The recording itself stays unchanged.

### Series S memory profiles

To play with your own save, run
`./start-macos.sh --play --series-s --ram-profile auto`. For a private
Rush Hour copy, use
`./start-macos.sh --benchmark --rush-hour --series-s --ram-profile auto`.
Both use CrossArch and ARM64EC, 1280×720 → 1920×1080 and
hardware ray tracing, with the FPS limit, VSync and frame generation off.
Play upscales with FSR 4 unless you choose MetalFX in **F10 → Graphics** or add
`--fsr4 off`. The benchmark uses MetalFX unless you add `--fsr4 full-rg`.

Replace `auto` with a profile below to try it on any supported Apple silicon
Mac. Omit `--ram-profile` to use `full`. Automatic selection uses installed
unified memory, so Macs with the same chip can select different profiles.

| Profile | Auto selection | GPU budget | Streaming target | Reusable mip cache |
| --- | --- | ---: | ---: | ---: |
| `16` | Below 24 GiB | 8 GiB | 2 GiB | 96 MiB |
| `24` | 24 to under 32 GiB | 12 GiB | 3 GiB | 192 MiB |
| `full` | 32 GiB or more | System | Standard | Adaptive |

These are experimental budgets. The `16` profile still peaked at 18.42 GiB
in a 150-second test on a 48 GB M5 Pro. We have not verified it on a
16 GB Mac. All three profiles require a GPU with hardware ray tracing.
The driver can impose a smaller GPU budget. Required loads still have
access to the native streaming pool.
Smaller targets can reduce texture or geometry detail, and smaller caches
can increase reloads. Total memory also includes the game, Wine and
pipelines. A profile name does not guarantee a hardware requirement or
a particular frame rate. Check the peak process footprint and swap
activity in the benchmark report. Each Series S report records the
selected profile under `result.preset.memory`.

To reduce distant detail separately, add `--draw-distance 70` to either
command. For example, run
`./start-macos.sh --play --series-s --ram-profile 16 --draw-distance 70`.
Objects and grass switch to lower detail sooner and small objects may
disappear earlier. This keeps the same 720p input and 1080p output.
Choose 70, 80, 90 or 100 percent. Omit the option to use the game setting
and adjust it live under **F10 → Graphics → Detail → Draw distance**.
Rush Hour checks that an explicit value took effect and records it under
`result.preset.draw_distance_pct`.

### Replay a short benchmark

Use a save that **already starts in a vehicle**. Run
`./start-macos.sh --benchmark --record drive` and drive when the game
hands you control. The player picker shows the preset and confirms Player A.
VODKA waits for the first 1080p frame and three seconds of camera control,
records 36 seconds of gamepad input and closes the test. The original save
stays untouched. Use the right stick for the camera during a recording.
For an on-foot save use `--record run`. Keep NativeAim enabled.

Run **`./start-macos.sh --benchmark`** to replay it with Series X at
1920×1080 in and out, hardware RT, a 30 FPS cap and frame generation off.
The test uses a fresh copy of the same starting save. It reports native FPS,
frame times, freezes, distance and milliseconds per 1,000 draws. Each run
also saves a per-frame CSV. Traffic and physics can change the path.
If the route, time or weather differs, treat the result as a standalone run.

Use `--name road` on both commands to keep a second route. The recording
command also accepts `--seconds 60`. Saves, gamepad readings, positions and
reports stay local under `~/.cache/vodka-macos/benchmarks/`. Keep that
folder private. See [benchmark details](macos.md#replaying-a-gameplay-benchmark).

### Using Rosetta or an older version of macOS

On macOS versions earlier than 27, VODKA automatically uses the x64 Wine
path. On newer Macs, run `./start-macos.sh --quick-start` to choose it
for one session. This path needs a compatible x64 Wine installation such
as [CrossOver for Mac](https://www.codeweavers.com/crossover/download).
If your Wine installation lacks
D3DMetal 4.0 beta 3 or newer with DXC, download the
[Game Porting Toolkit evaluation environment](https://developer.apple.com/download/all/?q=Game%20Porting%20Toolkit)
(Apple sign-in may be required). Select the folder containing **redist/lib**
or **redist/lib** itself. Keep it accessible on disk.

### Selecting the game

Select a game or library folder on any drive. You can also pick the
executable, **MicrosoftGame.config**, a required DLL or a **.rpf** archive
in the game’s root folder. VODKA checks the executable’s SHA-256, so a
renamed file works even without an extension. If several copies match,
choose one from the list. If the picker fails, use `--setup-crossarch --manual`
for CrossArch or `--setup --manual` for Rosetta.

### Rosetta commands and custom paths

These options use the standard x64 Wine launcher. Supplying custom paths
through `WINE`, `VODKA_GPTK_LIB`, `VODKA_GAME`, `LARP_MACOS_HOME` or
`LARP_DATA_DIR` also keeps the no-argument launcher on this path.
For CrossArch with a custom profile, pass `--play` explicitly.

| Task | Command |
| --- | --- |
| Use standard Rosetta quick start for one session | `./start-macos.sh --quick-start` |
| Watch the intro and choose the account yourself | `./start-macos.sh --no-quick-start` |
| Skip the intro and choose the account yourself | `./start-macos.sh --skip-intro` |
| Launch Series S at native 720p with F9 and automatic Player A confirmation | `LARP_PERF_OVERLAY=1 ./start-macos.sh --quick-start --output 720p` |
| Launch Series S with the full F9 panel, 720p input and 1080p output | `LARP_PERF_OVERLAY=1 ./start-macos.sh --console series-s --render-mode quality --fps 30` |
| Launch Series S with F9 and 720p upscaled to 4K | `LARP_PERF_OVERLAY=1 ./start-macos.sh --console series-s --output 4k` |
| Launch Series X at native 1080p with a 25 FPS game cap | `LARP_PERF_OVERLAY=1 ./start-macos.sh --console series-x --render-mode native --fps 25` |
| Enter paths without opening a picker | `sh ./start-macos.sh --manual` |
| Pick a different game | `./start-macos.sh --choose` |
| Select a library or external disk folder | `./start-macos.sh "/Volumes/Games/My Library"` |
| Supply all paths yourself | `./start-macos.sh --wine "/Applications/CrossOver.app" --gptk "/Volumes/Games/GPTK/redist/lib" "/Volumes/Games/My Game/Renamed.exe"` |
| Check dependencies and paths without starting | `./start-macos.sh --check "/path/to/game"` |
| Build with x64 Wine | `./start-macos.sh --setup "/path/to/game"` |
| Prewarm shaders and launch with the standard Rosetta runtime | `sh ./start-macos.sh --prewarm` |
| Test the Switch Pro for 15 seconds | `./start-macos.sh --pad-test` |

### Saved settings and caches

The launcher saves the game path and any Rosetta Wine and GPTK paths in
`~/.cache/vodka-macos/launcher.json`. Story saves are in **data/** under
the same directory. Rosetta uses **cache/** for compiled shaders. CrossArch
keeps its cache and play logs under **translator-comparison/.play/crossarch-ec/**.
With `--no-arm64ec`, the corresponding folder is **crossarch/**.
Back up **data/** before changing installations. Downloaded CrossArch
tools live under `~/.cache/vodka-macos/tools/`.
If you update from a ZIP, extract it into a fresh folder and start it there.
If you update with Git, run `./start-macos.sh --setup-crossarch` once to rebuild.

Rosetta setup also looks for CrossOver Preview when regular CrossOver is absent.
If both are installed, use `./start-macos.sh --wine "/Applications/CrossOver Preview.app"`
to select Preview. Use `--gptk` to point to an external GPTK if needed.
VODKA uses its own Wine prefix. You don't need to create a default bottle.
If Preview still asks for one, refresh the saved paths with
`./start-macos.sh --setup --wine "/Applications/CrossOver Preview.app" --gptk "/path/to/GPTK/redist/lib"`.
Replace the GPTK path with your local folder.

Both runtimes skip the intro by default. The 1080p CrossArch preset runs
full prewarming. Standard Rosetta quick start overlaps selective prewarming
with asset loading. Set `LARP_MACOS_OVERLAP_PREWARM=1` for its shorter window.
The account picker may flash briefly while VODKA confirms Player A.
Manual input at the picker cancels the automatic press. Skipping the intro saved about
12 seconds on an M5 Pro. In a recent warm launch, Player A was confirmed
after 16.5 seconds and camera control returned after 48 seconds. The game
still loads the world and prepares shaders. Keep the shader cache between
launches. [See startup timings and how to measure your own](macos.md#startup-timings).

### Where are my saves?

Quit the game and back up the whole `data` folder before moving saves.
In Finder, press **Command+Shift+G** and paste the default Player A folder.

```text
~/.cache/vodka-macos/data/7952987A/saves/0009000000000001/00000000-0000-0000-0000-00007952987a/
```

The [separate SixM profile](#set-up-a-separate-multiplayer-profile) uses
`~/.cache/vodka-macos-sixm/data/` with the same subfolders. A custom
`LARP_MACOS_HOME` changes the profile root. An explicit `LARP_DATA_DIR`
overrides its data folder. If the folder is missing, make one in-game save
with the intended profile first. For imports from another port, check that
the title, profile and save layout match. Keep the original until you have
successfully loaded the copy.

### Shader prewarming

The 1080p CrossArch preset prepares shaders and waits for the full pipeline
queue on every launch. A large history can mean a long loading screen even
with cached shaders. To use selective loading for one session at the same
resolution with VSync, close the game and run

```sh
./start-macos.sh --play --selective
```

With selective loading, new material and render settings can cause first-use
hitches. On the standard Rosetta launcher, `./start-macos.sh --prewarm` requests
full preparation for one session and `--quick-start` returns to selective loading.
[More about shader and pipeline caching](macos.md#prewarming-and-rosetta-diagnostics).

## Requirements and downloads

| Component | What to install |
| --- | --- |
| Mac | Apple silicon with hardware ray tracing. Tested on M5 Pro with macOS 27.2.1. Other Macs are unverified. |
| [ARM64 MetalSharp Wine](#crossarch-on-apple-silicon) | The launcher offers to install v17.0 with GPTK 4 beta 4 on macOS 27 or later. |
| [Rosetta 2](https://support.apple.com/en-us/102527) | Used for setup and the standard x64 Wine path. The launcher offers Apple’s installer when missing. |
| [Wine via CrossOver](https://www.codeweavers.com/crossover/download) | Rosetta fallback. Tested with CrossOver 26.3, Wine 11.0. Use a licensed install or trial. A suitable standalone Wine tree can also be selected with `--wine`. |
| [Apple Game Porting Toolkit](https://developer.apple.com/games/game-porting-toolkit/) | For x64 Wine without a suitable bundled toolkit. [Developer download](https://developer.apple.com/download/all/?q=Game%20Porting%20Toolkit) for D3DMetal 4.0 beta 3 or newer, including libdxcompiler.dylib and the Wine libraries. D3DMetal 3.0 is too old. |
| [Xcode tools](https://developer.apple.com/xcode/resources/) | Run `xcode-select --install` for clang, the macOS SDK, Git and Python 3. |
| [Homebrew](https://brew.sh/) | Standard Apple silicon installation under `/opt/homebrew`. The launcher offers to install missing [LLVM](https://formulae.brew.sh/formula/llvm), [lld](https://formulae.brew.sh/formula/lld), [MinGW-w64](https://formulae.brew.sh/formula/mingw-w64) and [rustup](https://formulae.brew.sh/formula/rustup). |
| [Rust](https://rust-lang.org/tools/install/) | rustup installs the version pinned in [rust-toolchain.toml](../rust-toolchain.toml), including `x86_64-pc-windows-gnullvm`. |
| Microsoft x64 d3dcompiler_47.dll | The launcher offers a checksum-verified download from [Mozilla’s fxc2 mirror](https://github.com/mozilla/fxc2/tree/807d26f4e4e9e9d0d0d6c1e05493b28eafb20e91/dll). Set `VODKA_FXC` to a local copy matching a supported checksum to skip downloading. |

## Controls and graphics

- **Nintendo Switch Pro** uses Apple GameController for the first connected pad.
  USB input was tested. The helper reads the active macOS controller profile.
  With default mappings the bottom button (Nintendo B) confirms. With both
  face-button pairs swapped, the right button (Nintendo A) confirms.
  Run `sh ./start-macos.sh --pad-test` to see the mapping and press each
  button to check what the game receives. If using a per-app profile,
  check that the helper sees it. A global profile also applies to the helper.
  Set `VODKA_SWITCH_PAD=0` to use Wine input alone without the Apple bridge.
  Switch rumble and Bluetooth have not been verified.
- **Keyboard** uses WASD. Choose **Classic** under the game’s **Settings → Controls**
  for Shift to sprint and Space to jump. On Standard FPS, try Control while moving.
- **Live settings**. Press **F10** or **Fn+F10** during CrossArch play.
  Under **Graphics**, use left/right to change **Upscaling mode** or
  switch **Frame generation** between Off and 2×. Under **Display**, change
  **Display mode** or **Frame rate limit**. These four changes last for
  this session. Reset restores the launch value. A locked row means the
  preset or runtime doesn't allow that change. Low-memory mode keeps the
  render scale and frame generation fixed. Benchmarks keep their preset.
  Changing output resolution or switching between MetalFX and FSR 4 still
  requires a restart.
- **Window size**. Press **Option+Return** (Alt+Enter in Wine) to switch
  between borderless fullscreen and the previous window. **Option+←/→**
  fits the game in the left or right half of the current display.
  **Option+↑** fits the desktop and **Option+↓** returns to the game's
  output size, limited to the available space. These shortcuts leave the
  render resolution and frame generation unchanged.
  Add `--output auto` to match the main display at launch, including the
  14-inch and 16-inch MacBook Pro. Higher resolutions can reduce FPS.
  With the Rosetta launcher a fixed `LARP_RESOLUTION` wins over auto. The default stays at 1080p.
- **Graphics** default to windowed Series S, 720p upscaled to 1080p, hardware
  DXR and 2× frame generation by [AMD Redstone](macos-redstone-framegen.md). MetalFX
  makes the frames where Redstone cannot. If MetalFX interpolation fails repeatedly, VODKA
  uses motion-vector interpolation via D3DMetal. For blurry phone text try
  **Depth of field → Off** and restart. This affects the entire scene.
- **Upscaler** defaults to [FSR 4](macos.md#fsr-4). To go back to MetalFX, use
  **F10 → Graphics → Upscaler** and restart VODKA. Series X story play
  honors this setting at native resolution. Add `--fsr4 off` for a one-time override.
  Add `--no-framegen` to play without generated frames. The F9 overlay names the
  upscaler and frame generator that made the last frame, also after a fallback.
  For native 1080p and motion-vector frame generation, run
  `./start-macos.sh --play --series-x --mvfg`. Use `--framegen` instead for MetalFX 2×.
  Add `--settle` to `--play` or `--play --series-x` to try WinMac's
  [settle generator](macos.md#settle-frame-generation) instead (experimental).
- **Per-launch controls**. `--fps` caps game frames before interpolation.
  CrossArch uses `--play --render-scale`. The Rosetta option `--render-mode` accepts `quality`, `ultra-quality` and `native`. At 1080p
  output, native requests a 1920×1080 input. `--output 720p` sets both
  input and output to 1280×720 and requires native rendering.
  Use `--output 1080p` for the standard upscale.
  `--output 4k` requests 3840×2160 with 1280×720 input unless you set
  `--render-mode` or `LARP_UPSCALER_SCALE`. The game draws its HUD directly
  into the 4K picture. F9 adapts to window size and display scaling. Adjust
  it under **F10 → Display → Performance overlay size**. Higher output
  resolutions can lower FPS. These options also work with `--prewarm`.
- **F9 memory on Apple silicon** shows **Game RAM** as the game process’s
  macOS memory footprint alongside installed unified memory, in GiB.
  **Game RSS** appears instead if only the resident set is available.
  **GPU (shared)** uses the same memory pool and can overlap Game RAM.
  Don’t add the two. **GPU target** and **DXGI budget** are streaming and
  driver limits, respectively.
- **Quick start** uses the game's `-skipToIIS` argument and waits for the
  initial Account Picker button prompts. Input during those prompts cancels
  automatic confirmation. If the prompts are different or the prompt hook is
  disabled, press A yourself. Game data and pipelines still need to load.
- **Experimental**. Loading crashes and first-use shader stalls can occur.
  On an M5 Pro with 48 GB, a native 720p run with
  [extended lighting views](macos.md#packed-lighting-views)
  and a 30 FPS cap averaged 29.56 game FPS and 59.12 successful presents/s
  over 92 seconds. The 5th percentile was 27.48 game FPS, so sustained
  30/60 remains a goal. See [measurements and troubleshooting](macos.md) and
  [implementation comparison](macos-comparison.md).

### Troubleshooting on macOS

- **Setup stopped at a prompt**. A blank answer cancels installation. Run
  the launcher again and approve the missing item when ready.
- **Missing runtime or checksum error**. Retry setup with a working connection
  or use the signed app ZIP linked above. Keep the full app bundle intact.
- **Game moved or external drive disconnected**. Reconnect the drive or
  select the new game folder with `./start-macos.sh --setup-crossarch --choose`.
- **Long startup**. Check the Terminal messages and the play log before
  launching again. [Selective prewarming](#shader-prewarming) starts sooner.

Try one change per launch and compare the same scene. The standard launcher
accepts the diagnostic environment variables below. CrossArch isolates most
overrides, so use the explicit commands shown for Rosetta diagnostics.

- **Frame freezes or audio dropouts on CrossArch**. Run
  `VODKA_HOST_PRESSURE=1 ./start-macos.sh --play` to capture memory and thermal
  pressure alongside the play log. See the [report and opt-in experiments](macos.md#experiments-for-frame-stalls-and-audio-dropouts).
- **GPU stalls with MetalFX**. Try `D3DM_ENABLE_METALFX=0 ./start-macos.sh --quick-start`
  with no other graphics overrides. This selects the game's upscaler and
  disables frame generation. Turning off frame generation alone still lets
  MetalFX upscale. [The M4 Max stall](https://github.com/mathiash98/vodka-macos/issues/2)
  remains under investigation. Keep the GPU timeout enabled.
- **Music stutter or crackling dialogue**. On CrossArch, run
  `LARP_AUDIO_TIMING=1 ./start-macos.sh --play` and check the play log.
  See [audio diagnostics](macos.md#story-dialogue-and-audio-stutter)
  to compare pipeline worker counts and stereo output separately.
- **Missing shadow bounds**. For the known D3DMetal three-channel buffer issue,
  see the [experimental RGB32 workaround](macos.md#shader-descriptor-layout)
  before trying `LARP_RGB32_RAW=1`.
- **Lights disappearing in square tiles**. Try
  [conservative coverage](macos.md#local-lights-and-conservative-rasterization)
  with `LARP_CONSERVATIVE=3`. Extra draws can lower FPS.
- **Ghosts around moving objects**. For MetalFX 2×, try
  `LARP_METALFX_FG_REPAIR=1 ./start-macos.sh --quick-start` to replace invalid motion
  vectors. Separately try `LARP_METALFX_FG_GUARD=1` to correct generated
  pixels where both real frames agree. Both passes default to off and
  add GPU work. They do not affect MVFG or native frames.
- **Scene resolution with game TAA**. See the opt-in
  [scene scale setting](macos.md#sharper-picture-without-an-upscaler).
  For MetalFX, use `--render-mode` instead.

### Checking WindowServer memory after quitting

Before launching the game, run this in a separate Terminal from the repository root.

```sh
sh tools/macos/windowserver.sh | tee "windowserver-$(date +%Y%m%d-%H%M%S).csv"
```

Launch normally and leave the sampler open for five minutes after quitting.
It records WindowServer memory, compression, resident size and port count,
plus system-wide swap. No administrator access is needed. The memory columns
overlap. Compare each column with its own baseline across runs. Include the
display resolution and scaling, output size, window mode and frame generation
setting when reporting growth. Use `--once` for a single snapshot.

## CrossArch on Apple silicon

Follow the [quick start](../README.md#install-and-play) on macOS 27 or later. CrossArch runs
the x64 game through ARM64 Wine. The launcher looks for `VODKA_ARM_WINE`,
then **MetalSharp-Wine.app** beside the launcher, in `target/macos/` and
finally in the profile's `tools/` folder. If needed, setup offers the signed
app ZIP. The standalone tarball lacked the required entitlement on the test Mac.

To use a different location, run
`VODKA_ARM_WINE="/path/to/MetalSharp-Wine.app" ./start-macos.sh --play`.
Use the same override each time. `VODKA_COMPARE_GPTK` selects an alternate
ARM64 toolkit. Setup leaves saved Rosetta Wine and GPTK paths intact.

Use `./start-macos.sh --play` to require CrossArch. If the probe fails,
the launch stops. Use `./start-macos.sh --quick-start` for Rosetta instead.

To prefer Rosetta on this checkout, run
`mkdir -p .cache && printf 'rosetta\n' > .cache/default-runtime`.
The value `crossarch` still forces the CrossArch preset. Remove
`.cache/default-runtime` to restore automatic selection.

| Optional action | Command |
| --- | --- |
| Check runtime files without launching | `./start-macos.sh --play --check` |
| Test CrossArch, DXR and GPU readback without launching | `./start-macos.sh --play --probe` |
| Play at 1080p with VSync and selective prewarming | `./start-macos.sh --play --selective --vsync` |
| Play at 1080p without VSync | `./start-macos.sh --play --no-vsync` |
| Play at 1080p in borderless fullscreen | `./start-macos.sh --play --borderless` |
| Play at 1080p with a 40 FPS cap | `./start-macos.sh --play --fps 40` |
| Play at 4K with VSync and selective prewarming | `./start-macos.sh --play --4k --vsync` |

On a 16 GB Mac, try `./start-macos.sh --play --low-memory`. This experimental
Series S preset keeps the 720p input, 1080p output and hardware ray tracing.
It turns off frame generation, asks the renderer to use the smaller
of 8192 MiB or the system GPU budget, and streams within 2048 MiB, so
distant detail may drop. The game can still use more unified
memory for CPU data and caches. Check memory pressure in Activity Monitor.
To isolate frame generation alone, use `--play --no-framegen`.

For a 1440-line monitor, `--play --qhd` requests a 2560×1440 picture with
a 16:9 aspect ratio. The game still renders at 1280×720. A larger window
can still stretch the finished picture. Series X uses a separate native
2304×1440 mode via `--play --series-x --1440p`.

The default 1080p preset waits for shader preparation before starting the game.
Startup then preloads the pipeline list with `LARP_LAZY_PIPELINES=0`.
Both stages can take many minutes. A compiler command failure stops
the launch. Individual unsupported shaders may still be skipped.

### Advanced runtime options

Use the comparison launcher directly for custom settings after setup.
It only enables ARM64EC when explicitly requested so a baseline run stays
reproducible. This example runs at native 720p with ARM64EC, MetalFX 2×,
F9, sound and Apple controller input.

```sh
./start-macos.sh --compare-runtime crossarch --thread-qos --play --arm64ec
```

| Option for the comparison launcher | Effect |
| --- | --- |
| `--output 1080p` or `--output 4k` | Upscale 1280×720 to the selected resolution. The game HUD renders at 4K. |
| `--vsync` | Synchronize presentation and disable tearing. |
| `--prewarm` | Run full shader and pipeline preparation. The comparison launcher otherwise uses selective prewarming. |
| `--arm64ec` | Select the [native host and DLL](#arm64ec-on-crossarch) with CrossArch and `--play`. Paired `--run` tests change only the DLL on a shared x64 host. |
| `--draw-history DIR` | Use draw and quad lists from an earlier runtime's pipelines directory as read-only scheduling hints. |

The play prefix has its own executable, bindings and mods folder. **Progress
goes to your regular save.** The 4K preset uses the regular D3DMetal 4.0b3
draw history if present. Matching pipelines compile in the new runtime.

With selective prewarming, run `python3 -B tools/macos/warm_now.py` to request up to
16 additional predictions over 30 seconds. VODKA checks once per second
and queues at most one job at a time on the existing workers. It waits
for eight consecutive frames of 80 ms or less without a pipeline wait,
an empty compiler queue and at least 4 GiB of memory headroom. The request
can expire without doing any work. The play log records each admission
as `pipelines: live prewarm queued`. Comparison runs ignore requests.

### ARM64EC on CrossArch

**Start VODKA.command**, `./start-macos.sh --play`, and Rush Hour use the
ARM64EC release executable and helper DLL by default on macOS 27 or newer.
CrossArch runs the x64 game and a few short guest hooks. D3DMetal handles
graphics. The DLL handles large texture conversions, descriptor decoding
and decompression.

For setup without playing, run `./start-macos.sh --setup-crossarch`.
Setup installs the Rust ARM64EC target if needed and looks for LLVM-MinGW
on your PATH. To use your own tools, set `VODKA_LLVM_MINGW` to the compiler
root and `VODKA_ARM64EC_SDK` to the [import library root](../tools/macos/arm64ec/README.md).
Setup can reuse a local WinMac SDK read-only. It asks before downloading
missing tools or libraries.

Look for `VODKA host: ARM64EC release` in Terminal and
`ARM64EC host executable, x64 guest hooks` in the game log. Regular play
uses **your regular story save**. The benchmark works on a copy.
Expect a longer first prewarm if you previously used the x64 preset.

For the x64 host without the DLL, run `./start-macos.sh --play --no-arm64ec`.
Use `./start-macos.sh --setup-crossarch --no-arm64ec` to prepare that host
without playing. See the [comparison guide](../tools/macos/arm64ec/README.md)
for paired runs with copied saves.

The playtest below used FSR 4 with MetalFX frame generation. MetalFX was
the default upscaler then.

**M5 Pro playtest, December 20, 2026.** This earlier run used the x64
host with the ARM64EC helper DLL. The game reached its **30 native FPS**
cap during play. Over five minutes from the first generated frame, it
averaged **27.5 native FPS** and **53.9 successful presents/s** including
generated frames. The median of the one-second render samples was **29.6 FPS**.
Four frame intervals exceeded 250 ms, including two over one second.

The Mac had 48 GB of memory and ran macOS 27.2.1. This Series S run used
hardware ray tracing, VSync, [FSR 4.1.1 Full Reduced Grid](macos.md#fsr-4)
to upscale 1280×720 to 1920×1080, and MetalFX 2× frame generation. Measuring the DLL’s effect
requires a second run on the same route with the DLL disabled.

### Compare with Rosetta 2

For a matched test, extract `MetalSharp-Wine-17.0-x86_64.zip` from the same
release into `target/macos/` as `MetalSharp-Wine-x86_64.app`. Use **copied
saves** and quit the first session before launching the second. Both
runtimes need the same x64 executable for this test.

```sh
./start-macos.sh --setup-crossarch --no-arm64ec
./start-macos.sh --compare-runtime rosetta --probe
./start-macos.sh --compare-runtime crossarch --thread-qos --run city1
./start-macos.sh --compare-runtime rosetta --thread-qos --run city1
```

Both runs request MetalSharp Wine's user-initiated thread priority
(`WINE_THREAD_QOS=1`). Omit `--thread-qos` on both sides to test standard priority.

Each pair takes one snapshot of the saved game and uses separate prefixes and
caches under `~/.cache/vodka-macos/translator-comparison/city1/`. Use a new
name for each repeat. For a 1080p comparison, add `--output 1080p` to both runs.
By default both sessions request windowed Series S, native 720p,
F9, Metal 3, hardware RT, MetalFX 2x and muted audio. Confirm Player A if needed.
Use the same route and camera movement and compare the same length of gameplay
in each `game.log`. Check for successful MetalFX interpolation in both logs.
Present rates count successful calls and can differ from the display refresh rate.

### Gameplay results on one M5 Pro

These earlier 720p runs used the standard x64 executable without ARM64EC.
The [1080p playtest](#arm64ec-on-crossarch) used different settings.

Three runs on the same M5 Pro with 48 GB and macOS 27.2.1 covered about
three minutes of movement and camera rotation each. All used Series S at
native 1280×720, hardware ray tracing, MetalFX 2× and VSync off. The final
column counts frames taking more than 100 ms. Successful presents include
generated frames and do not measure physical display refreshes.

| Runtime | Wine | Native FPS | Successful presents/s | Mean draws/frame | Frames over 100 ms |
| --- | --- | ---: | ---: | ---: | ---: |
| MetalSharp with CrossArch | 12.0-rc1 | 23.73 | 47.45 | 5,872 | 0 |
| MetalSharp with Rosetta 2 | 12.0-rc1 | 21.80 | 43.59 | 5,848 | 3 |
| CrossOver with Rosetta 2 | 11.0 | 19.29 | 38.58 | 5,841 | 1 |

CrossArch averaged about 23% more native FPS than CrossOver and 8.9% more
than MetalSharp with Rosetta 2 in these runs. The route, Wine version and
background CPU load varied. These 720p results do not predict performance
at the default 1080p output. Sustained 30 native FPS and 60 presents/s
remain a target.

## SixM multiplayer

**SixM is optional.** This repository does not include or download SixM.
Install its DLLs only in the separate multiplayer profile below. To switch
modes after setup, quit the game and run one command from the repository root.
Both commands use Series S at 720p upscaled to 1080p. Each profile keeps
its own progress.

| Mode | Launch command |
| --- | --- |
| Single player | `./start-macos.sh --compare-runtime crossarch --thread-qos --output 1080p --play` |
| SixM | `LARP_MACOS_HOME="$HOME/.cache/vodka-macos-sixm" ./start-macos.sh --compare-runtime crossarch --thread-qos --output 1080p --play` |

One CrossArch client running [SixM build 189](https://github.com/traidy2222/sixm/releases/tag/p11.194)
joined the public **SixM Official EU 24/7 (Free Roam)** server with 13 other
players present. The test used a copied save and the server certificate
fingerprint from the public listing. This was a short connection test.

### Set up a separate multiplayer profile

Use the [CrossArch setup](#crossarch-on-apple-silicon) above first. Quit the
game. The commands below use a separate launcher configuration, saves, Wine
prefix and mods folder. Keep the `LARP_MACOS_HOME` setting on each launch.
These SixM commands use the original CrossArch profile without ARM64EC.
Select your game folder again if prompted. To share the downloaded runtime,
set `VODKA_ARM_WINE` to its full app path for both commands.

```sh
LARP_MACOS_HOME="$HOME/.cache/vodka-macos-sixm" ./start-macos.sh --setup-crossarch --no-arm64ec
mkdir -p "$HOME/.cache/vodka-macos-sixm/translator-comparison/.play/crossarch/bin/mods"
open "$HOME/.cache/vodka-macos-sixm/translator-comparison/.play/crossarch/bin/mods"
```

Download `sixm-mod-p11.zip` from [SixM releases](https://github.com/traidy2222/sixm/releases).
Copy **sixm.dll** and **sixm_host.dll** directly into the folder that opened.
Keep both from the same release. Read [what SixM shares](https://github.com/traidy2222/sixm/blob/main/docs/players/privacy.md)
before joining. Never share your `identity.key`.

### Playing online

Launch SixM with the multiplayer command above.
Open the server browser with **F8**, choose a name and a free-roam server,
then press **Enter**. On a Mac keyboard you may need **Fn** with the function
keys. The SixM console normally uses **F9**, which also toggles VODKA’s HUD.
Use **Ctrl+Shift+F8** for the recovery console if the shortcuts conflict.

Once connected, press **backtick** for the roster, **T** for chat or **F3**
for vehicles. On a Switch Pro, hold **R** and press D-pad Down for the roster
or Up for the browser. **L + D-pad Left** opens the spawn menu. On servers
with the standard [SixM controls](https://github.com/traidy2222/sixm/blob/main/docs/players/playing.md),
type `/players` in chat to find a friend’s number, then `/tp #12` to join
player 12 nearby. Both players need the same server, mode and zone.

- **Server list returns HTTP 500** — Check the [public directory API](https://sixm-servers.vercel.app/api/servers).
  If that also fails, retry `servers` in the SixM console later. To connect
  directly, use `join HOST:PORT FINGERPRINT` with the trusted host’s full
  64-character SHA-256 certificate fingerprint. Stop if the certificate differs.
- **Playing as a guest** — Quit the game and update both DLLs. On the EU
  server, build 188 showed the guest warning and build 189 joined without it.
- **Traffic disappears or stutters** — In one busy street scene, a sedan
  disappeared just after SixM logged the removal of a Lowline sedan.
  Five slow SixM object updates took 42–48 ms each during the
  17-second clip. The logs do not identify the exact car on screen. To
  investigate, compare the same location in single player with the same
  camera angle and graphics settings.

See the [SixM player guide](https://github.com/traidy2222/sixm/blob/main/docs/players/getting-started.md)
for modes, reconnects and controls.
