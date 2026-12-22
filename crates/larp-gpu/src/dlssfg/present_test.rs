use super::*;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM;

#[test]
fn only_sample_exact_shader_readable_hud() {
    use windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE;
    let rgba = DXGI_FORMAT_R8G8B8A8_UNORM;
    let mut plane = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: 3840, Height: 2160, DepthOrArraySize: 1, MipLevels: 1, Format: rgba,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ..Default::default()
    };
    let size = [1280, 720];
    assert_eq!(hud_sample_format(size, &plane, rgba, false), Some(rgba));
    let float = windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32G32B32A32_FLOAT;
    let half = windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;
    assert_eq!(hud_sample_format([1920, 1080], &plane, rgba, false), Some(float));
    assert_eq!(hud_sample_format([1920, 1080], &plane, rgba, true), Some(half));
    assert_eq!(hud_sample_format(size, &plane, rgba, true), Some(half));
    assert!(hud_sample_format([2560, 1440], &plane, rgba, false).is_none());
    assert!(hud_sample_format([2560, 1440], &plane, rgba, true).is_none());
    assert!(hud_sample_format(size, &plane, DXGI_FORMAT::default(), false).is_none());
    plane.Flags |= D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE;
    assert!(hud_sample_format(size, &plane, rgba, false).is_none());
    plane.Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    plane.Height = 2400;
    assert!(hud_sample_format(size, &plane, rgba, false).is_none());
}

#[test]
fn composite_only_with_one_sdr_or_hdr10_pair_and_hud() {
    let rgba = DXGI_FORMAT_R8G8B8A8_UNORM;
    let hdr10 = windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R10G10B10A2_UNORM;
    assert!(can_composite(rgba, 1, 1, false));
    assert!(can_composite(hdr10, 1, 1, true));
    for (generated, overlays) in [(0, 1), (2, 1), (1, 0), (1, 2)] {
        assert!(!can_composite(rgba, generated, overlays, false));
        assert!(!can_composite(hdr10, generated, overlays, true));
    }
    assert!(!can_composite(rgba, 1, 1, true));
    assert!(!can_composite(hdr10, 1, 1, false));
    assert!(!can_composite(DXGI_FORMAT::default(), 1, 1, false));
}

#[test]
#[ignore = "requires a D3D12 device and native FXC"]
fn compose_midpoint_and_real_with_hud() {
    check_composite(false);
}

#[test]
#[ignore = "requires a D3D12 device and native FXC"]
fn guarded_midpoint_rejects_ghosts_preserves_highlights_and_real_hud() {
    check_composite(true);
}

