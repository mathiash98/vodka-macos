//! `LARP_MACOS_WIRES=smooth`: power lines drawn again at output resolution.
//!
//! The title draws overhead wires with conservative rasterization, which Metal
//! has not. At render resolution a wire is then a row of whole pixels with gaps,
//! and no upscaler makes a smooth line of that. So each wire draw of the main
//! view goes, with the title's own mesh program and no pixel stage, into a
//! multisampled depth target of the upscaler's output size instead ([`draw`]).
//! After the upscale and its sharpening, a compute pass ([`resolve`]) darkens the
//! picture by how many of a pixel's samples a wire covers and the scene does not
//! hide.
//!
//! The title's camera moves by the upscaler's jitter each frame, and it tells the
//! jitter only with the upscale, after the wires. It repeats, so the draws are
//! moved against the one expected ([`Jitters`]).
//!
//! The title's depth of field runs before the upscale, so it never sees these
//! wires. Its composite's focus is kept ([`focus`]), and a frame with any blur has
//! the wires' coverage spread by the title's own circle of confusion, at the
//! wire's distance, before the picture is darkened.
//!
//! That wires need a second draw after the upscale, the prediction of the jitter
//! and fainter wires with distance are from WinMac (GPL-3.0-or-later), which adds up
//! coverage with a pixel program instead of multisampled depth.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use crate::host::{HostList, transition};

pub(crate) const DEPTH: DXGI_FORMAT = DXGI_FORMAT_D32_FLOAT;
const READ: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
const WRITE: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_DEPTH_WRITE;
const FILL: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
/// A wire's coverage, its blur in the title's units and its depth.
const SPREAD: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
const CONSTANTS: u32 = 32;
/// Descriptor tables of [`VIEWS`] views, used in turn.
const TABLES: u32 = 96;
const VIEWS: u32 = 5;

/// Whether the wires are drawn again after the upscale.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        larp_core::host::on_macos() && std::env::var("LARP_MACOS_WIRES").is_ok_and(|v| v.trim() == "smooth")
    })
}

/// `LARP_MACOS_WIRE_TUNE=gain,full,dark`: how much coverage counts, the distance
/// in metres from which wires grow fainter (0: never), and how bright a covered
/// pixel still looks, as a part of what is behind.
///
/// The title widens a far wire to a whole pixel and has its pixel program, which
/// these draws leave out, make it as transparent as it is too wide. A wire's width
/// on screen goes with one over its distance, and so does its strength here.
struct Tune {
    gain: f32,
    full: f32,
    dark: f32,
}

fn tune() -> &'static Tune {
    static TUNE: OnceLock<Tune> = OnceLock::new();
    TUNE.get_or_init(|| parse_tune(&std::env::var("LARP_MACOS_WIRE_TUNE").unwrap_or_default()))
}

fn parse_tune(text: &str) -> Tune {
    let mut given = text.split(',').map(|v| v.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0));
    let mut next = |default| given.next().flatten().unwrap_or(default);
    Tune { gain: next(1.0), full: next(80.0), dark: next(0.25).min(1.0) }
}

/// Samples a pixel of the wires' depth has: 8 where the device has them, else 4.
pub(crate) fn samples(device: &ID3D12Device) -> u32 {
    static SAMPLES: OnceLock<u32> = OnceLock::new();
    *SAMPLES.get_or_init(|| {
        let mut asked = D3D12_FEATURE_DATA_MULTISAMPLE_QUALITY_LEVELS { Format: DEPTH, SampleCount: 8, ..Default::default() };
        // SAFETY: a plain query into a struct of its size.
        let answer = unsafe {
            device.CheckFeatureSupport(
                D3D12_FEATURE_MULTISAMPLE_QUALITY_LEVELS,
                (&raw mut asked).cast(),
                size_of_val(&asked) as u32,
            )
        };
        if answer.is_ok() && asked.NumQualityLevels > 0 { 8 } else { 4 }
    })
}

/// The upscales' jitters in the order recorded. They repeat, so the next one is
/// known before the title tells it.
struct Jitters(Vec<[f32; 2]>);

impl Jitters {
    const KEPT: usize = 160;

    fn push(&mut self, jitter: [f32; 2]) {
        if self.0.len() == Self::KEPT {
            self.0.remove(0);
        }
        self.0.push(jitter);
    }

    /// The jitter after the last one: the shortest period that held for its own
    /// length, and at least eight frames, goes on.
    fn next(&self) -> Option<[f32; 2]> {
        let (j, n) = (&self.0, self.0.len());
        let same = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4;
        (1..=n / 2)
            .find(|&p| n >= p + p.max(8) && (n - p.max(8)..n).all(|i| same(j[i], j[i - p])))
            .map(|p| j[n - p])
    }
}

