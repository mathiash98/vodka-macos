//! WinMac's "settle" frame generation for macOS (sahib453/WinMac a125de0, GPL-3.0-or-later), an optional 2x generator
//! beside MetalFX and [`crate::mvfg`]. `LARP_MACOS_SETTLE=1` turns it on.
//!
//! `settle.hlsl` says what each pass does. In short: an optical flow between the two real pictures, the title's motion
//! carried to half time, then one pass that checks each pixel's motion against both pictures and blends in whatever
//! fits better. It aims at what motion vectors alone get wrong: shadows under a moving car, poles and wires.
//!
//! It takes the same inputs as MVFG and shares its history in the presenter. Its thresholds are for display-encoded
//! 8-bit pictures, so other formats and sizes go to MVFG ([`supports`]).
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::mvfg::{Frame, make_resource, read_format, texture_srv, write_format};

const SOURCE: &str = include_str!("settle.hlsl");

/// Descriptors in one generation's table: t0-t4, then u0 (the output) and u1-u5 (our buffers).
const SRVS: u32 = 5;
const BUFFERS: usize = 5;
const TABLE: u32 = SRVS + 1 + BUFFERS as u32;
/// Tables in our heap, used as a ring: each lasts until its list has run.
const TABLES: u32 = 32;

/// The passes, by the shader's PASS number.
const CLEAR: usize = 0;
const LUMA: usize = 1;
const DOWN: usize = 2;
const SEARCH_TOP: usize = 3;
const SEARCH: usize = 4;
const SEARCH_FINE: usize = 5;
const MEDIAN: usize = 6;
const WIDEN: usize = 7;
const HALF_TIME: usize = 8;
const HISTOGRAM: usize = 9;
const DIFFER: usize = 10;
const VERDICT: usize = 11;
const MOTION: usize = 12;
const CAMERA: usize = 13;
const PROJECT: usize = 14;
const RESOLVE: usize = 15;
const PASSES: usize = 16;

/// The luma pyramid's levels, the finest at half the picture's size.
const LEVELS: usize = 6;
const LUMA_DIVISOR: u32 = 2;
/// The words of `misc` before the flow at half time (`FIELD_AT` in the shader).
const FIELD_AT: u32 = 4640;
/// Parts and shifts the scene check compares.
const PARTS: u32 = 27;

const F_DEPTH_INVERTED: u32 = 1;
const F_HISTORY: u32 = 2;

/// `Constants` in the shader.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Constants {
    rsz: [u32; 2],
    osz: [u32; 2],
    vscale: [f32; 2],
    vscale_a: [f32; 2],
    focal: f32,
    aspect: f32,
    flags: u32,
    flow_set: u32,
    lsz: [u32; 2],
    luma_at: u32,
    flow_at: u32,
    other_size: [u32; 2],
    other_at: u32,
    pad: u32,
}
const CONSTANTS: u32 = 20;
const _: () = assert!(size_of::<Constants>() == CONSTANTS as usize * 4);

/// Whether settle was asked for. Read once: the presenter picks its generator before the first pair.
pub(crate) fn asked() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| std::env::var("LARP_MACOS_SETTLE").as_deref() == Ok("1"))
}

/// What the rules were made for: 8-bit pictures of 1280x720 to 3840x2160, drawn from 43 % of that on a side or more, in
/// nearly its shape. A key keeps 22 bits for the render pixel.
pub(crate) fn supports(size: [u32; 2], format: DXGI_FORMAT, render: [u32; 2]) -> bool {
    let [w, h] = render.map(u64::from);
    let [ow, oh] = size.map(u64::from);
    read_format(format) == DXGI_FORMAT_R8G8B8A8_UNORM
        && w > 0 && h > 0 && w * h <= 1 << 22
        && (1280..=3840).contains(&ow) && (720..=2160).contains(&oh)
        && w <= ow && h <= oh
        && w * 100 >= ow * 43 && h * 100 >= oh * 43
        && (w * oh * 100).abs_diff(h * ow * 100) < h * ow * 3
}

/// One level of the pyramid: its luma pixels and flow blocks, and where they start.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Level {
    size: [u32; 2],
    luma_at: u32,
    flow_at: u32,
}

impl Level {
    fn blocks(&self) -> [u32; 2] {
        self.size.map(|n| n.div_ceil(8))
    }
}

fn area([w, h]: [u32; 2]) -> u32 {
    w * h
}

/// The levels, finest first, and the luma pixels and flow blocks of all of them.
fn levels(size: [u32; 2]) -> ([Level; LEVELS], u32, u32) {
    let (mut luma_at, mut flow_at) = (0, 0);
    let made = std::array::from_fn(|k| {
        let level = Level { size: size.map(|n| (n / LUMA_DIVISOR >> k).max(1)), luma_at, flow_at };
        luma_at += area(level.size);
        flow_at += area(level.blocks());
        level
    });
    (made, luma_at, flow_at)
}

