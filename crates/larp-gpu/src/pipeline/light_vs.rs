//! Zero-GS conservative light-grid vertex-shader inflation for Apple Silicon.
//!
//! The title bins lights into a 32x32-pixel (`40x23` at 720p) grid using 4 procedural
//! bounding-volume vertex shaders (`a67d0bcde30cead3` point cube, `445209c4ba12b9b4`
//! capsule box, `7f4b62129572a14d` spot frustum, `2ddb7155cc11676b` hemisphere box)
//! paired with pixel shader `5ad3a82b1c3cc63a` and `ConservativeRaster`.
//!
//! Instead of emulating conservative rasterization with a Geometry Shader (which
//! forces D3DMetal 4 into Object+Mesh emulation), we inflate each light proxy's
//! 3D radius `R` inside the vertex shader itself by `k * max(0.0, clip_w(center))`
//! (~0.5 grid cell in world space at the light's depth):
//! - 100% native Vertex -> Tiler -> Fragment hardware path (zero GS overhead).
//! - Even sub-pixel distant lamps expand to >= 1 grid cell so they never flicker
//!   between sample points.
//! - Zero light bleed: pixel shader `5ad3a82b1c3cc63a` still tests the unmodified
//!   light record from the buffer for every covered cell.
//! - Zero shader cache invalidation: runs only on these 4 VS containers at PSO
//!   creation time when `LARP_CONSERVATIVE_GRID=vs` or `hybrid` is set.

fn fail(msg: impl Into<String>) -> String {
    msg.into()
}

struct PatchSpec {
    hash: &'static str,
    /// Expected GFX10 code length (bytes).
    code_len: usize,
    /// Byte offset (after all control-flow branches, right before first use of `radius_vgpr`)
    /// where the 7 inflation instructions (32 bytes) are inserted.
    insert_at: usize,
    /// Light center `(cx, cy, cz)` base VGPR (3 consecutive VGPRs).
    center_vgpr: u8,
    /// Light radius `R` VGPR (`offset:112` load).
    radius_vgpr: u8,
    /// Unused/dead temporary VGPR at `insert_at` (within existing VGPR allocation).
    tmp_vgpr: u8,
}

const SPECS: &[PatchSpec] = &[
    // Point light (8-vertex cube): v[5:7]=center, v0=R, v8=unused everywhere.
    PatchSpec {
        hash: "a67d0bcde30cead3",
        code_len: 704,
        insert_at: 0x0148,
        center_vgpr: 5,
        radius_vgpr: 0,
        tmp_vgpr: 8,
    },
    // Capsule / line light (8-vertex oriented box): v[5:7]=center, v0=R, v20=unused everywhere.
    PatchSpec {
        hash: "445209c4ba12b9b4",
        code_len: 960,
        insert_at: 0x0184,
        center_vgpr: 5,
        radius_vgpr: 0,
        tmp_vgpr: 20,
    },
    // Spot light (9-vertex frustum): v[9:11]=center, v0=R, v18=dead after 0x01ac.
    PatchSpec {
        hash: "7f4b62129572a14d",
        code_len: 960,
        insert_at: 0x0244,
        center_vgpr: 9,
        radius_vgpr: 0,
        tmp_vgpr: 18,
    },
    // Hemisphere / half-box light: v[5:7]=center, v11=R, v20=unused everywhere.
    PatchSpec {
        hash: "2ddb7155cc11676b",
        code_len: 896,
        insert_at: 0x0180,
        center_vgpr: 5,
        radius_vgpr: 11,
        tmp_vgpr: 20,
    },
];

/// Returns true if `hash` is one of the 4 supported light-grid vertex shaders.
pub(crate) fn is_light_vs(hash: &str) -> bool {
    SPECS.iter().any(|s| s.hash == hash)
}

/// Encodes a GFX10 VOP2 instruction: `vdst = op(src0, vsrc1)`.
#[inline]
const fn vop2(opcode: u32, vdst: u8, vsrc1: u8, src0: u16) -> u32 {
    ((opcode & 0x3F) << 25) | ((vdst as u32) << 17) | ((vsrc1 as u32) << 9) | (src0 as u32 & 0x1FF)
}

