//! The level layout, and headless GPU checks of whole generations on scenes whose half way picture is known.
use super::*;
use crate::host::transition;
use crate::mvfg::{Previous, texture_desc};
use windows::Win32::Foundation::RECT;

const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
const READ: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
const WRITE: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
const TARGET: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_RENDER_TARGET;

#[test]
fn levels_do_not_overlap() {
    for size in [[1280, 720], [1920, 1080], [2304, 1440], [3840, 2160]] {
        let (levels, luma, flow) = levels(size);
        assert_eq!(levels[0].size, size.map(|n| n / 2));
        for pair in levels.windows(2) {
            assert_eq!(pair[1].luma_at, pair[0].luma_at + area(pair[0].size));
            assert_eq!(pair[1].flow_at, pair[0].flow_at + area(pair[0].blocks()));
            assert!(pair[1].size.iter().all(|&n| n > 0));
        }
        let last = levels[LEVELS - 1];
        assert_eq!((luma, flow), (last.luma_at + area(last.size), last.flow_at + area(last.blocks())));
    }
}

#[test]
fn only_what_the_rules_were_made_for() {
    assert!(supports([1920, 1080], FORMAT, [1280, 720]));
    assert!(supports([1920, 1080], FORMAT, [1920, 1080]));
    assert!(supports([1920, 1080], DXGI_FORMAT_R8G8B8A8_TYPELESS, [1120, 624]));
    assert!(!supports([1920, 1080], DXGI_FORMAT_R16G16B16A16_FLOAT, [1280, 720]));
    assert!(!supports([1920, 1080], FORMAT, [640, 360]));
    assert!(!supports([1920, 1080], FORMAT, [1280, 800]));
    assert!(!supports([1024, 576], FORMAT, [1024, 576]));
    assert!(!supports([3840, 2160], FORMAT, [3840, 2160]));
}

/// Tiles of `seed`'s colours, moved right by `shift`; `shade` stays where it is on the screen.
#[derive(Clone, Copy)]
struct Scene {
    seed: u32,
    shift: i32,
    bright: f32,
    shade: Option<RECT>,
}

const TILE: i32 = 24;
const COLOURS: u32 = 12;

impl Scene {
    fn index(&self, x: i32, y: i32) -> u32 {
        let mut n = (x as u32).wrapping_mul(0x9e37_79b1) ^ (y as u32).wrapping_mul(0x85eb_ca77) ^ self.seed;
        n = (n ^ (n >> 15)).wrapping_mul(0xc2b2_ae3d);
        (n ^ (n >> 13)) % COLOURS
    }

    fn colour(&self, index: u32, shaded: bool) -> [f32; 4] {
        let part = |k: u32| (0.15 + 0.7 * ((index * k + 3) % COLOURS) as f32 / COLOURS as f32) * self.bright * if shaded { 0.4 } else { 1.0 };
        [part(5), part(7), part(1), 1.0]
    }

    fn at(&self, x: i32, y: i32) -> [f32; 4] {
        let index = self.index((x - self.shift).div_euclid(TILE), y.div_euclid(TILE));
        self.colour(index, self.shade.is_some_and(|s| x >= s.left && x < s.right && y >= s.top && y < s.bottom))
    }

    /// The clears that draw it.
    fn draw(&self, size: [u32; 2]) -> Vec<([f32; 4], Vec<RECT>)> {
        let mut parts: Vec<Vec<RECT>> = vec![Vec::new(); 2 * COLOURS as usize];
        let clip = |r: RECT, to: RECT| RECT {
            left: r.left.max(to.left), top: r.top.max(to.top), right: r.right.min(to.right), bottom: r.bottom.min(to.bottom),
        };
        let screen = RECT { left: 0, top: 0, right: size[0] as i32, bottom: size[1] as i32 };
        for ty in 0..=screen.bottom / TILE {
            for tx in (-self.shift).div_euclid(TILE)..=(screen.right - self.shift).div_euclid(TILE) {
                let left = tx * TILE + self.shift;
                let tile = clip(RECT { left, top: ty * TILE, right: left + TILE, bottom: (ty + 1) * TILE }, screen);
                let index = self.index(tx, ty) as usize;
                for (shaded, rect) in [(0, Some(tile)), (1, self.shade.map(|s| clip(tile, s)))] {
                    if let Some(rect) = rect.filter(|r| r.left < r.right && r.top < r.bottom) {
                        parts[index + shaded * COLOURS as usize].push(rect);
                    }
                }
            }
        }
        // Plain tiles first, then what the shade covers of them.
        parts.into_iter().enumerate()
            .map(|(i, rects)| (self.colour(i as u32 % COLOURS, i as u32 >= COLOURS), rects))
            .filter(|(_, rects)| !rects.is_empty())
            .collect()
    }
}