/// The title's focus, as its depth of field composite works out a pixel's circle
/// of confusion from the depth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Focus {
    /// Metres from the reversed depth `d`: `[0] / ([1] + 1 - d)`.
    pub(crate) depth: [f32; 2],
    /// Metres between which near blur ends and far blur begins.
    pub(crate) ranges: [f32; 4],
    /// The most near and far blur of `ranges`, in the title's blur units.
    pub(crate) most: [f32; 2],
    /// The lens: its strength, the distance in focus in metres, and the units of
    /// a circle of 1.
    pub(crate) lens: [f32; 3],
    /// Only `ranges` count, not the lens.
    pub(crate) ranged: bool,
    /// The title's blur units in the height of the picture.
    pub(crate) height: f32,
}

/// The title's limit, in its blur units.
const MOST: f32 = 23.0;

impl Focus {
    /// From the composite's camera record (at 4: focal length, aperture and focus
    /// distance in millimetres) and its constants.
    pub(crate) fn read(camera: &[u8; 16], constants: &[u8; 256]) -> Option<Focus> {
        let at = |b: &[u8], o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let c = |o| at(constants, o);
        let [length, aperture, distance] = [4, 8, 12].map(|o| at(camera, o));
        // (as the composite: nothing is out of focus then)
        if !(length < distance) {
            return None;
        }
        let focus = Focus {
            depth: [c(8), c(12)],
            ranges: [80, 84, 88, 92].map(c),
            most: [c(144), c(148)],
            lens: [aperture * c(168) * length / (distance - length), distance / 1000.0, c(180) * 0.5 * c(220)],
            ranged: constants[232..236] != [0; 4],
            height: c(180) * c(220),
        };
        let sound = focus.depth.iter().chain(&focus.ranges).chain(&focus.most).chain(&focus.lens).all(|v| v.is_finite());
        (sound && focus.metres(0.001) > 0.0 && focus.height.is_finite() && focus.height >= 1.0).then_some(focus)
    }

    /// How far away the reversed depth `depth` is.
    fn metres(&self, depth: f32) -> f32 {
        self.depth[0] / (self.depth[1] + 1.0 - depth)
    }

    /// The circle of confusion's radius `metres` away, in the title's units; near blur is negative.
    fn blur(&self, metres: f32) -> f32 {
        let [near, sharp, soft, far] = self.ranges;
        let [strength, distance, pixels] = self.lens;
        let ease = |t: f32| t * t * (3.0 - 2.0 * t);
        let mut blur = if self.ranged { 0.0 } else { pixels * (strength * (1.0 - distance / metres)).clamp(-1.0, 1.0) };
        if self.ranged || self.most.iter().any(|m| *m > 0.0) {
            if metres < sharp {
                blur = blur.min(self.most[0] * (ease(((metres - near) / (sharp - near)).clamp(0.0, 1.0)) - 1.0));
            } else if metres > soft {
                blur = blur.max(self.most[1] * ease(((metres - soft) / (far - soft)).clamp(0.0, 1.0)));
            }
        }
        blur.clamp(-MOST, MOST)
    }

    /// The most blur a wire can have, from 3 metres to 2 kilometres away.
    fn widest(&self) -> f32 {
        (0..=64).map(|k| self.blur(3.0 * (2000.0f32 / 3.0).powf(k as f32 / 64.0)).abs()).fold(0.0, f32::max)
    }
}

/// The last composites' cameras, read back: the title works out its focus on the
/// card. Each waits with the constants it was drawn with.
struct Cameras {
    buffer: ID3D12Resource,
    bytes: usize,
    waiting: [Option<(u64, [u8; 256])>; Self::KEPT],
    next: u64,
}

impl Cameras {
    const KEPT: usize = 8;
    /// What a camera's bytes are until the card's copy lands: no float it writes.
    const EMPTY: [u8; 16] = [0xAD; 16];

    fn new(host: &crate::host::Host) -> Option<Cameras> {
        let buffer = host.read_back_buffer(crate::hostmem::Pool::ReadBack, (Self::KEPT * 16) as u64)?;
        let mut bytes = std::ptr::null_mut();
        // SAFETY: a read-back buffer, mapped for as long as it lives.
        unsafe { buffer.Map(0, None, Some(&mut bytes)) }.ok()?;
        (!bytes.is_null()).then(|| Cameras { buffer, bytes: bytes as usize, waiting: [None; Self::KEPT], next: 0 })
    }

    fn at(&self, slot: usize) -> *mut [u8; 16] {
        (self.bytes + slot * 16) as *mut [u8; 16]
    }

