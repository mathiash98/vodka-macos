//! WinMac-16GB's constant fallback for indirect diffuse light (ambient.rs and
//! ambient_set.rs, GPL-3.0). Run only when explicitly selected with RT off.
//! Read the depth the resolve just used, and replace the probe history in
//! place before the title consumes it. No texture references cross frames.
use std::sync::{Arc, Mutex, Once, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use crate::host::{Host, HostList};
use crate::resource::HostTexture;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Role {
    Diffuse,
    Reflections,
}

impl Role {
    // Locations from WinMac's ambient_set, in (root slot, dword offset).
    // The caller additionally checks the translated shader's actual bindings.
    pub(crate) fn output(self) -> (u8, u32) {
        match self {
            Self::Diffuse => (1, 176),
            Self::Reflections => (1, 40),
        }
    }
}

pub(crate) const DEPTH: (u8, u32) = (0, 464);

fn identify(container: &[u8]) -> Option<Role> {
    let contains = |b: &[u8]| container.windows(b.len()).any(|w| w == b);
    if contains(b"CS_ScreenProbes_TemporalResolve") {
        Some(Role::Diffuse)
    } else if contains(b"CS_UpdateHistory") {
        Some(Role::Reflections)
    } else {
        None
    }
}

pub(crate) fn role(bytes: &[u8], hash: &str) -> Option<Role> {
    let pass = PASS.get()?.as_ref()?;
    let role = identify(bytes)?;
    if role == Role::Reflections && pass.reflect <= 0.0 {
        return None;
    }
    tracing::info!(hash, ?role, "ambient light: matched compute program");
    Some(role)
}

const SLOTS: u32 = 256;
const WORDS: usize = 12;
struct Pass {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
    views: ID3D12DescriptorHeap,
    step: u32,
    level: f32,
    reflect: f32,
    floor: f32,
    shade: f32,
    free: Mutex<Vec<u32>>,
}

static PASS: OnceLock<Option<Pass>> = OnceLock::new();

// A descriptor pair cannot be rewritten until its recorded list is recycled.
struct Pair(&'static Pass, u32);
impl Drop for Pair {
    fn drop(&mut self) {
        self.0
            .free
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(self.1);
    }
}

fn setting(name: &str, fallback: f32) -> f32 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(fallback)
}

/// Create the shader-visible heap before any other thread submits a list.
pub(crate) fn prewarm(host: &Host) {
    if std::env::var("LARP_AMBIENT").as_deref() != Ok("1")
        || std::env::var("LARP_RT").as_deref() != Ok("off")
    {
        return;
    }
    PASS.get_or_init(|| {
        make(host)
            .inspect(|p| {
                tracing::info!(
                    level = p.level,
                    reflect = p.reflect,
                    floor = p.floor,
                    shade = p.shade,
                    "ambient light: LARP_AMBIENT=1, constant fallback ready"
                )
            })
            .inspect_err(|e| tracing::warn!(error = %e, "ambient light: failed to create pass"))
            .ok()
    });
}

fn make(host: &Host) -> windows::core::Result<Pass> {
    let device = &host.device;
    let code = crate::host::compile(include_str!("ambient.hlsl"), s!("main"), s!("cs_5_1"))?;
    let ranges = [
        D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
        D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
    ]
    .map(|kind| D3D12_DESCRIPTOR_RANGE {
        RangeType: kind,
        NumDescriptors: 1,
        BaseShaderRegister: 0,
        RegisterSpace: 0,
        OffsetInDescriptorsFromTableStart: D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND,
    });
    let table = D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                NumDescriptorRanges: ranges.len() as u32,
                pDescriptorRanges: ranges.as_ptr(),
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    };
    let root = crate::host::root_signature_from_params(
        device,
        &[crate::host::root_param_constants(0, WORDS as u32), table],
    )?;
    let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    let reflect = setting("LARP_AMBIENT_REFLECT", 0.5);
    // SAFETY: the root and shader are live, and the descriptor count covers all pairs.
    unsafe {
        let pso = device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: code.as_ptr().cast(),
                BytecodeLength: code.len(),
            },
            ..Default::default()
        })?;
        let views = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: kind,
            NumDescriptors: SLOTS * 2,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        })?;
        Ok(Pass {
            root,
            pso,
            views,
            step: device.GetDescriptorHandleIncrementSize(kind),
            level: setting("LARP_AMBIENT_LEVEL", 0.6),
            reflect,
            floor: setting("LARP_AMBIENT_REFLECT_FLOOR", 0.15).min(reflect),
            shade: setting("LARP_AMBIENT_SHADE", 1.0),
            free: Mutex::new((0..SLOTS).rev().collect()),
        })
    }
}

/// Keep only existing host textures. A missing view must not trigger creation
/// of a fresh texture with unknown state instead of the title's bound image.
fn texture(address: usize) -> Option<Arc<HostTexture>> {
    let held = crate::resource::held_texture(address)?;
    crate::resource::host_copy_made(held.get())
}

