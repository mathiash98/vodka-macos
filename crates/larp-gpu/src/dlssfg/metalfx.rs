//! MetalFX interpolation via D3DMetal's NGX bridge. Adapted from the
//! direct NGX path in larp-macos c97f36cc (GPL-3.0-or-later).
//! The parent owns the command lists, input lifetime, HUD and pacing.
use super::{Inputs, Pictures, View, single};
use crate::dlss::{Map, Params, succeeded};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    D3D12_RESOURCE_STATE_UNORDERED_ACCESS, ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC};
use windows::core::Interface;

const NGX_FEATURE_FRAME_GENERATION: i32 = 11;

/// Tests only: evaluate without `DLSSG.OutputReal`, as before the fix, to
/// reproduce D3DMetal's refusal. Tests pass it otherwise.
#[cfg(test)]
pub(super) static OMIT_REAL: AtomicBool = AtomicBool::new(false);

/// Whether evaluations name `DLSSG.OutputReal`. D3DMetal 4.0b3 refuses every
/// evaluation without it (0xbad00000) and VODKA then falls back to MVFG.
/// With it, MetalFX generated a frame for each real frame in the title
/// (Series S, 1120x624 to 1080p, Metal 3, hardware RT) for over six
/// minutes, but one earlier run lost the GPU after about 100 s. Opt in with
/// `LARP_METALFX_FG_OUTPUT_REAL=1` until longer runs settle that.
fn output_real() -> bool {
    #[cfg(test)]
    return !OMIT_REAL.load(Relaxed);
    #[cfg(not(test))]
    {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var("LARP_METALFX_FG_OUTPUT_REAL").as_deref() == Ok("1"))
    }
}

/// NGX's feature and the map it is evaluated with.
pub(super) struct NgxFeature {
    pub(super) cleanup: std::sync::Mutex<crate::fgfix::State>,
    handle: usize,
    params: usize,
    /// `DLSSG.OutputReal`. D3DMetal's bridge (4.0b3,
    /// `ngx::FrameGenerator::Evaluate`) needs a Metal texture behind each of
    /// Backbuffer, MVecs, Depth, OutputInterpolated and OutputReal, and
    /// answers 0xbad00000 before it encodes anything when one is missing.
    /// The bridge writes the real picture here. The presenter still shows
    /// its own kept copy, so this texture only has to exist. It stays in
    /// the unordered-access state for its whole life and is dropped after
    /// the feature is released.
    real: ID3D12Resource,
}

impl Drop for NgxFeature {
    fn drop(&mut self) {
        let Some(ngx) = crate::dlss::ngx() else {
            return;
        };
        let _held = crate::dlss::lock();
        // SAFETY: a handle and a map from the core; every list of ours that
        // evaluated the feature has run ([`Presenting::retire`], or waited
        // for when frame generation goes off: [`switch`]).
        unsafe {
            let result = (ngx.release)(self.handle as *mut c_void);
            if !succeeded(result) {
                tracing::warn!(
                    result = format_args!("{result:#x}"),
                    "MetalFX frame generation: the feature could not be released"
                );
            }
            (ngx.destroy)(self.params as *mut Params);
        }
    }
}