fn check_composite(guard: bool) {
    crate::host::invalidate_target_views();
    let host = crate::host::host().expect("D3D12");
    let device = &host.device;
    let format = DXGI_FORMAT_R8G8B8A8_UNORM;
    let rt = D3D12_RESOURCE_STATE_RENDER_TARGET;
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: 64,
        Height: 32,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ..Default::default()
    };
    let back = texture(&desc, D3D12_RESOURCE_STATE_PRESENT).unwrap();
    let hud_desc = D3D12_RESOURCE_DESC { Width: 128, Height: 64, ..desc };
    let mut pictures = Pictures {
        composite: None,
        guard_requested: guard,
        sampled_hud: None,
        kept: texture(&desc, rt).unwrap(),
        alternate: Some(texture(&desc, rt).unwrap()),
        generated: vec![texture(&desc, rt).unwrap()],
        over: vec![(texture(&hud_desc, rt).unwrap(), format)],
        made_for: (64, 32, format.0),
        over_for: vec![(128, 64, format.0)],
    };
    // SAFETY: clear, composite and sample on one list. All inputs and
    // readbacks stay live through the fence. No window or Present needed.
    unsafe {
        let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
        let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).unwrap();
        let hud = &pictures.over[0].0;
        let view = host.rtv(1, Some(hud), None);
        let strip = RECT { left: 0, top: 0, right: 24, bottom: 64 };
        let translucent = RECT { left: 24, top: 0, right: 48, bottom: 64 };
        list.ClearRenderTargetView(view, &[0.; 4], None);
        list.ClearRenderTargetView(view, &[0., 1., 0., 1.], Some(&[strip]));
        list.ClearRenderTargetView(view, &[0., 0.5, 0., 0.5], Some(&[translucent]));
        list.ResourceBarrier(&[transition(hud, rt, OVER_REST)]);
        let mut samples = Vec::new();
        let sources = [&pictures.generated[0], &pictures.kept, pictures.alternate.as_ref().unwrap()];
        // An implausible red midpoint between two similar blue scenes,
        // with a white highlight that must survive the color guard.
        let other = if guard { [0., 0., 239. / 255., 1.] } else { [1., 0., 1., 1.] };
        let colors = [[1., 0., 0., 1.], [0., 0., 1., 1.], other];
        for (source, color) in sources.into_iter().zip(colors) {
            let target = host.rtv(2, Some(source), None);
            list.ClearRenderTargetView(target, &color, None);
            if guard && source == &pictures.generated[0] {
                let highlight = RECT { left: 48, top: 0, right: 64, bottom: 32 };
                list.ClearRenderTargetView(target, &[1.; 4], Some(&[highlight]));
            } else if guard && source == &pictures.kept {
                // Moving scene detail: the real colors disagree, so the
                // interpolator's red must survive even without a highlight.
                let moving = RECT { left: 38, top: 0, right: 46, bottom: 32 };
                list.ClearRenderTargetView(target, &[0., 1., 0., 1.], Some(&[moving]));
            }
            list.ResourceBarrier(&[transition(source, rt, PICTURE_REST)]);
        }
        for combined in [false, true] {
            if combined {
                pictures.composite = Some(crate::planes::Composite::new(
                    device, format, &pictures.kept, pictures.alternate.as_ref(), &pictures.generated[0], &pictures.over[0], guard,
                ).unwrap());
                assert_eq!(pictures.composite.as_ref().unwrap().guards_midpoint(), guard);
                assert!(pictures.composite.as_ref().unwrap().table(&back).is_none());
            }
            for source in sources {
                let panel = pictures.record_show(host, &list, &back, ([64, 32], format), source);
                assert!(panel.is_none());
                list.ResourceBarrier(&[transition(&back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                samples.push(crate::capture::read_back(device, &list, &back).unwrap());
                list.ResourceBarrier(&[transition(&back, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT)]);
            }
        }
        list.Close().unwrap();
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        host.run_own(&list, &fence, 1).unwrap();
        let start = Instant::now();
        while fence.GetCompletedValue() == 0 {
            assert!(start.elapsed() < Duration::from_secs(15), "composition timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(fence.GetCompletedValue(), 1);
        let mut reference = Vec::new();
        for (i, (buffer, layout)) in samples.iter().enumerate() {
            let expected = match (guard, i) {
                (true, 3) => [0, 0, 247],
                (true, 2 | 5) => [0, 0, 239],
                _ => [[255u8, 0, 0], [0, 0, 255], [255, 0, 255]][i % 3],
            };
            let mut ptr = std::ptr::null_mut();
            buffer.Map(0, None, Some(&mut ptr)).unwrap();
            let offset = layout.Offset as usize + 16 * layout.Footprint.RowPitch as usize;
            let row = std::slice::from_raw_parts(ptr.cast::<u8>().add(offset), 64 * 4);
            let row = row.to_vec();
            buffer.Unmap(0, None);
            assert_eq!(row[16..19], [0, 255, 0]);
            assert_eq!(row[128..131], expected);
            assert!(row[65].abs_diff(128) <= 1);
            for channel in [0, 2] {
                assert!(row[64 + channel].abs_diff(expected[channel] / 2) <= 1);
            }
            if guard && i % 3 == 0 {
                assert_eq!(row[168..171], [255, 0, 0]);
                assert_eq!(row[208..211], [255, 255, 255]);
            }
            if i < 3 {
                reference.push(row);
            } else if !guard || i != 3 {
                assert!(row.iter().zip(&reference[i - 3]).all(|(a, b)| a.abs_diff(*b) <= 1));
            }
        }
    }
}

/// Exercise the actual two record_show paths without a swap chain. Fill
/// both scenes with spatial detail so a constant-color clear cannot make
/// scene copies unrealistically cheap. Most of the HUD is transparent.
#[test]
#[ignore = "requires D3D12 and native FXC, run with --test-threads=1"]
fn compare_1080p_pair_with_4k_hud() {
    compare_pair([1920, 1080], false, false);
}

#[test]
#[ignore = "requires D3D12 and native FXC, run with --test-threads=1"]
fn compare_saved_hud_with_4k_copy() {
    compare_pair([1280, 720], true, true);
    compare_pair([1920, 1080], true, true);
    compare_pair([1920, 1080], true, false);
}

fn compare_pair([width, height]: [u32; 2], compact: bool, full_pattern: bool) {
    // The test owns raw back buffers, outside the swap chain's resize path.
    crate::host::invalidate_target_views();
    use windows::Win32::Graphics::Direct3D12::*;
    let host = crate::host::host().expect("D3D12");
    let device = &host.device;
    let format = DXGI_FORMAT_R8G8B8A8_UNORM;
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(width),
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let hud = D3D12_RESOURCE_DESC { Width: 3840, Height: 2160, Flags: D3D12_RESOURCE_FLAG_NONE, ..desc };
    let back = D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, ..desc };
    let targets = [0, 1].map(|_| texture(&back, D3D12_RESOURCE_STATE_PRESENT).unwrap());
    let mut pictures = Pictures {
        composite: None,
        guard_requested: false,
        sampled_hud: None,
        kept: texture(&desc, D3D12_RESOURCE_STATE_COPY_DEST).unwrap(),
        alternate: None,
        generated: vec![texture(&desc, D3D12_RESOURCE_STATE_COPY_DEST).unwrap()],
        over: vec![(texture(&hud, if compact { OVER_REST } else { D3D12_RESOURCE_STATE_COPY_DEST }).unwrap(), format)],
        made_for: (width, height, format.0),
        over_for: vec![(3840, 2160, format.0)],
    };
    let original = compact.then(|| texture(&hud, D3D12_RESOURCE_STATE_COPY_DEST).unwrap());
    let output = hud_sample_format([width, height], &hud, format, false).unwrap();
    let mut scaled = compact.then(|| (texture(&D3D12_RESOURCE_DESC { Format: output, ..back }, OVER_REST).unwrap(), output));
    let mut sample = compact.then(|| crate::planes::HudSample::new(device, format, output).unwrap());
    if compact {
        pictures.composite = Some(crate::planes::Composite::new(
            device, format, &pictures.kept, None, &pictures.generated[0], &pictures.over[0], false,
        ).unwrap());
    }
    let mut combined = Some(crate::planes::Composite::new(
        device, format, &pictures.kept, None, &pictures.generated[0], scaled.as_ref().unwrap_or(&pictures.over[0]), false,
    ).unwrap());
    // SAFETY: all uploads, descriptors, targets and command allocators stay
    // live through their submission's fence. Only one batch is in flight.
    unsafe {
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        let mut sent = 0;
        let mut submit = |list: &ID3D12GraphicsCommandList| {
            list.Close().unwrap();
            sent += 1;
            let start = Instant::now();
            host.run_own(list, &fence, sent).unwrap();
            while fence.GetCompletedValue() < sent {
                assert!(start.elapsed() < Duration::from_secs(15), "composition timed out");
                std::thread::yield_now();
            }
            let ms = start.elapsed().as_secs_f64() * 1000.;
            assert_eq!(fence.GetCompletedValue(), sent);
            ms
        };
        let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
        let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).unwrap();
        let mut uploads = Vec::new();
        for (i, tex) in [&pictures.generated[0], &pictures.kept, original.as_ref().unwrap_or(&pictures.over[0].0)].into_iter().enumerate() {
            let mut layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
            let mut bytes = 0;
            device.GetCopyableFootprints(&tex.GetDesc(), 0, 1, 0, Some(&mut layout), None, None, Some(&mut bytes));
            let (upload, ptr) = host.upload_buffer(crate::hostmem::Pool::Upload, bytes).unwrap();
            let fp = layout.Footprint;
            for y in 0..fp.Height {
                let row = ptr.add(layout.Offset as usize + (y * fp.RowPitch) as usize);
                for x in 0..fp.Width {
                    let rgba = if i == 2 {
                        // Cover every part of the plane with hard edges and
                        // partial alpha for both sampling ratios.
                        let a = if full_pattern {
                            match (x + y) % 5 {
                                0 => 0, 1 => 255, _ => (x ^ y) as u8,
                            }
                        } else if x < 650 && y > 1211 { (x ^ y) as u8 } else { 0 };
                        [a / 2, a, a / 3, a]
                    } else {
                        let v = (x + width * y + i as u32).wrapping_mul(0x9e3779b9);
                        [v as u8, (v >> 13) as u8, (v >> 24) as u8, 255]
                    };
                    row.add(x as usize * 4).cast::<[u8; 4]>().write(rgba);
                }
            }
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&upload),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: layout },
            };
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(tex),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            list.ResourceBarrier(&[transition(tex, D3D12_RESOURCE_STATE_COPY_DEST, if i == 2 { OVER_REST } else { PICTURE_REST })]);
            uploads.push(upload);
        }
        submit(&list);
        drop(uploads);
        let mut reference: Vec<Vec<u8>> = Vec::new();
        let mut times = [vec![], vec![]];
        // ABBA order. Verify both outputs before timing and discard the
        // first full batches. 32 legacy views fit the 64-slot descriptor ring.
        for batch in 0..44 {
            let fused = matches!(batch % 4, 1 | 2);
            let active = if compact { pictures.sampled_hud.is_some() } else { pictures.composite.is_some() };
            if fused != active {
                if let Some(saved) = &mut scaled {
                    std::mem::swap(&mut pictures.over[0], saved);
                    std::mem::swap(&mut pictures.sampled_hud, &mut sample);
                }
                std::mem::swap(&mut pictures.composite, &mut combined);
            }
            alloc.Reset().unwrap();
            list.Reset(&alloc, None).unwrap();
            let count = if batch < 2 { 1 } else { 16 };
            for _ in 0..count {
                if let Some(hud) = &original {
                    let copy = D3D12_RESOURCE_STATE_COPY_SOURCE;
                    if !fused { list.ResourceBarrier(&[transition(hud, OVER_REST, copy)]); }
                    pictures.save_plane(host, &list, &pictures.over[0].0, hud);
                    if !fused { list.ResourceBarrier(&[transition(hud, copy, OVER_REST)]); }
                }
                for (target, source) in targets.iter().zip([&pictures.generated[0], &pictures.kept]) {
                    assert!(pictures.record_show(host, &list, target, ([width, height], format), source).is_none());
                }
            }
            if batch >= 2 {
                let ms = submit(&list) / f64::from(count);
                if batch >= 4 { times[usize::from(fused)].push(ms); }
                continue;
            }
            let mut reads = Vec::new();
            for target in &targets {
                list.ResourceBarrier(&[transition(target, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                reads.push(crate::capture::read_back(device, &list, target).unwrap());
                list.ResourceBarrier(&[transition(target, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT)]);
            }
            submit(&list);
            for (i, (buffer, layout)) in reads.into_iter().enumerate() {
                let mut ptr = std::ptr::null_mut();
                buffer.Map(0, None, Some(&mut ptr)).unwrap();
                let mut image = Vec::with_capacity((width * height * 4) as usize);
                for y in 0..height as usize {
                    let offset = layout.Offset as usize + y * layout.Footprint.RowPitch as usize;
                    image.extend_from_slice(std::slice::from_raw_parts(ptr.cast::<u8>().add(offset), width as usize * 4));
                }
                buffer.Unmap(0, None);
                if fused {
                    let diff = image.iter().zip(&reference[i]).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                    assert!(diff <= u8::from(!compact), "picture {i} differs by {diff}");
                } else {
                    assert!(image.iter().any(|&v| v != 0));
                    reference.push(image);
                }
            }
            assert!(reference[0] != reference[1]);
        }
        let labels = if compact { ["4K copy", "sampled HUD"] } else { ["copy + draw", "single draw"] };
        for (name, mut samples) in labels.into_iter().zip(times) {
            samples.sort_by(f64::total_cmp);
            println!("{height}p pair {name}: submit to fence, median {:.3} ms, p95 {:.3} ms",
                (samples[9] + samples[10]) * 0.5, samples[18]);
        }
    }
}
