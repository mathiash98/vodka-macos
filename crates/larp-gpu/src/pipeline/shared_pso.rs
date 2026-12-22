//! Share only the immutable D3D12 object. Different title keys can produce
//! the same PSO after blend repair, topology conversion or mesh linking.
//! Binding metadata, fallback choices and the driver's blob keys stay local.

use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::AtomicU64;
use std::sync::{LazyLock, Mutex, TryLockError, Weak};

#[derive(PartialEq)]
struct Vertex {
    strip: D3D12_INDEX_BUFFER_STRIP_CUT_VALUE,
    topology: D3D12_PRIMITIVE_TOPOLOGY_TYPE,
    inputs: Vec<(CString, [u32; 6])>,
    geometry: Vec<u8>,
    node_mask: u32,
    flags: D3D12_PIPELINE_STATE_FLAGS,
}

#[derive(PartialEq)]
pub(super) struct Key {
    device: usize,
    // ROOT_CACHE interns these by device, flags, parameters and static
    // samplers and holds them alive. Include sampler placement as well.
    root: usize,
    places: Vec<u8>,
    stages: [Option<Arc<[u8]>>; 2],
    // None means the mesh stream, always triangles, with no input layout.
    vertex: Option<Vertex>,
    blend: D3D12_BLEND_DESC,
    sample_mask: u32,
    raster: [u32; 11],
    depth: D3D12_DEPTH_STENCIL_DESC,
    depth_bounds: bool,
    targets: D3D12_RT_FORMAT_ARRAY,
    depth_format: DXGI_FORMAT,
    samples: DXGI_SAMPLE_DESC,
}

impl Key {
    /// Match the final stream in mesh_pipeline or the graphics descriptor
    /// passed to the driver. D3D12 bakes culling and depth into both PSOs.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        device: usize,
        root: usize,
        places: &[u8],
        stages: [Option<Arc<[u8]>>; 2],
        g: &GraphicsState,
        sample_mask: u32,
        depth_bounds: bool,
        desc: Option<&D3D12_GRAPHICS_PIPELINE_STATE_DESC>,
    ) -> Self {
        let vertex = desc.map(|d| Vertex {
            strip: d.IBStripCutValue,
            topology: d.PrimitiveTopologyType,
            inputs: g
                .inputs
                .iter()
                .zip(&g.names)
                .take(d.InputLayout.NumElements as usize)
                .map(|(e, name)| {
                    (
                        name.clone(),
                        [
                            e.SemanticIndex,
                            e.Format.0 as u32,
                            e.InputSlot,
                            e.AlignedByteOffset,
                            e.InputSlotClass.0 as u32,
                            e.InstanceDataStepRate,
                        ],
                    )
                })
                .collect(),
            geometry: code_bytes(&d.GS).to_vec(),
            node_mask: d.NodeMask,
            flags: d.Flags,
        });
        let r = desc.map_or(g.rasterizer, |d| d.RasterizerState);
        Self {
            device,
            root,
            places: places.to_vec(),
            stages,
            vertex,
            blend: desc.map_or_else(|| host_blend(&g.blend, &g.targets), |d| d.BlendState),
            sample_mask: desc.map_or(sample_mask, |d| d.SampleMask),
            // No struct padding, borrowed pointers or float rounding in the key.
            raster: [
                r.FillMode.0 as u32,
                r.CullMode.0 as u32,
                r.FrontCounterClockwise.0 as u32,
                r.DepthBias as u32,
                r.DepthBiasClamp.to_bits(),
                r.SlopeScaledDepthBias.to_bits(),
                r.DepthClipEnable.0 as u32,
                r.MultisampleEnable.0 as u32,
                r.AntialiasedLineEnable.0 as u32,
                r.ForcedSampleCount,
                r.ConservativeRaster.0 as u32,
            ],
            depth: desc.map_or(g.depth, |d| d.DepthStencilState),
            depth_bounds,
            targets: desc.map_or(g.targets, |d| D3D12_RT_FORMAT_ARRAY {
                RTFormats: d.RTVFormats,
                NumRenderTargets: d.NumRenderTargets,
            }),
            depth_format: desc.map_or(g.depth_format, |d| d.DSVFormat),
            samples: desc.map_or(g.samples, |d| d.SampleDesc),
        }
    }

    // DXIL container headers include a checksum. Use them only to choose
    // a bucket: equality below checks every byte, including post-link code.
    fn bucket(&self) -> u64 {
        let mut h = DefaultHasher::new();
        (
            self.device,
            self.root,
            self.vertex.is_some(),
            self.sample_mask,
            self.raster,
        )
            .hash(&mut h);
        for bytes in self.stages.iter().flatten() {
            bytes.len().hash(&mut h);
            bytes[..bytes.len().min(32)].hash(&mut h);
        }
        h.finish()
    }
}

