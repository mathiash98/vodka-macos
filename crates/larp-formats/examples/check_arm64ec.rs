//! CrossArch-only differential check. Run beside the opt-in ARM64EC DLL.
//! No game, shader cache or GPU required.
use larp_deflate::Decompressor;
use larp_formats::texture::{Desc, Dimension, Layout, Swizzle};

fn copies(swizzle: Swizzle, element_bytes: u32, width: u32, height: u32) -> (Vec<u8>, Vec<u8>) {
    let desc = Desc {
        dimension: Dimension::Tex2d,
        width,
        height,
        depth: 2,
        mips: 3,
        element_bytes,
        block: if width == 2048 { 4 } else { 1 },
        samples: 1,
        swizzle,
    };
    let layout = Layout::new(&desc).unwrap();
    let mut tiled = vec![0xa5; layout.size as usize];
    let mut result = Vec::new();
    for mip in 0..desc.mips {
        let pitch = (((width >> mip) / desc.block) * element_bytes) as usize + 17;
        let size = pitch * ((height >> mip) / desc.block) as usize;
        let data: Vec<_> = (0..size)
            .map(|i| (i ^ (i >> 9) ^ (i >> 17)) as u8)
            .collect();
        layout.tile(&mut tiled, mip, 1, &data, pitch, size).unwrap();
        let mut out = vec![0xcd; size];
        layout
            .detile(&tiled, mip, 1, &mut out, pitch, size)
            .unwrap();
        result.extend(out);
    }
    (tiled, result)
}

fn decode(d: &mut Decompressor) {
    let mut stream = [
        0x78, 0x9c, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0xc8, 0x40, 0x27, 0x01, 0x68, 0x03, 0x08,
        0xb1, 0, 0,
    ];
    let mut buf = [0; 24];
    assert_eq!(d.zlib(&stream, &mut buf), Ok(23));
    assert_eq!(&buf[..23], b"hello hello hello hello");
    assert_eq!(d.zlib(&stream, &mut buf[..22]), Err(larp_deflate::Error(3)));
    stream[15] ^= 1;
    assert_eq!(d.zlib(&stream, &mut buf), Err(larp_deflate::Error(1)));
}

fn check_descriptors(api: &larp_arm64ec::DescriptorKernels) {
    use larp_arm64ec::Slots;
    use std::sync::atomic::{AtomicU64, Ordering};
    #[repr(C, align(128))]
    struct Counter(AtomicU64);
    #[repr(align(16))]
    struct Table([[u64; 4]; 32]);
    let counters: Vec<_> = (0..4096).map(|_| Counter(AtomicU64::new(0))).collect();
    let table = Table(std::array::from_fn(|i| [i as u64, !0, 7, 9]));
    let base = table.0.as_ptr() as u64;
    let entries: [u32; 32] = std::array::from_fn(|i| 0xfabd0000 | (31 - i as u32));
    let mut out = [[0; 4]; 32];
    let snapshot = |slots, dst: &mut [[u64; 4]]| {
        // SAFETY: the live aligned table holds every valid slot below. The
        // counters have the same stride and writer layout as the GPU crate.
        unsafe { api.snapshot(slots, dst, counters.as_ptr().cast()) }
    };
    assert_eq!(
        snapshot(
            Slots::Table {
                base,
                entries: &entries,
                mask: 0xffff
            },
            &mut out
        ),
        0
    );
    assert!(out.iter().eq(table.0.iter().rev()));
    let mut hash = 123u64 ^ 32;
    for (e, r) in entries.iter().zip(&out) {
        for w in [u64::from(e & 0x3ffff), r[0], r[1], r[2], r[3]] {
            hash = (hash ^ w).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        }
    }
    assert_eq!(
        api.table_hash(123, 32, &entries, &out, 0x3ffff),
        hash ^ (hash >> 32)
    );
    let mut handles = [base; 32];
    handles[0] = 0;
    handles[1] = u64::MAX;
    handles[7] = base + 4;
    let stripe = |h: u64| {
        let slot = h >> 5;
        ((slot ^ (slot >> 12) ^ (slot >> 24)) & 4095) as usize
    };
    let other = (1..32)
        .find(|i| stripe(base + 32 * i) != stripe(base))
        .unwrap();
    handles[31] = base + 32 * other;
    let busy = &counters[stripe(handles[31])].0;
    busy.store(1, Ordering::Release);
    assert_eq!(
        snapshot(Slots::Handles(&handles), &mut out),
        (1 << 31) | (1 << 7)
    );
    assert_eq!(&out[..2], &[[0; 4]; 2]);
    assert_eq!(out[30], table.0[0]);
    busy.store(1 << 17, Ordering::Release);
    let mut handles = handles;
    handles[7] = base;
    assert_eq!(snapshot(Slots::Handles(&handles), &mut out), 0);
    assert_eq!(out[31], table.0[other as usize]);
    let overflow = Slots::Table {
        base: u64::MAX - 15,
        entries: &[0, 1],
        mask: 0xffff,
    };
    assert_eq!(snapshot(overflow, &mut out[30..]), 0);
    assert_eq!(out[30..], [[0; 4]; 2]);
    println!("PASS: ARM64EC live slots, retry mask, overflow, hashes");
}

