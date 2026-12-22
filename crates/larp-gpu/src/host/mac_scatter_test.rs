//! Run alone with LARP_HEAP_SCATTER=1 under tools/macos/test-wine.sh.
use super::*;

#[test]
#[ignore = "requires D3DMetal with LARP_HEAP_SCATTER=1 and no other submissions"]
fn mac_scatter_round_trip() {
    assert!(larp_core::host::on_macos() && heap_scatter_on());
    let host = host().expect("D3D12");
    const SIZE: usize = 256 * 1024;
    let (dst, _heap) = host.uav_buffer_in_heap(Pool::FedHeap, SIZE as u64).unwrap();
    let readback = host.read_back_buffer(Pool::ReadBack, SIZE as u64).unwrap();
    let patterns = [0x31, 0x79].map(|seed| {
        (0..SIZE).map(|i| ((i * 37) ^ (i >> 8) ^ seed) as u8).collect::<Vec<_>>()
    });
    let sources = patterns.each_ref().map(|bytes| {
        let (buffer, data) = host.upload_buffer(Pool::Upload, SIZE as u64).unwrap();
        // SAFETY: each fresh mapping has SIZE writable bytes.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, SIZE) };
        buffer
    });
    let mut expected = vec![0u8; SIZE];
    let mut upload = |source: usize, offset: usize, at: usize, len: usize| {
        expected[at..at + len].copy_from_slice(&patterns[source][offset..offset + len]);
        CopyUp {
            class: CopyClass::Heap,
            from: &sources[source],
            to: &dst,
            offset: offset as u64,
            at: at as u64,
            len: len as u64,
        }
    };
    // Seed gaps through the copy queue. Several subsequent writes split
    // otherwise aligned spans, and the final large write spans three chunks.
    let number = FINISHED.load(Ordering::Acquire) + 1;
    host.copy_send(number, &[upload(0, 0, 0, SIZE)]);
    // The copy-only pass does not initialize HEAP_SCATTER. Follow it with
    // two real graphics preludes so both scatter batches are exercised.
    for pass in 0..3 {
        let mut batch = PreludeSends::default();
        let mut copies = Vec::new();
        for i in 0..128 {
            let at = i * 1024 + pass * 256;
            copies.push(upload(i % 2, i * 512 + 32, at, 512));
            if i % 3 == 0 {
                copies.push(upload(1 - i % 2, i * 512 + 4, at + 12, 20));
            }
        }
        copies.push(upload(pass % 2, 16, SIZE / 2, 32784));
        if pass != 0 {
            let mut submitted = host.submitted.lock().unwrap();
            assert!(host.heap_scatter_send(number, &copies, Some(&mut batch)));
            host.flush_prelude_sends(&mut submitted, &mut batch);
        } else {
            // Without a graphics prelude the host now uses the copy queue.
            assert!(!host.heap_scatter_send(number, &copies, None));
            host.copy_send(number, &copies);
        }
        // A subsequent small copy must wait for all preceding scatter writes.
        let tail = [upload(0, 16, 16 + pass * 256, 4)];
        assert!(!host.heap_scatter_send(number, &tail, None));
        if pass != 0 {
            HEAP_SCATTER.get().unwrap().as_ref().unwrap().before_heap_copy(host);
        }
        host.copy_send(number, &tail);
    }
    host.behind_copies(crate::queues::GRAPHICS);
    let device = &host.device;
    // SAFETY: sources, destination and placed heap live through this queue's
    // fence. The result is mapped only after both queues have completed.
    unsafe {
        let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
        let list: ID3D12GraphicsCommandList =
            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).unwrap();
        list.CopyBufferRegion(&readback, 0, &dst, 0, SIZE as u64);
        list.Close().unwrap();
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        host.run_own(&list, &fence, 1).unwrap();
        let start = std::time::Instant::now();
        while fence.GetCompletedValue() == 0 {
            assert!(start.elapsed().as_secs() < 15, "scatter timed out");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(fence.GetCompletedValue(), 1);
        let mut ptr = std::ptr::null_mut();
        readback.Map(0, None, Some(&mut ptr)).unwrap();
        assert!(!ptr.is_null());
        let actual = std::slice::from_raw_parts(ptr.cast::<u8>(), SIZE);
        let mismatch = actual.iter().zip(&expected).position(|(a, b)| a != b);
        readback.Unmap(0, None);
        assert_eq!(mismatch, None, "first incorrect byte");
    }
    let [ranges, dispatches, bytes] = MAC_SCATTER.each_ref().map(|c| c.load(Ordering::Relaxed));
    assert_eq!(dispatches, 4);
    assert!(ranges >= 256);
    assert_eq!(bytes, 2 * (128 * 512 + 32784));
}