struct Slot<T> {
    // Separate from value so a DXIL trim never waits on a driver or writer.
    key: Mutex<Option<Box<Key>>>,
    retain: bool,
    value: Mutex<Option<T>>,
}

pub(super) struct Owner<T = ID3D12PipelineState> {
    _slot: Option<Arc<Slot<T>>>,
    pub(super) stage_id: usize,
}

impl<T> Owner<T> {
    fn new(slot: Option<Arc<Slot<T>>>) -> Self {
        // Two wrappers of a shared PSO can reuse the same stage allocation
        // at different times. Give each a fresh identity so promoted roots
        // cannot leak across those wrappers. Odd IDs are disjoint from the
        // aligned COM pointers used by non-shared pipelines.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        Self {
            _slot: slot,
            stage_id: NEXT.fetch_add(2, Relaxed),
        }
    }
}

struct Index<T> {
    buckets: HashMap<u64, Vec<Weak<Slot<T>>>>,
    sweep_at: usize,
    retain: bool,
}

struct Cache<T>(Mutex<Index<T>>);

impl<T: Clone> Cache<T> {
    fn new() -> Self {
        Self(Mutex::new(Index {
            buckets: HashMap::new(),
            sweep_at: 1024,
            retain: true,
        }))
    }

    fn trim(&self) {
        let buckets = {
            let mut index = self.0.lock().unwrap_or_else(|e| e.into_inner());
            // Late shader reloads must stay transient. Still coalesce workers
            // that are building the same descriptor at the same time.
            index.retain = false;
            index.sweep_at = 1024;
            std::mem::take(&mut index.buckets)
        };
        // Detach every key, including linked and geometry code, without
        // releasing the PSOs still in use. Weak<[u8]> alone would keep the
        // byte allocation of an Arc slice alive after the last strong drop.
        for slot in buckets.into_values().flatten().filter_map(|s| s.upgrade()) {
            drop(slot.key.lock().unwrap_or_else(|e| e.into_inner()).take());
        }
    }

    fn slot(&self, key: Key) -> Arc<Slot<T>> {
        let hash = key.bucket();
        let mut index = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // Keys (including shader bytes) are released with the last owner.
        // Reclaim empty buckets occasionally even if never requested again.
        if index.buckets.len() >= index.sweep_at {
            index.buckets.retain(|_, bucket| {
                bucket.retain(|slot| slot.strong_count() != 0);
                !bucket.is_empty()
            });
            index.sweep_at = (2 * index.buckets.len()).max(1024);
        }
        let retain = index.retain;
        let bucket = index.buckets.entry(hash).or_default();
        bucket.retain(|s| s.strong_count() != 0);
        if let Some(slot) = bucket
            .iter()
            .filter_map(Weak::upgrade)
            .find(|s| s.key.lock().unwrap_or_else(|e| e.into_inner()).as_deref() == Some(&key))
        {
            return slot;
        }
        let slot = Arc::new(Slot {
            key: Mutex::new(Some(Box::new(key))),
            retain,
            value: Mutex::new(None),
        });
        bucket.push(Arc::downgrade(&slot));
        slot
    }