enum Maker {
    Settle(Context),
    Motion(crate::mvfg::Context),
}

/// The generated picture between `earlier` and `later`, tightly packed, and the milliseconds of each timed batch.
fn generate(maker: &Maker, earlier: Scene, later: Scene, size: [u32; 2], render: [u32; 2], batches: u64) -> (Vec<u8>, Vec<f64>) {
    let host = crate::host::host().expect("D3D12");
    let device = &host.device;
    crate::host::invalidate_target_views();
    let input = |size, format| {
        make_resource(&texture_desc(size, format, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET), TARGET, "input").unwrap()
    };
    let pictures = [input(size, FORMAT), input(size, FORMAT)];
    let depth = input(render, DXGI_FORMAT_R32_FLOAT);
    let vectors = input(render, DXGI_FORMAT_R32G32_FLOAT);
    let output = make_resource(&texture_desc(size, FORMAT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS), WRITE, "output").unwrap();
    let motion = (earlier.shift - later.shift) as f32 * render[0] as f32 / size[0] as f32;
    let frame = Frame {
        depth: &depth, vectors: &vectors, picture: &pictures[1], outputs: std::slice::from_ref(&output),
        size, format: FORMAT, render, vectors_scale: [1., 1.], planes: [0.1, 1000.], depth_inverted: true,
        previous: Previous { picture: &pictures[0], depth: &depth, vectors: &vectors, render, vectors_scale: [1., 1.] },
    };
    let mut times = Vec::new();
    let mut picture = Vec::new();
    // SAFETY: each batch waits on its own fence before the inputs are used again or the result is read.
    unsafe {
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        for batch in 0..=batches {
            let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).unwrap();
            if batch == 0 {
                for (slot, (picture, scene)) in pictures.iter().zip([earlier, later]).enumerate() {
                    let view = host.rtv(slot as u32, Some(picture), None);
                    for (colour, rects) in scene.draw(size) {
                        list.ClearRenderTargetView(view, &colour, Some(&rects));
                    }
                }
                list.ClearRenderTargetView(host.rtv(2, Some(&depth), None), &[0.01, 0., 0., 0.], None);
                list.ClearRenderTargetView(host.rtv(3, Some(&vectors), None), &[motion, 0., 0., 0.], None);
                for texture in pictures.iter().chain([&depth, &vectors]) {
                    list.ResourceBarrier(&[transition(texture, TARGET, READ)]);
                }
            }
            let count = if batch == 0 { 1 } else { 5 };
            for _ in 0..count {
                match maker {
                    Maker::Settle(context) => context.generate(&list, &frame, 1.0).unwrap(),
                    Maker::Motion(context) => context.generate(&list, &frame).unwrap(),
                }
            }
            let read = (batch == 0).then(|| {
                list.ResourceBarrier(&[transition(&output, WRITE, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                let read = crate::capture::read_back(device, &list, &output).unwrap();
                list.ResourceBarrier(&[transition(&output, D3D12_RESOURCE_STATE_COPY_SOURCE, WRITE)]);
                read
            });
            list.Close().unwrap();
            let start = std::time::Instant::now();
            host.run_own(&list, &fence, batch + 1).unwrap();
            while fence.GetCompletedValue() < batch + 1 {
                assert!(start.elapsed().as_secs() < 15, "timed out waiting for frame generation");
                std::thread::sleep(std::time::Duration::from_micros(50));
            }
            assert_eq!(fence.GetCompletedValue(), batch + 1);
            if batch > 0 {
                times.push(start.elapsed().as_secs_f64() * 1000. / f64::from(count));
            }
            if let Some((buffer, layout)) = read {
                let mut ptr = std::ptr::null_mut();
                buffer.Map(0, None, Some(&mut ptr)).unwrap();
                for y in 0..size[1] as usize {
                    let row = layout.Offset as usize + y * layout.Footprint.RowPitch as usize;
                    picture.extend_from_slice(std::slice::from_raw_parts(ptr.cast::<u8>().add(row), size[0] as usize * 4));
                }
                buffer.Unmap(0, None);
            }
        }
    }
    (picture, times)
}

/// The mean difference from `expected` inside `area`, of 255, and the part of its pixels off by more than 8.
fn error(picture: &[u8], size: [u32; 2], area: RECT, expected: impl Fn(i32, i32) -> [f32; 4]) -> (f64, f64) {
    let (mut sum, mut off, mut pixels) = (0.0, 0.0, 0.0);
    for y in area.top..area.bottom {
        for x in area.left..area.right {
            let want = expected(x, y);
            let at = (y as usize * size[0] as usize + x as usize) * 4;
            let worst = (0..3).map(|c| (f64::from(picture[at + c]) - f64::from(want[c]) * 255.0).abs()).fold(0.0, f64::max);
            sum += worst;
            off += f64::from(u8::from(worst > 8.0));
            pixels += 1.0;
        }
    }
    (sum / pixels, off / pixels)
}

const SIZE: [u32; 2] = [1280, 720];
const INNER: RECT = RECT { left: 80, top: 0, right: 1200, bottom: 720 };
const PLAIN: Scene = Scene { seed: 1, shift: 0, bright: 1.0, shade: None };

fn settle(size: [u32; 2], render: [u32; 2]) -> Maker {
    Maker::Settle(Context::make(size, FORMAT, render).unwrap())
}

#[test]
#[ignore = "requires a D3D12 device and native FXC"]
fn a_moving_scene_lands_half_way() {
    let (picture, _) = generate(&settle(SIZE, SIZE), PLAIN, Scene { shift: 16, ..PLAIN }, SIZE, SIZE, 0);
    let half = Scene { shift: 8, ..PLAIN };
    let (mean, off) = error(&picture, SIZE, INNER, |x, y| half.at(x, y));
    println!("settle, moving scene: mean error {mean:.3}, {:.2} % of pixels off", off * 100.0);
    assert!(off < 0.02, "{:.1} % of pixels are not half way", off * 100.0);
}

#[test]
#[ignore = "requires a D3D12 device and native FXC"]
fn a_still_scene_stays() {
    let whole = RECT { left: 0, top: 0, right: 1280, bottom: 720 };
    let (picture, _) = generate(&settle(SIZE, SIZE), PLAIN, PLAIN, SIZE, SIZE, 0);
    let (mean, off) = error(&picture, SIZE, whole, |x, y| PLAIN.at(x, y));
    assert!(mean < 1.0 && off == 0.0, "mean error {mean}, {off} off");
}

#[test]
#[ignore = "requires a D3D12 device and native FXC"]
fn a_cut_shows_the_later_picture() {
    let whole = RECT { left: 0, top: 0, right: 1280, bottom: 720 };
    let later = Scene { seed: 9, bright: 1.0, ..PLAIN };
    let (picture, _) = generate(&settle(SIZE, SIZE), Scene { bright: 0.2, ..PLAIN }, later, SIZE, SIZE, 0);
    let (mean, off) = error(&picture, SIZE, whole, |x, y| later.at(x, y));
    assert!(mean < 1.0 && off == 0.0, "mean error {mean}, {off} off");
}

/// What settle is for: the road moves under a shadow that stays with the car, and every pixel has the road's motion.
#[test]
#[ignore = "requires a D3D12 device and native FXC"]
fn a_shadow_that_stays_is_steadier_than_mvfg() {
    let shade = RECT { left: 500, top: 300, right: 780, bottom: 460 };
    let earlier = Scene { shade: Some(shade), ..PLAIN };
    let later = Scene { shift: 32, ..earlier };
    let half = Scene { shift: 16, ..earlier };
    // Where the road's motion carries the shadow's two upright edges.
    let edges = [shade.left, shade.right].map(|x| RECT { left: x - 20, top: 304, right: x + 20, bottom: 456 });
    let mean = |maker: &Maker| {
        let (picture, _) = generate(maker, earlier, later, SIZE, SIZE, 0);
        edges.iter().map(|&edge| error(&picture, SIZE, edge, |x, y| half.at(x, y)).0).sum::<f64>() / 2.0
    };
    let ours = mean(&settle(SIZE, SIZE));
    let theirs = mean(&Maker::Motion(crate::mvfg::Context::make(SIZE, FORMAT, SIZE).unwrap()));
    println!("edges of a still shadow, mean error of 255: settle {ours:.2}, MVFG {theirs:.2}");
    assert!(ours < theirs, "settle {ours}, MVFG {theirs}");
}

#[test]
#[ignore = "requires a D3D12 device and native FXC"]
fn time_beside_mvfg() {
    for (render, size) in [([1280, 720], [1920, 1080]), ([1920, 1080], [1920, 1080])] {
        let makers = [
            ("settle", settle(size, render)),
            ("MVFG", Maker::Motion(crate::mvfg::Context::make(size, FORMAT, render).unwrap())),
        ];
        for (name, maker) in &makers {
            let (_, mut times) = generate(maker, PLAIN, Scene { shift: 16, ..PLAIN }, size, render, 14);
            times.sort_by(f64::total_cmp);
            println!("{name} {render:?} -> {size:?}: {:.2} ms a frame, median of {} batches", times[times.len() / 2], times.len());
        }
    }
}
