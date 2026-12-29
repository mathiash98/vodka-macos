# DualSense effects: haptics, triggers, footsteps and crashes

This documents the DualSense feature set in this branch: firmware-aware motor
rumble on stock v0.7.6, voice-coil haptics shaping, on-foot footstep feedback
driven by the player's animation, a hybrid crash effect (voice coils, motors
and triggers) and trigger edits including a gear-shift click.

It was developed for and tested in gameplay on the Xbox Series build
`1.0.2.1` with a DualSense (USB and Bluetooth). All new behaviour is
environment-gated; with no `LARP_DS_*` variables set the output is the stock
v0.7.6 behaviour, except for the firmware-aware report encoding from #2415,
which is on by default. The tested configuration is collected in
[Recommended configuration](#recommended-configuration).

## Background

The DualSense does not contain conventional ERM rumble motors. Its grips hold
two linear voice-coil actuators:

- HID rumble reports (classic compatible vibration, or the enhanced v2
  encoding selected by newer firmware) are firmware-emulated motor waveforms
  on those same coils. PC APIs only expose two `0..255` motor magnitudes, so
  stock output feels coarse and Xbox-like.
- Native haptics is PCM audio streamed to the controller's 4-channel USB audio
  endpoint: channels 1-2 feed the speaker, channels 3-4 drive the left/right
  voice coils at 48 kHz.

VODKA already captures the title's `PadHaptics` submix and plays it on
channels 3-4. Stock v0.7.6 writes the same report flags on every output
(`valid_flag0 = 0x03`: compatible vibration plus disable-audio-haptics), and
only sends the legacy half-strength motor encoding. The stack here fixes the
report encoding, adds independent motor and voice-coil controls, and
synthesizes effects for events the Xbox build does not express as haptics
(footsteps, crashes, gear changes).

## What is included

### 1. Firmware-aware rumble report (port of #2415)

- Reads the controller firmware version from feature report `0x20` bytes
  44-45. Firmware `0`/unavailable (for example over Bluetooth where the
  feature read is not available) or `>= 0x0224` selects the v2/snapshot
  encoding: while motors are active the report sets `valid_flag0 = 0x02` and
  sets the v2 enable bit (`0x04` in `enableBits3`); when both motors are zero
  the flag byte is `0x00`, keeping audio haptics enabled at rest and between
  motor events. Older firmware uses the legacy `0x03` encoding with the
  half-strength motor values.
- Primes the motor emulation with a dedicated start report on the zero to
  non-zero transition so the first edge is not lost.
- Throttles failed output writes to one attempt per 50 ms and retries the
  latest state instead of queueing stale effects; a successful write clears
  the retry gate and advances the sent state.
- Logs `DualSense rumble mode fw=... v2=... bluetooth=...` once when the pad
  is opened.

### 2. Motor rumble tuning

Applied only to DualSense pads (both the native HID path and the SDL path;
DualShock 4 and other pads pass through untouched).

- `LARP_DS_RUMBLE_GAIN` (1-8, default 1): linear scale of both motors.
- `LARP_DS_MIRROR_MOTORS` (`1`/`on`/`true`/`yes`, default off): after scaling,
  mirrors the larger motor onto the heavy motor (`low = max(low, high)`), so
  light-motor-only cues such as grass/terrain also drive the heavy motor.
  Mirrors the frontier fix for #1087/#1283.
- `LARP_DS_RUMBLE_SHAPE` (default off): replaces the linear gain with a
  piecewise response on the normalised level: below 10% scales with gain
  capped at 20%, 10-60% rises at slope 0.5 (engine/acceleration pulses stay
  below ~42%), 60-70% ramps to full, and 70%+ is full force (collisions
  unchanged). Useful when linear gain amplifies low-speed hum too much.
- `LARP_DS_GENTLE_RUMBLE` (default off; upstream #759/#724): below 10%
  strength, the small motor follows the requested value directly instead of
  the PS5 curve's ~42% floor. Levels 10%+ are unchanged.

### 3. In-vehicle and on-foot motor shaping

The title sends a low-level continuous motor baseline while driving and
weak motor levels on foot. These gates remove the constant hum while keeping
strong events:

- `LARP_DS_VEHICLE_MOTOR_MUTE=1` (default off): all classic motor rumble is
  muted while seated in any vehicle. Driving feedback then comes from the
  voice-coil `PadHaptics` path only. The crash override below still drives
  both motors on DualSense.
- Soft alternatives if mute is off:
  - `LARP_DS_VEHICLE_MOTOR_FLOOR` (0..1, default 0 = off) and
    `LARP_DS_VEHICLE_MOTOR_ATTEN` (0..1, default 1): in a vehicle, reports
    whose larger raw motor is below the floor are scaled by the attenuation
    before gain/mirror. Values at or above the floor pass unchanged.
- `LARP_DS_ONFOOT_MOTOR_FLOOR` (0..1, default 0 = off) and
  `LARP_DS_ONFOOT_MOTOR_ATTEN` (0..1, default 1): outside a vehicle, raw
  reports below the floor are muted; stronger reports pass, then are scaled
  by the attenuation after gain/mirror. Only strong effects (impacts,
  weapons, collisions) keep classic motors on foot.

### 4. Voice-coil haptics boost and low-frequency bridge

The 4-channel haptics player keeps feeding the endpoint while any synthetic
stream is active (footsteps, coil bridge or crash), writing zeros for frames
with no PadHaptics data.

- `LARP_HAPTICS_GAIN_DB` (stock, range -24..+24, default 8): output gain on
  channels 3-4. `+20` matches the PS5-strength actuator gain.
- `LARP_DS_COIL_BASS` (0..8, default 0 = off): multiplier on each PadHaptics
  block's raw peak, added to the target amplitude of a low-frequency sine.
- `LARP_DS_COIL_MOTOR_AMP` (0..2, default 0 = off): multiplier on the title's
  latest raw `SetRumble` level (`max(low, high)`), added to the same target
  amplitude. This makes the voice coils respond to the title's motor requests
  across the whole game, independent of the motor path.
- `LARP_DS_COIL_FREQ` (5..120 Hz, default 50): frequency of that added sine.
  The target is `min(max(input_peak * COIL_BASS, motor_drive * MOTOR_AMP), 0.8)`
  with a smoothed envelope (0.01 attack / 0.002 release coefficients per
  sample) and continuous phase across chunks. The synthetic sine is
  multiplied by both the haptics output gain and the vehicle scale below.
- `LARP_DS_VEHICLE_SCALE` (0..2, default 1): scales in-vehicle PadHaptics and
  the added coil sine (not on-foot haptics, footsteps, crash blasts or classic
  motors).
- `LARP_DS_HAPTICS_VEHICLE_FLOOR` (0..1, default 0 = off) and
  `LARP_DS_HAPTICS_VEHICLE_ATTEN` (0..1, default 1): optional soft in-vehicle
  attenuation of PadHaptics blocks quieter than the floor (`atten + (1 - atten)
  * (peak / floor)^2`). Not needed when classic motors are muted and the full
  PadHaptics stream is wanted.

### 5. Footstep haptics driven by animation gait

Footsteps are fired from the player's own leg-swing animation, not from audio
timing:

- The local player's ECS ped component `0x14` carries two antiphase `float32`
  leg-swing channels at `+0x0c4` (one foot) and `+0x0d4` (the other). The
  pointer, handle, entity type/ECS tables and component element size are all
  validated before reading (Xbox Series `1.0.2.1` offsets). Outside on-foot
  gameplay or if the component is unavailable the read returns `None` and the
  fallback below takes over.
- `LARP_DS_GAIT_STEP=1` (default off): a positive-peak detector runs on those
  two values for the local player while on foot. A channel arms above `0.25`,
  resets below `0.10`, and confirms a peak when the value turns downward;
  per-channel debounce is 180 ms and global debounce is 150 ms. Each confirmed
  peak fires one synthetic step thump.
- Because the detector follows the animation channels and keeps sampling
  after the stick is released, movement starts with the character's natural
  wind-up (no thump until the first real step) and stopping ends with the
  animation's own final weight-transfer peak(s) instead of an abrupt stop.
- Step pulse shape: a decaying low-frequency thump (4 ms linear attack,
  exponential decay with 28 ms time constant, 70 ms total) written to
  channels 3-4 and multiplied by the haptics output gain:
  - `LARP_DS_STEP_PULSE` (0..0.5 peak amplitude, default 0 = off): walking /
    jogging amplitude.
  - `LARP_DS_SPRINT_PULSE` (0..0.5, default 0 = off): amplitude used when the
    left-stick magnitude is at or above `LARP_DS_SPRINT_THRESH` (0.1..1.0,
    default 0.75).
  - `LARP_DS_STEP_FREQ` (5..120 Hz, default 50): thump frequency.
  - `LARP_DS_STEP_THRESH` (0.05..1.0, default 0.2): minimum stick magnitude
    for on-foot movement detection.
- Fallback when the animation gait is unavailable: `LARP_DS_SFX_STEP=1`
  taps the title's 16-channel `SFX Mix` group from the existing mixer output
  hook, computes per-block RMS/HF/peak, and runs a footstep onset detector
  (`LARP_DS_SFX_FLOOR` default 0.0015 RMS, `LARP_DS_SFX_RATIO` default 1.6x
  over a slow noise EMA, cadence-gated to 75% of the expected stick-speed
  step period). `LARP_DS_STEP_SYNC=1` adds a PadHaptics peak onset detector
  as an alternative trigger. A phase-locked oscillator keeps the step cadence
  when other audio masks detections, anchored by accepted onsets; a softer
  stop-settle thump is scheduled after releasing the stick
  (`LARP_DS_STEP_SETTLE_MS` default 150 ms,
  `LARP_DS_STEP_SETTLE_GAIN` default 0.65 of the walk amplitude).
  `LARP_DS_FOOTSTEP_BOOST` (1..8, default 1 = off) and
  `LARP_DS_FOOTSTEP_THRESH` (default 0.08) optionally boost quiet on-foot
  PadHaptics blocks separately.

### 6. Crash effect: hybrid voice-coil blast, motors and trigger vibration

A crash-sized raw motor request (`SetRumble` max level at or above
`LARP_DS_CRASH_FLOOR`; default `0` = off, recommended `0.72` of full scale)
arms a short crash window (160 ms, extended while spikes continue up to
350 ms). `off`/`none`/`false`/`0` or an invalid value disables it. The crash
effect is DualSense-only.

- **Voice-coil blast**: a decaying bassy sine sweep on channels 3-4, 3 ms
  attack, 90 ms exponential decay, sweeping from `LARP_DS_CRASH_FREQ_START`
  (default 80 Hz) to `LARP_DS_CRASH_FREQ_END` (default 36 Hz) with a 50 ms
  sweep time constant. Amplitude is the raw crash level times
  `LARP_DS_CRASH_COIL_AMP` (default 0.22) times the haptics output gain.
- **Classic motors**: both motors are driven at the crash strength with a
  3 ms attack and 120 ms decay, scaled by `LARP_DS_CRASH_CLASSIC_GAIN`
  (default 1.0), overriding the normal motor path for the crash window even
  when in-vehicle motor rumble is muted (DualSense only; DualShock 4 is left
  untouched). `LARP_DS_CRASH_CLASSIC=0` disables this half.
- **Trigger vibration**: for the first 120 ms of the crash both triggers get
  a full-zone `0x26` vibration at 70 Hz with an amplitude decaying as
  `exp(-t / 0.045 s)` from the crash level. The gear click below takes
  priority if both overlap.

`SetRumble` below the floor never triggers the crash effect, so ordinary
driving pulses and gear bursts do not arm it.

### 7. Adaptive trigger editing and gear-shift click

The title's own trigger effects (resistance and vibration from its PlayStation
preset forwarding) are still sent, with optional edits:

- `LARP_DS_TRIGGER_RESISTANCE` (0..2, default 1; `off`/`none`/`false` = 0):
  scales resistance kinds `0x21` (Feedback) and `0x25` (Weapon), including the
  per-zone packed strengths. `0` releases the trigger (zero payload) so a
  `SetRumble` trigger level can show through.
- `LARP_DS_TRIGGER_VIBRATION` (0..2, default 1): scales vibration kind `0x26`
  per-zone amplitudes. `0` disables it.
- `LARP_DS_TRIGGER_MAX` (1..8, default 8): hard ceiling for scaled strengths.
  Scaling to zero removes that effect; >1 can strengthen up to the ceiling.
- `LARP_DS_TRIGGER_LOG=1` (default off): logs the final left/right 11-byte
  trigger effects whenever they change.

**Gear-shift click** (`LARP_DS_GEAR_CLICK=1`, default off): the vehicle notch
hook already reads the title's component-17 gear words every frame. When that
hook is active in the player's vehicle, a change between two valid geared
states is a gear edge (`gear_edge_ms`), and the trigger layer plays a short
sequence **per trigger**, depending on whether that trigger already carries a
title effect:

- **Free trigger (no active title effect):**
  1. release the trigger (`0x05` Off) for `LARP_DS_GEAR_RELEASE_MS` (default
     70 ms), like letting go;
  2. a heavy `0x25` Weapon zone snap (zone 2 through 8) for
     `LARP_DS_GEAR_SNAP_MS` (default 45 ms) at
     `LARP_DS_GEAR_CLICK_STRENGTH` (1..8, default 8);
  3. a full-zone `0x26` vibration pulse for `LARP_DS_GEAR_VIB_MS` (default
     65 ms) at `LARP_DS_GEAR_CLICK_FREQ` (20..120 Hz, default 60) with the
     same strength;
  4. an optional Off suspension for `LARP_DS_GEAR_SUSPEND_MS` (default 0),
     then the title's effect resumes.
- **Trigger with an active title effect** (for example the R2 throttle notch
  `0x25` Weapon or engine-start resistance/vibration, or the L2 brake
  feedback): a held trigger is already past a Weapon snap's zones, so a new
  Weapon snap is masked by the existing threshold and does not click. Instead:
  1. a full-strength `0x21` Feedback resistance preload on all zones for
     `LARP_DS_GEAR_PRESS_MS` (default 25 ms; 0..=200);
  2. release Off (`0x05`) for `LARP_DS_GEAR_RELEASE_MS` (default 70 ms) — the
     resistance-to-release transition is felt as a click at any trigger
     position, even while R2 is held through the throttle threshold;
  3. a full-zone `0x26` vibration pulse for `LARP_DS_GEAR_VIB_MS` (default
     65 ms);
  4. the title's own trigger effect is restored unchanged.

Cooldown is 150 ms and the click only fires while the player was in a vehicle
within the last 500 ms (`in_player_vehicle`, stamped by the notch producer).
The click is deliberately not routed through `LARP_DS_TRIGGER_STRENGTH`, so
softening the title's resistance does not soften the shift click. The
`gear snap: heavy trigger click` log line carries `left_threshold` and
`right_threshold` to show which per-trigger path ran.

### 8. Diagnostics

All diagnostics are off by default and write only log lines:

- `LARP_DS_RUMBLE_LOG=1`: every non-zero raw `SetRumble` with low/high and
  trigger percentages and the current seat.
- `LARP_DS_HAPTICS_PEAK_LOG=1`: rising `PadHaptics` peaks above 0.004 (at
  most one per 50 ms) with the seat.
- `LARP_HAPTICS_LOG=1` (stock): 5-second `haptics: levels` lines, extended
  with `sync_onsets` and `sfx_onsets` counters.
- `LARP_DS_SFX_DIAG=1`: every `SFX Mix` analysis block and onset rejection
  details.
- `LARP_DS_TRIGGER_LOG=1`: trigger effect changes; gear-word changes are
  logged by the vehicle notch hook when its logging is enabled.
- `DualSense rumble mode ...`, `crash rumble: ...` and
  `gear snap: heavy trigger click` log lines appear on those events.

## Recommended configuration

These are the values used for the verified configuration. Set them in the
process environment before starting VODKA. Omitted variables stay at the
defaults listed above (all off/neutral).

```sh
# motor rumble: frontier #1087 config on top of the firmware-aware report
LARP_DS_RUMBLE_GAIN=5
LARP_DS_MIRROR_MOTORS=1
LARP_DS_RUMBLE_SHAPE=0
LARP_DS_GENTLE_RUMBLE=0

# driving: voice-coil haptics only for normal driving (crash still uses motors)
LARP_DS_VEHICLE_MOTOR_MUTE=1
LARP_DS_HAPTICS_VEHICLE_FLOOR=0
LARP_DS_HAPTICS_VEHICLE_ATTEN=1
LARP_DS_VEHICLE_SCALE=0.8
# on foot: keep only strong classic motor effects, softened
LARP_DS_ONFOOT_MOTOR_FLOOR=0.5
LARP_DS_ONFOOT_MOTOR_ATTEN=0.35

# voice-coil haptics: PS5-level actuator gain + low-frequency bridge
LARP_HAPTICS_GAIN_DB=20
LARP_DS_COIL_BASS=1.5
LARP_DS_COIL_MOTOR_AMP=0.5
LARP_DS_COIL_FREQ=18

# footsteps from animation gait: subtle walk, stronger sprint
LARP_DS_GAIT_STEP=1
LARP_DS_STEP_PULSE=0.01
LARP_DS_SPRINT_PULSE=0.02
LARP_DS_SPRINT_THRESH=0.75
LARP_DS_STEP_FREQ=65
LARP_DS_STEP_THRESH=0.2
LARP_DS_STEP_SETTLE_MS=150
LARP_DS_STEP_SETTLE_GAIN=0.65
LARP_DS_FOOTSTEP_BOOST=1
# audio SFX fallback if the gait component is ever unavailable
LARP_DS_SFX_STEP=1
LARP_DS_STEP_SYNC=0
LARP_DS_SFX_FLOOR=0.0015
LARP_DS_SFX_RATIO=1.6

# crashes: tight sub-bass sweep + short motor blast + trigger vibration
LARP_DS_CRASH_FLOOR=0.72
LARP_DS_CRASH_CLASSIC=1
LARP_DS_CRASH_COIL_AMP=0.45
LARP_DS_CRASH_CLASSIC_GAIN=1.65
LARP_DS_CRASH_FREQ_START=70
LARP_DS_CRASH_FREQ_END=14

# triggers: softer title resistance, gear-shift click
LARP_DS_TRIGGER_RESISTANCE=0.5
LARP_DS_TRIGGER_MAX=8
LARP_DS_TRIGGER_VIBRATION=1
LARP_DS_GEAR_CLICK=1
LARP_DS_GEAR_CLICK_STRENGTH=8
LARP_DS_GEAR_PRESS_MS=25
LARP_DS_GEAR_SNAP_MS=45
LARP_DS_GEAR_VIB_MS=65
LARP_DS_GEAR_CLICK_FREQ=60
LARP_DS_GEAR_RELEASE_MS=70
LARP_DS_GEAR_SUSPEND_MS=0
```

## Tested behaviour

The stack was exercised in gameplay on the Xbox Series `1.0.2.1` build with a
DualSense (firmware 1587, v2 enhanced rumble mode) in USB mode, and separately
verified over Bluetooth in earlier sessions.

- **Vibration / motors**: normal driving no longer carries the low-level
  motor hum; event spikes and collisions remain. The crash override produces
  the short full-strength motor blast even in a vehicle. Motor tuning reports
  `gain=5.0 mirror_motors=true`.
- **Voice-coil haptics**: PadHaptics plays on channels 3-4 at `+20 dB` gain;
  the low-frequency bridge supplies the coil rumble driven by `SetRumble`
  requests across the whole game, scaled down 20% in vehicles. Crash sweeps
  are clearly distinct from ordinary driving feedback.
- **Footsteps**: the gait-driven thump lines up with the visible footfalls,
  starts only after the character's wind-up, and lands the final settle step
  when stopping. In a captured on-foot session the gait reader confirmed 142
  footfalls over 356 s of recorded on-foot time (129 sprint / 13 walk, median
  interval 0.354 s, channels alternating on 130 of 141 transitions), matching
  the detector's peak criteria; a 26-minute play session with
  `LARP_HAPTICS_LOG=1` showed zero `starved` frames and no errors. The audio
  SFX fallback (PLL/onset detector) was separately validated earlier with
  387 onsets across 46 five-second windows before the gait path replaced it
  while readable.
- **Triggers**: the title's resistive effects are forwarded at half strength
  (`LARP_DS_TRIGGER_RESISTANCE=0.5`), and the gear-shift click fires one
  release, a Weapon snap and a 65 ms trigger vibration pulse per gear change
  (39 clicks logged in a single driving session), after which the title's
  resistance resumes.
- **Crashes**: collision-level `SetRumble` spikes (78-98% raw) triggered the
  hybrid effect (84 crash events logged across a driving session). Each crash
  combines the coil sweep, the 120 ms motor blast and the 120 ms trigger
  vibration; lower-level engine and gear pulses did not arm it.
- **Stability**: the test runs completed without crashes or device-removal
  errors.

## Compatibility and limitations

- The gait read and the crash/gear hooks target the GTA VI Xbox Series build
  `1.0.2.1` (the build the rest of VODKA supports). Gait offsets are read with
  pointer/ECS/size validation; if the component cannot be read the footstep
  path falls back to the audio SFX-Mix detector/PLL, and with no
  `LARP_DS_*` variables set none of the synthetic paths run.
- The report-flag switch between audio-haptics at rest and classic motor
  emulation while motors are active is a property of the DualSense firmware
  protocol: audio haptics and classic vibration share the same coil actuators
  and the report cannot select both concurrently. This stack sends the motor
  encoding only while a motor level is non-zero, leaving the rest of the time
  to PadHaptics audio.
- `LARP_DS_VEHICLE_MOTOR_MUTE` also leaves the crash effect intact because the
  crash classic-motor override is applied after tuning in the pad writer.
- The `LARP_DS_HAPTICS` / `LARP_DS_TRIGGERS` switches from upstream are
  unchanged; `0` still disables that whole layer.
- Added unit tests cover the shaped curve, tuning/clamping/mirroring, firmware
  boundary, report encoding on USB/Bluetooth, trigger scaling, gear-click
  phase sequence, crash sweep bounds, step pulse shape and footstep boost.
  `cargo check --locked -p larp-hle --tests --target x86_64-pc-windows-gnu`
  passes.

## Controller speaker

`LARP_PADSPEAKER=1` plays the police scanner, GPS and phone calls on the
DualSense's speaker, as the PS5 version does. It is off by default until it
has been tried in the game with a controller. The pad must be on a USB cable, or on
Bluetooth with [dualsense-mac-bluetooth](https://github.com/TxCsOffc/dualsense-mac-bluetooth)
on a Mac. The sounds stay on the main mix too. Add `LARP_PADSPEAKER_MOVE=1`
to take them off it while the pad plays them. By @TxCsOffc in
[#15](https://github.com/mathiash98/vodka-macos/pull/15).
