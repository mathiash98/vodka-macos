//! Optional, recording-local reductions of RT preparation work on D3DMetal.
//! Neither changes the acceleration-structure descriptors' sizes or order.

use super::*;

fn saved(counter: &AtomicU64, pass: &'static str, dispatches: u64) {
    let old = counter.fetch_add(dispatches, Ordering::Relaxed);
    let total = old.saturating_add(dispatches);
    if old.leading_zeros() != total.leading_zeros() {
        tracing::info!(pass, dispatches_saved = total, "macOS ray tracing: redundant dispatches skipped");
    }
}

pub(super) fn note_decode() {
    static SAVED: AtomicU64 = AtomicU64::new(0);
    saved(&SAVED, "input decode", 1);
}

// Include the root view's alignment bias and dword loads at the tail.
// Bail out on address wrap, a shader offset beyond 32 bits, or aliasing.
fn separate(src: u64, bytes: u64, output: u64, size: u64) -> bool {
    src >= 16 && output != 0 && bytes > 0 && bytes <= u64::from(u32::MAX) - 16
        && disjoint_copy(src & !15, ((src & 15) + bytes).next_multiple_of(4), output, size)
}

pub(super) fn decodes(jobs: &[Job], output: u64, size: u64) -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| larp_core::host::on_macos() && std::env::var("LARP_MACOS_RT_REUSE").as_deref() == Ok("1"))
        && jobs.iter().all(|job| {
            job.decodes.iter().all(|&(_, (src, bias), _, _, bytes)| {
                bytes >= 12 && bias < 16 && separate(src, bias + u64::from(bytes), output, size)
            }) && job.positions.iter().all(|&(_, (src, bias), vertices, stride)| {
                let last = u64::from(vertices.saturating_sub(1)) * u64::from(stride);
                vertices > 0 && bias < 16 && separate(src, bias + HEADER + last + 8, output, size)
            })
        })
}

// The position-copy shader reads only these three views. Check every
// intervening geometry too, not just the two writes to the same range.
fn outside_pool(d: &D3D12_RAYTRACING_GEOMETRY_DESC, pool: u64, size: u64) -> bool {
    if d.Type != D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES {
        return false;
    }
    if triangles_of(d) == 0 {
        return true; // Only the geometry header is written.
    }
    // SAFETY: the descriptor type was checked above.
    let t = unsafe { d.Anonymous.Triangles };
    let v = t.VertexBuffer;
    let outside = |address, bytes| separate(address, bytes, pool, size);
    v.StrideInBytes <= u64::from(u32::MAX)
        && outside(v.StartAddress, u64::from(t.VertexCount - 1) * v.StrideInBytes + 16)
        && (t.Transform3x4 == 0 || outside(t.Transform3x4, 48))
        && match t.IndexFormat {
            DXGI_FORMAT_UNKNOWN => true,
            DXGI_FORMAT_R16_UINT => outside(t.IndexBuffer, u64::from(t.IndexCount) * 2),
            DXGI_FORMAT_R32_UINT => outside(t.IndexBuffer, u64::from(t.IndexCount) * 4),
            _ => false,
        }
}

/// No pool reads occur between these writes. TRIANGLES writes every header
/// dword and all 36 bytes per triangle, so only a full overwrite of the same
/// allocation and shape can supersede an earlier dispatch. Keep the final
/// Arc (including its sparse mapping) and preserve order among survivors.
fn remove_overwritten<R>(
    writes: &mut Vec<(usize, Arc<R>)>,
    shape: impl Fn(usize) -> (usize, u64),
) -> u64 {
    let mut last = crate::host::FastMap::default();
    let mut removed = 0;
    writes.reverse();
    writes.retain(|(k, range)| {
        let layout = shape(*k);
        if last.insert(Arc::as_ptr(range) as usize, layout) == Some(layout) {
            removed += layout.0 as u64;
            return false;
        }
        true
    });
    writes.reverse();
    removed
}