/// Makes NGX's feature on `list` for pictures of `picture` and inputs of
/// `render`.
pub(super) fn make_ngx(
    list: &ID3D12GraphicsCommandList,
    picture: (u32, u32, i32),
    render: [u32; 2],
) -> Option<NgxFeature> {
    let ngx = crate::dlss::ngx()?;
    let Some(real) = super::texture(
        &D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(picture.0),
            Height: picture.1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT(picture.2),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        },
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
    ) else {
        tracing::error!(
            picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
            "MetalFX frame generation: no texture for the real picture (DLSSG.OutputReal)"
        );
        return None;
    };
    let _held = crate::dlss::lock();
    let mut params = std::ptr::null_mut();
    // SAFETY: the export; it writes the map's pointer.
    let result = unsafe { (ngx.allocate)(&mut params) };
    if !succeeded(result) || params.is_null() {
        tracing::error!(
            result = format_args!("{result:#x}"),
            "MetalFX frame generation: no parameter map"
        );
        return None;
    }
    let map = Map {
        params,
        layout: ngx.layout,
    };
    map.set_u32(c"CreationNodeMask", 1);
    map.set_u32(c"VisibilityNodeMask", 1);
    map.set_u32(c"Width", picture.0);
    map.set_u32(c"Height", picture.1);
    map.set_u32(c"DLSSG.BackbufferFormat", picture.2 as u32);
    map.set_u32(c"DLSSG.InternalWidth", render[0]);
    map.set_u32(c"DLSSG.InternalHeight", render[1]);
    map.set_u32(c"DLSSG.DynamicResolution", 0);
    let mut handle = std::ptr::null_mut();
    // SAFETY: an open list of ours, a map of the core's and its out pointer.
    let result = unsafe {
        (ngx.create)(
            list.as_raw(),
            NGX_FEATURE_FRAME_GENERATION,
            params,
            &mut handle,
        )
    };
    if !succeeded(result) || handle.is_null() {
        // SAFETY: a map from `allocate`.
        unsafe { (ngx.destroy)(params) };
        tracing::error!(
            result = format_args!("{result:#x}"),
            picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
            render = format_args!("{}x{}", render[0], render[1]),
            "MetalFX frame generation: the feature could not be made; the title's frames are presented as they are"
        );
        return None;
    }
    tracing::info!(
        ?picture,
        ?render,
        output_real = output_real(),
        "MetalFX 2x interpolator created (output_real: DLSSG.OutputReal named, LARP_METALFX_FG_OUTPUT_REAL=1)"
    );
    Some(NgxFeature {
        cleanup: Default::default(),
        handle: handle as usize,
        params: params as usize,
        real,
    })
}

/// Width, height and format of a texture, for the log.
fn shape(texture: &ID3D12Resource) -> String {
    // SAFETY: a live resource.
    let desc = unsafe { texture.GetDesc() };
    format!("{}x{} format {}", desc.Width, desc.Height, desc.Format.0)
}

/// What an evaluation is given, for the log: each texture's size and
/// format, the state it is in when the list reaches the evaluation, and
/// the parts and flags the map names.
fn evaluation_inputs(
    feature: &NgxFeature,
    pictures: &Pictures,
    inputs: &Inputs,
    vectors: &ID3D12Resource,
    hdr: bool,
    reset: bool,
    history: bool,
    real: bool,
) -> String {
    format!(
        "Backbuffer {} (non-pixel-shader read); MVecs {} (non-pixel-shader read{}), used {}x{} scale {} {}; \
         Depth {} (non-pixel-shader read), used {}x{}; OutputInterpolated {} (unordered access); \
         OutputReal {}; created for {}x{} format {} from {}x{}; HDR {hdr}; reset {reset}; \
         earlier camera {history}; depth inverted {}; vectors jittered {}, at output {}; jitter {} {}",
        shape(&pictures.kept),
        shape(vectors),
        if std::ptr::eq(vectors, &inputs.copies.vectors) { "" } else { ", repaired" },
        inputs.vectors_size[0],
        inputs.vectors_size[1],
        inputs.vectors_scale[0],
        inputs.vectors_scale[1],
        shape(&inputs.copies.depth),
        inputs.render[0],
        inputs.render[1],
        shape(&pictures.generated[0]),
        if real {
            format!("{} (unordered access)", shape(&feature.real))
        } else {
            "none: D3DMetal 4.0b3 refuses evaluations without it (LARP_METALFX_FG_OUTPUT_REAL=1 names it)".to_owned()
        },
        pictures.made_for.0,
        pictures.made_for.1,
        pictures.made_for.2,
        inputs.render[0],
        inputs.render[1],
        inputs.depth_inverted,
        inputs.vectors_jittered,
        inputs.vectors_at_output,
        inputs.jitter[0],
        inputs.jitter[1],
    )
}

