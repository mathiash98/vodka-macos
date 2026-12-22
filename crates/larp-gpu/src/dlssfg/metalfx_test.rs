//! MetalFX frame interpolation through D3DMetal's NGX bridge, outside the
//! title: the feature as the presenter makes it, evaluated on two frames
//! of the Series S preset's sizes (1120x624 depth and motion, a 1920x1080
//! RGBA8 picture), with the generated picture read back.
use super::*;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_FENCE_FLAG_NONE, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
    D3D12_RESOURCE_STATE_RENDER_TARGET, ID3D12Fence, ID3D12GraphicsCommandList,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16_FLOAT, DXGI_FORMAT_R32_FLOAT};

const PICTURE: [u32; 2] = [1920, 1080];
const RENDER: [u32; 2] = [1120, 624];

fn desc(size: [u32; 2], format: DXGI_FORMAT, uav: bool) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: if uav {
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS
        } else {
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET
        },
        ..Default::default()
    }
}

fn identity() -> [[f64; 4]; 4] {
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]
}

/// Clears `texture` through a render target view and returns it to `rest`.
unsafe fn clear(host: &Host, list: &ID3D12GraphicsCommandList, texture: &ID3D12Resource, rest: D3D12_RESOURCE_STATES, color: [f32; 4]) {
    let rt = D3D12_RESOURCE_STATE_RENDER_TARGET;
    unsafe {
        list.ResourceBarrier(&[transition(texture, rest, rt)]);
        list.ClearRenderTargetView(host.rtv(1, Some(texture), None), &color, None);
        list.ResourceBarrier(&[transition(texture, rt, rest)]);
    }
}

/// Two evaluations as the presenter records them: the first a reset, the
/// second with the first's camera. Gives each result and the centre texel
/// of the generated picture after the second.
fn two_frames(omit_real: bool) -> (Vec<Result<(), String>>, [u8; 4]) {
    let (results, texel, _) = frames(2, omit_real, true);
    (results, texel)
}

/// `count` frames, evaluated or not, each run and waited for alone. Also
/// gives each frame's time from submission to its fence.
fn frames(count: usize, omit_real: bool, evaluate: bool) -> (Vec<Result<(), String>>, [u8; 4], Vec<Duration>) {
    crate::host::require_gameplay_device().expect("a D3D12 device");
    let host = crate::host::host().expect("D3D12");
    let device = &host.device;
    if crate::dlss::ngx().is_none() {
        crate::dlss::prepare().expect("D3DMetal's NGX core");
    }
    assert!(crate::dlss::ngx().unwrap().metalfx_fg, "D3DMetal reports no MetalFX frame generation");
    let rgba = DXGI_FORMAT_R8G8B8A8_UNORM;
    let picture = desc(PICTURE, rgba, true);
    let pictures = Pictures {
        composite: None,
        guard_requested: false,
        sampled_hud: None,
        kept: texture(&picture, PICTURE_REST).unwrap(),
        alternate: None,
        generated: vec![texture(&picture, PICTURE_REST).unwrap()],
        over: Vec::new(),
        made_for: (PICTURE[0], PICTURE[1], rgba.0),
        over_for: Vec::new(),
    };
    let made_for = [desc(RENDER, DXGI_FORMAT_R32_FLOAT, false), desc(RENDER, DXGI_FORMAT_R16G16_FLOAT, false)];
    let copies = Arc::new(InputCopies {
        depth: texture(&made_for[0], INPUT_REST).unwrap(),
        vectors: texture(&made_for[1], INPUT_REST).unwrap(),
        made_for,
    });
    let inputs = Inputs {
        copies,
        render: RENDER,
        vectors_size: RENDER,
        vectors_scale: [1.0, 1.0],
        jitter: [0.0, 0.0],
        reset: false,
        planes: [0.1, 1000.0],
        fov: 1.0,
        depth_inverted: true,
        vectors_jittered: false,
        vectors_at_output: false,
        camera: None,
        consumed: Default::default(),
        serial: 0,
        nr_epoch: 0,
    };
    let view = View {
        to_world: identity(),
        from_world: identity(),
        to_clip: identity(),
        from_clip: identity(),
        near: 0.1,
        far: 1000.0,
        fov: 1.0,
        aspect: PICTURE[0] as f32 / PICTURE[1] as f32,
    };
    let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
    let mut feature = None;
    let mut results = Vec::new();
    let mut sample = None;
    let mut times = Vec::new();
    // Red, then blue, with no motion. The generated picture starts green.
    for frame in 0..count {
        let color = if frame % 2 == 0 { [1.0, 0.0, 0.0, 1.0] } else { [0.0, 0.0, 1.0, 1.0] };
        // SAFETY: one list per frame, run and waited for before the next;
        // every texture and the feature live past the wait.
        unsafe {
            let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).unwrap();
            if feature.is_none() {
                feature = Some(metalfx::make_ngx_with_output(&list, pictures.made_for, RENDER, !omit_real).expect("the interpolator"));
            }
            clear(host, &list, &pictures.kept, PICTURE_REST, color);
            clear(host, &list, &pictures.generated[0], PICTURE_REST, [0.0, 1.0, 0.0, 1.0]);
            clear(host, &list, &inputs.copies.depth, INPUT_REST, [0.5, 0.0, 0.0, 0.0]);
            clear(host, &list, &inputs.copies.vectors, INPUT_REST, [0.0; 4]);
            let read = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
            let uav = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
            list.ResourceBarrier(&[transition(&pictures.kept, PICTURE_REST, read)]);
            list.ResourceBarrier(&[transition(&pictures.generated[0], PICTURE_REST, uav)]);
            let mut cleanup = crate::fgfix::Frame::default();
            let previous = (frame > 0).then_some(view);
            if evaluate {
                results.push(metalfx::interpolate(
                    &mut cleanup, &list, feature.as_ref().unwrap(), &pictures, &pictures.kept, &inputs, &view, previous, frame == 0,
                ));
            }
            list.ResourceBarrier(&[transition(&pictures.generated[0], uav, PICTURE_REST)]);
            list.ResourceBarrier(&[transition(&pictures.kept, read, PICTURE_REST)]);
            if frame == count - 1 {
                sample = crate::capture::read_back(device, &list, &pictures.generated[0]);
            }
            list.Close().unwrap();
            let value = frame as u64 + 1;
            let start = Instant::now();
            host.run_own(&list, &fence, value).unwrap();
            while completion(fence.GetCompletedValue()).expect("device removed").0 < value {
                assert!(start.elapsed() < Duration::from_secs(15), "interpolation timed out");
                std::thread::yield_now();
            }
            times.push(start.elapsed());
        }
    }
    crate::host::invalidate_target_views();
    let (buffer, layout) = sample.expect("a readback");
    // SAFETY: a finished readback buffer of the generated picture's layout.
    let texel = unsafe {
        let mut ptr = std::ptr::null_mut();
        buffer.Map(0, None, Some(&mut ptr)).unwrap();
        let row = layout.Offset as usize + (PICTURE[1] as usize / 2) * layout.Footprint.RowPitch as usize;
        let at = ptr.cast::<u8>().add(row + (PICTURE[0] as usize / 2) * 4);
        let texel = [*at, *at.add(1), *at.add(2), *at.add(3)];
        buffer.Unmap(0, None);
        texel
    };
    drop(feature);
    (results, texel, times)
}