pub(super) fn copies(copies: &Copies, jobs: &[Job], writes: &mut Vec<(usize, Arc<Range>)>) {
    static ON: OnceLock<bool> = OnceLock::new();
    static SAVED: AtomicU64 = AtomicU64::new(0);
    if !*ON.get_or_init(|| larp_core::host::on_macos() && std::env::var("LARP_MACOS_RT_COPIES").as_deref() == Ok("1"))
        || !writes.iter().all(|(k, range)| {
            let g = &jobs[*k].geometries;
            !range.array && !g.is_empty() && copy_len(g).0 <= range.len
                && range.at.checked_add(range.len).is_some_and(|end| end <= copies.size)
                && g.iter().all(|d| outside_pool(d, copies.gpu, copies.size))
        })
    {
        return;
    }
    let removed = remove_overwritten(writes, |k| {
        let g = &jobs[k].geometries;
        (g.len(), copy_len(g).1)
    });
    if removed != 0 {
        saved(&SAVED, "position copies", removed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_reuse_is_opt_in_exact_and_local_to_the_recording() {
        for enabled in [false, true] {
            let mut decoder = LastDecode::new(enabled);
            let key = [512, 12, 8, 0];
            let mut calls = 0;
            for (src, out) in [(0x1000, 0x8000), (0x1_0000_1000, 0x8100)] {
                assert_eq!(decoder.output(src, key, out, || calls += 1), out);
            }
            let reused = decoder.output(0x1000, key, 0x8200, || calls += 1);
            assert_eq!(reused, if enabled { 0x8000 } else { 0x8200 });
            assert_eq!(calls, if enabled { 2 } else { 3 });
            let changed = [512, 12, 4, 0];
            assert_eq!(decoder.output(0x1000, changed, 0x8300, || {}), 0x8300);
            let mut refit = LastDecode::new(enabled);
            assert_eq!(refit.output(0x1000, key, 0x9000, || {}), 0x9000);
        }
    }

    #[test]
    fn only_equal_full_writes_to_the_same_allocation_are_removed() {
        let a = Arc::new(7);
        let b = Arc::new(7);
        let mut writes = vec![
            (0, a.clone()), (1, b.clone()), (2, a.clone()), (3, a.clone()), (4, a),
        ];
        let shape = [(3, 8), (3, 8), (3, 8), (3, 9), (2, 9)];
        assert_eq!(remove_overwritten(&mut writes, |k| shape[k]), 3);
        assert_eq!(writes.iter().map(|w| w.0).collect::<Vec<_>>(), [1, 2, 3, 4]);
        assert!(Arc::ptr_eq(&writes[0].1, &b));
    }

    #[test]
    fn overlapping_inputs_and_wrapping_addresses_fail_closed() {
        assert!(!separate(u64::MAX - 10, 32, 0x8000, 0x1000));
        assert!(!separate(0x1000, u64::from(u32::MAX), 0x8000, 0x1000));
        assert!(!separate(0x7ffc, 8, 0x8000, 0x1000));
        assert!(separate(0x7ffc, 4, 0x8000, 0x1000));
        let safe = |vb, ib, tf| {
            let d = D3D12_RAYTRACING_GEOMETRY_DESC {
                Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
                Flags: Default::default(),
                Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                    Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                        VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: vb, StrideInBytes: 12 },
                        VertexCount: 3,
                        VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
                        IndexFormat: DXGI_FORMAT_R16_UINT,
                        IndexBuffer: ib,
                        IndexCount: 3,
                        Transform3x4: tf,
                    },
                },
            };
            outside_pool(&d, 0x8000, 0x1000)
        };
        assert!(safe(0x1000, 0x2000, 0));
        assert!(!safe(0x7ff0, 0x2000, 0));
        assert!(!safe(0x1000, 0x7ffc, 0));
        assert!(!safe(0x1000, 0x2000, 0x7fe0));
    }
}