    /// The newest camera to land since the last asked for, with its constants.
    fn landed(&mut self) -> Option<([u8; 16], [u8; 256])> {
        let mut newest: Option<(u64, [u8; 16], [u8; 256])> = None;
        for slot in 0..Self::KEPT {
            let Some((number, constants)) = self.waiting[slot] else { continue };
            // SAFETY: a slot of the mapped buffer.
            let camera = unsafe { self.at(slot).read_volatile() };
            if camera.chunks(4).zip(Self::EMPTY.chunks(4)).any(|(a, b)| a == b) {
                continue;
            }
            self.waiting[slot] = None;
            if newest.is_none_or(|(n, ..)| n < number) {
                newest = Some((number, camera, constants));
            }
        }
        newest.map(|(_, camera, constants)| (camera, constants))
    }
}

/// Where the camera of a composite about to be drawn with `constants` is to be
/// copied to: 16 bytes of a read-back buffer.
pub(crate) fn camera_slot(host: &crate::host::Host, constants: &[u8; 256]) -> Option<(ID3D12Resource, u64)> {
    let mut shared = shared();
    if shared.cameras.is_none() {
        shared.cameras = Cameras::new(host);
    }
    let cameras = shared.cameras.as_mut()?;
    let slot = cameras.next as usize % Cameras::KEPT;
    // SAFETY: a slot of the mapped buffer. The card is long done with it.
    unsafe { cameras.at(slot).write_volatile(Cameras::EMPTY) };
    cameras.waiting[slot] = Some((cameras.next, *constants));
    cameras.next += 1;
    Some((cameras.buffer.clone(), slot as u64 * 16))
}

/// Keeps a focus the title worked out itself, not the card.
pub(crate) fn focus(focus: Option<Focus>) {
    shared().focus = focus.map(|f| (f, 0));
}

/// What the wires are drawn for, as the last upscale had it.
#[derive(Clone)]
struct Target {
    depth: ID3D12Resource,
    render: [u32; 2],
    output: [u32; 2],
    samples: u32,
}

struct Shared {
    jitters: Jitters,
    target: Option<Target>,
    /// Output pixels this frame's draws were moved by, set by the first.
    moved: Option<[f32; 2]>,
    /// The title's focus, and the upscales since.
    focus: Option<(Focus, u32)>,
    cameras: Option<Cameras>,
    /// The two textures the coverage is spread through, made at the first blur.
    spread: Option<([ID3D12Resource; 2], [u32; 2])>,
}

static SHARED: Mutex<Shared> =
    Mutex::new(Shared { jitters: Jitters(Vec::new()), target: None, moved: None, focus: None, cameras: None, spread: None });
/// Draws made again, frames blended, and those whose jitter was not foreseen.
static DRAWS: AtomicU64 = AtomicU64::new(0);
static FRAMES: AtomicU64 = AtomicU64::new(0);
static UNSTEADY: AtomicU64 = AtomicU64::new(0);
static BLURRED: AtomicU64 = AtomicU64::new(0);

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Sub-pixel offsets of the draws. The small cross keeps a wire thinner than the
/// distance between samples whole.
const OFFSETS: [[f32; 2]; 5] = [[0.0, 0.0], [-0.125, 0.0], [0.125, 0.0], [0.0, -0.125], [0.0, 0.125]];

/// How the main view's viewport scales to the output; `None` for another view.
fn scale(v: &D3D12_VIEWPORT, render: [u32; 2], output: [u32; 2]) -> Option<[f32; 2]> {
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    (near(v.TopLeftX, 0.0) && near(v.TopLeftY, 0.0) && near(v.Width, render[0] as f32) && near(v.Height, render[1] as f32))
        .then(|| [output[0] as f32 / v.Width, output[1] as f32 / v.Height])
}

/// Makes a wire draw (`emit`) into the wires' depth with `pipeline`. Whether it
/// did: the list then has targets, a pipeline and viewports of ours.
pub(crate) fn draw(list: &HostList, pipeline: &ID3D12PipelineState, views: &[D3D12_VIEWPORT], emit: impl Fn()) -> bool {
    let Some(host) = crate::host::host() else { return false };
    let (target, moved) = {
        let mut shared = shared();
        let Some(target) = shared.target.clone() else { return false };
        if views.is_empty() || views.iter().any(|v| scale(v, target.render, target.output).is_none()) {
            return false;
        }
        let expected = shared.jitters.next().unwrap_or_default();
        let moved = *shared.moved.get_or_insert_with(|| {
            std::array::from_fn(|k| expected[k] * target.output[k] as f32 / target.render[k] as f32)
        });
        (target, moved)
    };
    let view = depth_view();
    let depth = host.dsv(&target.depth, Some(&view));
    let [width, height] = target.output;
    list.keep(&target.depth);
    list.keep(pipeline);
    let mut shifted = views.to_vec();
    // SAFETY: an open list; the target rests in DEPTH_WRITE between resolves; the
    // pipeline has the root signature of the one bound, whose arguments stay.
    unsafe {
        list.list.OMSetRenderTargets(0, None, false, Some(&depth));
        list.list.SetPipelineState(pipeline);
        list.list.RSSetScissorRects(&vec![RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 }; views.len()]);
    }
    for [dx, dy] in OFFSETS {
        for (s, v) in shifted.iter_mut().zip(views) {
            let Some([sx, sy]) = scale(v, target.render, target.output) else { continue };
            s.TopLeftX = v.TopLeftX * sx + dx - moved[0];
            s.TopLeftY = v.TopLeftY * sy + dy - moved[1];
            s.Width = v.Width * sx;
            s.Height = v.Height * sy;
        }
        crate::draw::viewports(list, &shifted);
        emit();
    }
    DRAWS.fetch_add(1, Relaxed);
    true
}