/// The root signature, the pipelines and the heap, made once for the run.
struct Shared {
    root: ID3D12RootSignature,
    pipelines: Vec<ID3D12PipelineState>,
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Shared {}
// SAFETY: as above.
unsafe impl Sync for Shared {}

fn shared(device: &ID3D12Device) -> Result<&'static Shared, String> {
    static SHARED: OnceLock<Result<Shared, String>> = OnceLock::new();
    SHARED.get_or_init(|| Shared::new(device)).as_ref().map_err(Clone::clone)
}

/// Compile during loading. If the thread cannot start, [`Context::make`] does it.
pub(crate) fn prewarm(device: &ID3D12Device) {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        let device = device.clone();
        let _ = std::thread::Builder::new().name("larp-settle-warm".into()).spawn(move || {
            if let Err(why) = shared(&device) {
                tracing::warn!(%why, "settle frame generation: preload failed");
            }
        });
    });
}

impl Shared {
    fn new(device: &ID3D12Device) -> Result<Shared, String> {
        let started = std::time::Instant::now();
        let root = crate::mvfg::root_signature(device, CONSTANTS, SRVS, TABLE - SRVS)?;
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        // SAFETY: plain heap creation.
        let views: ID3D12DescriptorHeap = unsafe {
            device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: TABLE * TABLES,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
        }
        .map_err(|e| format!("its heap ({e})"))?;
        let pipelines = (0..PASSES)
            .map(|pass| crate::mvfg::compute_pipeline(device, &root, SOURCE, pass))
            .collect::<Result<Vec<_>, _>>()?;
        tracing::info!(ms = started.elapsed().as_millis() as u64, "settle frame generation: {PASSES} programs compiled");
        // SAFETY: plain queries of a live heap and device.
        unsafe {
            Ok(Shared {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                root,
                pipelines,
                next: AtomicU32::new(0),
            })
        }
    }
}

/// A frame generation context: for pictures of one size and format, and inputs of one render size at most.
pub(crate) struct Context {
    size: [u32; 2],
    format: DXGI_FORMAT,
    render: [u32; 2],
    levels: [Level; LEVELS],
    flow_set: u32,
    /// Keys, motion, luma, flow and misc (u1-u5), each with its count of 32-bit words.
    buffers: [(ID3D12Resource, u32); BUFFERS],
    /// The card memory it took, in bytes.
    pub(crate) memory: u64,
}

// SAFETY: D3D12 objects are free-threaded; the presenter serializes use of the scratch buffers.
unsafe impl Send for Context {}
// SAFETY: as above.
unsafe impl Sync for Context {}