    fn get_or_make<E>(
        &self,
        key: Key,
        worker: bool,
        make: impl FnOnce() -> Result<T, E>,
    ) -> Result<(T, Owner<T>, bool), E> {
        // Hold only this descriptor's lock during a driver call. On failure
        // the slot stays empty and a waiter can retry with its own blob.
        let slot = self.slot(key);
        let mut value = if worker {
            slot.value.lock().unwrap_or_else(|e| e.into_inner())
        } else {
            // A worker can still be fetching or queueing a blob after host
            // compilation. Never impose its writer backpressure on a draw.
            match slot.value.try_lock() {
                Ok(value) => value,
                Err(TryLockError::Poisoned(e)) => e.into_inner(),
                Err(TryLockError::WouldBlock) => {
                    return make().map(|v| (v, Owner::new(None), false));
                }
            }
        };
        let reused = value.is_some();
        let object = match value.as_ref() {
            Some(v) => v.clone(),
            None => {
                let v = make()?;
                *value = Some(v.clone());
                v
            }
        };
        drop(value);
        Ok((object, Owner::new(slot.retain.then_some(slot)), reused))
    }
}

static CACHE: LazyLock<Cache<ID3D12PipelineState>> = LazyLock::new(Cache::new);
static HITS: AtomicU64 = AtomicU64::new(0);

pub(in crate::pipeline) fn trim() {
    CACHE.trim();
}

pub(in crate::pipeline) fn hits() -> u64 {
    HITS.load(Relaxed)
}

