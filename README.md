# VODKA for macOS

Run the Windows x64 VODKA compatibility layer on Apple silicon with Wine and
Apple’s D3DMetal. **[CrossArch](#crossarch-on-apple-silicon) is the default
on macOS 27 or later when ARM64 MetalSharp Wine is installed as described below.**
Other installations use the standard Rosetta 2 launcher. This fork builds
the CLI locally and also supports [SixM multiplayer](#sixm-multiplayer).
Bring your own unpacked Xbox Series game files. The tested executable is version 1.0.2.1.

## Quick start

### Recommended setup for Apple silicon running macOS 27 or newer

**The linked setup ZIP works without CrossOver or CrossOver Preview.** The signed ARM64
MetalSharp Wine app includes GPTK 4 beta 4. Setup still uses
[Rosetta 2](https://support.apple.com/en-us/102527) for build tools and
offers to install it if needed.

1. Install [Homebrew](https://brew.sh/) and the [Apple Command Line Tools](https://developer.apple.com/xcode/resources/)
   (`xcode-select --install` in Terminal).
2. [Download the VODKA CrossArch setup ZIP](https://github.com/mathiash98/vodka-macos/archive/refs/heads/crossarch-quick-start.zip)
   and unzip it. Use this ZIP for the preview. The current main branch still
   checks for x64 Wine during first setup.
3. [Download MetalSharp-Wine-15.0-arm64.zip](https://github.com/metalsharp/MetalSharp-Wine/releases/download/v15.0/MetalSharp-Wine-15.0-arm64.zip)
   from the [v15.0 release](https://github.com/metalsharp/MetalSharp-Wine/releases/tag/v15.0).
   Unzip it and drag the whole **MetalSharp-Wine.app** next to **Start VODKA.command**.
   Finder may hide the `.app` extension.
4. Double-click **Start VODKA.command**. Select your unpacked game folder
   and approve any missing build tools. If Finder cannot run the shortcut,
   open Terminal in the VODKA folder and run `sh ./start-macos.sh --play`.
5. Look for **Series S • CrossArch • Metal 4** in Terminal. The first build
   and full shader prewarm can take a while. Keep Terminal open.

To verify the runtime without starting the game, run `./start-macos.sh --play --probe`.
If you see a CrossOver picker, check the app location and macOS version.
See [CrossArch options](#crossarch-on-apple-silicon) for custom locations.

**Updating the preview or moving the game** — Run `./start-macos.sh --setup-crossarch`
to rebuild after updating the source. Add `--choose` to pick a different game
or `--manual` to enter its path in Terminal. Then launch normally. Keep
your shader cache.

### Using the main branch or Rosetta

If you [download main](https://github.com/mathiash98/vodka-macos/archive/refs/heads/main.zip)
or clone this repository, put **MetalSharp-Wine.app** in `target/macos/`.
Create these folders if needed. First run `./start-macos.sh --setup` with
the x64 Wine dependencies below, then `./start-macos.sh --play` for CrossArch.
The `--setup-crossarch` shortcut and placing the app next to the launcher
are specific to the preview ZIP.

For the standard x64 Wine route, install the same build tools and VODKA,
then install [CrossOver for Mac](https://www.codeweavers.com/crossover/download).
Run `./start-macos.sh --quick-start`. If your Wine installation lacks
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
in the preview or `--setup --manual` on main and drag the folder into Terminal.

### Terminal and changing paths

```sh
# Open Terminal in the extracted VODKA folder.
./start-macos.sh --play --check
./start-macos.sh
```

With no arguments, Finder and Terminal use the same automatic runtime selection.
Use `--play` for CrossArch explicitly. The setup, path and graphics options
below use the standard launcher unless listed under [CrossArch](#crossarch-on-apple-silicon).

| Task | Command |
| --- | --- |
| Launch the default runtime and confirm Player A once | `./start-macos.sh` |
| Force CrossArch with full prewarming at 1080p | `./start-macos.sh --play` |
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
| Build with CrossArch in the preview ZIP | `./start-macos.sh --setup-crossarch "/path/to/game"` |
| Build with x64 Wine | `./start-macos.sh --setup "/path/to/game"` |
| Prewarm shaders and launch with the standard Rosetta runtime | `sh ./start-macos.sh --prewarm` |
| Test the Switch Pro for 15 seconds | `./start-macos.sh --pad-test` |

The launcher saves the game path and any Rosetta Wine and GPTK paths in
`~/.cache/vodka-macos/launcher.json`. Story saves are in **data/** under
the same directory. Rosetta uses **cache/** for compiled shaders. CrossArch
keeps its own cache and play logs under **translator-comparison/.play/crossarch/**. Back up
**data/** before changing installations. The launcher leaves game files and the
CrossOver application untouched. The first launch can spend several minutes
compiling shaders.

Rosetta setup also looks for CrossOver Preview when regular CrossOver is absent.
If both are installed, use `./start-macos.sh --wine "/Applications/CrossOver Preview.app"`
to select Preview. Use `--gptk` to point to an external GPTK if needed.
VODKA uses its own Wine prefix. You don't need to create a default bottle.
If Preview still asks for one, refresh the saved paths with
`./start-macos.sh --setup --wine "/Applications/CrossOver Preview.app" --gptk "/path/to/GPTK/redist/lib"`.
Replace the GPTK path with your local folder.

Both runtimes use quick start by default. The 1080p CrossArch preset runs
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
| [ARM64 MetalSharp Wine](#crossarch-on-apple-silicon) | Enables the CrossArch default on macOS 27 or later. The tested app includes GPTK 4 beta 4. |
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
  Open VODKA settings with F10 or Fn+F10.
- **Window size**. Press **Option+Return** (Alt+Enter in Wine) to switch
  between borderless fullscreen and the previous window. **Option+←/→**
  fits the game in the left or right half of the current display.
  **Option+↑** fits the desktop and **Option+↓** returns to the game's
  output size, limited to the available space. These shortcuts leave the
  render resolution and frame generation unchanged.
  Add `--output auto` to match the main display at launch, including the
  14-inch and 16-inch MacBook Pro. Higher resolutions can reduce FPS.
  A fixed `LARP_RESOLUTION` wins over auto. The default stays at 1080p.
- **Graphics** default to windowed Series S, 720p upscaled to 1080p, hardware
  DXR and 2× frame generation. If MetalFX interpolation fails repeatedly, VODKA
  uses motion-vector interpolation via D3DMetal. For blurry phone text try
  **Depth of field → Off** and restart. This affects the entire scene.
- **Upscaler** defaults to MetalFX. After [installing the optional FSR 4 hook](docs/macos.md#experimental-fsr-4),
  select **F10 → Picture → Upscaler** and restart VODKA. Frame generation
  stays on MetalFX. Use `./start-macos.sh --play --fsr4 off` for a one-time override.
- **Per-launch controls**. `--fps` caps game frames before interpolation.
  `--render-mode` accepts `quality`, `ultra-quality` and `native`. At 1080p
  output, native requests a 1920×1080 input. `--output 720p` sets both
  input and output to 1280×720 and requires native rendering.
  Use `--output 1080p` for the standard upscale.
  `--output 4k` requests 3840×2160 with 1280×720 input unless you set
  `--render-mode` or `LARP_UPSCALER_SCALE`. The game draws its HUD directly
  into the 4K picture. F9 adapts to window size and display scaling. Adjust
  it under **F10 → Picture → Performance overlay size**. Higher output
  resolutions can lower FPS. These options also work with `--prewarm`.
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

Try one change per launch and compare the same scene. The standard launcher
accepts the diagnostic environment variables below. CrossArch isolates most
overrides, so use the explicit commands shown for Rosetta diagnostics.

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

Follow the [recommended setup](#quick-start) on macOS 27 or later.
CrossArch runs the x64 game through ARM64 Wine. Use the signed ARM64 app
ZIP linked above. The standalone tarball lacked the required entitlement
on the test Mac.

Both versions accept `VODKA_ARM_WINE` and `target/macos/MetalSharp-Wine.app`.
The preview also finds `MetalSharp-Wine.app` beside the launcher. To use another folder, run
`VODKA_ARM_WINE="/path/to/MetalSharp-Wine.app" ./start-macos.sh --play`.

In the preview ZIP, the launcher builds with the bundled GPTK if the
binary or saved configuration is missing. It checks CrossArch and GPU readback
before starting Series S at 720p upscaled to 1080p with VSync, hardware DXR,
MetalFX 2×, full prewarming and your regular story save.

Use `./start-macos.sh --play` to require CrossArch. If the probe fails,
the launch stops. Use `./start-macos.sh --quick-start` for Rosetta instead.
Custom game, save, Wine and GPTK paths keep the standard launcher route.

To prefer Rosetta on this checkout, run
`mkdir -p .cache && printf 'rosetta\n' > .cache/default-runtime`.
The value `crossarch` still forces the CrossArch preset. Remove
`.cache/default-runtime` to restore automatic selection.

| Optional action | Command |
| --- | --- |
| Check runtime files without launching | `./start-macos.sh --play --check` |
| Test CrossArch, DXR and GPU readback without launching | `./start-macos.sh --play --probe` |
| Play at 1080p with VSync and selective prewarming | `./start-macos.sh --play --selective` |
| Play at 1080p without VSync | `./start-macos.sh --play --no-vsync` |
| Play at 4K with VSync and selective prewarming | `./start-macos.sh --play --4k` |

The 1080p preset waits for shader preparation before starting the game.
Startup then preloads the pipeline list with `LARP_LAZY_PIPELINES=0`.
Both stages can take many minutes. A compiler command failure stops
the launch. Individual unsupported shaders may still be skipped.

### Advanced runtime options

Use the comparison launcher directly for custom settings. This example runs
at native 720p with MetalFX 2×, F9, sound and Apple controller input.

```sh
./start-macos.sh --compare-runtime crossarch --thread-qos --play
```

| Option for the comparison launcher | Effect |
| --- | --- |
| `--output 1080p` or `--output 4k` | Upscale 1280×720 to the selected resolution. The game HUD renders at 4K. |
| `--vsync` | Synchronize presentation and disable tearing. |
| `--prewarm` | Run full shader and pipeline preparation. The comparison launcher otherwise uses selective prewarming. |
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

### Compare with Rosetta 2

For a matched test, extract `MetalSharp-Wine-15.0-x86_64.zip` from the same
release into `target/macos/` as `MetalSharp-Wine-x86_64.app`. Use **copied
saves** and quit the first session before launching the second.

```sh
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
F9, Metal 4, hardware RT, MetalFX 2x and muted audio. Confirm Player A if needed.
Use the same route and camera movement and compare the same length of gameplay
in each `game.log`. Check for successful MetalFX interpolation in both logs.
Present rates count successful calls and can differ from the display refresh rate.

### Gameplay results on one M5 Pro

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
Select your game folder again if prompted. On main, replace `--setup-crossarch`
with `--setup` for the first command.

```sh
LARP_MACOS_HOME="$HOME/.cache/vodka-macos-sixm" ./start-macos.sh --setup-crossarch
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

Based on [skuza-oss/vodka v0.7.7](https://github.com/skuza-oss/vodka/commit/6a4f304a73eb96a7ba3504a956ec93f4d6527614). The following Windows instructions and benchmarks are from upstream.

**[💬 Join VODKA on Fluxer](https://fluxer.gg/KWtkSeP9)** · **[☕ Support on Ko-fi](https://ko-fi.com/skuza)**

VODKA (by **skuza**) is a high-performance standalone Windows x64 fork of `larp`, an Xbox Series compatibility layer. It runs the title from a copy you supply and focuses on pushing rendered frame rates, VRAM stability, and effortless PC setup.

**This repository and its release ZIP contain no original game files, game code, game assets, saves, caches, or proprietary SDK binaries.** Supply your own copy of the Xbox Series title. The project is independent of the game's developer and publisher. The layer uses replacement HLSL written by hand or adapted from the layer's own shader translation output. See `shaders/replace/README.md` in the source tree.

## Community & support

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

New installations follow the Windows display language. Choose **Settings → Game & Paths → Launcher Language** to switch languages or return to **System Default**. This setting only changes the launcher. The game has its own text and subtitle setting.

With multiple controllers connected, Auto checks for duplicate input from remapping software. This can delay PlayStation buttons and triggers by about 16 ms. Two simultaneous button presses on different controllers can look like a duplicate.

If a PlayStation controller does not respond, install **SDL3** under **Runtimes** and choose **SDL** under **Settings → Controls → DualSense Controller → PlayStation input**. Restart the game. **Native** gives the controller priority and pauses other controllers while it reports input. **Auto** respects your existing environment overrides. Switching input modes keeps your saved trigger and vibration preferences.

A DualSense on a USB cable plays the PS5 version's haptics on its actuators and the police scanner, GPS and phone calls on its speaker, through the controller's own audio device. On a Mac the same works over Bluetooth with [dualsense-mac-bluetooth](https://github.com/TxCsOffc/dualsense-mac-bluetooth), which gives the pad an audio device of the same name and layout. While the pad's speaker plays them, these sounds leave the main mix, as on the PS5. `LARP_PADSPEAKER_MOVE=0` keeps them on both; `LARP_PADSPEAKER=0` turns the speaker off.

If the mouse pointer stays visible while you use a controller, try setting `LARP_HIDE_PAD_CURSOR=1`. You can also edit `bindings.ini` during play. The game reloads saved changes automatically.

### GUI launcher

Keep `vodka-launcher.exe` beside `vodka.exe`. Start on **Play**, choose your game folder and install the recommended files under **Runtimes**. Use **Repair** for files that fail verification. Set graphics options on **Play** and remap keys in **Settings → Controls**. Changes save automatically. If the launcher reports a missing Microsoft Edge WebView2 Runtime, install or repair the Evergreen Runtime and reopen the launcher. The `vodka.exe` command line works without WebView2.

To watch the opening videos, turn off **Settings → Game & Paths → Skip Intro Movies** before starting the game.

**Go back to an older version** in **Settings → Game & Paths → Previous versions**. Select an eligible stable release from v0.4.15 onward, then confirm **Install and restart**. This changes the VODKA launcher and runtime together. Game files, saves and caches stay in place. Older launchers may ignore newer settings, so keep a copy of custom settings and shaders. Use **Check updates** to return to the latest release.

### First-person camera

First-person FOV requires the supported 1.0.2.1 game executable. Open **Settings → Graphics → First-person FOV** or use **F10 → HDR & FX** in the game. Select **Default** to keep the original camera, or choose 70° to 120°. The number is the base horizontal angle on a 16:9 screen. Zoom and camera effects can change the visible angle. **F7** switches camera mode on supported builds.

### HDR

Turn on HDR in Windows, enable **HDR10** in **Settings → Graphics**, then restart the game. Adjust the four sliders there or use **F10 → HDR & FX** for live changes. **Default** keeps the game's own picture settings. Other values override the game's HDR menu each time it applies settings.

- **HDR peak brightness** (`hdr_peak_brightness`) sets the brightest highlights. Match your display's peak brightness. Choose 400 to 2000 nits in steps of 100, or 2500, 3000 or 4000. The game defaults to 1000.
- **HDR black level** (`hdr_black_level`) controls shadow depth. Lower values give deeper blacks.
- **HDR brightness** (`hdr_brightness`) controls overall brightness within the peak limit. Both brightness and black level range from 0 to 100 in steps of 5 and default to 50.
- **HDR HUD brightness** (`hdr_paper_white`) sets the brightness of the HUD, menus and overlays. Choose 80, 100, 120, 150 (default), 180, 203, 250, 300, 400 or 500 nits. Direct `vodka.exe` launches also accept `LARP_HDR_PAPER_WHITE` from 80 to 500. The launcher clears this variable, so use the slider when launching from there.

If the picture starts dim, change an HDR picture value in F10 and change it back. The game normally gets a one-frame black level adjustment shortly after the world appears to refresh its HDR settings. Set `LARP_HDR_REFRESH=0` to disable this startup workaround for troubleshooting.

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

Neural Rendering is experimental and off by default. It requires native Windows, an active upscaler and a current NVIDIA driver. Use **Get Runtimes** to install the model. GeForce RTX 50 and recognized RTX PRO Blackwell workstation and laptop GPUs require a signed NVIDIA model and confirmation from NGX. GeForce RTX 20/30/40 and recognized RTX A-series and RTX Ada workstation and laptop GPUs prefer the signed model and can use the SHA-256-verified openNR fallback with driver 610.88 or newer. A model number alone, such as RTX 5000, does not identify the architecture.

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

With DLSS, FSR or XeSS, Auto selects Quality on Series S and Performance on Series X. Scaled render sizes round to whole 16-pixel tiles to keep reflection buffers aligned: at 1920×1080, Quality renders at 1280×720 and Performance renders at 960×544 on either profile (1920×1088 for Series X Performance at 3840×2160). DLAA uses the exact output resolution. The launcher shows the expected input size beside each mode. Press F9 to see the game’s actual render and output sizes. The separate DLSS model preset changes how DLSS processes the image.

Choose **Performance overlay size** in **Graphics** or **F10 → HDR & FX** to resize the F9 panel from 75% to 200%. The panel shrinks to fit smaller windows. The default is 100%. An explicit `LARP_PANEL_SCALE` value such as `125%` overrides the saved size.

**XeSS frame generation** — Install **Intel XeSS** under **Runtimes**, set **Frame generation** to **2x**, then select **XeSS** as the **Frame generator** on NVIDIA or AMD. Restart the game. You can keep DLSS as your upscaler. This selects Intel’s swap chain and skips MFG Unlocker. It does not load a separate XeSS engine from an external SM86 pack.

FSR is also available for both upscaler and frame generator (`frame_generator = fsr`, `frame_generation = 2x`). The benchmark figures below count native rendered frames with frame generation disabled.

### PC Setup

The launcher's **PC Setup** page checks the usual causes of crashes and low frame rates: pagefile, NVIDIA shader cache profile, which GPU runs `vodka.exe` on PCs with two GPUs, hardware-accelerated GPU scheduling, driver version, game files, controller remappers, overlays, RAM and disk space, plus settings for your card's VRAM. **Apply all recommended** fixes them in one go (pagefile and GPU scheduling ask for administrator approval and a restart). Coming from LarpCity? The same page finds your LarpCity saves and imports them, backing up VODKA's own saves first.

### Mods

Open **Mods** in the launcher and select **Open folder**. Copy trusted `.dll` or `.asi` files directly into the `mods` folder beside `vodka.exe`. Return to the launcher to refresh the list. Mods can access your files and run code on your PC.

Close the game before switching mods on or off. The next launch uses the enabled files. Check **Console** for load errors. The optional extra folder is searched first. Duplicate names can be skipped, and ViceHook manages nearby ASI files.

**Native mods** and **VISE** are separate. Disabling native mods leaves VISE active. If VISE is installed, manage its loader, plugins and scripts in its own section. Luau scripts need `vise-luau.asi`. The launcher leaves conflicting files alone.

For command-line use, `LARP_MODS_DIR` adds a search folder and `LARP_NO_MODS=1` disables native mods. Native loading is based on LarpCity.

### Ultrawide (built-in VI-Ultrawide)

Turn on **Ultrawide** in the launcher's Graphics page (or set `LARP_ULTRAWIDE=1`) to play at your monitor's own resolution: 21:9, 32:9 or any other shape, with the HUD and menus laid out for it and the loading art fitted. It is [VI-Ultrawide](https://github.com/outcome/VI-Ultrawide) by **outcome**, built into `vodka.exe` (no `dxgi.dll` needed). Its options (a fixed `res_x`/`res_y` instead of the monitor's, `fov_scale`, `hud_scale`, `disable_upscaling`, ...) are in `ultrawide\uw-options.ini` beside `vodka.exe`, created on the first start with it on. Off by default; 16:9 players need nothing.

**Ultrawide and 16:10 monitors** — Choose **3440×1440** or a 16:10 size under **Resolution**, or set `LARP_RESOLUTION` to a preset such as `3440x1440`. These presets use VI-Ultrawide’s resolution, aspect ratio and UI fixes automatically, even with the Ultrawide toggle off. They ignore `uw-options.ini`. To return to a standard mode, turn off Ultrawide and choose Default or a 16:9 resolution.

### Native PC Keyboard & Mouse Controls

VODKA ships with native 1:1 raw mouse aiming, context-aware per-seat driving/boat/aircraft controls, surgical native RAGE actions (`H` headlights, `G` quick throw/detonate, `X` swap camera shoulder, `Ctrl` underwater dive, `RMB` drive-by aim without braking, scroll-wheel weapon switching, 0 ms minigame right-stick detection), PC keyboard key-cap / PlayStation button prompts, and a live in-game **`F10 → Controls`** editor (ported from `CNF-Mouse-Keyboard`, `Night6767/NativeKeyboardandMouse`, `Darner`, and `larpcity/larp`, GPL-3.0-or-later).

Keep your current controller scheme. With the default keyboard bindings, use **Shift** to run, **Space** to jump or use the handbrake, **Ctrl** to crouch or lean, **N** for the horn, and **Enter** to confirm menus. For automatic repeated taps, assign **Shift** to **Auto-Sprint Key** and choose **Tap A** under **Sprint Mode**. To mute controller feedback, set **Vibration & Haptics Strength** to **0** in the game's controller settings.

**Partial trigger pressure** — For a minigame that needs a steady trigger, hold **U** for LT or **O** for RT. Each starts at 50%. For a single-trigger prompt, a vehicle interaction, or a minigame that doesn't detect these keys, hold **Alt** as well (the default **RightStickMouse** modifier).

| Hold | Decrease | Increase |
| --- | --- | --- |
| **U** for LT | **7** | **8** |
| **O** for RT | **9** | **0** |

Use the top row of number keys. Release the number to keep that pressure, then release **U** or **O** to let go of the trigger. You can hold both triggers at different levels. For example, to steady engine RPM, hold **Alt + O**, tap **9** or **0** until the gauge is in range, then keep holding **Alt + O**. Existing key assignments take priority. In detected two-trigger minigames, the mouse buttons also raise pressure gradually while held and lower it on release.

**Aircraft** — With keyboard driving enabled, pilots use **W/S** for throttle, **Shift/Ctrl** for pitch, **Q/E** for yaw and **G** for landing gear. Throttle follows the forward and back bindings. Choose two non-conflicting pitch keys under **Vehicles & Aircraft** to keep those keys on throttle. If either direction has no usable key, forward and back control pitch instead.

- **Live hotkeys:** `F5` Force On-Foot toggle · `F6` cursor lock/unlock · `F7` First-Person View · `F8` cycle vehicle camera auto-center (`auto` 1.5 s / `off` / `on`) · `[` / `]` live AimSensitivity · `F9` performance HUD · `F10` settings & live Controls · `Alt+Enter` borderless fullscreen toggle.

### Photo mode export

Use the game's capture action in photo mode to save a full-size SDR PNG. The file is in the `screenshots` folder under Vodka's active data directory. Run `vodka.exe config` to see the directory, or set `LARP_DATA_DIR` to choose it. HDR10 captures are converted to SDR for the PNG.

### Post-Processing & Screen Effects

In **Settings → Graphics → Post-Processing & Screen Effects** (also in `settings.ini` and the in-game `F10` menu), you can toggle:

- **Motion Blur** (`motion_blur`) — camera and object motion blur.
- **Depth of Field** (`depth_of_field` / `LARP_DEPTH_OF_FIELD=0`) — *experimental*; disables depth-of-field blur so everything stays in focus.
- **Vignette** (`vignette` / `LARP_VIGNETTE=0`) — *experimental*; disables final-pass corner darkening (re-translates only the ~13 composite shaders on next launch).
- **Aim & Speed Vignette** (`aim_vignette` / `LARP_AIM_VIGNETTE=0`) — *experimental, build 1.0.2.1*; disables the extra dark vignette and exposure shift while aiming or driving fast.
- **Dark Screen Edges** (`dark_edges` / `LARP_DARK_EDGES=0`) — *experimental, partial*; disables the dark top/bottom/side screen gradients in both the composite and local-exposure grid.
- **Heat Haze** (`heat_haze` / `LARP_HEAT_HAZE=0`) — *experimental*; takes the built-in zero-heat-haze skip path in `PS_EarlyComposite_HeatHaze_*` and `CS_*ApplyDiffusionInScattering_HeatHaze`, removing heat shimmer distortion while keeping sky and atmospheric scattering intact.

All five shader/hook toggles default to **On** (leaving the title's look and full shader cache untouched until toggled off).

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

For a repeatable GPU crash, enable **Settings → Advanced → GPU crash details** before launching again. This adds diagnostic overhead. Turn it off after collecting the log. Command-line users can set `LARP_D3D12_DRED=hw` for hardware breadcrumbs on supported devices.

Keep the shader cache when updating. Upgrading to v0.7.7 requires one shader rebuild. Future updates can reuse unchanged translations when your GPU profile and settings match the verified shader table. The first launch can take longer while VODKA refreshes the pipeline manifest. It loads previously used pipelines and shadow casters while there is enough free RAM and Windows commit space.

The log reports frame intervals of 65 ms or more after startup. Search for `hitch: frame interval` and `DLSS frame generation: paused`. Times are in milliseconds. The preparation, wait and presentation counters can overlap, so adding them can overstate the delay.

Each hitch report shows the time and volume of data copied from the game's memory during preparation (`copies_ms`, `copies_mb`). `copyback_ms` measures time spent comparing and copying results back, and `copyback_mb` counts the data that changed. Both pairs measure activity between consecutive presents. Worker activity can cross frame boundaries, so compare several reports from the same view before attributing a slowdown to copying or streaming.

Optional environment variables for troubleshooting are listed below. Restart the game after changing one.

| Variable | Effect |
| --- | --- |
| `LARP_HITCH_MS=100` | Log frames of 100 ms or longer. Set to `0` to disable these reports. |
| `LARP_HOST_RAM_FLOOR_MB=768` | Skip new optional GPU copies when free system memory drops below 768 MiB. Off by default. Host copies may take more memory and run slower. |
| `LARP_THIN_PRIORITY=normal` | Restore the previous translator thread priority and Windows power policy. |
| `LARP_THIN_PRIORITY=normal-unthrottled` | Keep translator threads at normal priority while requesting the same Windows power policy as the default demand mode. Use this to test priority inheritance separately from power throttling. |
| `LARP_BG_ECORES=0` | Disable background efficiency-core placement on hybrid CPUs. |
| `LARP_ADAPTIVE_MIP_LIMITS=1` | Experimental. Allow up to four times as many texture requests per frame after two slow frames. Keeps the game's page budget and returns to normal under RAM or VRAM pressure. Off by default. |
| `LARP_IN_WORLD_PIPELINE_WORKERS=2` | Limit pipeline workers after startup to two, capped by the startup worker count. |
| `LARP_LAZY_PIPELINES=1` | Skip replay of the full pipeline list. Compute, bake, cull and previously used graphics pipelines still load at startup. Leave Lazy Pipeline Compilation off for the smoothest first visit to a scene. |
| `LARP_PIPELINE_BANNER=startup` | Show compilation progress only during startup. The launcher's hide option still takes precedence. |
| `LARP_KEEP_GRAPHICS_PIPELINES=base` | Keep extra base pipelines in RAM. `all` adds quad variants. Both can increase startup time and memory use. Extra retention stops below 4 GiB of physical or commit headroom. Leave unset for selective preloading. |
| `LARP_RR_PREWARM_SR=0` | Skip early creation of the fallback upscaler on high-memory GPUs. |
| `LARP_DLSS_KEEP_SR=1` | Keep Super Resolution resident alongside Ray Reconstruction on all GPUs. By default, GPUs under 10 GiB DXGI budget (or with under 1 GiB headroom) release idle Super Resolution after 3 s of clean Ray Reconstruction to avoid duplicate VRAM use, with a 15 s backoff if the game alternates rapidly. Set `=0` to always release on any GPU. |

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
- **[geektechniquestudios](https://github.com/larpcity/larp/pull/2998)** developed the fog tile bounds fix, ported to VODKA by **[rinsrevenge](https://github.com/skuza-oss/vodka/pull/404)**.
- **Darner**, by TrustNo1 and contributors, provided mouse and keyboard bindings, 1:1 mouse look, map and menu hooks, and post-processing shader/hook strips (`depth_of_field`, `vignette`, `aim_vignette`, `dark_edges`, originally by way of VIda and ZiZc3's VI-Patch) ported from `v2026.12.04.01`. Darner also provided the benchmark baseline. [Darner](https://git.gtahub.st/TrustNo1/Darner).
- **larp (CNF build)** and its contributors provided the direct source base for this fork. [CNF-larp-GTA-6](https://github.com/roystonfernz21/CNF-larp-GTA-6).
- **Community Enhanced larp** (`gamingwithhomie/larp`) and its contributors provided several ported correctness, stability, performance, and screen-effect toggles (save recovery, indirect-record validation, BC7 dictionary decoding, GPU buffer sync/readback, `Wait32BitValueX` mask, Chapter 1 hang fix, upload deduplication, VRAM/RT/query optimizations, and PR #591 screen-effect wiring). [gamingwithhomie/larp](https://github.com/gamingwithhomie/larp).
- **VI-Ultrawide**, by outcome, provides ultrawide and any-resolution support with a scaled HUD (v0.1.9, built in as `crates/larp-ultrawide`). [outcome/VI-Ultrawide](https://github.com/outcome/VI-Ultrawide).
- **Universal MFG-Unlocker** (`dashdogy/MFG-Unlocker`), downloaded on demand with pinned SHA-256 verification by the launcher and `scripts/get-runtimes.ps1`, unlocks native Streamline DLSS Frame Generation on RTX 20/30/40 GPUs. [dashdogy/MFG-Unlocker](https://github.com/dashdogy/MFG-Unlocker).
- **OceanDrive**, by SpaYco and contributors (GPL-3.0), provided async depth-tested geometry / depth-only / shadow / quad-mask PSO compilation, slow PSO stall diagnostics, Series S native TAAU upscaler fallback, and automatic NVIDIA shader-heap profile setup. [OceanDrive](https://oceanport.site/SpaYco/OceanDrive).
- **Upstream `larpcity/larp`** contributors (GPL-3.0-or-later) provided dozens of ported CPU/GPU/DXR/shader/correctness improvements integrated across `v0.3.0`–`v0.4.0` (including `#930`, `#1017`, `#1092`, `#1127`, `#1140`, `#1400`, `#1403`, `#1418`, `#1432`, `#1436`, `#1437`, `#1444`, `#1447`, `#1459`, `#1465`, `#1477`, `#1526`, `#1549`, `#1585`, `#1640`, `#1679`, `#1684`, `#1700`, `#1712`, `#1713`, `#1716`, `#1717`, `#1719`, `#1735`, `#1755`, `#1769`, `#1774`, `#1818`, `#1820`, `#1837`, `#1860`, `#1864`, `#1874`, `#1965`, `#2458`, `#3096`, `#3121`, `#3145`, `#3251`, `#3531`). [larpcity/larp](https://github.com/larpcity/larp).
- **GIMZZY** (`GimzzyLarpSrcV3.0.0`, GPL-3.0-or-later) provided the audio crackling fix suite (MMCSS `"Pro Audio"` + `THREAD_PRIORITY_TIME_CRITICAL`, x86_64 MXCSR FTZ+DAZ denormal flushing, 60 ms XMA decoded-ahead lead buffer, pooled XMA/Opus buffers, non-blocking refill, 50 ms dry-hold), RAM/VRAM leak & settle-hitch cures (`drivercache` NVIDIA DXCache working-set trimmer, `sweepfree`, `cardwait`, placed-view shape ring & descriptor normalization), GPU overlap/RT improvements (`sendprep`, `placeline`, `cullfirst`, `LARP_RT_FAST_TRACE`), and `larp-shader` passes (`meshexact`, `interphigh`, `f16native`).
- **DropItLikeItsHot** (`RicerBoy/DropItLikeItsHot`, GPL-3.0-or-later), **MiniXS** (`Androtim/MiniXS`, GPL-3.0-or-later), and **Boxon** (`CaullenOmdahl/Boxon`, GPL-3.0-or-later) provided `LARP_FILLED_LEVELS` (`#764`), the `descriptor::remake` / `with_host_or_pending` fixes (`#469`/`#471`), 64-way address-striped `watch.rs` + 4 KiB dirty tracking + 2 MiB `cold_skip` + hybrid `frame.rs` spin-sleep + dynamic MMCSS `"Games"` worker boost (`MiniXS #482`).
