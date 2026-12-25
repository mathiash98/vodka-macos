# VODKA for macOS

Run your own unpacked Xbox Series game **version 1.0.2.1** on Apple silicon
with hardware ray tracing. VODKA builds locally and uses Apple's D3DMetal.
On **macOS 27 or newer**, the default is **CrossArch + [ARM64EC](#arm64ec-on-crossarch)**.
VODKA's loader, renderer, shader translator and audio code run natively on
Apple silicon. CrossArch translates the x64 game. Setup can download
the ARM64 MetalSharp Wine app with GPTK included. You don't need CrossOver
or CrossOver Preview for this path.

## Quick start

1. [Download VODKA for macOS (main ZIP)](https://github.com/mathiash98/vodka-macos/archive/refs/heads/main.zip)
   and extract the whole folder. Keep it somewhere writable.
2. Double-click **Start VODKA.command**. If asked, install Apple's Command
   Line Tools, then reopen the launcher. If [Homebrew](https://brew.sh/)
   is missing, the launcher can open its official installation page. Install
   it in the standard Apple silicon location and reopen the launcher.
3. Select the folder containing **MicrosoftGame.config** and **common.rpf**.
   VODKA checks the game files and remembers your selection.
4. Read the prompts in Terminal. Type **y** and press **Return** for each
   missing component you want to install. These can include Rosetta for build
   tools, Homebrew packages, Rust, [MetalSharp Wine](https://github.com/metalsharp/MetalSharp-Wine/releases/tag/v17.0)
   (1.6 GB), the Microsoft shader compiler and
   [LLVM-MinGW](https://github.com/mstorsjo/llvm-mingw/releases/tag/20261202)
   (125 MB) for ARM64EC. If you don't have the Microsoft import libraries,
   setup also offers to install msitools and download 289 MB of build packages.
   VODKA checks the Wine, shader compiler, LLVM-MinGW and Microsoft package
   downloads against pinned SHA-256 hashes. CrossArch also offers an 84 MB
   Wine source download for automatic audio switching.
5. Keep Terminal open. VODKA builds, tests CrossArch and the GPU, prepares
   shaders and launches the game. The first build and full prewarm can take
   several minutes. Wait for the pipeline counter before playing.

**Next time**, double-click the same file. Your game selection, tools, saves
and shader cache are reused. On CrossArch the preset is Series S, 720p upscaled to
1080p, hardware ray tracing, MetalFX 2× frame generation and full
prewarming. Play starts uncapped with VSync off. VODKA skips the intro and confirms Player A once.

**If Finder won't run the file**, open Terminal, type `sh` followed by a
space, drag **start-macos.sh** from the extracted folder into Terminal
and press **Return**. You can also run `sh ./start-macos.sh --help` from
that folder to see the options.

**If setup stops**, read the last message in Terminal. Fix the missing
component and reopen **Start VODKA.command**. A cancelled or failed
download can be retried. If you moved the game, reconnect its drive
or pick the new location. Keep `~/.cache/vodka-macos/data/` safe.
It contains your story saves.

### Common CrossArch commands

Run these from the VODKA folder. Close the game before changing setup.

| Task | Command |
| --- | --- |
| Set up, then play | `./start-macos.sh --play` |
| Set up without playing, or rebuild after a Git update | `./start-macos.sh --setup-crossarch` |
| Select a different game folder | `./start-macos.sh --setup-crossarch --choose` |
| Drag a path into Terminal if the picker fails | `./start-macos.sh --setup-crossarch --manual` |
| Test Wine, CrossArch and the GPU after setup | `./start-macos.sh --play --probe` |
| Try [Series X at native 1080p](docs/macos.md#series-x-at-native-1080p) with hardware RT and frame generation off | `./start-macos.sh --play --series-x` |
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
[display limits and F10](docs/macos.md#custom-output-and-frame-rate).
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
See [audio setup and troubleshooting](docs/macos.md#switch-audio-outputs-during-play).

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
Add `--fsr4 full-rg --fsr4-src /path/to/fsr4-native-macos` to measure
[FSR 4](docs/macos.md#experimental-fsr-4) instead of MetalFX.

Add `--name default` to reuse the frozen save from an existing recording.
The recording itself stays unchanged.

### Series S memory profiles

To play with your own save, run
`./start-macos.sh --play --series-s --ram-profile auto`. For a private
Rush Hour copy, use
`./start-macos.sh --benchmark --rush-hour --series-s --ram-profile auto`.
Both use CrossArch and ARM64EC, MetalFX at 1280×720 → 1920×1080 and
hardware ray tracing, with the FPS limit, VSync and frame generation off.
Ordinary `--play` keeps its existing settings. Series S play also accepts
`--fsr4` and follows an installed FSR 4 chosen in **F10 → Graphics**.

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
folder private. See [benchmark details](docs/macos.md#replaying-a-gameplay-benchmark).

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
launches. [See startup timings and how to measure your own](docs/macos.md#startup-timings).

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
[More about shader and pipeline caching](docs/macos.md#prewarming-and-rosetta-diagnostics).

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
| [Rust](https://rust-lang.org/tools/install/) | rustup installs the version pinned in [rust-toolchain.toml](rust-toolchain.toml), including `x86_64-pc-windows-gnullvm`. |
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
  DXR and 2× frame generation. If MetalFX interpolation fails repeatedly, VODKA
  uses motion-vector interpolation via D3DMetal. For blurry phone text try
  **Depth of field → Off** and restart. This affects the entire scene.
- **Upscaler** defaults to MetalFX. After [installing the optional FSR 4 hook](docs/macos.md#experimental-fsr-4),
  select **F10 → Graphics → Upscaler** and restart VODKA. Series X story play
  honors this setting at native resolution. Add `--fsr4 off` for a one-time override.
  For native 1080p and motion-vector frame generation, run
  `./start-macos.sh --play --series-x --mvfg`. Use `--framegen` instead for MetalFX 2×.
  Add `--settle` to `--play` or `--play --series-x` to try WinMac's
  [settle generator](docs/macos.md#settle-frame-generation) instead (experimental).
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
  [extended lighting views](docs/macos.md#packed-lighting-views)
  and a 30 FPS cap averaged 29.56 game FPS and 59.12 successful presents/s
  over 92 seconds. The 5th percentile was 27.48 game FPS, so sustained
  30/60 remains a goal. See [measurements and troubleshooting](docs/macos.md) and
  [implementation comparison](docs/macos-comparison.md).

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
  pressure alongside the play log. See the [report and opt-in experiments](docs/macos.md#experiments-for-frame-stalls-and-audio-dropouts).
- **GPU stalls with MetalFX**. Try `D3DM_ENABLE_METALFX=0 ./start-macos.sh --quick-start`
  with no other graphics overrides. This selects the game's upscaler and
  disables frame generation. Turning off frame generation alone still lets
  MetalFX upscale. [The M4 Max stall](https://github.com/mathiash98/vodka-macos/issues/2)
  remains under investigation. Keep the GPU timeout enabled.
- **Music stutter or crackling dialogue**. On CrossArch, run
  `LARP_AUDIO_TIMING=1 ./start-macos.sh --play` and check the play log.
  See [audio diagnostics](docs/macos.md#story-dialogue-and-audio-stutter)
  to compare pipeline worker counts and stereo output separately.
- **Missing shadow bounds**. For the known D3DMetal three-channel buffer issue,
  see the [experimental RGB32 workaround](docs/macos.md#shader-descriptor-layout)
  before trying `LARP_RGB32_RAW=1`.
- **Lights disappearing in square tiles**. Try
  [conservative coverage](docs/macos.md#local-lights-and-conservative-rasterization)
  with `LARP_CONSERVATIVE=3`. Extra draws can lower FPS.
- **Ghosts around moving objects**. For MetalFX 2×, try
  `LARP_METALFX_FG_REPAIR=1 ./start-macos.sh --quick-start` to replace invalid motion
  vectors. Separately try `LARP_METALFX_FG_GUARD=1` to correct generated
  pixels where both real frames agree. Both passes default to off and
  add GPU work. They do not affect MVFG or native frames.
- **Scene resolution with game TAA**. See the opt-in
  [scene scale setting](docs/macos.md#sharper-picture-without-an-upscaler).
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

Follow the [quick start](#quick-start) on macOS 27 or later. CrossArch runs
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
It turns off frame generation and asks the renderer to use the smaller
of 8192 MiB or the system GPU budget. The game can still use more unified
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
root and `VODKA_ARM64EC_SDK` to the [import library root](tools/macos/arm64ec/README.md).
Setup can reuse a local WinMac SDK read-only. It asks before downloading
missing tools or libraries.

Look for `VODKA host: ARM64EC release` in Terminal and
`ARM64EC host executable, x64 guest hooks` in the game log. Regular play
uses **your regular story save**. The benchmark works on a copy.
Expect a longer first prewarm if you previously used the x64 preset.

For the x64 host without the DLL, run `./start-macos.sh --play --no-arm64ec`.
Use `./start-macos.sh --setup-crossarch --no-arm64ec` to prepare that host
without playing. See the [comparison guide](tools/macos/arm64ec/README.md)
for paired runs with copied saves.

For the playtest settings below, [install and select FSR 4](docs/macos.md#experimental-fsr-4)
first, then use `./start-macos.sh --play --selective`. Only install
the hook from a checkout you trust. Its builder runs locally. MetalFX is
the default upscaler.

**M5 Pro playtest, December 20, 2026.** This earlier run used the x64
host with the ARM64EC helper DLL. The game reached its **30 native FPS**
cap during play. Over five minutes from the first generated frame, it
averaged **27.5 native FPS** and **53.9 successful presents/s** including
generated frames. The median of the one-second render samples was **29.6 FPS**.
Four frame intervals exceeded 250 ms, including two over one second.

The Mac had 48 GB of memory and ran macOS 27.2.1. This Series S run used
hardware ray tracing, VSync, [FSR 4.1.1 Full Reduced Grid](docs/macos.md#experimental-fsr-4)
to upscale 1280×720 to 1920×1080, and MetalFX 2× frame generation. FSR 4
requires separate installation and selection. Measuring the DLL’s effect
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

## Upstream Windows project

Based on [skuza-oss/vodka v0.9.0](https://github.com/skuza-oss/vodka/commit/e71f45ab581e2a6e4562e3dd4413ee72a29add5b). The following Windows instructions and benchmarks are from upstream.

**[🌐 vodka.build](https://vodka.build/)** · **[💬 Join VODKA on Fluxer](https://fluxer.gg/KWtkSeP9)** · **[☕ Support on Ko-fi](https://ko-fi.com/skuza)**

> [!CAUTION]
> **Official downloads only — the ONLY official VODKA website is [vodka.build](https://vodka.build/).** Any other site claiming to be VODKA is fake. Impersonators have distributed malware alongside the launcher.
>
> Download VODKA only from **[vodka.build](https://vodka.build/)**, **[GitHub Releases](https://github.com/skuza-oss/vodka/releases)**, or the official mirror **[git.gtahub.st/skuza/vodka](https://git.gtahub.st/skuza/vodka)**. Always verify your download against `SHA256SUMS.txt` from the same release before running it.

VODKA (by **skuza**) is a high-performance standalone Windows x64 fork of `larp`, an Xbox Series compatibility layer. It runs the title from a copy you supply and focuses on pushing rendered frame rates, VRAM stability, and effortless PC setup.

**This repository and its release ZIP contain no original game files, game code, game assets, saves, caches, or proprietary SDK binaries.** Supply your own copy of the Xbox Series title. The project is independent of the game's developer and publisher. The layer uses replacement HLSL written by hand or adapted from the layer's own shader translation output. See `shaders/replace/README.md` in the source tree.

## Community & support

- Official website: [vodka.build](https://vodka.build/)
- Chat, help and news: [VODKA on Fluxer](https://fluxer.gg/KWtkSeP9)
- Support development: [Ko-fi](https://ko-fi.com/skuza)
- Mirror (code and releases, used by the launcher when GitHub is down): [git.gtahub.st/skuza/vodka](https://git.gtahub.st/skuza/vodka)

## Requirements

- **Minimum GPU** is **NVIDIA RTX** or **AMD Radeon RX 6000+ (RDNA 2+)**, with **8 GB or more of VRAM** on either family. NVIDIA RTX is the tested Windows configuration. GPUs without mesh shaders may show missing objects.
- ⚠️ AMD Radeon support is experimental (RDNA 2 or newer). Even high-end GPUs may crash, show missing textures or fail to start. Start with FSR and frame generation off.
- Selected Radeon RX 7000 cards enable the car glass shader by default. RX 6000, RX 9000 and unrecognized Radeon devices skip it because some drivers hang or crash during compilation. Car windows may appear dark or flicker when it is skipped. Set `LARP_AMD_GLASS_PREPASS=0` before starting the launcher to disable the shader on other Radeon cards.
- Windows 10 or 11 x64 and an x86-64-v3 CPU with AVX2. For experimental Linux support, see the [Linux guide](linux/README.md).
- A Direct3D 12 GPU and driver with enhanced barriers, Shader Model 6.6, Resource Binding Tier 3 for direct descriptor indexing, and support for 32-lane waves. Hardware ray tracing requires DXR. The benchmark below used an RTX 3070 and the Series S preset. Other GPUs, drivers, and the Series X preset may behave differently. [Direct3D 12 descriptor indexing requirements](https://microsoft.github.io/DirectX-Specs/d3d/HLSL_SM_6_6_DynamicResources.html#device-capability).
- On Windows, Microsoft Direct3D 12 Agility SDK 1.620.2 beside the executable. The downloader also offers DLSS, FidelityFX, Streamline, and SDL3 for the features you use.

## Quick start

For a per-user Windows installation, download `VODKA-Setup.exe` and `SHA256SUMS.txt` from the same release. Compare the installer hash using `Get-FileHash -Algorithm SHA256 .\VODKA-Setup.exe` before running it. Choose a dedicated VODKA folder.

For a portable installation, download `vodka-win64.zip` and `SHA256SUMS.txt` from the same release. Compare the listed hash with the output of `Get-FileHash -Algorithm SHA256 .\vodka-win64.zip`, then extract the ZIP to a writable folder outside your game directory.

To keep launcher settings beside the executable, create an empty file named `vodka-portable.txt` next to `vodka-launcher.exe` before first launch. Existing saves and settings stay where they are.

New installations follow the Windows display language. Choose **Settings → Launcher → Language** to switch languages or return to **System Default**. This setting only changes the launcher. The game has its own text and subtitle setting.

With multiple controllers connected, Auto checks for duplicate input from remapping software. This can delay PlayStation buttons and triggers by about 16 ms. Two simultaneous button presses on different controllers can look like a duplicate.

If a PlayStation controller does not respond, install **SDL3** under **System → Runtimes** and choose **SDL** under **Settings → Controls → PlayStation controller input**. Restart the game. **Native** gives the controller priority and pauses other controllers while it reports input. **Auto** respects your existing environment overrides. Switching input modes keeps your saved trigger and vibration preferences.

For high polling rates such as 8 kHz, try `LARP_MOUSE_RAW_BATCH=1` to combine queued movement on the dedicated mouse thread. This is off by default.

Set `LARP_HIDE_PAD_CURSOR=1` to hide the pointer on controller input until the mouse moves again. Leave it unset or use `LARP_HIDE_PAD_CURSOR=0` to keep the default behavior. You can also edit `bindings.ini` during play. The game reloads saved changes automatically.

### GUI launcher

Keep `vodka-launcher.exe` beside `vodka.exe`. The redesigned single-window launcher opens with H5 branding and the Dawn startup splash.

1. Choose your game folder in **Settings → Launcher → Folders**. You can also change the paths for saves, settings and the shader cache there.
2. The launcher automatically installs missing runtimes recommended for your GPU. Open **System → Runtimes** to install optional components or select **Repair** for files that fail verification. To manage downloads yourself, turn off **Install runtimes automatically** in **Settings → Launcher**.
3. In **Settings → Graphics**, choose a console profile under **Console quality** and a separate **Quality preset**. **Undo** restores only the settings affected by your last profile or preset change in this session.
4. Set resolution, HDR and the frame rate limit in **Settings → Display**. Remap keys in **Settings → Controls → Key bindings**. Changes save automatically. Select **Play** to start the game.

If the launcher reports a missing Microsoft Edge WebView2 Runtime, install or repair the Evergreen Runtime and reopen the launcher. The `vodka.exe` command line works without WebView2.

To watch the opening videos, turn off **Settings → Game → Skip intro videos** before starting the game.

**Go back to an older version** in **Settings → Launcher → Version → Other versions**. Select an eligible stable release from v0.4.15 onward, then confirm **Install and restart**. This changes the VODKA launcher and runtime together. Game files, saves and caches stay in place. Older launchers may ignore newer settings, so keep a copy of custom settings and shaders. Use **Check for updates** to return to the latest release.

### In-game settings and performance

- **F9** is the default performance overlay key. It cycles through the compact overlay, the full overlay and off. Both show the running VODKA version, FPS and frame time. The full view plots the last 120 frames and marks hitches with a dot and their duration.
- **F10** opens **Graphics**, **Display**, **Controls**, **Key bindings** and **Advanced**. Click a tab, scroll the list and drag sliders, or use Tab and the arrow keys. On a controller, use the shoulder buttons and D-pad. The info panel shows when each change takes effect. Set the resolution in the launcher before starting the game.
- To restore one setting, choose **Reset to default**, press Delete or use X on a controller. An orange dot marks a saved value that differs from the default.

**Rain fix** is on by default on game version 1.0.2.1. It restores missing rain in free roam and leaves mission and cutscene weather alone. Turn it off under **Settings → Game → Fixes** in the launcher or set `LARP_RAIN_FIX=0` for direct launches. **F10 → Graphics → Effects → Rain fix** overrides that choice immediately. Reset it to default to follow the launcher or environment again.

**Smooth frame pacing** keeps frames evenly spaced when the game runs below the frame rate limit. It is on by default and may add a little input delay. Change it under **F10 → Graphics → Smoothness and response** or **Settings → Display → Screen** in the launcher. Direct `vodka.exe` launches also accept `LARP_FRAME_PACING=0`, which overrides `frame_pacing` in `settings.ini`. On Windows, the launcher clears this variable.

Find these settings under **F10 → Display → Overlays**. The launcher also offers the overlay key, size and alerts under **Settings → Display → Overlays**.

- **Performance overlay key** changes the shortcut immediately. Choose **Off** to disable the shortcut while keeping the launch setting independent. The overlay takes priority over other shortcuts on the same key, including the **F11** alert control. **F10** stays reserved for settings. In `settings.ini`, set `panel_key = f12` or `panel_key = off` under `[picture]`. For direct launches, `LARP_PANEL_KEY` overrides this setting.
- **Performance overlay size** scales the panel from 75% to 200% (default 100%). Enable **Performance overlay** in the launcher to see the size control there. The panel shrinks to fit. `LARP_PANEL_SCALE` overrides the saved size.
- **Performance overlay position** moves the panel to any corner. The default is top left. Set `LARP_PANEL_POSITION` to `top-left`, `top-right`, `bottom-left` or `bottom-right` to override `panel_position`.
- **Settings menu size** scales F10 from 75% to 115% (default 100%). `LARP_MENU_SCALE` overrides `menu_scale`.
- **Overlay opacity** sets the background of the performance overlay, settings menu and notices from 40% to 100% (default 80%). `LARP_OVERLAY_OPACITY` overrides `overlay_opacity`. Both percentage overrides accept `85`, `85%` or `0.85`. F10 saves these choices in `settings.ini`.
- Open **F10 → Display → Performance alerts** to change the default **Auto** mode. Press **F11** during a warning to dismiss alerts until you restart the game. **Always** shows what limits FPS at the top of the screen. In this mode, **F11** hides or shows the bar. Choose **Off** to stop alerts.

### First-person camera

On game version 1.0.2.1, turn on **First-person view** under **F10 → Display → Camera** or **Settings → Game → Camera** in the launcher. **F7** switches views. **First-person field of view** sets the horizontal angle at 16:9 from 70° to 120°. Zoom and camera effects can change the visible angle. Use **Reset to default** in F10 to restore the original angle.

### HDR

Turn on HDR in Windows, enable **HDR** in **Settings → Display**, then restart the game. Adjust the four sliders there or under **F10 → Display → Brightness and HDR** while playing. Each slider overrides the game’s HDR menu until you reset it to default.

- **Peak brightness** (`hdr_peak_brightness`) sets the brightest highlights. Match your display's peak brightness. Choose 400 to 2000 nits in steps of 100, or 2500, 3000 or 4000. The game defaults to 1000.
- **Black level** (`hdr_black_level`) controls shadow depth. Lower values give deeper blacks.
- **Picture brightness** (`hdr_brightness`) controls overall brightness within the peak limit. Both brightness and black level range from 0 to 100 in steps of 5 and default to 50.
- **HUD brightness** (`hdr_paper_white`) sets the brightness of the HUD, menus and overlays. Choose 80, 100, 120, 150 (default), 180, 203, 250, 300, 400 or 500 nits. Direct `vodka.exe` launches also accept `LARP_HDR_PAPER_WHITE` from 80 to 500. The launcher clears this variable, so use the slider when launching from there.

If the picture starts dim, change **Picture brightness** under **F10 → Display** and change it back. The game normally gets a one-frame black level adjustment shortly after the world appears to refresh its HDR settings. Set `LARP_HDR_REFRESH=0` to disable this startup workaround for troubleshooting.

### Linux launcher

Windows and Linux use the same Tauri launcher. On Linux, install GTK 3 and WebKitGTK 4.1, extract `vodka-linux-x86_64.tar.gz` on a Linux filesystem and run `./vodka-launcher` inside the extracted `vodka` directory. In **System**, choose Proton with umu or an initialized Wine prefix for the Windows runtime, then select **Check setup**. Linux support is experimental. See the [Linux guide](linux/README.md) for dependencies, manual updates and command-line helpers.

### Command line

Open PowerShell in the extracted folder. This example downloads the Direct3D runtime, DLSS, Streamline, MFG-Unlocker (for RTX 20/30/40 DLSS Frame Generation), FidelityFX, and SDL3. Use `-Components D3D12` for the Direct3D runtime alone. The downloader verifies pinned SHA-256 digests and saves upstream license terms beside them.

```powershell
.\scripts\get-runtimes.ps1 -Components D3D12,DLSS,Streamline,MFG,FSR,SDL3
$env:LARP_DLSS_PATH = Join-Path $PWD.Path 'dlss'
$env:LARP_STREAMLINE_DIR = Join-Path $PWD.Path 'streamline'
$env:LARP_MFG_UNLOCKER = Join-Path $PWD.Path 'mfg\MFGUnlocker.dll'
$env:LARP_FSR_PATH = Join-Path $PWD.Path 'fsr'
$env:LARP_RESOLUTION = '1920x1080'
$env:LARP_FRAME_RATE = '60'
.\vodka.exe run 'F:\Games\Xbox Series Title\game_scarlett_master.exe' --execute --console series-s
```

Run `.\vodka.exe config` to see the active data and cache paths. On Windows they default to `%LOCALAPPDATA%\larp\data` and `%LOCALAPPDATA%\larp\cache`. If a `data` or `cache` folder already exists beside `vodka.exe`, as in a portable installation, that folder is used instead, and the launcher picks it up on first run too. Set `LARP_DATA_DIR` and `LARP_CACHE_DIR` to use other locations outside the source checkout.

### DLSS 5 Neural Rendering

Neural Rendering is experimental and off by default. It requires native Windows, an active upscaler and a current NVIDIA driver. Install the model under **System → Runtimes**. GeForce RTX 50 and recognized RTX PRO Blackwell workstation and laptop GPUs require a signed NVIDIA model and confirmation from NGX. GeForce RTX 20/30/40 and recognized RTX A-series and RTX Ada workstation and laptop GPUs prefer the signed model and can use the SHA-256-verified openNR fallback with driver 610.88 or newer. A model number alone, such as RTX 5000, does not identify the architecture.

### Native DLSS Frame Generation on RTX 20/30/40/50 (Built-in MFG-Unlocker)

On NVIDIA RTX GPUs (including RTX 20/30/40 series), the launcher integrates [Universal MFG-Unlocker v1.7.3](https://github.com/dashdogy/MFG-Unlocker) directly alongside NVIDIA Streamline so you get **native DLSS Frame Generation (2×–4×) + NVIDIA Reflex** with much higher visual quality than FSR Frame Generation:

```ini
upscaler = dlss
upscaler_mode = quality
frame_generator = dlss
frame_generation = 2x
reflex = on
```

Game Default (TAAU) uses the game’s own upscaler. At 1920×1080 it renders at 1280×720. Existing `upscaler = off` settings keep this behavior.

`upscaler_mode` takes `native` (DLAA with DLSS), `ultra quality`, `quality`, `balanced`, `performance` or `ultra performance`.

For Series S DLAA, select an output resolution up to 2560×1440, then choose DLSS and Native / DLAA. Auto works if it selects DLSS. Native mode is experimental on Series S and falls back to Quality if the memory checks fail.

With DLSS, FSR or XeSS, Auto selects Quality on Series S and Performance on Series X. Scaled render sizes round to whole 16-pixel tiles to keep reflection buffers aligned: at 1920×1080, Quality renders at 1280×720 and Performance renders at 960×544 on either profile (1920×1088 for Series X Performance at 3840×2160). DLAA uses the exact output resolution. The launcher shows the expected input size beside each mode. Open the performance overlay to see the game’s actual render and output sizes. The separate DLSS model preset changes how DLSS processes the image.

**XeSS frame generation** requires **Intel XeSS** from **System → Runtimes**. In **Settings → Graphics**, set **Frame generation** to **2x**, then select **XeSS** under **Frame generation type** on NVIDIA or AMD. Restart the game. You can keep DLSS as your upscaler. This selects Intel’s swap chain and skips MFG Unlocker. It does not load a separate XeSS engine from an external SM86 pack.

FSR is also available for both upscaler and frame generator (`frame_generator = fsr`, `frame_generation = 2x`). The benchmark figures below count native rendered frames with frame generation disabled.

### PC recommendations and save imports

Open **System → Health → PC recommendations** to check the page file, GPU selection, driver, NVIDIA shader cache profile, hardware-accelerated GPU scheduling, game files, controller remappers, overlays, RAM, disk space and VRAM settings. **Apply all recommended** applies eligible fixes together. Page file and GPU scheduling changes require administrator approval and a restart.

To play with saves from LarpCity or another VODKA folder, open **Saves**. **Use this folder** switches to them without copying anything. **Import** copies them, and only while your current folder has no saves.

### Mods

Open **Mods → Folders** in the launcher and select **Open folder**. Copy trusted `.dll` or `.asi` files directly into the `mods` folder beside `vodka.exe`. Return to the launcher to refresh the list. Mods can access your files and run code on your PC.

Close the game before switching mods on or off. The next launch uses the enabled files. Check **System → Logs** for load errors. The optional extra folder is searched first. Duplicate names can be skipped, and ViceHook manages nearby ASI files.

**Native mods** and **VISE** are separate. Disabling native mods leaves VISE active. If VISE is installed, manage its loader, plugins and scripts in its own section. Luau scripts need `vise-luau.asi`. The launcher leaves conflicting files alone.

For command-line use, `LARP_MODS_DIR` adds a search folder and `LARP_NO_MODS=1` disables native mods. Native loading is based on LarpCity.

### Ultrawide (built-in VI-Ultrawide)

In **Settings → Display**, use **Aspect ratio** to filter **Resolution** by 16:9, 16:10, 21:9, 32:9, 3:2 or 4:3. Choose **Auto** to see all 24 sizes grouped by aspect ratio, with your display's group first. **Benchmark** offers the same sizes. The launcher shows the expected Auto output and flags black bars or downsampling.

An explicit **Resolution** (or `LARP_RESOLUTION`, for example `3440x1440`) takes precedence over `uw-options.ini`. VODKA applies the required aspect and UI fixes automatically using [VI-Ultrawide](https://github.com/outcome/VI-Ultrawide) by **outcome**, built into `vodka.exe` without a separate `dxgi.dll`.

For native display sizing and custom FOV or HUD settings, set **Resolution** to **Auto** and enable **Ultrawide options (uw-options.ini)** (or set `LARP_ULTRAWIDE=1` without an explicit resolution). The first launch with this option enabled creates `ultrawide\uw-options.ini` beside `vodka.exe`. Set `res_x` and `res_y` there to override the detected size, or adjust `fov_scale`, `hud_scale` and `disable_upscaling`. The option is off by default.

On Series X at **3440x1440** or **2560x1080** with default HUD scale, you can try `LARP_UW_MAP=plane` for blocky HDR text or oversized pause-map markers. It draws the interface into a separate buffer at the HUD layout size. Leave `hud_scale` blank. Remove the variable and restart to return to the standard layout.

### Mouse and keyboard

Use **F10 → Controls** for aim sensitivity, driving, **Extra PC keys** and **Button icons**. Open **F10 → Key bindings** to remap an action. Select its key, then press a new key or mouse button. Esc cancels and Delete clears the binding.

Extra PC keys include **H** for headlights, **G** for quick throw or detonation, **X** to switch shoulders, **Ctrl** to dive and the right mouse button to aim from a vehicle without braking. Controls are adapted from `CNF-Mouse-Keyboard`, `Night6767/NativeKeyboardandMouse`, `Darner` and `larpcity/larp` (GPL-3.0-or-later).

Keep your current controller scheme. With the default keyboard bindings, use **Shift** to run, **Space** to jump or use the handbrake, **Ctrl** to crouch or lean, **N** for the horn, and **Enter** to confirm menus. For automatic repeated taps, bind **Shift** to **Auto-sprint** under **F10 → Key bindings** and choose **Tap** under **F10 → Controls → Sprint input**. To mute controller feedback, set **Vibration & Haptics Strength** to **0** in the game's controller settings.

**Partial trigger pressure** — For a minigame that needs a steady trigger, hold **U** for LT or **O** for RT. Each starts at 50%. For a single-trigger prompt, a vehicle interaction, or a minigame that doesn't detect these keys, hold **Alt** as well (the default **RightStickMouse** modifier).

| Hold | Decrease | Increase |
| --- | --- | --- |
| **U** for LT | **7** | **8** |
| **O** for RT | **9** | **0** |

Use the top row of number keys. Release the number to keep that pressure, then release **U** or **O** to let go of the trigger. You can hold both triggers at different levels. For example, to steady engine RPM, hold **Alt + O**, tap **9** or **0** until the gauge is in range, then keep holding **Alt + O**. Existing key assignments take priority. In detected two-trigger minigames, the mouse buttons also raise pressure gradually while held and lower it on release.

**Slow walk** — Walk is unbound by default. Add `Walk = LAlt` to `bindings.ini` and hold **Left Alt** while moving on foot. Set `WalkScale` to a fraction (0.1–1.0) or percentage (10%–100%) of full stick travel. The default is 0.3. Values outside the range are clamped. Vehicles, menus, minigames and the radio keep normal movement. With this example and the default `RightStickMouse = Alt`, use **Right Alt** for mouse stick control and partial triggers.

With **Keyboard vehicle controls** on, pilots use **W/S** for throttle, **Shift/Ctrl** for pitch, **Q/E** for yaw and **G** for landing gear. Throttle follows the forward and back bindings. Choose two non-conflicting pitch keys under **F10 → Key bindings → Aircraft** or **Vehicles and aircraft** in the launcher to keep those keys on throttle. If either direction has no usable key, forward and back control pitch instead.

For a classic PC flight layout, enable **Aircraft bumper yaw** under **F10 → Controls → Aircraft**. Edit the active `bindings.ini`, use **F10 → Key bindings → Aircraft**, or open **Keybinds → Vehicles and aircraft** in the launcher:

```ini
AircraftYawLeft = A
AircraftYawRight = D
AircraftPitchForward = Num8
AircraftPitchBack = Num5
AircraftRollLeft = Num4
AircraftRollRight = Num6
AircraftFire = Space
AircraftGear = G
```

Yaw, pitch and landing gear bindings apply even when **Aircraft bumper yaw** is off. The switch enables separate roll and fire bindings, the tenkeyless option and controller remapping. Save the file to reload valid changes during play. `Num4` means the numeric keypad, while `4` means the top number row; enable Num Lock for the keypad. Throttle continues to follow `MoveUp` / `MoveDown` (W/S by default), so changing those shared bindings also changes movement and ground-vehicle controls.

`AircraftRollLeft`, `AircraftRollRight`, and `AircraftFire` are unbound by default in the launcher. Roll directions accept multiple keys; `AircraftFire` accepts one key. Clear the bindings to keep the original shared roll axis and fire mapping.

Set both roll directions to usable, non-conflicting keys to replace the shared left/right movement axis **only while piloting**. A/D can then supply yaw without also banking. `AircraftFire` sends aircraft weapon fire independently of the yaw keys. On foot, in ground vehicles, as a passenger and in menus, the ordinary bindings remain active. Quick Navigation keeps its menu buttons, and manual right-stick / forced on-foot modes keep their existing behavior.

With **NativeActions** enabled on supported retail build 1.0.2.1, yaw uses dedicated native flight inputs once both directions are connected. Holding the yaw key then no longer sends the virtual X/B buttons shared with phone actions; the explicit cancel binding still works. Until those routes are available, or with native actions disabled, yaw keeps the virtual-pad fallback and can still overlap phone actions.

Leaving the optional roll/fire bindings unassigned preserves the shared roll axis and fire fallback. An incomplete or conflicting roll pair falls back to the shared movement axis. Existing files and the default layout are not rewritten. Keyboard driving must be enabled; some aircraft do not have weapons or retractable landing gear.

Under **Display → Overlays**, select Off, Simple or Full. Cycling the overlay saves the mode for next time. If the file cannot be saved, the shortcut still works for this session. For direct launches, `LARP_PERF_OVERLAY` sets the starting mode and leaves the saved preference alone. You can also choose the settings menu key (F1 to F4 or F10), change the performance overlay key, or turn off the first-person shortcut to free F7. These shortcuts take priority over actions such as the horn or headlights. If the overlay uses F7, move it to another key before using F7 for first person or an action. The controller View + Menu chord also opens settings. If needed, reset `menu_key` to `default` in `settings.ini` to restore F10.

**Other shortcuts** · `F5` temporarily use on-foot controls · `F6` lock or unlock the cursor · `F7` switch views · `F8` cycle vehicle camera auto-center · `[` / `]` adjust aim sensitivity · `Alt+Enter` toggle borderless fullscreen.

`F8` cycles **Camera auto-center** through **Auto**, **Off** and **Original**, and saves the choice to `bindings.ini`. **Auto** waits 1.5 seconds after you move the mouse. **Original** keeps the game's own timing. The launcher calls these **1.5 s** and **Console**, and `bindings.ini` uses `auto` and `on`. If VODKA cannot save `bindings.ini`, the camera keeps its current mode.

**Classic PC flight layout on controllers** — Enable **Aircraft bumper yaw** in **F10 → Controls** or the launcher's **Keybinds → Vehicles and aircraft**. It is off by default. With **Extra PC keys** enabled and both native yaw routes connected on supported build 1.0.2.1, Xbox **LB/RB** or DualSense **L1/R1** turn the nose. Hold **X** or **Square** for the weapon wheel, and release to close it. **A** or **Cross** fires and confirms. **B** or **Circle** keeps its usual cancel action. Drone races keep the default controls. For a keyboard without a number pad, also enable **Aircraft tenkeyless** to use the keyboard look keys for pitch and roll.

### Photo mode export

Use the game's capture action in photo mode to save a full-size SDR PNG. The file is in the `screenshots` folder under Vodka's active data directory. Run `vodka.exe config` to see the directory, or set `LARP_DATA_DIR` to choose it. HDR10 captures are converted to SDR for the PNG.

### Effects

Find these settings under **Settings → Graphics → Effects** in the launcher and **F10 → Graphics → Effects** in game. You can also edit `settings.ini`.

- **Motion blur** (`motion_blur`) blurs camera and object movement.
- **Depth of field** (`depth_of_field` / `LARP_DEPTH_OF_FIELD=0`) keeps everything in focus when off.
- **Colour filter** (`color_filter` in `[picture]`) reduces the yellow cast in the rendered picture. **F10 → Graphics → Effects** and the launcher offer 0% (default, unchanged), 25%, 50%, 75% and 100% (strongest correction). `LARP_COLOR_FILTER=0..100` overrides the saved choice. Changes take effect live without rebuilding game shaders. The filter also affects UI drawn into the scene. Separately drawn UI stays unchanged.
- **Vignette** (`vignette` / `LARP_VIGNETTE=0`) darkens the corners. Turning it off rebuilds about 13 shaders at the next launch.
- **Aim and speed vignette** (`aim_vignette` / `LARP_AIM_VIGNETTE=0`) darkens the corners and changes exposure while aiming or driving fast. Requires version 1.0.2.1.
- **Dark screen edges** (`dark_edges` / `LARP_DARK_EDGES=0`) darkens the borders. Turn it back on if you see blocky edges.
- **Heat haze** (`heat_haze` / `LARP_HEAT_HAZE=0`) adds a shimmer above hot surfaces. Turning it off leaves the sky and atmosphere intact.

The five effects below **Motion blur** are experimental and default to **On**.

## Performance

Measured on an **RTX 3070 8 GB** + **Ryzen 5 7600 (6C/12T)**, Xbox Series S preset, **1920×1080**, **DLSS Quality (Preset K)**, **Hardware Ray Tracing ON**, **Native / Frame Generation OFF**, 8 subrender workers, warm caches:

### VODKA v0.4.0 vs LarpCity `v1.2.6-rc.2` (Back-to-Back Warm Runs, `-NoCardTimes`)

| Benchmark | **VODKA v0.4.0** | LarpCity `v1.2.6-rc.2` (`06c7b857`) | Gain |
| --- | ---: | ---: | ---: |
| **City — Median (120 s open world)** | **`30.4 fps`** (`33.0 ms`) | `25.4 fps` (`39.4 ms`) | **+19.7%** (`+5.0 fps` / `-6.4 ms`) |
| **City — Matched Draws (`8.4k–9.1k`)** | **`29.8 fps`** | `26.0 fps` | **+14.6%** (`+3.8 fps`) |
| **City — 1% Low (p99 frametime)** | **`23.4 fps`** (`42.8 ms`) | `20.4 fps` (`49.1 ms`) | **+14.7%** (`+3.0 fps`) |
| **City — CPU Frame Prep** | **`3.9 ms`** | `6.3 ms` | **-38.1%** (`-2.4 ms`) |
| **Prologue — Median (best of 2 `rc.2`)** | **`47.0 fps`** | `43.2 fps` | **+8.8%** (`+3.8 fps`) |
| **Prologue — 1% Low (p99 frametime)** | **`36.2 fps`** | `33.0 fps` | **+9.7%** (`+3.2 fps`) |
| **Prologue — Peak VRAM** | **`6,122 MB`** | `6,414 MB` | **-292 MB** |

### Deterministic Prologue Cutscene (Historical Progression, `-NoCardTimes`)

| Metric / Draw Band | Original `cnf` v2 (`ce75e9b`) | **VODKA v0.2.2** | **VODKA v0.3.0 (Fat LTO + PGO)** | Gain vs `cnf` v2 |
| --- | --- | --- | --- | --- |
| **Overall Median FPS** | `40.20 fps` (`25.60 ms`) | `49.70 fps` (`20.10 ms`) | **`49.70 fps`** (`20.10 ms`) | **+23.6%** (`-5.50 ms`) |
| **Overall Mean FPS** | `36.34 fps` | `45.59 fps` | **`47.11 fps`** | **+29.6%** |
| **500–2000 draws** (interior / close-ups) | `43.80 fps` (`23.90 ms`) | `52.50 fps` (`19.10 ms`) | **`55.20 fps`** (`18.10 ms`) | **+26.0%** (`-5.80 ms`) |
| **3000–4500 draws** (heavy outdoor / water) | `27.60 fps` (`36.20 ms`) | `35.90 fps` (`27.80 ms`) | **`38.60 fps`** | **+39.9%** |
| **4500–7000 draws** (peak complexity) | `31.50 fps` (`31.70 ms`) | `35.90 fps` (`27.80 ms`) | **`36.90 fps`** | **+17.1%** |
| **Time to World Entry** | `60.5 s` | `52.4 s` | **`42.4 s`** | **-29.9%** (`-18.1 s`) |
| **Peak VRAM** | `7511 MB` | `7428 MB` | **`6415 MB`** | **-1096 MB** |

### Apples-to-Apples Same-Path `v0.2.2` → `v0.3.0` Progression (`LARP_CARD_TIMES=1`, `-Fast`)

| Build (same binary path & warm cache) | Overall Median | Mean | 1% Low | CPU Prep Median | `500–2000` draws | `3000–4500` draws |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **VODKA v0.2.2** baseline | `38.70 fps` (`26.00 ms`) | `39.67 fps` | `25.40 fps` | `6.20 ms` | `49.50 fps` (`22.00 ms`) | `30.20 fps` |
| **VODKA v0.3.0 (Fat LTO + PGO)** | **`50.00 fps`** (`20.00 ms`) | **`47.14 fps`** | **`33.40 fps`** | **`3.00 ms`** | **`55.70 fps`** (`18.40 ms`) | **`37.60 fps`** |
| **Net `v0.3.0` Gain vs `v0.2.2`** | **+11.30 FPS (+29.2%)** | **+7.47 FPS** | **+8.00 FPS (+31.5%)** | **-3.20 ms (>2×)** | **+6.20 FPS (-3.60 ms)** | **+7.40 FPS (+24.5%)** |

### Open-World City Stress Test (`v0.3.0`, 15 s warmup + 120 s measurement, `-NoCardTimes`, 7000+ draws)

- **Overall:** **`33.00 fps` median** (`30.30 ms`), **`32.96 fps` mean**, **`48.4 s` world entry**, **`5867 MB` peak VRAM** (with NVIDIA DXCache trimmer reclaiming up to **~3.0 GB** of system RAM working set and `sendprep` gaining up to **1.29 ms/frame** of CPU/GPU overlap).
- **By draw band:** `3000–4500`: **`37.70 fps`** · `4500–7000`: **`33.10 fps`** · `7000+`: **`32.00 fps`** (`31.30 ms`).

In addition to Sprints 1–8 (which cut D3D12 command-list submissions from **152.5 to 78 lists/frame** and stripped >28,000 static DXIL instructions while keeping bit-exact unfused `SV_Position` invariance), `v0.3.0` adds Fat LTO + Prologue/City PGO (`x86-64-v3`), `RaytraceVBuffer` release-counter removal & `RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES` across 81 compute RT shaders, VRAM `LiveSlab` + `PREFER_FAST_TRACE` DXR acceleration, lock-free descriptor & region hot paths, 8 GB VRAM size-segregated heaps + `ownedslab` + `placeline`, split `sendprep` submissions, the complete **Gimzzy v3.0.0** audio-crackling and RAM/VRAM leak fix pack, and `larp-shader` exact mesh output counts & native f16/interp fixes. See the [changelog](CHANGELOG.md) for full details.

### Offline shader prewarming

To pre-translate shaders into the active `LARP_CACHE_DIR\shaders` cache before launching (also integrated into the GUI launcher):

```powershell
.\vodka.exe prepare-shaders 'F:\Games\Xbox Series Title' --pipelines
```

Choose **Settings → Advanced → Shader preparation**. **Full** is the launcher default. **Balanced** prepares compute shaders and graphics shaders used in previous draws. **Fast** translates shaders without preparing pipelines. On the command line, use `--prepare-mode full`, `--prepare-mode balanced` or `--prepare-mode fast`. The CLI defaults to Fast. The existing `--pipelines` flag selects Full and cannot be combined with `--prepare-mode`.

## Diagnosing long frames

For a repeatable GPU crash, enable **Settings → Advanced → GPU crash diagnostics** before launching again. This adds diagnostic overhead. Turn it off after collecting the log. After a graphics failure the launcher records lighter details by itself (`LARP_D3D12_DRED=hw`) until three runs have ended cleanly; **Crash details after a graphics failure** in the same place turns that off. Command-line users can set `LARP_D3D12_DRED=hw` for hardware breadcrumbs on supported devices. A value you set yourself always wins over both launcher settings.

Keep the shader cache when updating. Upgrading to v0.7.7 requires one shader rebuild. Future updates can reuse unchanged translations when your GPU profile and settings match the verified shader table. The first launch can take longer while VODKA refreshes the pipeline manifest. It loads previously used pipelines and shadow casters while there is enough free RAM and Windows commit space.

The log reports frame intervals of 65 ms or more after startup. Search for `hitch: frame interval` and `DLSS frame generation: paused`. Times are in milliseconds. The preparation, wait and presentation counters can overlap, so adding them can overstate the delay.

Each hitch report shows the time and volume of data copied from the game's memory during preparation (`copies_ms`, `copies_mb`). `copyback_ms` measures time spent comparing and copying results back, and `copyback_mb` counts the data that changed. Both pairs measure activity between consecutive presents. Worker activity can cross frame boundaries, so compare several reports from the same view before attributing a slowdown to copying or streaming.

Optional environment variables for troubleshooting are listed below. Restart the game after changing one.

| Variable | Effect |
| --- | --- |
| `LARP_HITCH_MS=100` | Log frames of 100 ms or longer. Set to `0` to disable these reports. |
| `LARP_LOG_HITCH_DETAIL=1` | Add a `submission detail for long frame` line to each hitch report. The three parts of `prep_ms` cover initial uploads and write tracking (`prep_setup_ms`), list refreshes and snapshots (`prep_refresh_ms`), then remaining uploads and finalization (`prep_send_ms`). The `send_*_ms` values split `prep_send_ms` into tile mappings (`tiles`), streamed mips (`mips`), texture uploads and views (`textures`), locked buffer objects (`objects`), geometry (`pieces`), buffer uploads (`buffers`), copy queue submission (`copy_queue`), GPU-side copies (`card`) and the upload signal with command list closes (`close`). `submit_lock_ms` measures acquiring the submission lock. `async_submit_ms` covers CPU work after preparation through the asynchronous queue call. `sync_submit_ms` and `relay_wait_ms` separate synchronous CPU time from relay waits. The top relay reason ranks accumulated time. Work can overlap and cross frame boundaries. |
| `LARP_DSTORAGE_SHIELD=0` | Turn off the temporary priority boost for urgent storage reads. |
| `LARP_DSTORAGE_BARRIER_PRIO=0` | Turn off FIFO realtime texture-ring draining and immediate polled synchronous packfile reads. |
| `LARP_SNAPSHOT_SCATTER=0` | Copy shader data snapshots one at a time instead of filling a batch with a GPU shader. |
| `LARP_SNAPSHOT_WIPE=0` | When snapshots are copied individually, clear the padding for each one separately. This has no effect on batches filled by a GPU shader. |
| `LARP_RESET_TARGET_VIEWS=0` | Skip cleanup of unused standalone render target views after a reset. This can keep more video memory in use. |
| `LARP_PLACE_VALUES=0` | Disable an optimization that lets some Radeon compute shaders reuse calculations across branches. Changing this setting can make VODKA prepare shaders and pipelines again. |
| `LARP_HELPER_AT_ENTRY` | Set to `0` to disable the early helper-lane check used by five pixel shaders on native RDNA 3 drivers. Changing this setting can make VODKA prepare shaders and pipelines again. |
| `LARP_SCRIPT_GUARD=0` | Disable recovery from two known script crashes on game version 1.0.2.1. Use this only to reproduce a crash. |
| `LARP_RR_SPECULAR_MOTION=0` | Stop generating motion vectors for reflections when DLSS Ray Reconstruction is active. |
| `LARP_STREAM_SPEED_RULE` | Experimental. At driving speed, `title` (default) keeps the game's limit on texture upgrades, `soft` relaxes it when memory and the loading queue have room, and `off` removes it. |
| `LARP_STREAM_SCORE=1` | Log how long texture updates take and how long detail is held back. Search for `stream score`. |
| `LARP_RR_CHECK=1` | Log missing or delayed inputs to DLSS Ray Reconstruction and whether reflection motion vectors are in use. Search for `RR check`. |
| `LARP_MESH_DRAIN` | To diagnose GPU hangs, set this to a comma-separated list of 16-digit hexadecimal mesh shader hashes or `all`. This adds waits before selected mesh draws and can slow the game. |
| `LARP_HOST_QUERIES` | `0` answers the game's occlusion queries as visible without running them on the GPU, `1` runs them. By default they run, except on macOS with `D3DM_MTL4=1`, where they can hang the GPU. |
| `LARP_HOST_RAM_FLOOR_MB=768` | Skip new optional GPU copies when free system memory drops below 768 MiB. Off by default. Host copies may take more memory and run slower. |
| `LARP_THIN_PRIORITY=normal` | Restore the previous translator thread priority and Windows power policy. |
| `LARP_THIN_PRIORITY=normal-unthrottled` | Keep translator threads at normal priority while requesting the same Windows power policy as the default demand mode. Use this to test priority inheritance separately from power throttling. |
| `LARP_REFLEX_CPU_SLEEP=always` | Let Reflex delay every game tick when it runs directly through the NVIDIA driver. By default (`auto`), VODKA skips that delay and pauses the driver's low latency mode while the processor limits the frame rate and the driver reports idle GPU time, and restores both when the GPU becomes the limit or the driver gives no report. `never` also skips it when the GPU is the limit. Frame generation keeps the delay in every mode. Has no effect when Reflex runs through Streamline. See [which Reflex setting applies](#which-reflex-setting-applies). |
| `LARP_BG_ECORES=0` | Disable background efficiency-core placement on hybrid CPUs. |
| `LARP_ADAPTIVE_MIP_LIMITS=1` | Experimental. Allow up to four times as many texture requests per frame after two slow frames. Keeps the game's page budget and returns to normal under RAM or VRAM pressure. Off by default. |
| `LARP_IN_WORLD_PIPELINE_WORKERS=2` | Limit pipeline workers after startup to two, capped by the startup worker count. |
| `LARP_D3D12_BG_MODE=no-work` | For [NVIDIA crash #1176](https://github.com/skuza-oss/vodka/issues/1176) on Windows with Developer Mode already enabled, set this before starting the launcher. After startup pipelines drain, look for `D3D12 background processing mode applied` in the log. This stops new D3D12 background shader recompiles and may reduce performance. Remove the variable and restart the launcher to undo it. |
| `LARP_LAZY_PIPELINES=1` | Skip replay of the full pipeline list. Compute, bake, cull and previously used graphics pipelines still load at startup. Leave Lazy Pipeline Compilation off for the smoothest first visit to a scene. |
| `LARP_PIPELINE_BANNER=startup` | Show compilation progress only during startup. The launcher's hide option still takes precedence. |
| `LARP_KEEP_GRAPHICS_PIPELINES=base` | Keep extra base pipelines in RAM. `all` adds quad variants. Both can increase startup time and memory use. Extra retention stops below 4 GiB of physical or commit headroom. Leave unset for selective preloading. |
| `LARP_RR_HOLD_FRAMES=0` | Do not repeat the last Ray Reconstruction picture when a frame misses its inputs. The number is the most upscaling passes in a row that may repeat it, `0` to `60` (default `8`). Whatever the number, a picture is never repeated later than two shown frames after it was made. |
| `LARP_RR_IN_ORDER=0` | With raw reflections: record Ray Reconstruction where the game asks for it instead of behind the frame's reflections. For troubleshooting only. |
| `LARP_RR_PREWARM_SR=0` | Skip early creation of the fallback upscaler on high-memory GPUs. |
| `LARP_RR_RAW=1` | Raw reflections: the game traces reflections at the full render size and hands them on unfiltered, and DLSS Ray Reconstruction cleans them. Sharper, fuller reflections, most of all on water and glass, at the cost of some FPS and VRAM. Off by default. Needs an RTX card, DLSS and Ray Reconstruction turned on at the start (`LARP_RR=1` or the setting); both stay on while raw reflections run. If a raw pass keeps failing, the game goes back to its own filters for the rest of the run, and DLSS and Ray Reconstruction can be changed again. It keeps tracing at the full render size until you quit, so most of the FPS cost stays until then. Some pipelines are prepared at the next start after a change. Same as **Raw reflections** in F10 and the launcher. While set, the variable wins, but the Windows launcher clears it. |
| `LARP_ANISO_16=0` | Use the game's own anisotropic filtering instead of 16x, which is on by default. Some pipelines are prepared again at the next start after a change. Same as **16x anisotropic filtering** in F10 and the launcher. While set, the variable wins, but the Windows launcher clears it. |
| `LARP_FULL_REFLECTIONS=1` | Trace reflections at full detail at every quality level, as the game's own Ultra level does. Off by default. Costs some FPS. Does not rebuild shaders. Same as **Full-detail reflections** in F10 and the launcher. While set, the variable wins, but the Windows launcher clears it. |
| `LARP_SECONDARY_MIP_BIAS=soft` | Softer textures with upscaling, for less shimmer on fine patterns such as metal grating and fabric. The default, `sharp`, uses the sharpness the game sets for its upscaler. `off` ignores it, which looks blurrier. Does not rebuild shaders. Same as **Texture sharpness** in F10 and the launcher. While set, the variable wins, but the Windows launcher clears it. |
| `LARP_DLSS_KEEP_SR=1` | Keep Super Resolution resident alongside Ray Reconstruction on all GPUs. By default, idle Super Resolution is released after 3 s of clean Ray Reconstruction to avoid duplicate VRAM use, with a bounded 60 s to 10 min hold backoff if the game alternates rapidly (shortened under severe VRAM pressure). Set `=0` to always release on any GPU. |

### Which Reflex setting applies

Before each game tick, the first rule that matches decides whether Reflex may delay it. Frame markers continue whenever Reflex is on.

1. **Reflex is off:** there is no delay and there are no markers. DLSS Frame Generation turns Reflex on when it is set to off. XeSS Frame Generation pauses Reflex unless `LARP_REFLEX_WITH_XEFG=1` is set.
2. **Reflex runs through Streamline:** the log shows `Reflex: through Streamline`. `LARP_REFLEX_CPU_SLEEP` has no effect.
   1. `LARP_SL_REFLEX_SLEEP=1` always allows the delay and `LARP_SL_REFLEX_SLEEP=0` always skips it.
   2. A frame limit set by `LARP_SL_REFLEX_LIMIT` keeps the delay.
   3. The delay is skipped while DLSS Frame Generation runs with MFG Unlocker or DLSS INT8. It stays on in all other cases, including native DLSS Frame Generation.
3. **Reflex runs directly through the NVIDIA driver:** frame generation that is requested or running keeps the delay, whatever `LARP_REFLEX_CPU_SLEEP` says. Otherwise `always`, `never` or `auto` decides. `LARP_SL_REFLEX_SLEEP` and `LARP_SL_REFLEX_LIMIT` have no effect.

Scheduling, pipeline retention and long-frame diagnostics incorporate work from [recompdev/Tequila v0.1.0](https://github.com/recompdev/tequila/tree/b1bafc74a939a183e36f98b175cb277c15a50b1f) under the GNU GPL.

## Build from source

Install Rust via rustup, Visual Studio Build Tools with the C++ x64 workload and Windows SDK, and an x64 DirectX Shader Compiler. This checkout specifies its Rust toolchain in `rust-toolchain.toml`. Set `DXC` to select a specific compiler. The launcher also needs Node.js 24, pnpm 11 and WebView2. Install NSIS for the Windows installer.

Run checks from the repository root in PowerShell. The launcher check installs the locked dependencies and builds the web UI before compiling the Tauri tests. These checks do not require game files.

```powershell
.\scripts\check.ps1                   # Runtime and launcher
.\scripts\check.ps1 -Scope Runtime    # Runtime only
.\scripts\check.ps1 -Scope Launcher   # Launcher only
.\scripts\tests\build-release.ps1     # Temporary packaging fixtures
```

Keep `shader-replace` beside `vodka.exe` when moving a build. If you use a custom Cargo target directory, build with that directory selected to stage the matching shaders. You can also point `LARP_SHADER_REPLACE` to an existing compiled shader folder.

Keep Cargo build outputs separate for each checkout. Sharing a target directory between checkouts can reuse stale binaries. Cargo's registry cache can still be shared. Replacement shaders compile with up to four DXC workers. Use `cargo build -j 1` to compile them serially.

To package a clean checkout, run the release script. For a local test build with uncommitted changes, pass `-AllowDirty`.

```powershell
.\scripts\build-release.ps1
```

The script builds `vodka.exe` with `-C target-cpu=x86-64-v3` and bundles it with `vodka-launcher.exe` and the replacement shaders. It writes the portable folder, ZIP, installer and checksums under `dist\`. Use `-SkipInstaller` for a portable build. This also removes any previous installer from `dist\`. Use `-TargetDir` for a dedicated Cargo output directory or `-SkipBuild` to repackage an existing compatible release build. Extract the resulting ZIP outside the checkout and follow the quick start.

## License and credits

VODKA is licensed under **GPL-3.0-or-later**. Third-party source retains its upstream notices. Publish each binary release alongside equivalent access to the complete corresponding source for that exact build at no additional charge, including its build scripts, shader sources, and launcher sources when applicable. See [LICENSE](LICENSE) and [GPLv3 section 6](https://www.gnu.org/licenses/gpl-3.0.html#section6).

- **VIctory**, by Marvisak and contributors, provides the original Xbox Series compatibility layer. [VIctory](https://github.com/Marvisak/VIctory).
- **XCL**, by ivall and contributors, served as a reference for title behavior. The resulting fixes were written in VIctory's code. [XCL](https://github.com/ivall/xcl).
- **[@frizzynero](https://github.com/nerofrizzy)** (GitHub nerofrizzy) contributed the ideas and implementation behind the shader cache write fallback and opt-in sun-shadow tile packing adapted from [Whiskey v0.1.1](https://github.com/nerofrizzy/Whiskey/releases/tag/v0.1.1).
- **[oVolkra](https://github.com/skuza-oss/vodka/pull/991)** corrected the layout of 3D texture mip levels across depth blocks in VODKA and [LarpCity](https://github.com/larpcity/larp/pull/4123).
- **[wh0am-i](https://github.com/skuza-oss/vodka/pull/1314)** contributed the design for retaining warm pipeline lists across configurations.
- **[borxR](https://github.com/skuza-oss/vodka/pull/1324)** contributed save read size checks.
- **[YCX81](https://github.com/skuza-oss/vodka/pull/1327)** contributed launcher diagnostics for fatal missing imports.
- **[CreativeNa](https://github.com/skuza-oss/vodka/issues/1323)** reported a compiler compatibility problem in two replacement shaders.
- **[VGLALALA](https://github.com/VGLALALA/vodka-rdna/pull/63)** identified five pixel shaders for the optional Radeon discard workaround.
- **[joshdude/PengVIn](https://git.gtahub.st/joshdude/PengVIn)** (GPL-3.0-or-later) provided the basis for Linux PCIe and Resizable BAR diagnostics, log search that ignores ANSI escape sequences, and the sharded texture layout cache.
- **[larp-more-better](https://github.com/larp-more-better/larp-more-better)** (GPL-3.0-or-later): **EmanuelErnesto** provided single-pass mip-0 detiling and direct plain-file DirectStorage reads (larp-more-better PR #219). VODKA also adapted v0.6.3's small-buffer packing, streaming category floors and graphics presets (the latter also from recompdev/tequila v0.3.0, `49973e7`). Later ports include resource cleanup, frame timing and descriptor waits from v0.8.0.
- **[larpalpatin/LarpCeption](https://github.com/larpalpatin/LarpCeption)** v2 (REA's `super4-gpu-only`, `35bfab6`, GPL-3.0-or-later) originated dynamic LPT scheduling with ready-phase hoisting, the lighting splits and the phase 11 scene/water/SSR split. VODKA adapted this work via **[cuddlyblanket/larp-frontier](https://git.gtahub.st/cuddlyblanket/larp-frontier)** and larp-more-better. See [Frontier's credits](https://git.gtahub.st/cuddlyblanket/larp-frontier/src/commit/2d1a38811dfb9806b04db75a51a4eaf5ba389fcc/CREDITS.md).
- **[mythical](https://git.gtahub.st/cuddlyblanket/larp-frontier/commit/96e6ddc141e05df91d8282e8d45e2327834d3d66)** wrote the screen-space reflection ray pre-pass and idle LDS read rules in larpcity/larp #4059 (GPL-3.0-or-later). VODKA adapted the rules in `whole.rs` and `idle_lds_reads.rs` via Frontier, SousaTrashBin/larp (`959b4f0`) and [VGLALALA/vodka-rdna #39](https://github.com/VGLALALA/vodka-rdna/pull/39).
- **[MrEikka/jaxe](https://git.gtahub.st/MrEikka/jaxe)** provided the XeSS frame generation port's source (`crates/jaxe-gpu/src/xefg.rs`, GPL-3.0), cube range checks via ByBogdy and half-float rounding and tests (`735b23a27d`, ported by @notgoodatstocks in #4879).
- **[ka1qux/Clancy](https://github.com/ka1qux/clancy-larp)** provided the translation manifest framework, per-profile output digests and script frame layout. **LinkoArts** contributed the entity search recovery used by the script guard.
- **[megafist-dragon](https://github.com/skuza-oss/vodka/pull/468)** contributed local shadow rules via recompdev/tequila. [Frontier credits affluentlizard](https://git.gtahub.st/cuddlyblanket/larp-frontier/commit/d46b4937e5addbca2390cfe41917d8e7376a2a9c) for its related plain-visibility shadow atlas fix. VODKA packs visibility and class together and uses the filter normalization from [Zedjones](https://github.com/skuza-oss/vodka/pull/4057).
- **[iws322112](https://github.com/larpcity/larp/pull/183)** contributed the facial animation shader adapted via lucasreis1 and vodka-rdna #51.
- **[geektechniquestudios](https://github.com/larpcity/larp/pull/2998)** developed the fog tile bounds fix, ported to VODKA by **[rinsrevenge](https://github.com/skuza-oss/vodka/pull/404)**.
- **Darner**, by TrustNo1 and contributors, provided mouse and keyboard bindings, 1:1 mouse look, map and menu hooks, and post-processing shader/hook strips (`depth_of_field`, `vignette`, `aim_vignette`, `dark_edges`, originally by way of VIda and ZiZc3's VI-Patch) ported from `v2026.12.04.01`. Darner also provided the benchmark baseline. [Darner](https://git.gtahub.st/TrustNo1/Darner).
- **larp (CNF build)** and its contributors provided the direct source base for this fork. Upstream author [roystonfernz21](https://github.com/roystonfernz21).
- **Community Enhanced larp** (`gamingwithhomie/larp`) and its contributors provided several ported correctness, stability, performance, and screen-effect toggles (save recovery, indirect-record validation, BC7 dictionary decoding, GPU buffer sync/readback, `Wait32BitValueX` mask, Chapter 1 hang fix, upload deduplication, VRAM/RT/query optimizations, and PR #591 screen-effect wiring). [gamingwithhomie/larp](https://github.com/gamingwithhomie/larp).
- **VI-Ultrawide**, by outcome, provides ultrawide and any-resolution support with a scaled HUD (v0.1.9, built in as `crates/larp-ultrawide`). [outcome/VI-Ultrawide](https://github.com/outcome/VI-Ultrawide).
- **Universal MFG-Unlocker** (`dashdogy/MFG-Unlocker`), downloaded on demand with pinned SHA-256 verification by the launcher and `scripts/get-runtimes.ps1`, unlocks native Streamline DLSS Frame Generation on RTX 20/30/40 GPUs. [dashdogy/MFG-Unlocker](https://github.com/dashdogy/MFG-Unlocker).
- **OceanDrive**, by SpaYco and contributors (GPL-3.0), provided async depth-tested geometry / depth-only / shadow / quad-mask PSO compilation, slow PSO stall diagnostics, Series S native TAAU upscaler fallback, and automatic NVIDIA shader-heap profile setup. [OceanDrive](https://oceanport.site/SpaYco/OceanDrive).
- **Upstream `larpcity/larp`** contributors (GPL-3.0-or-later) provided dozens of ported CPU/GPU/DXR/shader/correctness improvements integrated across `v0.3.0`–`v0.4.0` (including `#930`, `#1017`, `#1092`, `#1127`, `#1140`, `#1400`, `#1403`, `#1418`, `#1432`, `#1436`, `#1437`, `#1444`, `#1447`, `#1459`, `#1465`, `#1477`, `#1526`, `#1549`, `#1585`, `#1640`, `#1679`, `#1684`, `#1700`, `#1712`, `#1713`, `#1716`, `#1717`, `#1719`, `#1735`, `#1755`, `#1769`, `#1774`, `#1818`, `#1820`, `#1837`, `#1860`, `#1864`, `#1874`, `#1965`, `#2458`, `#3096`, `#3121`, `#3145`, `#3251`, `#3531`). [larpcity/larp](https://github.com/larpcity/larp).
- **GIMZZY** (`GimzzyLarpSrcV3.0.0`, GPL-3.0-or-later) provided the audio crackling fix suite (MMCSS `"Pro Audio"` + `THREAD_PRIORITY_TIME_CRITICAL`, x86_64 MXCSR FTZ+DAZ denormal flushing, 60 ms XMA decoded-ahead lead buffer, pooled XMA/Opus buffers, non-blocking refill, 50 ms dry-hold), RAM/VRAM leak & settle-hitch cures (`drivercache` NVIDIA DXCache working-set trimmer, `sweepfree`, `cardwait`, placed-view shape ring & descriptor normalization), GPU overlap/RT improvements (`sendprep`, `placeline`, `LARP_RT_FAST_TRACE`), and `larp-shader` passes (`meshexact`, `interphigh`, `f16native`).
- **DropItLikeItsHot** (DILIH, `RicerBoy/DropItLikeItsHot`, GPL-3.0-or-later) provided `LARP_FILLED_LEVELS` (`#764`) and `DILIH_CULL_FIRST` (`cullwatch`), ported as `cullfirst` (`LARP_CULL_FIRST`) to wait for depth-pyramid and culling pipelines.
- **MiniXS** (`Androtim/MiniXS`, GPL-3.0-or-later) and **Boxon** (`CaullenOmdahl/Boxon`, GPL-3.0-or-later) provided the `descriptor::remake` / `with_host_or_pending` fixes (`#469`/`#471`) and 64-way address-striped `watch.rs` + 4 KiB dirty tracking + 2 MiB `cold_skip` + hybrid `frame.rs` spin-sleep + dynamic MMCSS `"Games"` worker boost (`MiniXS #482`).