pub(super) fn build(
    name: &str,
    shaders: &[Arc<Shader>],
    key: impl FnOnce() -> Key,
    create: impl FnOnce() -> windows::core::Result<ID3D12PipelineState>,
) -> windows::core::Result<(ID3D12PipelineState, Option<Owner>)> {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    let enabled = *ENABLED.get_or_init(|| {
        larp_core::host::on_macos()
            && std::env::var("LARP_MACOS_SHARED_PSO").as_deref() == Ok("1")
            // Preserve the per-object first bind and prebind measurements.
            && parse_bind_trace_us(std::env::var("LARP_PSO_BIND_TRACE_US").ok().as_deref()) == 0
            && std::env::var("LARP_PSO_PREBIND").as_deref() != Ok("1")
    });
    let create = || create().inspect(|pso| crate::host::name(pso, || format!("{shaders:?}")));
    if !enabled || blobs::warming() {
        return create().map(|pso| (pso, None));
    }
    let (pso, owner, reused) = CACHE.get_or_make(key(), blobs::is_pipeline_worker(), create)?;
    if reused {
        HITS.fetch_add(1, Relaxed);
        blobs::record_name(name);
    }
    Ok((pso, Some(owner)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::thread;

    fn mesh(g: &GraphicsState) -> Key {
        Key::new(
            1,
            2,
            &[1],
            [Some(Arc::from([0u8; 64])), None],
            g,
            u32::MAX,
            false,
            None,
        )
    }

    #[test]
    fn equivalent_final_mesh_states_share_despite_distinct_title_keys() {
        let title = |blend: bool| {
            let mut g = GraphicsState::default();
            g.targets.NumRenderTargets = 1;
            g.targets.RTFormats[0] = DXGI_FORMAT_R32_UINT;
            g.blend.IndependentBlendEnable = true.into();
            g.blend.RenderTarget[0].BlendEnable = blend.into();
            g
        };
        let (a, b) = (title(true), title(false));
        assert_ne!(a.describe(), b.describe());
        let cache = Cache::new();
        let (_, owner, hit) = cache
            .get_or_make(mesh(&a), true, || Ok::<_, ()>(17))
            .unwrap();
        assert!(!hit);
        let (value, second, hit) = cache.get_or_make(mesh(&b), true, || Err(())).unwrap();
        assert!(
            hit && Arc::ptr_eq(
                owner._slot.as_ref().unwrap(),
                second._slot.as_ref().unwrap()
            )
        );
        assert_eq!(value, 17);
    }

    #[test]
    fn same_bucket_requires_matching_bytes_and_fixed_state() {
        let cache = Cache::<u32>::new();
        let mut g = GraphicsState::default();
        let original = cache.slot(mesh(&g));
        let distinct = |key: Key| assert!(!Arc::ptr_eq(&original, &cache.slot(key)));
        let mut changed = mesh(&g);
        Arc::make_mut(changed.stages[0].as_mut().unwrap())[63] = 1;
        assert_eq!(
            changed.bucket(),
            original.key.lock().unwrap().as_ref().unwrap().bucket()
        );
        distinct(changed);
        distinct(Key {
            device: 3,
            ..mesh(&g)
        });
        distinct(Key {
            root: 4,
            ..mesh(&g)
        });
        distinct(Key {
            places: vec![2],
            ..mesh(&g)
        });
        distinct(Key {
            sample_mask: 1,
            ..mesh(&g)
        });
        distinct(Key {
            depth_bounds: true,
            ..mesh(&g)
        });
        g.rasterizer.DepthBiasClamp = -0.0;
        distinct(mesh(&g));
        g.rasterizer.DepthBiasClamp = 0.0;
        g.rasterizer.CullMode = D3D12_CULL_MODE_NONE;
        distinct(mesh(&g));
        g.rasterizer.CullMode = D3D12_CULL_MODE_BACK;
        g.depth.DepthEnable = false.into();
        distinct(mesh(&g));
    }

    #[test]
    fn graphics_uses_final_inputs_and_geometry_fallback() {
        let mut g = GraphicsState::default();
        g.inputs.push(D3D12_INPUT_ELEMENT_DESC::default());
        g.names.push(CString::new("POSITION").unwrap());
        let mut d = D3D12_GRAPHICS_PIPELINE_STATE_DESC::default();
        d.InputLayout.NumElements = 1;
        let key = |g: &GraphicsState, d: &D3D12_GRAPHICS_PIPELINE_STATE_DESC| {
            Key::new(1, 2, &[], [None, None], g, 0, false, Some(d))
        };
        let first = key(&g, &d);
        g.names[0] = CString::new("POSITION").unwrap();
        assert!(first == key(&g, &d));
        g.names[0] = CString::new("TEXCOORD").unwrap();
        assert!(first != key(&g, &d));
        d.InputLayout.NumElements = 0;
        let expanded = key(&g, &d);
        assert!(first != expanded);
        g.inputs[0].AlignedByteOffset = 16;
        assert!(expanded == key(&g, &d));
        let gs = [1u8, 2, 3];
        d.GS = D3D12_SHADER_BYTECODE {
            pShaderBytecode: gs.as_ptr().cast(),
            BytecodeLength: gs.len(),
        };
        assert!(expanded != key(&g, &d));
        d.GS = D3D12_SHADER_BYTECODE::default();
        assert!(expanded == key(&g, &d));
    }

    #[test]
    fn concurrent_requests_create_once_and_live_owners_bound_lifetime() {
        let cache = Cache::new();
        let start = Barrier::new(8);
        let calls = AtomicU64::new(0);
        let owners = thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        let key = mesh(&GraphicsState::default());
                        start.wait();
                        cache
                            .get_or_make(key, true, || Ok::<_, ()>(calls.fetch_add(1, Relaxed)))
                            .unwrap()
                            .1
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(calls.load(Relaxed), 1);
        let weak = Arc::downgrade(owners[0]._slot.as_ref().unwrap());
        drop(owners);
        assert!(weak.upgrade().is_none());
        let (_, _, hit) = cache
            .get_or_make(mesh(&GraphicsState::default()), true, || Ok::<_, ()>(9))
            .unwrap();
        assert!(!hit);
    }

    #[test]
    fn shared_pso_owners_do_not_alias_promoted_stage_cache_on_address_reuse() {
        let cache = Cache::new();
        let make = || {
            cache
                .get_or_make(mesh(&GraphicsState::default()), true, || Ok::<_, ()>(7))
                .unwrap()
                .1
        };
        let live = make();
        let previous = make();
        let stage_ptr = 0x5000usize;
        let old_entry = (stage_ptr, previous.stage_id);
        drop(previous);
        let next = make();
        assert!(Arc::ptr_eq(
            live._slot.as_ref().unwrap(),
            next._slot.as_ref().unwrap()
        ));
        assert_ne!(old_entry, (stage_ptr, next.stage_id));
        assert_eq!(next.stage_id & 1, 1);
    }

    #[test]
    fn trimming_drops_dxil_even_for_live_owners_and_does_not_repin_reloads() {
        let cache = Cache::new();
        let code: Arc<[u8]> = Arc::from([4u8; 256]);
        let key = || Key {
            stages: [Some(code.clone()), None],
            ..mesh(&GraphicsState::default())
        };
        let (_, live, _) = cache.get_or_make(key(), true, || Ok::<_, ()>(7)).unwrap();
        assert_eq!(Arc::strong_count(&code), 2);
        cache.trim();
        assert_eq!(Arc::strong_count(&code), 1);
        let slot = live._slot.as_ref().unwrap();
        assert!(slot.key.lock().unwrap().is_none());
        assert_eq!(*slot.value.lock().unwrap(), Some(7));

        // A late reload has its own live object but releases the lookup key
        // immediately when there is no concurrent worker sharing the slot.
        let (value, late, hit) = cache.get_or_make(key(), false, || Ok::<_, ()>(8)).unwrap();
        assert_eq!(value, 8);
        assert!(!hit && late._slot.is_none());
        assert_eq!(Arc::strong_count(&code), 1);
    }

    #[test]
    fn title_thread_bypasses_busy_worker_and_reuses_completed_object() {
        use std::sync::mpsc;
        use std::time::Duration;
        let cache = Cache::new();
        let key = || mesh(&GraphicsState::default());
        let (started, busy) = mpsc::channel();
        let (release, writer) = mpsc::channel();
        thread::scope(|scope| {
            let cache = &cache;
            let worker = scope.spawn(move || {
                blobs::waits_for_room();
                cache
                    .get_or_make(key(), blobs::is_pipeline_worker(), || {
                        started.send(()).unwrap();
                        // Simulate an occupied writer queue, bounded so a
                        // regression fails rather than hanging the test.
                        writer.recv_timeout(Duration::from_secs(2)).unwrap();
                        Ok::<_, ()>(7)
                    })
                    .unwrap()
            });
            busy.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(!blobs::is_pipeline_worker());
            let (private, owner, hit) = cache
                .get_or_make(key(), blobs::is_pipeline_worker(), || Ok::<_, ()>(8))
                .unwrap();
            assert_eq!(private, 8);
            assert!(!hit && owner._slot.is_none());
            release.send(()).unwrap();
            let (_, first, _) = worker.join().unwrap();
            let (value, second, hit) = cache.get_or_make(key(), false, || Err(())).unwrap();
            assert_eq!(value, 7);
            assert!(
                hit && Arc::ptr_eq(
                    first._slot.as_ref().unwrap(),
                    second._slot.as_ref().unwrap()
                )
            );
        });
    }

    #[test]
    fn failed_creation_is_retryable_even_with_waiters() {
        let cache = Cache::new();
        let g = GraphicsState::default();
        let waiter = cache.slot(mesh(&g));
        assert!(cache.get_or_make(mesh(&g), true, || Err(())).is_err());
        let (value, owner, hit) = cache
            .get_or_make(mesh(&g), true, || Ok::<_, ()>(9))
            .unwrap();
        assert!(Arc::ptr_eq(&waiter, owner._slot.as_ref().unwrap()));
        assert_eq!(value, 9);
        assert!(!hit);
    }
}