fn depth_view() -> D3D12_DEPTH_STENCIL_VIEW_DESC {
    D3D12_DEPTH_STENCIL_VIEW_DESC {
        Format: DEPTH,
        ViewDimension: D3D12_DSV_DIMENSION_TEXTURE2DMS,
        ..Default::default()
    }
}

/// An upscale just recorded on a list.
pub(crate) struct Upscale<'a> {
    pub(crate) output: *mut std::ffi::c_void,
    pub(crate) depth: &'a ID3D12Resource,
    pub(crate) render: [u32; 2],
    pub(crate) upscale: [u32; 2],
    /// As the title gives it, in render pixels.
    pub(crate) jitter: [f32; 2],
    pub(crate) planes: [f32; 2],
    pub(crate) reversed: bool,
}

/// Blends this frame's wires over the upscaled picture and clears them for the
/// next frame. Whether it recorded anything: the list's compute state is then ours.
pub(crate) fn resolve(list: &HostList, frame: &Upscale) -> bool {
    if frame.render.contains(&0) || frame.upscale.contains(&0) {
        return false;
    }
    let Some(host) = crate::host::host() else { return false };
    // SAFETY: an open list.
    if unsafe { list.list.GetType() } != D3D12_COMMAND_LIST_TYPE_DIRECT {
        return refuse("the upscale is not on the graphics queue");
    }
    if !frame.reversed {
        return refuse("the scene's depth is not reversed");
    }
    // SAFETY: the host texture of the title's output, alive through this call.
    let Some(output) = (unsafe { ID3D12Resource::from_raw_borrowed(&frame.output) }) else { return false };
    let Some(pass) = pass(&host.device) else { return false };
    // SAFETY: live resources.
    let (out, scene) = unsafe { (output.GetDesc(), frame.depth.GetDesc()) };
    let Some(scene_format) = readable(scene.Format) else { return refuse("the scene's depth cannot be read") };
    if out.Format != DXGI_FORMAT_R16G16B16A16_FLOAT && out.Format != DXGI_FORMAT_R32G32B32A32_FLOAT {
        return refuse("the picture's format cannot be blended in place");
    }
    let ratio: [f32; 2] = std::array::from_fn(|k| frame.upscale[k] as f32 / frame.render[k] as f32);
    let (target, made, moved, blur) = {
        let mut shared = shared();
        let moved = shared.moved.take();
        shared.jitters.push(frame.jitter);
        let kept = shared.target.clone().filter(|t| t.output == frame.upscale);
        let made = kept.is_none();
        let Some(mut target) = kept.or_else(|| make(&host.device, frame)) else {
            shared.target = None;
            return refuse("no depth target");
        };
        target.render = frame.render;
        shared.target = Some(target.clone());
        // A camera is a few frames old once it lands, and stands until the next does.
        if let Some((camera, constants)) = shared.cameras.as_mut().and_then(Cameras::landed) {
            shared.focus = Focus::read(&camera, &constants).map(|f| (f, 0));
        }
        if let Some((_, age)) = &mut shared.focus {
            *age += 1;
        }
        shared.focus = shared.focus.filter(|(_, age)| *age <= 8);
        let blur = shared.focus.map(|(f, _)| (f, f.widest())).filter(|(_, widest)| *widest > 0.5);
        let blur = blur.filter(|_| moved.is_some() && !made).and_then(|(focus, widest)| {
            if shared.spread.as_ref().is_none_or(|(_, size)| *size != frame.upscale) {
                shared.spread = spread(&host.device, frame.upscale).map(|t| (t, frame.upscale));
            }
            // (two and a half deviations of half the circle, as the shader spreads it)
            let reach = ((widest * frame.upscale[1] as f32 / focus.height * 1.25).ceil() as u32).clamp(1, 64);
            shared.spread.clone().map(|(textures, _)| (focus, reach, textures))
        });
        (target, made, moved, blur)
    };
    let l = &list.list;
    list.keep(&target.depth);
    list.flush_pending_barriers();
    let view = depth_view();
    let depth = host.dsv(&target.depth, Some(&view));
    let Some(moved) = moved.filter(|_| !made) else {
        // Nothing drawn. A new target starts from no wires.
        if made {
            // SAFETY: an open graphics list; the target was made in DEPTH_WRITE.
            unsafe { l.ClearDepthStencilView(depth, D3D12_CLEAR_FLAG_DEPTH, 0.0, 0, None) };
        }
        return false;
    };
    let look: [f32; 2] = std::array::from_fn(|k| frame.jitter[k] * ratio[k]);
    let shift: [f32; 2] = std::array::from_fn(|k| look[k] - moved[k]);
    let unsteady = shift.iter().any(|s| s.abs() > 1e-3);
    let tune = tune();
    let bits = |v: f32| v.to_bits();
    let (f, reach) = blur.as_ref().map_or((None, 0), |(f, reach, _)| (Some(*f), *reach));
    let of = |get: fn(&Focus) -> f32| bits(f.as_ref().map_or(0.0, get));
    let params: [u32; CONSTANTS as usize] = [
        frame.upscale[0],
        frame.upscale[1],
        tune.gain.to_bits(),
        tune.full.to_bits(),
        shift[0].to_bits(),
        shift[1].to_bits(),
        look[0].to_bits(),
        look[1].to_bits(),
        (1.0 / ratio[0]).to_bits(),
        (1.0 / ratio[1]).to_bits(),
        frame.render[0],
        frame.render[1],
        frame.planes[0].min(frame.planes[1]).max(0.0).to_bits(),
        tune.dark.to_bits(),
        target.samples,
        reach,
        of(|f| f.ranges[0]),
        of(|f| f.ranges[1]),
        of(|f| f.ranges[2]),
        of(|f| f.ranges[3]),
        of(|f| f.most[0]),
        of(|f| f.most[1]),
        of(|f| f.lens[0]),
        of(|f| f.lens[1]),
        of(|f| f.lens[2]),
        u32::from(f.is_some_and(|f| f.ranged)),
        of(|f| f.depth[0]),
        of(|f| f.depth[1]),
        bits(f.map_or(0.0, |f| frame.upscale[1] as f32 / f.height)),
        0,
        0,
        0,
    ];
    let wires = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R32_FLOAT,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2DMS,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        ..Default::default()
    };
    let behind = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: scene_format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() },
        },
    };
    let picture = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: out.Format,
        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 } },
    };
    let coverage = D3D12_SHADER_RESOURCE_VIEW_DESC { Format: SPREAD, ..behind };
    let spreads = D3D12_UNORDERED_ACCESS_VIEW_DESC { Format: SPREAD, ..picture };
    // A pass that reads coverage from `from` and writes it to `to`, or the picture.
    let run = |pipeline: &ID3D12PipelineState, from: Option<&ID3D12Resource>, to: Option<&ID3D12Resource>| {
        let slot = pass.next.fetch_add(1, Relaxed) % TABLES * VIEWS;
        let cpu = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + ((slot + at) * pass.step) as usize };
        // SAFETY: an open list with our heap and root signature set; slots of our
        // heap; views of live textures, or null ones the pass does not read.
        unsafe {
            host.device.CreateShaderResourceView(&target.depth, Some(&wires), cpu(0));
            host.device.CreateShaderResourceView(frame.depth, Some(&behind), cpu(1));
            host.device.CreateShaderResourceView(from, Some(&coverage), cpu(2));
            host.device.CreateUnorderedAccessView(output, None::<&ID3D12Resource>, Some(&picture), cpu(3));
            host.device.CreateUnorderedAccessView(to, None::<&ID3D12Resource>, Some(&spreads), cpu(4));
            crate::shows::wrote(cpu(0), Some(&target.depth), "as the wires' depth");
            crate::shows::wrote(cpu(1), Some(frame.depth), "as the scene's depth behind the wires");
            crate::shows::wrote(cpu(2), from, "as the wires' coverage read");
            crate::shows::wrote(cpu(3), Some(output), "as the picture the wires go over");
            crate::shows::wrote(cpu(4), to, "as the wires' coverage written");
            l.SetPipelineState(pipeline);
            l.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(slot * pass.step) });
            l.Dispatch(frame.upscale[0].div_ceil(8), frame.upscale[1].div_ceil(8), 1);
        }
    };
    crate::cardzones::own(list, "layer: wires over the upscaled picture");
    // The upscaler or the sharpening wrote the picture just before.
    let written = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                // SAFETY: a borrowed pointer; the barrier never releases it.
                pResource: unsafe { std::mem::transmute_copy(output) },
            }),
        },
    };
    // SAFETY: an open graphics list; slots of our heap; the picture and the scene's
    // depth live through the list in the states the upscaler had them in; our heap,
    // root signature and pipeline live for the process.
    unsafe {
        l.ResourceBarrier(&[written, transition(&target.depth, WRITE, READ)]);
        l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetComputeRoot32BitConstants(0, CONSTANTS, params.as_ptr().cast(), 0);
        if let Some((_, _, [first, second])) = &blur {
            list.keep(first);
            list.keep(second);
            l.ResourceBarrier(&[transition(first, READ, FILL)]);
            run(&pass.gather, None, Some(first));
            l.ResourceBarrier(&[transition(first, FILL, READ), transition(second, READ, FILL)]);
            run(&pass.across, Some(first), Some(second));
            l.ResourceBarrier(&[transition(second, FILL, READ)]);
            run(&pass.down, Some(second), None);
        } else {
            run(&pass.sharp, None, None);
        }
        l.ResourceBarrier(&[transition(&target.depth, READ, WRITE)]);
        l.ClearDepthStencilView(depth, D3D12_CLEAR_FLAG_DEPTH, 0.0, 0, None);
    }
    let unsteady = UNSTEADY.fetch_add(u64::from(unsteady), Relaxed) + u64::from(unsteady);
    let blurred = BLURRED.fetch_add(u64::from(blur.is_some()), Relaxed) + u64::from(blur.is_some());
    let frames = FRAMES.fetch_add(1, Relaxed) + 1;
    if frames == 1 || frames.is_multiple_of(600) {
        tracing::info!(
            frames,
            draws = DRAWS.load(Relaxed),
            unsteady,
            blurred,
            samples = target.samples,
            planes = ?frame.planes,
            "scene wires: drawn again at output resolution (LARP_MACOS_WIRES=smooth)"
        );
    }
    true
}