#[test]
#[ignore = "requires D3DMetal with MetalFX frame interpolation, run with --test-threads=1"]
fn metalfx_time_per_frame() {
    let median = |mut t: Vec<Duration>| {
        let t = &mut t[4..];
        t.sort();
        t[t.len() / 2]
    };
    let (_, _, plain) = frames(40, false, false);
    let (results, _, evaluated) = frames(40, false, true);
    assert!(results.iter().all(Result::is_ok), "{results:?}");
    let (plain, evaluated) = (median(plain), median(evaluated));
    println!(
        "submission to fence, median of 36 after 4: clears only {:.2} ms, clears and MetalFX {:.2} ms, MetalFX {:.2} ms",
        plain.as_secs_f64() * 1e3,
        evaluated.as_secs_f64() * 1e3,
        evaluated.saturating_sub(plain).as_secs_f64() * 1e3,
    );
}

#[test]
#[ignore = "requires D3DMetal with MetalFX frame interpolation, run with --test-threads=1"]
fn metalfx_checks_the_default_output_map() {
    let (results, texel) = two_frames(true);
    println!("without OutputReal: {results:?}, centre {texel:?}");
    // Newer bridges can write the generated picture with the default map.
    if results.iter().all(Result::is_ok) {
        assert_generated(texel);
        return;
    }
    for result in &results {
        let error = result.as_ref().expect_err("inconsistent evaluation without OutputReal");
        assert!(error.contains("0xbad00000"), "{error}");
    }
    // Nothing was written: the sentinel stays.
    assert_eq!(texel, [0, 255, 0, 255]);
}

#[test]
#[ignore = "requires D3DMetal with MetalFX frame interpolation, run with --test-threads=1"]
fn metalfx_interpolates_series_s_sizes() {
    let (results, texel) = two_frames(false);
    println!("with OutputReal: {results:?}, centre {texel:?}");
    for result in &results {
        result.as_ref().expect("MetalFX evaluation");
    }
    assert_generated(texel);
}

fn assert_generated(texel: [u8; 4]) {
    // Written by MetalFX: the frames' colours (blue, with no motion, on
    // D3DMetal 4.0b3) in place of the green sentinel.
    assert!(texel[1] < 64, "the generated picture was not written: {texel:?}");
    assert!(u16::from(texel[0]) + u16::from(texel[2]) > 128, "{texel:?}");
}
