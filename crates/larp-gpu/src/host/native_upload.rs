//! Plan and record a complete copy batch on the native side of CrossArch.
//! A translated API call for every small streaming region used to cross
//! back into the ARM driver separately. Keep submission, tile waits, leases
//! and fence retirement in the caller, exactly as for an ordinary copy list.
#[cfg(target_arch = "x86_64")]
use super::copy_stream::Upload;
use super::*;
use larp_arm64ec::RecordUploads;
#[cfg(target_arch = "arm64ec")]
use larp_arm64ec::Upload;

#[cfg(target_arch = "x86_64")]
impl CopyBatch {
    pub(super) fn record_native<R: std::borrow::Borrow<ID3D12Resource>>(
        &mut self,
        host: &Host,
        copies: &[CopyUp<R>],
        behind_tiles: bool,
        record: RecordUploads,
    ) -> bool {
        thread_local! {
            static PACKETS: std::cell::RefCell<Vec<Upload>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        PACKETS
            .try_with(|scratch| {
                let Ok(mut packets) = scratch.try_borrow_mut() else {
                    return false;
                };
                packets.clear();
                packets.extend(copies.iter().filter(|c| c.len != 0).map(CopyUp::upload));
                if packets.is_empty() {
                    return true;
                }
                let (_, list) = self.open.get_or_insert_with(|| {
                    host.copy_list()
                        .unwrap_or_else(|| fail(format_args!("no list for the copy queue")))
                });
                // SAFETY: as in CopyBatch::record, all resources stay alive
                // through execution. Both slices are private for the synchronous
                // call. The DLL never stores a pointer or closes the list.
                let ok = crate::submitzones::host(|| unsafe {
                    record(
                        list.as_raw(),
                        packets.as_ptr(),
                        packets.len(),
                        &mut self.counts,
                    )
                });
                if ok == 0 {
                    return false;
                }
                self.needs_tiles_wait |= behind_tiles;
                true
            })
            .unwrap_or(false)
    }
}

#[cfg(target_arch = "arm64ec")]
const _: RecordUploads = vodka_record_uploads_v1;

/// # Safety
/// The host lends an open ID3D12GraphicsCommandList, `n` readable packets,
/// and exclusive counters. Each packet describes a valid copy from immutable
/// staging memory to a distinct destination resource, both live until the
/// host fence. Input pointers are never retained or reference-counted here.
#[cfg(target_arch = "arm64ec")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vodka_record_uploads_v1(
    raw: *mut std::ffi::c_void,
    packets: *const Upload,
    n: usize,
    counts: *mut [u64; 2 * COPY_CLASSES],
) -> i32 {
    if raw.is_null()
        || packets.is_null()
        || counts.is_null()
        || n == 0
        || n > isize::MAX as usize / size_of::<Upload>()
    {
        return 0;
    }
    // SAFETY: validity, alignment, exclusivity and lifetime are part of the ABI.
    let (uploads, counts) = unsafe { (std::slice::from_raw_parts(packets, n), &mut *counts) };
    // Reject the *whole* batch before the first side effect. Retrying the
    // x64 path after a partially recorded overlap would change write order.
    if uploads.iter().any(|c| {
        c.to == 0
            || c.from == 0
            || c.class >= COPY_CLASSES
            || c.len == 0
            || c.at.checked_add(c.len).is_none()
            || c.offset.checked_add(c.len).is_none()
    }) {
        return 0;
    }
    // SAFETY: the list is a borrowed COM interface, not an owned reference.
    let list = unsafe { ID3D12GraphicsCommandList::from_raw_borrowed(&raw) }.unwrap();
    let get = |i: usize| uploads[i];
    let plan = copy_stream::prepare(n, get);
    plan.emit(get, |i, at, offset, len| {
        let c = uploads[i];
        let dst = c.to as *mut std::ffi::c_void;
        let src = c.from as *mut std::ffi::c_void;
        // SAFETY: same planner as the host. Adjacent ranges only merge
        // for identical resource pairs, offsets and upload classes.
        unsafe {
            list.CopyBufferRegion(
                ID3D12Resource::from_raw_borrowed(&dst).unwrap(),
                at,
                ID3D12Resource::from_raw_borrowed(&src).unwrap(),
                offset,
                len,
            );
        }
        counts[2 * c.class] = counts[2 * c.class].wrapping_add(1);
        counts[2 * c.class + 1] = counts[2 * c.class + 1].wrapping_add(len);
    });
    1
}