/// Builds the 8-dword (32-byte) GFX10 patch sequence:
/// ```text
/// s_waitcnt  lgkmcnt(0)         ; ensure ViewProj s[0:15] is loaded
/// v_mul_f32  tmp, s3,  cx       ; tmp = ViewProj.row3.x * cx
/// v_fmac_f32 tmp, s7,  cy       ; tmp += ViewProj.row3.y * cy
/// v_fmac_f32 tmp, s11, cz       ; tmp += ViewProj.row3.z * cz
/// v_add_f32  tmp, s15, tmp      ; tmp += ViewProj.row3.w (= clip_w of center)
/// v_max_f32  tmp, 0,   tmp      ; tmp = max(0.0, clip_w)
/// v_fmac_f32 R,   k,   tmp      ; R += k * max(0.0, clip_w)
/// ```
fn build_patch_bytes(spec: &PatchSpec, k: f32) -> [u8; 32] {
    const S_WAITCNT_LGKM0: u32 = 0xBF8C_C07F;
    const OP_ADD_F32: u32 = 3;
    const OP_MUL_F32: u32 = 8;
    const OP_MAX_F32: u32 = 16;
    const OP_FMAC_F32: u32 = 43;
    const SRC_INLINE_ZERO: u16 = 128;
    const SRC_LITERAL: u16 = 255;

    let words: [u32; 8] = [
        S_WAITCNT_LGKM0,
        vop2(OP_MUL_F32, spec.tmp_vgpr, spec.center_vgpr, 3),
        vop2(OP_FMAC_F32, spec.tmp_vgpr, spec.center_vgpr + 1, 7),
        vop2(OP_FMAC_F32, spec.tmp_vgpr, spec.center_vgpr + 2, 11),
        vop2(OP_ADD_F32, spec.tmp_vgpr, spec.tmp_vgpr, 15),
        vop2(OP_MAX_F32, spec.tmp_vgpr, spec.tmp_vgpr, SRC_INLINE_ZERO),
        vop2(OP_FMAC_F32, spec.radius_vgpr, spec.tmp_vgpr, SRC_LITERAL),
        k.to_bits(),
    ];
    let mut out = [0u8; 32];
    for (i, w) in words.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

fn patch_dxil_part(dxil: &[u8], spec: &PatchSpec, k: f32) -> Result<Vec<u8>, String> {
    if dxil.len() < 0x24 || &dxil[0x18..0x1C] != b"XDAT" {
        return Err(fail("missing XDAT header"));
    }
    let count = u32::from_le_bytes(dxil[0x1C..0x20].try_into().unwrap()) as usize;
    if count > 64 {
        return Err(fail("XDAT count too large"));
    }

    let mut native_idx = None;
    for i in 0..count {
        let base = 0x24 + i * 12;
        if base + 12 > dxil.len() {
            return Err(fail("XDAT entry out of bounds"));
        }
        let kind = u32::from_le_bytes(dxil[base..base + 4].try_into().unwrap());
        if kind == 0x0d {
            native_idx = Some(i);
            break;
        }
    }
    let idx = native_idx.ok_or_else(|| fail("no native XBCH entry in XDAT"))?;
    let entry_base = 0x24 + idx * 12;
    let xbch_off = u32::from_le_bytes(dxil[entry_base + 4..entry_base + 8].try_into().unwrap()) as usize;
    let xbch_size = u32::from_le_bytes(dxil[entry_base + 8..entry_base + 12].try_into().unwrap()) as usize;
    if xbch_off + xbch_size > dxil.len() || xbch_size < 0x18 {
        return Err(fail("XBCH out of bounds"));
    }

    let xbch = &dxil[xbch_off..xbch_off + xbch_size];
    if &xbch[0..4] != b"XBCH" {
        return Err(fail("missing XBCH magic"));
    }
    let packed_size = u64::from_le_bytes(xbch[8..16].try_into().unwrap()) as usize;
    let unpacked_size = u64::from_le_bytes(xbch[16..24].try_into().unwrap()) as usize;
    if 0x18 + packed_size > xbch.len() {
        return Err(fail("XBCH packed stream out of bounds"));
    }

    let mut fssm = vec![0u8; unpacked_size];
    let (decomp, rc) = zlib_rs::decompress_slice(&mut fssm, &xbch[0x18..0x18 + packed_size], Default::default());
    if rc != zlib_rs::ReturnCode::Ok || decomp.len() != unpacked_size {
        return Err(format!("XBCH inflate failed: {rc:?}"));
    }
    if fssm.len() < 0x10 || &fssm[0..4] != b"FSSM" {
        return Err(fail("missing FSSM magic"));
    }

    let payload_off = 0x10usize;
    let vs_rec_rel = u64::from_le_bytes(fssm[payload_off + 0x28..payload_off + 0x30].try_into().unwrap()) as usize;
    if vs_rec_rel == 0xDEAD_BEEF_DEAD_BEEF {
        return Err(fail("no VS record in FSSM"));
    }
    let rec = payload_off + vs_rec_rel;
    let code_rel = u64::from_le_bytes(fssm[rec..rec + 8].try_into().unwrap()) as usize;
    let code_len = u64::from_le_bytes(fssm[rec + 8..rec + 16].try_into().unwrap()) as usize;
    if code_len != spec.code_len {
        return Err(format!("unexpected code_len {code_len} (expected {}) for {}", spec.code_len, spec.hash));
    }
    let code_start = payload_off + code_rel;
    let code_end = code_start + code_len;
    if code_end > fssm.len() {
        return Err(fail("VS code out of FSSM bounds"));
    }

    // Verify the shader ends with >= 32 bytes of trailing padding after `s_endpgm` (0xBF81_0000).
    let orig_code = &fssm[code_start..code_end];
    let endpgm_off = orig_code
        .chunks_exact(4)
        .position(|w| w == 0xBF81_0000u32.to_le_bytes())
        .ok_or_else(|| fail("s_endpgm not found in VS code"))?
        * 4;
    let patch = build_patch_bytes(spec, k);
    if spec.insert_at >= endpgm_off || endpgm_off + 4 + patch.len() > code_len {
        return Err(format!("insufficient trailing padding after s_endpgm ({endpgm_off:#x}/{code_len:#x})"));
    }

    // Shift `insert_at..endpgm_off+4` forward by 32 bytes and write the patch at `insert_at`,
    // keeping total `code_len` and `FSSM` size unchanged.
    let mut new_code = vec![0u8; code_len];
    new_code[..spec.insert_at].copy_from_slice(&orig_code[..spec.insert_at]);
    new_code[spec.insert_at..spec.insert_at + patch.len()].copy_from_slice(&patch);
    new_code[spec.insert_at + patch.len()..endpgm_off + 4 + patch.len()]
        .copy_from_slice(&orig_code[spec.insert_at..endpgm_off + 4]);
    fssm[code_start..code_end].copy_from_slice(&new_code);

    // Recompress FSSM into a new XBCH blob.
    let mut comp_buf = vec![0u8; zlib_rs::compress_bound(fssm.len())];
    let (comp, rc) = zlib_rs::compress_slice(&mut comp_buf, &fssm, zlib_rs::DeflateConfig::new(6));
    if rc != zlib_rs::ReturnCode::Ok {
        return Err(format!("XBCH deflate failed: {rc:?}"));
    }
    let new_packed_len = comp.len();

    let mut new_xbch = Vec::with_capacity(0x18 + new_packed_len);
    new_xbch.extend_from_slice(&xbch[0..8]); // "XBCH" + version
    new_xbch.extend_from_slice(&(new_packed_len as u64).to_le_bytes());
    new_xbch.extend_from_slice(&(fssm.len() as u64).to_le_bytes());
    new_xbch.extend_from_slice(comp);

    let mut out = dxil.to_vec();
    if new_xbch.len() <= xbch_size {
        out[xbch_off..xbch_off + new_xbch.len()].copy_from_slice(&new_xbch);
        out[xbch_off + new_xbch.len()..xbch_off + xbch_size].fill(0);
        out[entry_base + 8..entry_base + 12].copy_from_slice(&(new_xbch.len() as u32).to_le_bytes());
    } else {
        // Append 4-byte-aligned at the end of the DXIL part and update XDAT entry + part dword count.
        while out.len() % 4 != 0 {
            out.push(0);
        }
        let new_off = out.len();
        out.extend_from_slice(&new_xbch);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        out[entry_base + 4..entry_base + 8].copy_from_slice(&(new_off as u32).to_le_bytes());
        out[entry_base + 8..entry_base + 12].copy_from_slice(&(new_xbch.len() as u32).to_le_bytes());
        let dwords = (out.len() / 4) as u32;
        out[4..8].copy_from_slice(&dwords.to_le_bytes());
    }
    Ok(out)
}

fn rebuild_dxbc_with_dxil(container: &[u8], new_dxil: &[u8]) -> Result<Vec<u8>, String> {
    if container.len() < 32 || &container[0..4] != b"DXBC" {
        return Err(fail("not a DXBC container"));
    }
    let part_count = u32::from_le_bytes(container[28..32].try_into().unwrap()) as usize;
    if 32 + part_count * 4 > container.len() {
        return Err(fail("DXBC part table out of bounds"));
    }

    let mut parts: Vec<([u8; 4], Vec<u8>)> = Vec::with_capacity(part_count);
    let mut replaced = false;
    for i in 0..part_count {
        let off = u32::from_le_bytes(container[32 + i * 4..36 + i * 4].try_into().unwrap()) as usize;
        if off + 8 > container.len() {
            return Err(fail("DXBC part header out of bounds"));
        }
        let fourcc: [u8; 4] = container[off..off + 4].try_into().unwrap();
        let len = u32::from_le_bytes(container[off + 4..off + 8].try_into().unwrap()) as usize;
        if off + 8 + len > container.len() {
            return Err(fail("DXBC part body out of bounds"));
        }
        if &fourcc == b"DXIL" && !replaced {
            parts.push((fourcc, new_dxil.to_vec()));
            replaced = true;
        } else {
            parts.push((fourcc, container[off + 8..off + 8 + len].to_vec()));
        }
    }
    if !replaced {
        return Err(fail("DXIL part not found in container"));
    }

    let header_len = 32 + parts.len() * 4;
    let total_len: usize = header_len + parts.iter().map(|(_, d)| 8 + d.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(b"DXBC");
    out.extend_from_slice(&container[4..24]); // digest + version
    out.extend_from_slice(&(total_len as u32).to_le_bytes());
    out.extend_from_slice(&(parts.len() as u32).to_le_bytes());
    let mut cursor = header_len;
    for (_, d) in &parts {
        out.extend_from_slice(&(cursor as u32).to_le_bytes());
        cursor += 8 + d.len();
    }
    for (fourcc, d) in &parts {
        out.extend_from_slice(fourcc);
        out.extend_from_slice(&(d.len() as u32).to_le_bytes());
        out.extend_from_slice(d);
    }
    Ok(out)
}

/// Translates a light-grid vertex shader `container` with 3D world-space radius inflation
/// `R += k * max(0.0, clip_w(center))`, returning the host DXIL bytecode.
pub(crate) fn inflate_light_vs(hash: &str, container: &[u8], k: f32) -> Result<Vec<u8>, String> {
    let spec = SPECS
        .iter()
        .find(|s| s.hash == hash)
        .ok_or_else(|| format!("unsupported light VS hash {hash}"))?;
    let c = larp_shader::Container::parse(container).map_err(|e| format!("parse console VS container: {e}"))?;
    let dxil_part = c.part(larp_shader::FourCC::DXIL).ok_or_else(|| fail("missing DXIL part"))?.data;
    let patched_dxil = patch_dxil_part(dxil_part, spec, k)?;
    let patched_container = rebuild_dxbc_with_dxil(container, &patched_dxil)?;
    let host = larp_shader::emit::translate(&patched_container)
        .map_err(|e| format!("translate inflated light VS: {e}"))?;
    Ok(host.dxil)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_bytes_decode_to_expected_rdna2_sp3() {
        let spec = &SPECS[0];
        let mut code = build_patch_bytes(spec, 0.045).to_vec();
        code.extend_from_slice(&0xBF81_0000u32.to_le_bytes()); // s_endpgm
        let insns = larp_shader::gfx10::decode(&code).expect("decode patch");
        let lines: Vec<String> = insns.iter().map(|i| i.text(false)).collect();
        assert_eq!(lines[0], "s_waitcnt lgkmcnt(0)");
        assert_eq!(lines[1], "v_mul_f32 v8, s3, v5");
        assert_eq!(lines[2], "v_fmac_f32 v8, s7, v6");
        assert_eq!(lines[3], "v_fmac_f32 v8, s11, v7");
        assert_eq!(lines[4], "v_add_f32 v8, s15, v8");
        assert_eq!(lines[5], "v_max_f32 v8, 0, v8");
        assert_eq!(lines[6], "v_fmac_f32 v0, lit(0x3d3851ec), v8");
        assert_eq!(lines[7], "s_endpgm");
    }

    #[test]
    fn inflate_cached_light_vs_shaders_if_present() {
        let Some(home) = std::env::var_os("HOME") else { return };
        let path = std::path::PathBuf::from(home)
            .join(".cache/vodka-macos/cache/d3dmetal-4.0b4/pipelines/created-shaders.bin");
        let Ok(file) = std::fs::File::open(&path) else { return };
        let mut r = std::io::BufReader::new(file);
        use std::io::Read;
        let mut magic = [0u8; 8];
        if r.read_exact(&mut magic).is_err() {
            return;
        }
        let mut len_buf = [0u8; 4];
        let mut body = Vec::new();
        let mut verified = 0;
        while r.read_exact(&mut len_buf).is_ok() {
            let len = u32::from_le_bytes(len_buf) as usize;
            body.resize(len, 0);
            if r.read_exact(&mut body).is_err() {
                break;
            }
            let h = blake3::hash(&body).to_hex()[..16].to_owned();
            if is_light_vs(&h) {
                let dxil = inflate_light_vs(&h, &body, 0.045)
                    .unwrap_or_else(|e| panic!("inflate_light_vs failed for {h}: {e:#}"));
                assert!(dxil.len() > 1000 && &dxil[0..4] == b"DXBC");
                verified += 1;
                if verified == SPECS.len() {
                    break;
                }
            }
        }
        assert_eq!(verified, SPECS.len(), "expected to verify all 4 cached light VS shaders");
    }
}