/// Says once why the wires stay as the title drew them.
fn refuse(why: &'static str) -> bool {
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| tracing::warn!(why, "scene wires: not drawn again (said once)"));
    false
}

/// The format a depth texture of `format` is read with.
fn readable(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    Some(match format {
        DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_FLOAT => DXGI_FORMAT_R32_FLOAT,
        DXGI_FORMAT_R32G8X24_TYPELESS | DXGI_FORMAT_D32_FLOAT_S8X24_UINT => DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
        _ => return None,
    })
}

fn make(device: &ID3D12Device, frame: &Upscale) -> Option<Target> {
    let samples = samples(device);
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(frame.upscale[0]),
        Height: frame.upscale[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R32_TYPELESS,
        SampleDesc: DXGI_SAMPLE_DESC { Count: samples, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
        ..Default::default()
    };
    let clear = D3D12_CLEAR_VALUE { Format: DEPTH, ..Default::default() };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture.
    let result = unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, WRITE, Some(&clear), &mut made) };
    if let Err(error) = result {
        tracing::warn!(%error, samples, "scene wires: the depth target was not made");
    }
    let depth = made?;
    crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &depth);
    Some(Target { depth, render: frame.render, output: frame.upscale, samples })
}

/// The textures the coverage is spread through, each resting in [`READ`].
fn spread(device: &ID3D12Device, [width, height]: [u32; 2]) -> Option<[ID3D12Resource; 2]> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(width),
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: SPREAD,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let make = || {
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a texture.
        unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, READ, None, &mut made) }
            .map_err(|error| tracing::warn!(%error, "scene wires: no texture for their blur"))
            .ok()?;
        let made = made?;
        crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
        Some(made)
    };
    Some([make()?, make()?])
}

struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    /// The wires over the picture as they are.
    sharp: ID3D12PipelineState,
    /// With depth of field: their coverage, spread across, then down over the picture.
    gather: ID3D12PipelineState,
    across: ID3D12PipelineState,
    down: ID3D12PipelineState,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| {
        Pass::new(device).map_err(|error| tracing::warn!(%error, "scene wires: no blend pass; they stay as drawn")).ok()
    })
    .as_ref()
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        use windows::core::s;
        let range = |kind, count, at| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: count,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: at,
        };
        // t0 to t2, then u0 and u1.
        let ranges = [range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 3, 0), range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 2, 3)];
        let params = [
            crate::host::root_param_constants(0, CONSTANTS),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            ..Default::default()
        };
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        // SAFETY: the descriptions point at live data; plain creation.
        unsafe {
            let mut blob = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let make = |entry| {
                let code = crate::host::compile(SOURCE, entry, s!("cs_5_1"))?;
                device.CreateComputePipelineState::<ID3D12PipelineState>(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                    ..Default::default()
                })
            };
            let [sharp, gather, across, down] =
                [make(s!("sharp"))?, make(s!("gather"))?, make(s!("across"))?, make(s!("down"))?];
            let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: TABLES * VIEWS,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            Ok(Pass {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                next: AtomicU32::new(0),
                root,
                sharp,
                gather,
                across,
                down,
            })
        }
    }
}

