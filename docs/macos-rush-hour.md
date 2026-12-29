# Rush Hour on an M5 Pro

These self-reported tests ran on 21 December 2026 on a MacBook Pro with 20 GPU cores, 48 GB unified memory and macOS 27.2.1 (26B131). The three runs below used an ARM64EC release host, MetalSharp Wine v15 with CrossArch, D3DMetal 4.0 beta 4 and hardware ray tracing. **Frame generation was off.** No video was recorded during these measurements.

The [Rush Hour route](macos-guide.md#run-the-scripted-rush-hour-benchmark) uses a private copy of a free-roam save. The controller adapted from PengVIn requests sunny weather at 17:45 and follows waypoints. After streaming and an eight-second warmup, it measures 150 seconds on foot, in city traffic, in combat and on a highway escape. Traffic and vehicle physics vary. Each row measures one drive.

| Run | Real FPS | Frames | Draws/frame | ms/1k draws | p95 ms | p99 ms | Worst ms | >250 ms | >1 s | Peak process GiB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 34 · Series S | 27.65 | 4,148 | 6,686 | 5.416 | 50.8 | 64.0 | 174.4 | 0 | 0 | 18.24 |
| 35 · Series X | 22.88 | 3,432 | 7,430 | 5.887 | 57.4 | 74.5 | 166.1 | 0 | 0 | 21.58 |
| 24 · Series X tuned | 24.06 | 3,609 | 7,198 | 5.774 | 53.3 | 69.8 | 113.2 | 0 | 0 | 21.70 |

- **Run 34** used [7c7b3d37](https://github.com/mathiash98/vodka-macos/commit/7c7b3d37122a3b6f62489a51dd9ac9e8449130b1), 1280×720 upscaled to 1920×1080 with MetalFX temporal, uncapped and VSync off. Thermal pressure reached level 2. Treat it as a standalone result. See [MetalWatch #49](https://github.com/metalwatch-vi/metalwatch-vi.github.io/issues/49).
- **Run 35** used [a6fa43a2](https://github.com/mathiash98/vodka-macos/commit/a6fa43a2fc1f0d107d7c7f27eaee2472c8d8cef8) with a local prewarm change prioritizing previously slow depth pipelines. It rendered and presented at 1920×1080 with MetalFX at 1× and a 30 FPS cap. The earlier default run 30 had a pause and a route deviation. The difference in worst frame time cannot be attributed to prewarming alone.
- **Run 24** is the fastest recorded Series X drive here. It used an earlier tuned development build at native 1920×1080 with a 30 FPS cap. The tuning differs from the standard launcher.

FPS counts real frames over the full measured interval. The cost per 1,000 draws divides total frame time by total draws for complete frames with draw counts and multiplies by 1,000. It includes CPU waits. The short drives cannot establish an hourly freeze rate.

## Drive history

Each block represents 0.25 FPS above 20. D marks added diagnostics and * marks runs flagged for standalone use. Settings, cache state, weather, routing and thermal conditions varied. The order shows development history and does not isolate the effect of any change.

```text
 #  Mode     FPS    Draws/frame   ms/1k   20      22      24      26      28
 1  X  *   21.33     7352         6.380   █████
 2  X D*   22.31     7369         6.109   █████████
 3  X  *   21.61     7248         6.390   ██████
 4  X  *   21.91     7429         6.148   ████████
 5  X  *   22.34     7410         6.046   █████████
 6  X      22.85     7314         5.989   ███████████
 7  X      23.03     7338         5.920   ████████████
 8  X  *   22.67     7271         6.066   ███████████
 9  X  *   22.74     7482         5.881   ███████████
10  X D*   20.35     7401         6.646   █
11  X  *   20.70     7318         6.604   ███
12  X  *   21.63     7244         6.383   ███████
13  X D*   20.92     7220         6.638   ████
14  X  *   20.78     7294         6.611   ███
15  X  *   21.97     7237         6.292   ████████
16  X  *   21.99     7227         6.293   ████████
17  X  *   22.28     7224         6.215   █████████
18  X  *   21.87     7240         6.316   ███████
19  X  *   21.73     7150         6.441   ███████
20  X  *   22.99     7426         5.858   ████████████
21  X  *   22.70     7376         5.974   ███████████
22  X  *   22.24     7220         6.232   █████████
23  X  *   22.44     7257         6.151   ██████████
24  X      24.06     7198         5.774   ████████████████
25  X  *   22.09     7598         5.960   ████████
26  X  *   23.61     7352         5.762   ██████████████
27  X D*   23.08     7455         5.816   ████████████
28  X D*   23.53     7276         5.842   ██████████████
29  X D*   23.23     7473         5.764   █████████████
30  X  *   22.89     7222         6.052   ████████████
31  X  *   23.32     7370         5.823   █████████████
32  X  *   23.49     7303         5.832   ██████████████
33  X  *   23.89     7119         5.885   ████████████████
34  S  *   27.65     6686         5.416   ███████████████████████████████
35  X      22.88     7430         5.887   ████████████
```