impl Context {
    pub(crate) fn make(size: [u32; 2], format: DXGI_FORMAT, render: [u32; 2]) -> Result<Context, String> {
        if !supports(size, format, render) {
            return Err(format!("no rules for {}x{} format {} from {}x{}", size[0], size[1], format.0, render[0], render[1]));
        }
        let host = crate::host::host().ok_or("no host device")?;
        shared(&host.device)?;
        let (levels, luma, flow_set) = levels(size);
        let buffer = |words: u32, what: &str| {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: u64::from(words) * 4,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_UNKNOWN,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                ..Default::default()
            };
            make_resource(&desc, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, what).map(|made| (made, words))
        };
        let buffers = [
            buffer(area(render), "the scatter keys")?,
            buffer(area(render), "the repaired motion")?,
            buffer(luma, "the luma pyramid")?,
            buffer(flow_set * 2, "the optical flow")?,
            buffer(FIELD_AT + 2 * area(levels[0].blocks()), "the flow at half time")?,
        ];
        let memory = buffers.iter().map(|(_, words)| u64::from(*words) * 4).sum();
        Ok(Context { size, format, render, levels, flow_set, buffers, memory })
    }

    /// Records the frame half way between the one before and `f`'s picture on `list`. `fov`: the vertical field of view
    /// in radians. Err: what failed; nothing was recorded.
    pub(crate) fn generate(&self, list: &ID3D12GraphicsCommandList, f: &Frame, fov: f32) -> Result<(), String> {
        let host = crate::host::host().ok_or("no host device")?;
        let device = &host.device;
        let shared = shared(device)?;
        let [output] = f.outputs else {
            return Err(format!("{} frames asked for, settle makes one", f.outputs.len()));
        };
        if f.size != self.size || f.format != self.format || f.render[0] > self.render[0] || f.render[1] > self.render[1]
            || !supports(f.size, f.format, f.render)
        {
            return Err(format!(
                "the frame ({}x{} format {}, render {}x{}) does not fit the context",
                f.size[0], f.size[1], f.format.0, f.render[0], f.render[1]
            ));
        }
        if !(fov > 0.08 && fov < 2.62) {
            return Err(format!("a field of view of {fov} radians"));
        }
        let mut flags = 0;
        if f.depth_inverted {
            flags |= F_DEPTH_INVERTED;
        }
        if f.previous.render == f.render && f.previous.vectors_scale == f.vectors_scale {
            flags |= F_HISTORY;
        }
        let [w, h] = f.render.map(|n| n as f32);
        let base = Constants {
            rsz: f.render,
            osz: f.size,
            vscale: f.vectors_scale,
            vscale_a: f.previous.vectors_scale,
            focal: 0.5 * h / (0.5 * fov).tan(),
            aspect: f.size[0] as f32 * h / (f.size[1] as f32 * w),
            flags,
            flow_set: self.flow_set,
            ..Default::default()
        };
        // A level, and the one it is made from.
        let at = |k: usize, other: Option<([u32; 2], u32)>| {
            let level = &self.levels[k];
            let (other_size, other_at) = other.unwrap_or(([1, 1], 0));
            Constants { lsz: level.size, luma_at: level.luma_at, flow_at: level.flow_at, other_size, other_at, ..base }
        };

        let slot = shared.next.fetch_add(1, Relaxed) % TABLES * TABLE;
        let cpu = |i: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: shared.cpu + ((slot + i) * shared.step) as usize };
        // SAFETY: live resources.
        let format_of = |r: &ID3D12Resource| unsafe { r.GetDesc() }.Format;
        for (i, (resource, format)) in [
            (f.previous.picture, f.format),
            (f.picture, f.format),
            (f.depth, format_of(f.depth)),
            (f.vectors, format_of(f.vectors)),
            (f.previous.vectors, format_of(f.previous.vectors)),
        ].into_iter().enumerate() {
            texture_srv(device, resource, format, cpu(i as u32));
        }
        // SAFETY: live resources and slots of our heap.
        unsafe {
            device.CreateUnorderedAccessView(output, None::<&ID3D12Resource>, Some(&D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: write_format(f.format),
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 } },
            }), cpu(SRVS));
            for (i, (buffer, words)) in self.buffers.iter().enumerate() {
                device.CreateUnorderedAccessView(buffer, None::<&ID3D12Resource>, Some(&D3D12_UNORDERED_ACCESS_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_UINT,
                    ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Buffer: D3D12_BUFFER_UAV { FirstElement: 0, NumElements: *words, ..Default::default() },
                    },
                }), cpu(SRVS + 1 + i as u32));
            }
        }

        let all_uav = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER { pResource: std::mem::ManuallyDrop::new(None) }),
            },
        };
        // SAFETY: an open list; our heap, root signature and pipelines, live for the run; the table written above;
        // resources that live at least as long as the list (the context's, kept by the caller until its lists have
        // run; the caller's inputs and pictures, likewise).
        unsafe {
            let run = |pass: usize, c: &Constants, [x, y]: [u32; 2]| {
                list.SetPipelineState(&shared.pipelines[pass]);
                list.SetComputeRoot32BitConstants(0, CONSTANTS, (c as *const Constants).cast(), 0);
                list.Dispatch(x, y, 1);
            };
            // Passes between two barriers touch different buffers, or different parts of one.
            let settle = || list.ResourceBarrier(std::slice::from_ref(&all_uav));
            let groups = |size: [u32; 2]| size.map(|n| n.div_ceil(8));
            list.SetDescriptorHeaps(&[Some(shared.views.clone())]);
            list.SetComputeRootSignature(&shared.root);
            list.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: shared.gpu + u64::from(slot * shared.step) });

            let finest = at(0, None);
            run(CLEAR, &finest, [self.buffers[4].1.div_ceil(64), 1]);
            run(LUMA, &finest, groups(self.levels[0].size));
            run(MOTION, &finest, groups(f.render));
            settle();
            run(CAMERA, &finest, [1, 1]);
            for k in 1..LEVELS {
                let finer = &self.levels[k - 1];
                run(DOWN, &at(k, Some((finer.size, finer.luma_at))), groups(self.levels[k].size));
                settle();
            }
            run(HISTOGRAM, &at(1, None), groups(self.levels[1].size));
            run(PROJECT, &finest, groups(f.render));
            for k in (0..LEVELS).rev() {
                let blocks = self.levels[k].blocks();
                let search = if k == LEVELS - 1 { SEARCH_TOP } else if k > 0 { SEARCH } else { SEARCH_FINE };
                run(search, &at(k, None), blocks);
                settle();
                run(MEDIAN, &at(k, None), groups(blocks));
                settle();
                if k > 0 {
                    let finer = self.levels[k - 1].blocks();
                    run(WIDEN, &at(k - 1, Some((blocks, self.levels[k].flow_at))), groups(finer));
                    settle();
                }
            }
            run(HALF_TIME, &finest, groups(self.levels[0].blocks()));
            run(DIFFER, &finest, [PARTS, 1]);
            settle();
            run(VERDICT, &finest, [1, 1]);
            settle();
            run(RESOLVE, &finest, groups(f.size));
            settle();
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "settle_test.rs"]
mod tests;