#[cfg(all(test, target_arch = "x86_64"))]
#[test]
#[ignore = "run alone with the ARM64EC renderer DLL under CrossArch"]
fn native_upload_readback() {
    larp_arm64ec::enable().expect("load the private renderer DLL");
    let record = larp_arm64ec::kernels()
        .unwrap()
        .record_uploads
        .expect("native encoder");
    let host = host().expect("D3DMetal host");
    const SIZE: usize = 256 * 1024;
    let (src, data) = host.upload_buffer(Pool::Upload, SIZE as u64).unwrap();
    let dst = host.read_back_buffer(Pool::ReadBack, SIZE as u64).unwrap();
    let bytes: Vec<_> = (0..SIZE).map(|i| ((i * 37) ^ (i >> 7)) as u8).collect();
    // SAFETY: exclusive new mapping with exactly SIZE writable bytes.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, SIZE) };
    let mut expected = vec![0u8; SIZE];
    let mut copies = Vec::new();
    let mut push = |offset: usize, at: usize, len: usize, class| {
        expected[at..at + len].copy_from_slice(&bytes[offset..offset + len]);
        copies.push(CopyUp {
            from: &src,
            to: &dst,
            class,
            at: at as u64,
            offset: offset as u64,
            len: len as u64,
        });
    };
    for i in 0..32 {
        push(i * 8192, i * 8192, 8192, CopyClass::Heap);
    }
    let mut batch = CopyBatch::new();
    assert!(batch.record_native(host, &copies, false, record));
    assert_eq!(batch.counts, [1, SIZE as u64, 0, 0, 0, 0, 0, 0]);
    // Use a second, separate list for overlapping uploads. Compare against
    // chronological CPU writes, including gaps, split spans and class totals.
    let number = FINISHED.load(Ordering::Acquire) + 1;
    // On failure keep the resources until the isolated test process
    // exits. A timeout does not mean the GPU has stopped using either.
    let hold = std::mem::ManuallyDrop::new((src.clone(), dst.clone()));
    batch.flush(host, number);
    let mut mixed = Vec::new();
    for i in 0..512 {
        for (offset, at, len, class) in [
            (i * 128, i * 512, 480, CopyClass::Object),
            (SIZE / 2 + i * 128, i * 512 + 8, 48, CopyClass::Pieces),
        ] {
            expected[at..at + len].copy_from_slice(&bytes[offset..offset + len]);
            mixed.push(CopyUp {
                from: &src,
                to: &dst,
                class,
                at: at as u64,
                offset: offset as u64,
                len: len as u64,
            });
        }
    }
    let recorded = batch.record_native(host, &mixed, false, record);
    let counts = batch.counts;
    batch.publish(host, number);
    let sent = host.copy_sent.load(Ordering::Acquire);
    assert!(sent > 0);
    let start = std::time::Instant::now();
    // SAFETY: both resources live until the fence covers both lists.
    unsafe {
        while host.copy_fence.GetCompletedValue() < sent {
            assert!(start.elapsed().as_secs() < 15, "copy queue timeout");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        host.device.GetDeviceRemovedReason().unwrap();
        drop(std::mem::ManuallyDrop::into_inner(hold));
        assert!(recorded);
        assert_eq!(counts, [0, 0, 1024, 512 * 432, 0, 0, 512, 512 * 48]);
        let mut ptr = std::ptr::null_mut();
        dst.Map(0, None, Some(&mut ptr)).unwrap();
        assert!(!ptr.is_null());
        let readback = std::slice::from_raw_parts(ptr.cast::<u8>(), SIZE);
        let mismatch = readback.iter().zip(expected).position(|(a, b)| *a != b);
        dst.Unmap(0, None);
        assert_eq!(mismatch, None, "first incorrect byte");
    }
}
