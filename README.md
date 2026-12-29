# VODKA for macOS

Play your own unpacked copy of the Xbox Series game (**version 1.0.2.1**) on
an Apple silicon Mac, with hardware ray tracing, AMD FSR 4 upscaling and
AMD Redstone frame generation. No game files are included.

## What you need

- An Apple silicon Mac with hardware ray tracing (M3 or newer) and **macOS 27 or newer**.
  Tested on an M5 Pro with 48 GB. [Older macOS versions](docs/macos-guide.md#using-rosetta-or-an-older-version-of-macos)
  need CrossOver.
- Your own unpacked game folder, with **MicrosoftGame.config** and **common.rpf**.
- [Homebrew](https://brew.sh/) and Apple's Command Line Tools. The launcher helps you install both.

## Install and play

1. [Download the ZIP](https://github.com/mathiash98/vodka-macos/archive/refs/heads/main.zip)
   and extract it somewhere writable.
2. Double-click **Start VODKA.command**. If macOS won't open it, type `sh ` in
   Terminal, drag **start-macos.sh** into the window and press **Return**.
3. Select your game folder.
4. Type **y** for each missing component. The largest is a 1.6 GB Wine app.
5. Wait for the build and the shaders. The first start takes several minutes.

Double-click the same file to play again.

## Defaults

| | Default | Change it |
| --- | --- | --- |
| Picture | Series S, 720p upscaled to 1080p | `--series-x` for native 1080p, or `--output` |
| Upscaler | [FSR 4](docs/macos.md#fsr-4) | `--fsr4 off` for MetalFX |
| Frame generation | [Redstone 2×](docs/macos-redstone-framegen.md) | `--redstone3x`, or `--no-framegen` for none |
| Frame rate | Uncapped, VSync off | `--fps 30`, `--vsync` |

If FSR 4 or Redstone can't run, MetalFX takes over.

## Commands

| Task | Command |
| --- | --- |
| Play | `./start-macos.sh --play` |
| Play as Series X at native 1080p | `./start-macos.sh --play --series-x` |
| Fit your display | `./start-macos.sh --play --output auto` |
| Ultrawide, drawn at half size | `./start-macos.sh --play --output 3440x1440 --render-scale 0.5` |
| Borderless fullscreen | `./start-macos.sh --play --borderless` |
| 16 GB Mac | `./start-macos.sh --play --low-memory` |
| Start sooner, with some stutter | `./start-macos.sh --play --selective` |
| Choose another game folder | `./start-macos.sh --setup-crossarch --choose` |
| Run the benchmark | `./start-macos.sh --benchmark --rush-hour` |
| See every option | `./start-macos.sh --help` |

## In the game

- **F9** shows FPS, resolution, and the upscaler and frame generator in use.
- **F10** opens the settings. Changing the upscaler or output size needs a restart.
- **Option+Return** switches between a window and fullscreen.
- Controllers work, and so do keyboard and mouse. See [controls](docs/macos-guide.md#controls-and-graphics).

Your saves are in `~/.cache/vodka-macos/data`. Back that folder up.
[More about saves](docs/macos-guide.md#where-are-my-saves).

## Problems

- **Setup stopped:** read the last message in Terminal, then open the launcher again.
- **Game folder moved:** run `./start-macos.sh --setup-crossarch --choose`.
- **Low FPS:** use the Series S default and a smaller `--output`.
- **Ghosting or odd frames:** try `--no-framegen`, then `--fsr4 off`.
- **Anything else:** see [troubleshooting](docs/macos-guide.md#troubleshooting-on-macos)
  or [open an issue](https://github.com/mathiash98/vodka-macos/issues).

## More

- [macOS guide](docs/macos-guide.md): all options, audio, memory, benchmarks and multiplayer
- [Developer settings and measurements](docs/macos.md)
- [Contributing](CONTRIBUTING.md) and [changelog](CHANGELOG.md)
- **On Windows?** Use the original [VODKA](https://github.com/skuza-oss/vodka) by skuza, which this is based on.

Licensed under [GPL-3.0-or-later](LICENSE). VODKA builds on the work of many
people. See the [full credits](https://github.com/mathiash98/vodka-macos/blob/main/docs/credits.md).