pub(crate) fn record(list: &HostList, role: Role, image: usize, depth: Option<usize>) -> bool {
    let Some(pass) = PASS.get().and_then(Option::as_ref) else {
        return false;
    };
    let Some(host) = crate::host::host() else {
        return false;
    };
    let Some(light) = texture(image) else {
        static WARN: Once = Once::new();
        WARN.call_once(|| tracing::warn!(?role, "ambient light: no live output texture"));
        return false;
    };
    // SAFETY: the host texture is held through inspection and recording.
    let d = unsafe { light.texture.GetDesc() };
    if d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
        || d.DepthOrArraySize != 1
        || d.SampleDesc.Count != 1
        || !d.Flags.contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
        || !(d.Format == DXGI_FORMAT_R32_TYPELESS
            || d.Format == DXGI_FORMAT_R32_UINT
            || light.casts().contains(&(DXGI_FORMAT_R32_UINT.0 as u32)))
    {
        static WARN: Once = Once::new();
        WARN.call_once(|| {
            tracing::warn!(
                ?role,
                format = d.Format.0,
                flags = d.Flags.0,
                "ambient light: incompatible output"
            )
        });
        return false;
    }
    let depth = depth.and_then(texture).filter(|t| {
        // SAFETY: a strong reference is held during inspection.
        let z = unsafe { t.texture.GetDesc() };
        z.Format == DXGI_FORMAT_R32G8X24_TYPELESS
            && z.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
            && z.DepthOrArraySize == 1
            && z.SampleDesc.Count == 1
            && (z.Width, z.Height) == (d.Width, d.Height)
    });
    let Some(index) = pass.free.lock().unwrap_or_else(|e| e.into_inner()).pop() else {
        static WARN: Once = Once::new();
        WARN.call_once(|| tracing::warn!("ambient light: descriptor pool exhausted"));
        return false;
    };
    list.hold(Box::new(Pair(pass, index)));
    list.keep(&light.texture);
    if let Some(depth) = &depth {
        list.keep(&depth.texture);
    }
    let offset = index * 2 * pass.step;
    let width = d.Width as u32;
    let height = d.Height;
    let held = if role == Role::Reflections {
        pass.reflect
    } else {
        0.0
    };
    let shade = if depth.is_some() { pass.shade } else { 0.0 };
    let words: [u32; WORDS] = [
        pass.level.to_bits(),
        1f32.to_bits(),
        0.98f32.to_bits(),
        0.94f32.to_bits(),
        shade.to_bits(),
        0.6f32.to_bits(),
        0.1f32.to_bits(),
        0.45f32.to_bits(),
        held.to_bits(),
        pass.floor.to_bits(),
        width,
        height,
    ];
    list.note_gpu_commands(|| false);
    crate::barriers::after_compute_write(list);
    // SAFETY: dispatch on the title's open list, with its UAV and depth SRV still
    // in the same layouts. The list retains both textures and the descriptor pair.
    unsafe {
        let cpu = pass.views.GetCPUDescriptorHandleForHeapStart();
        let gpu = pass.views.GetGPUDescriptorHandleForHeapStart();
        let at = D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: cpu.ptr + offset as usize,
        };
        let view = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R32_UINT,
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        host.device.CreateUnorderedAccessView(
            &light.texture,
            None::<&ID3D12Resource>,
            Some(&view),
            at,
        );
        let seen = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV {
                    MipLevels: 1,
                    ..Default::default()
                },
            },
        };
        let beside = D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: at.ptr + pass.step as usize,
        };
        host.device.CreateShaderResourceView(
            depth.as_ref().map(|t| &t.texture),
            Some(&seen),
            beside,
        );
        let l = &list.list;
        l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(&pass.pso);
        l.SetComputeRoot32BitConstants(0, WORDS as u32, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(
            1,
            D3D12_GPU_DESCRIPTOR_HANDLE {
                ptr: gpu.ptr + u64::from(offset),
            },
        );
        l.Dispatch(width.div_ceil(8), height.div_ceil(8), 1);
    }
    crate::barriers::after_compute_write(list);
    static DIFFUSE: Once = Once::new();
    static REFLECTIONS: Once = Once::new();
    match role {
        Role::Diffuse => DIFFUSE.call_once(|| {
            tracing::info!(
                width,
                height,
                shade,
                level = pass.level,
                "ambient light: diffuse pass recorded"
            )
        }),
        Role::Reflections => REFLECTIONS
            .call_once(|| tracing::info!(width, height, held, "ambient light: reflections held")),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_probe_resolve_and_history_update_are_targeted() {
        assert_eq!(
            identify(b"\0CS_ScreenProbes_TemporalResolve_Wrapped"),
            Some(Role::Diffuse)
        );
        assert_eq!(
            identify(b"CS_UpdateHistory_Wrapped"),
            Some(Role::Reflections)
        );
        assert_eq!(identify(b"CS_ScreenProbes_Gather"), None);
    }
    #[test]
    fn ambient_pass_builds() {
        if let Some(host) = crate::host::host() {
            make(host).expect("ambient light shader and descriptor heap");
        }
    }
}