/// Reversed depth: nearer is larger, 0 is no wire. The scene's depth has the
/// jitter in it (`look`); the wires' has only what was not foreseen (`shift`).
/// The picture is linear and its exposure is not known here, so a wire scales what
/// is behind it, in steps even to the eye: its edge stays smooth before any sky.
///
/// A circle of confusion is spread as a Gaussian of half its radius, first across
/// and then down. Up to half a unit is sharp and from one on is all blur, as in the
/// title's composite.
const SOURCE: &str = r"
cbuffer Params : register(b0) {
    uint2 size; float gain; float full;
    float2 shift; float2 look;
    float2 to_render; uint2 render;
    float near_plane; float dark; uint samples; int reach;
    float4 ranges;
    float2 most; float strength; float focused;
    float pixels; uint ranged; float2 metres;
    float scale; float3 pad;
};
Texture2DMS<float> wires : register(t0);
Texture2D<float> scene : register(t1);
Texture2D<float4> coverage : register(t2);
RWTexture2D<float4> picture : register(u0);
RWTexture2D<float4> spread : register(u1);

float scene_at(uint2 id) {
    int2 base = int2(floor((float2(id) + look + 0.5) * to_render - 0.5));
    float hides = 0.0;
    for (uint i = 0; i < 4; i++) {
        int2 texel = clamp(base + int2(i & 1, i >> 1), int2(0, 0), int2(render) - 1);
        hides = max(hides, scene.Load(int3(texel, 0)));
    }
    return hides;
}

// How much of a pixel wires cover, and the depth of the nearest.
float2 wire_at(uint2 id) {
    int2 at = clamp(int2(id) + int2(round(shift)), int2(0, 0), int2(size) - 1);
    float covered = 0.0, nearest = 0.0;
    float z[8] = { 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0 };
    uint i;
    for (i = 0; i < samples; i++) {
        z[i] = wires.Load(at, i);
        nearest = max(nearest, z[i]);
    }
    if (nearest > 0.0) {
        float hides = scene_at(id);
        for (i = 0; i < samples; i++) {
            if (z[i] > 0.0 && z[i] * 1.01 >= hides) covered += 1.0;
        }
        covered = saturate(covered / float(samples) * gain);
        if (full > 0.0 && near_plane > 0.0) covered *= saturate(full * nearest / near_plane);
    }
    return float2(covered, nearest);
}

void darken(uint2 id, float covered) {
    float4 was = picture[id];
    picture[id] = float4(max(was.rgb, 0.0) * pow(lerp(1.0, dark, covered), 2.2), was.a);
}

float ease(float t) { return t * t * (3.0 - 2.0 * t); }

// The title's circle of confusion at a depth, in its units.
float blur_at(float depth) {
    float away = metres.x / (metres.y + 1.0 - depth);
    float blur = ranged != 0 ? 0.0 : pixels * clamp(strength * (1.0 - focused / away), -1.0, 1.0);
    if (ranged != 0 || most.x > 0.0 || most.y > 0.0) {
        if (away < ranges.y) blur = min(blur, most.x * (ease(saturate((away - ranges.x) / (ranges.y - ranges.x))) - 1.0));
        else if (away > ranges.z) blur = max(blur, most.y * ease(saturate((away - ranges.z) / (ranges.w - ranges.z))));
    }
    return min(abs(blur), 23.0);
}

float weight(int off, float blur) {
    float wide = max(blur * scale * 0.5, 0.4);
    float x = float(off) / wide;
    return lerp(off == 0 ? 1.0 : 0.0, exp(-0.5 * x * x) / (wide * 2.5066), saturate(2.0 * blur - 1.0));
}

float3 along(int2 id, int2 way) {
    float3 sum = float3(0.0, 0.0, 0.0);
    for (int i = -reach; i <= reach; i++) {
        int2 at = id + way * i;
        if (at.x >= 0 && at.y >= 0 && at.x < int(size.x) && at.y < int(size.y)) {
            float3 c = coverage.Load(int3(at, 0)).xyz;
            if (c.x > 0.0) sum += float3(c.x, c.x * c.y, c.x * c.z) * weight(i, c.y);
        }
    }
    return sum.x > 0.0 ? float3(sum.x, sum.y / sum.x, sum.z / sum.x) : float3(0.0, 0.0, 0.0);
}

[numthreads(8, 8, 1)]
void sharp(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    float covered = wire_at(id.xy).x;
    if (covered > 0.0) darken(id.xy, covered);
}

[numthreads(8, 8, 1)]
void gather(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    float2 wire = wire_at(id.xy);
    spread[id.xy] = wire.x > 0.0 ? float4(wire.x, blur_at(wire.y), wire.y, 0.0) : float4(0.0, 0.0, 0.0, 0.0);
}

[numthreads(8, 8, 1)]
void across(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    spread[id.xy] = float4(along(int2(id.xy), int2(1, 0)), 0.0);
}