pub(super) fn interpolate(
    frame: &mut crate::fgfix::Frame,
    list: &ID3D12GraphicsCommandList,
    feature: &NgxFeature,
    pictures: &Pictures,
    inputs: &Inputs,
    view: &View,
    previous: Option<View>,
    reset: bool,
) -> Result<(), String> {
    let ngx = crate::dlss::ngx().ok_or("MetalFX lost its NGX core")?;
    let earlier = previous.filter(|_| !reset).unwrap_or(*view);
    let clip_to_earlier = single(&view.clip_to_clip_of(&earlier));
    let earlier_to_clip = single(&earlier.clip_to_clip_of(view));
    let map = Map {
        params: feature.params as *mut Params,
        layout: ngx.layout,
    };
    let to_clip = single(&view.to_clip);
    let from_clip = single(&view.from_clip);
    let identity = single(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);
    let [right, up, forward, at] = view.axes();
    let (width, height) = (
        inputs.render[0].max(1) as f32,
        inputs.render[1].max(1) as f32,
    );
    let scale = |v: f32| if v == 0.0 { 1.0 } else { v };
    // Motion the title marks as invalid, repaired from the nearest-depth valid neighbour (crate::fgfix).
    let repaired = crate::fgfix::repair(
        &feature.cleanup,
        frame,
        list,
        &inputs.copies.vectors,
        &inputs.copies.depth,
        inputs.vectors_size,
        inputs.render,
        inputs.vectors_scale,
        inputs.depth_inverted,
    );
    let vectors = repaired.as_ref().unwrap_or(&inputs.copies.vectors);
    let _held = crate::dlss::lock();
    map.set_resource(c"DLSSG.Backbuffer", pictures.kept.as_raw());
    map.set_resource(c"DLSSG.MVecs", vectors.as_raw());
    map.set_resource(c"DLSSG.Depth", inputs.copies.depth.as_raw());
    map.set_resource(c"DLSSG.HUDLess", std::ptr::null_mut());
    map.set_resource(c"DLSSG.UI", std::ptr::null_mut());
    map.set_resource(c"DLSSG.UIAlpha", std::ptr::null_mut());
    map.set_resource(c"DLSSG.BidirectionalDistortionField", std::ptr::null_mut());
    map.set_resource(c"DLSSG.OutputInterpolated", pictures.generated[0].as_raw());
    let real = output_real();
    map.set_resource(c"DLSSG.OutputReal", if real { feature.real.as_raw() } else { std::ptr::null_mut() });
    map.set_resource(c"DLSSG.OutputDisableInterpolation", std::ptr::null_mut());
    map.set_u32(c"DLSSG.MultiFrameCount", 1);
    map.set_u32(c"DLSSG.MultiFrameIndex", 1);
    map.set_pointer(c"DLSSG.CameraViewToClip", to_clip.as_ptr().cast());
    map.set_pointer(c"DLSSG.ClipToCameraView", from_clip.as_ptr().cast());
    map.set_pointer(c"DLSSG.ClipToLensClip", identity.as_ptr().cast());
    map.set_pointer(c"DLSSG.ClipToPrevClip", clip_to_earlier.as_ptr().cast());
    map.set_pointer(c"DLSSG.PrevClipToClip", earlier_to_clip.as_ptr().cast());
    // The upscaler's jitter is in render pixels; in clip space as the title
    // gives it to its shaders: twice it, with y down, over the size.
    map.set_f32(c"DLSSG.JitterOffsetX", 2.0 * inputs.jitter[0] / width);
    map.set_f32(c"DLSSG.JitterOffsetY", -2.0 * inputs.jitter[1] / height);
    map.set_f32(c"DLSSG.MvecScaleX", scale(inputs.vectors_scale[0]));
    map.set_f32(c"DLSSG.MvecScaleY", scale(inputs.vectors_scale[1]));
    map.set_f32(c"DLSSG.CameraPinholeOffsetX", 0.0);
    map.set_f32(c"DLSSG.CameraPinholeOffsetY", 0.0);
    for (names, v) in [
        (
            [
                c"DLSSG.CameraPosX",
                c"DLSSG.CameraPosY",
                c"DLSSG.CameraPosZ",
            ],
            at,
        ),
        (
            [c"DLSSG.CameraUpX", c"DLSSG.CameraUpY", c"DLSSG.CameraUpZ"],
            up,
        ),
        (
            [
                c"DLSSG.CameraRightX",
                c"DLSSG.CameraRightY",
                c"DLSSG.CameraRightZ",
            ],
            right,
        ),
        (
            [
                c"DLSSG.CameraFwdX",
                c"DLSSG.CameraFwdY",
                c"DLSSG.CameraFwdZ",
            ],
            forward,
        ),
    ] {
        for (name, value) in names.into_iter().zip(v) {
            map.set_f32(name, value);
        }
    }
    map.set_f32(c"DLSSG.CameraNear", view.near);
    map.set_f32(c"DLSSG.CameraFar", view.far);
    map.set_f32(c"DLSSG.CameraFOV", view.fov);
    map.set_f32(c"DLSSG.CameraAspectRatio", view.aspect);
    let hdr = pictures.made_for.2 == DXGI_FORMAT_R16G16B16A16_FLOAT.0;
    map.set_u32(c"DLSSG.ColorBuffersHDR", u32::from(hdr));
    map.set_u32(c"DLSSG.DepthInverted", u32::from(inputs.depth_inverted));
    map.set_u32(c"DLSSG.CameraMotionIncluded", 1);
    map.set_u32(c"DLSSG.Reset", u32::from(reset));
    map.set_u32(c"DLSSG.NotRenderingGameFrames", 0);
    map.set_u32(c"DLSSG.OrthoProjection", 0);
    map.set_u32(c"DLSSG.MvecDilated", 0);
    map.set_u32(c"DLSSG.MvecJittered", u32::from(inputs.vectors_jittered));
    map.set_u32(c"DLSSG.MenuDetectionEnabled", 0);
    // The title's textures may be larger than the part a frame uses.
    for (base, size, used) in [
        (
            [c"DLSSG.MVecsSubrectBaseX", c"DLSSG.MVecsSubrectBaseY"],
            [c"DLSSG.MVecsSubrectWidth", c"DLSSG.MVecsSubrectHeight"],
            inputs.vectors_size,
        ),
        (
            [c"DLSSG.DepthSubrectBaseX", c"DLSSG.DepthSubrectBaseY"],
            [c"DLSSG.DepthSubrectWidth", c"DLSSG.DepthSubrectHeight"],
            inputs.render,
        ),
    ] {
        map.set_u32(base[0], 0);
        map.set_u32(base[1], 0);
        map.set_u32(size[0], used[0]);
        map.set_u32(size[1], used[1]);
    }
    // SAFETY: an open list of ours, a live feature and its map; the
    // matrices the map points to live until the call returns.
    let result = unsafe {
        (ngx.evaluate)(
            list.as_raw(),
            feature.handle as *const c_void,
            map.params,
            std::ptr::null(),
        )
    };
    static FIRST: AtomicBool = AtomicBool::new(true);
    if succeeded(result) {
        if FIRST.swap(false, Relaxed) {
            tracing::info!(
                result = format_args!("{result:#x}"),
                inputs = %evaluation_inputs(feature, pictures, inputs, vectors, hdr, reset, previous.is_some(), real),
                "MetalFX frame generation: first evaluation accepted"
            );
        }
        Ok(())
    } else {
        FIRST.store(false, Relaxed);
        Err(format!(
            "MetalFX evaluation failed ({result:#x}); {}",
            evaluation_inputs(feature, pictures, inputs, vectors, hdr, reset, previous.is_some(), real)
        ))
    }
}
