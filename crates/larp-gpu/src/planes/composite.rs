//! One full-screen draw for a 2x scene and its premultiplied HUD. The
//! presenter's private textures have stable identities until resize.

use super::*;

pub(crate) struct Composite {
    pass: Pass,
    pipeline: ID3D12PipelineState,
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
    ) -> windows::core::Result<Self> {
        // MVFG alternates its real color to preserve the prior frame.
        // Give each source a permanent table, including the second color.
        let pass = Pass::new(device, 2, if alternate.is_some() { 6 } else { 4 })?;
        let pipeline = pass.make(device, format, false, windows::core::s!("composite"))?;
        let tables = [kept, midpoint].into_iter().chain(alternate).enumerate().map(|(i, source)| {
            let slot = 2 * i as u32;
            let table = write_view(&pass, device, slot, hud, *viewed);
            write_view(&pass, device, slot + 1, source, format);
            (source.clone(), table)
        }).collect();
        Ok(Self { pass, pipeline, tables })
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
        draw(
            &self.pass,
            host,
            list,
            back,
            size,
            &self.pipeline,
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
        ] {
            let code = crate::host::compile(SOURCE, entry, profile).unwrap();
            assert!(code.starts_with(b"DXBC"));
        }
    }
}