[numthreads(8, 8, 1)]
void down(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    float3 c = along(int2(id.xy), int2(0, 1));
    if (c.x <= 0.0) return;
    // A blurred wire does not run over what is nearer than it.
    if (scene_at(id.xy) > c.z * 1.01) c.x *= 1.0 - saturate(2.0 * c.y - 1.0);
    if (c.x > 0.0) darken(id.xy, saturate(c.x));
}
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_jitter_is_known_once_the_sequence_has_repeated() {
        for period in [1usize, 8, 16, 32, 72] {
            let at = |k: usize| [((k % period) as f32 * 0.37).fract() - 0.5, ((k % period) as f32 * 0.61).fract() - 0.5];
            let known = period + period.max(8);
            let mut seen = Jitters(Vec::new());
            for k in 0..3 * period + 40 {
                match seen.next() {
                    Some(j) => assert_eq!(j, at(k), "period {period}, frame {k}"),
                    None => assert!(k < known, "period {period}, frame {k}"),
                }
                seen.push(at(k));
            }
            seen.push([0.123, 0.321]);
            assert!(period == 1 || seen.next().is_none(), "another sequence, period {period}");
        }
    }

    #[test]
    fn only_the_main_view_is_drawn_again() {
        let view = |x, y, w, h| D3D12_VIEWPORT { TopLeftX: x, TopLeftY: y, Width: w, Height: h, MinDepth: 0.0, MaxDepth: 1.0 };
        let of = |v| scale(&v, [1280, 720], [1920, 1080]);
        assert_eq!(of(view(0.0, 0.0, 1280.0, 720.0)), Some([1.5, 1.5]));
        assert_eq!(of(view(0.0, 0.0, 640.0, 360.0)), None);
        assert_eq!(of(view(640.0, 0.0, 1280.0, 720.0)), None);
    }

    #[test]
    fn tuning_keeps_its_defaults_where_nothing_sound_is_given() {
        let of = |t| { let t = parse_tune(t); (t.gain, t.full, t.dark) };
        assert_eq!(of(""), (1.0, 80.0, 0.25));
        assert_eq!(of("0.8,0"), (0.8, 0.0, 0.25));
        assert_eq!(of("x,-1,0.1"), (1.0, 80.0, 0.1));
    }

    #[test]
    fn the_blend_shader_compiles() {
        use windows::core::s;
        for (name, entry) in [("sharp", s!("sharp")), ("gather", s!("gather")), ("across", s!("across")), ("down", s!("down"))] {
            let code = crate::host::compile(SOURCE, entry, s!("cs_5_1")).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(code.starts_with(b"DXBC"), "{name}");
        }
    }

    /// A composite's camera and constants: 50 mm focused at 10 m.
    fn composite(ranged: u32, most: [f32; 2]) -> ([u8; 16], [u8; 256]) {
        let (mut camera, mut constants) = ([0; 16], [0; 256]);
        let put = |b: &mut [u8], o: usize, v: f32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        for (o, v) in [(4, 50.0), (8, 20.0), (12, 10_000.0)] {
            put(&mut camera, o, v);
        }
        let values = [(8, -0.05), (12, -1.000005), (80, 1.0), (84, 5.0), (88, 50.0), (92, 100.0), (144, most[0]), (148, most[1])];
        for (o, v) in values.into_iter().chain([(168, 0.03), (180, 1.0), (220, 1280.0)]) {
            put(&mut constants, o, v);
        }
        constants[232..236].copy_from_slice(&ranged.to_le_bytes());
        (camera, constants)
    }

    #[test]
    fn a_wire_blurs_with_its_distance_from_the_focus() {
        let (camera, constants) = composite(0, [0.0, 0.0]);
        let lens = Focus::read(&camera, &constants).unwrap();
        assert!((lens.metres(0.05 / 10.0) - 10.0).abs() < 0.05 && lens.metres(0.05 / 500.0) > 400.0);
        assert!(lens.blur(10.0).abs() < 1e-3);
        assert!(lens.blur(5.0) < 0.0 && lens.blur(20.0) > 0.0);
        assert!(lens.blur(100.0) > lens.blur(20.0));
        assert!(lens.widest() >= lens.blur(100.0) && lens.widest() <= MOST);

        let (camera, constants) = composite(1, [4.0, 8.0]);
        let ranged = Focus::read(&camera, &constants).unwrap();
        assert_eq!([0.5, 5.0, 20.0, 50.0, 75.0, 200.0].map(|m| ranged.blur(m)), [-4.0, 0.0, 0.0, 0.0, 4.0, 8.0]);
    }

    #[test]
    fn no_focus_is_taken_from_a_lens_or_constants_that_make_none() {
        let (mut camera, mut constants) = composite(0, [0.0, 0.0]);
        constants[8..12].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(Focus::read(&camera, &constants), None);
        let (_, constants) = composite(0, [0.0, 0.0]);
        camera[12..16].copy_from_slice(&50.0f32.to_le_bytes());
        assert_eq!(Focus::read(&camera, &constants), None);
        assert_eq!(Focus::read(&[0; 16], &[0; 256]), None);
    }
}