fn check_memory(api: &larp_arm64ec::Kernels) {
    use larp_arm64ec::CopySpan;
    use std::mem::MaybeUninit;

    // Exercise unaligned starts, vector boundaries, exact tails and adjacent
    // writes. The sentinels in the gaps must survive unchanged.
    let input: Vec<u8> = (0..=65536).map(|i| (i * 17 + i / 11) as u8).collect();
    let mut expected = vec![0xa5u8; 131072];
    let mut actual = vec![MaybeUninit::new(0xa5u8); expected.len()];
    let mut spans = Vec::new();
    let mut offset = 1;
    for i in 1..=256 {
        let n = i * 3 % 257;
        let src = &input[i..i + n];
        expected[offset..offset + n].copy_from_slice(src);
        spans.push(CopySpan::new(offset, src));
        offset += n + i % 5;
    }
    assert!(api.scatter(&mut actual, &spans));
    for invalid in [2, usize::MAX, expected.len() - 1] {
        let bad = [
            CopySpan::new(0, &input[..8]),
            CopySpan::new(invalid, &input[1..17]),
        ];
        assert!(!api.scatter(&mut actual, &bad));
    }
    // SAFETY: the full vector started initialized and the native path only
    // writes bytes from the initialized input.
    assert!(
        actual
            .iter()
            .zip(expected)
            .all(|(v, b)| unsafe { v.assume_init() } == b)
    );

    let mut out = [[0usize; 2]; 64];
    for n in [0, 1, 2, 7, 15, 16, 17, 63, 64, 65, 127, 128, 4096, 65535] {
        let base = &input[1..n + 1];
        for stride in [1, 2, 3, 31, 64, 2003, 65537] {
            let mut sample = base.to_vec();
            assert_eq!(api.differences(base, &sample, &mut out), Some(0));
            for i in (0..n).step_by(stride) {
                sample[i] ^= 0x80;
            }
            if n > 0 {
                sample[n - 1] ^= 3;
            }
            let mut expected = Vec::<[usize; 2]>::new();
            for (i, (a, b)) in sample.iter().zip(base).enumerate() {
                if a == b {
                    continue;
                }
                if let Some([start, len]) = expected.last_mut()
                    && *start + *len == i
                {
                    *len += 1;
                } else {
                    expected.push([i, 1]);
                }
            }
            let count = api.differences(&input[1..], &sample, &mut out);
            if expected.len() > out.len() {
                assert!(count.is_none());
            } else {
                assert_eq!(&out[..count.unwrap()], expected.as_slice());
            }
        }
    }
    println!("PASS: ARM64EC scatter, rejected offsets, exact dirty runs, overflow fallback");
}

fn main() {
    let cases = [
        (Swizzle::SW_64KB_S, 4, 512, 256),
        (Swizzle::SW_64KB_D, 8, 512, 256),
        (Swizzle::SW_64KB_D, 16, 256, 256),
        (Swizzle::SW_4KB_S, 4, 1024, 129),
        (Swizzle::SW_64KB_S, 4, 513, 259),
        (Swizzle::SW_64KB_S, 16, 2048, 1024),
    ];
    let expected = cases.map(|(s, b, w, h)| copies(s, b, w, h));
    let mut original = Decompressor::new().unwrap();
    decode(&mut original);
    larp_arm64ec::enable().expect("load ARM64EC DLL");
    let api = larp_arm64ec::kernels().unwrap();
    check_memory(api);
    if let Some(descriptors) = &api.descriptors {
        check_descriptors(descriptors);
    }
    for ((s, b, w, h), (tiled, linear)) in cases.into_iter().zip(expected) {
        let actual = copies(s, b, w, h);
        assert!(
            actual.0 == tiled && actual.1 == linear,
            "layout {s:?}, {b} bytes"
        );
    }
    // Exercise both allocators after loading to catch teardown mismatches.
    decode(&mut original);
    decode(&mut Decompressor::new().unwrap());
    let mut dst = [0xa5; 32];
    assert!(!api.band(
        true, &[0; 8], &mut dst, 256, 1, 256, 256, 4, 16, &[0; 16], &[0; 256]
    ));
    assert_eq!(dst, [0xa5; 32]);
    for (rows, bytes) in [(4, 16), (2, 16), (2, 32)] {
        let x: Vec<_> = (0..(256 / bytes) as u16).rev().collect();
        let y: Vec<_> = (0..256).map(|i| (i / rows * rows * 256) as u32).collect();
        let data: Vec<_> = (0..65536).map(|i| (i ^ (i >> 8)) as u8).collect();
        let mut buf = vec![0xcd; 273 * 256];
        assert!(api.band(true, &data, &mut buf, 273, 1, 256, 256, rows, bytes, &x, &y));
        for (r, line) in buf.chunks_exact(273).enumerate() {
            for (c, &col) in x.iter().enumerate() {
                let start = y[r] as usize + col as usize * rows * bytes + (r % rows) * bytes;
                assert_eq!(&line[c * bytes..][..bytes], &data[start..][..bytes]);
            }
            assert_eq!(&line[256..], &[0xcd; 17]);
        }
        let mut back = vec![0; 65536];
        assert!(api.band(
            false, &buf, &mut back, 273, 1, 256, 256, rows, bytes, &x, &y
        ));
        assert_eq!(back, data);
    }
    let words: Vec<_> = (0..137u32)
        .map(|i| ((i << 16) | 0xfc0000ab).to_le_bytes())
        .collect();
    let mut out = vec![std::mem::MaybeUninit::uninit(); words.len()];
    assert_eq!(api.decode(&words, [1, 2, 3], &mut out), None);
    assert_eq!(api.decode(&words, [54, 0, 83], &mut out), Some(136));
    for (i, slot) in out.into_iter().enumerate() {
        // SAFETY: the successful decode initialized every entry.
        assert_eq!(
            unsafe { slot.assume_init() },
            i as u32 | if i < 54 { 0 } else { 2 << 16 }
        );
    }
    println!("PASS: texture bands, pitched edges, zlib, descriptor batches");
}
