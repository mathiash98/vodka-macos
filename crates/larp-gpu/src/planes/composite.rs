//! One full-screen draw for a 2x scene and its premultiplied HUD. The
//! presenter's private textures have stable identities until resize.

use super::*;

pub(crate) struct Composite {
    pass: Pass,
    pipeline: ID3D12PipelineState,
    /// Only the midpoint's immutable table selects this pipeline.
    guard: Option<(u64, ID3D12PipelineState)>,
    tables: Vec<(ID3D12Resource, D3D12_GPU_DESCRIPTOR_HANDLE)>,
}

impl Composite {
    pub(crate) fn new(
        device: &ID3D12Device,
        format: DXGI_FORMAT,
        kept: &ID3D12Resource,
        alternate: Option<&ID3D12Resource>,
        midpoint: &ID3D12Resource,
        (hud, viewed): &(ID3D12Resource, DXGI_FORMAT),
        guard: bool,
    ) -> windows::core::Result<Self> {
        // Two real colors let us guard the midpoint without copying it
        // or saving an extra copy of each frame in a compute pass.
        let references = alternate.filter(|_| guard);
        let stride = if references.is_some() { 4 } else { 2 };
        let pass = Pass::new(device, stride, stride * if alternate.is_some() { 3 } else { 2 })?;
        let pipeline = pass.make(device, format, false, windows::core::s!("composite"))?;
        let mut guarded = None;
        let mut tables = Vec::with_capacity(3);
        for (i, source) in [kept, midpoint].into_iter().chain(alternate).enumerate() {
            let slot = stride * i as u32;
            let table = write_view(&pass, device, slot, hud, *viewed);
            write_view(&pass, device, slot + 1, source, format);
            if let Some(other) = references {
                write_view(&pass, device, slot + 2, kept, format);
                write_view(&pass, device, slot + 3, other, format);
                if source == midpoint {
                    guarded = Some((table.ptr, pass.make(device, format, false, windows::core::s!("guarded_midpoint"))?));
                }
            }
            tables.push((source.clone(), table));
        }
        Ok(Self { pass, pipeline, tables, guard: guarded })
    }

    pub(crate) fn guards_midpoint(&self) -> bool {
        self.guard.is_some()
    }

    pub(crate) fn table(&self, source: &ID3D12Resource) -> Option<D3D12_GPU_DESCRIPTOR_HANDLE> {
        self.tables.iter().find_map(|(texture, table)| (texture == source).then_some(*table))
    }

    pub(crate) fn record(
        &self,
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        size: [u32; 2],
        table: D3D12_GPU_DESCRIPTOR_HANDLE,
        sampled_hud: bool,
    ) {
        let pipeline = match &self.guard {
            Some((midpoint, pipeline)) if table.ptr == *midpoint => pipeline,
            _ => &self.pipeline,
        };
        draw(
            &self.pass,
            host,
            list,
            back,
            size,
            pipeline,
            table,
            !sampled_hud,
            sampled_hud,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::s;

    #[test]
    #[ignore = "requires native FXC"]
    fn compile_hud_and_composite_shaders() {
        for (entry, profile) in [
            (s!("corner"), s!("vs_5_1")),
            (s!("texel"), s!("ps_5_1")),
            (s!("composite"), s!("ps_5_1")),
            (s!("guarded_midpoint"), s!("ps_5_1")),
        ] {
            let code = crate::host::compile(SOURCE, entry, profile).unwrap();
            assert!(code.starts_with(b"DXBC"));
        }
    }
}
