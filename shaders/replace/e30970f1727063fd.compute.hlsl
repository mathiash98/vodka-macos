// e30970f1727063fd, compute: foliage / tree 8x8 octahedral impostor billboard matrix & atlas UV setup.
// Adapted from the PengVIn macOS research shader. Keep the final row at three
// floats so the last instance never reads a fourth word beyond the source view.
//
// Interface (matches translation 1:1):
// - b0, space0: UserData (12 dwords = uint4 ud[3]):
//     ud[1].x = tab0 (cluster entry buffer at +0)
//     ud[1].y = tab1 (camera buffer at +0, u16 instIdx SRV at +32, output UAV at +64, origin CBV at +96)
//     ud[1].z = (srcBase << 16) | outBase
//     ud[1].w = (disableOctahedral << 31) | (count << 16) | clusterIdx
//     ud[2].x = (f16 scaleY << 16) | f16 scaleX
//     ud[2].y = instMatrixHeapSlot (low 27 bits)
//     ud[2].w = USER_GROUP_BASE (1D dispatch group offset)
// - t252, space1: descriptor table slot lists
// - t253, space1: per-slot raw buffer view byte shifts
// - t255, space1: per-slot raw buffer view byte strides
//
#include "view_heap_layout.hlsli"

cbuffer UserData : register(b0, space0)
{
    uint4 ud[3];
};

ByteAddressBuffer t_tables  : register(t252, space1);
ByteAddressBuffer t_shifts  : register(t253, space1);
ByteAddressBuffer t_strides : register(t255, space1);

static const uint SHIFT_MAX_SLOT = NULL_SLOT; // 999999u standard, 2097151u wide via view_heap_layout.hlsli
static const uint RAW_MAX_OFFSET = 2147483584u;

uint table_word(uint table_base, uint byte_off)
{
    return t_tables.Load(((table_base + byte_off) >> 5u) << 2u);
}

ByteAddressBuffer open_raw(uint w, out uint base_off)
{
    bool hi = (w >> 31u) != 0u;
    base_off = hi ? (w << 4u) : t_shifts.Load(min(w, SHIFT_MAX_SLOT) << 2u);
    uint slot = min(hi ? HEAP_VIEW_SLOT : w, NULL_SLOT);
    return ResourceDescriptorHeap[slot];
}

ByteAddressBuffer open_cbv(uint w, out uint base_off)
{
    bool hi = (w >> 31u) != 0u;
    base_off = hi ? (w << 4u) : 0u;
    uint slot = min(hi ? HEAP_VIEW_SLOT : w, NULL_SLOT);
    return ResourceDescriptorHeap[slot];
}

RWByteAddressBuffer open_uav(uint w, out uint base_off)
{
    bool hi = (w >> 31u) != 0u;
    base_off = hi ? (w << 4u) : t_shifts.Load(min(w, SHIFT_MAX_SLOT) << 2u);
    uint slot = min(w, NULL_SLOT);
    return ResourceDescriptorHeap[slot];
}

uint raw_off(uint base_off, uint off)
{
    uint sum = base_off + off;
    return min((sum < base_off) ? off : sum, RAW_MAX_OFFSET);
}

float3 safe_norm(float3 v)
{
    return v * rsqrt(max(dot(v, v), asfloat(0x00800000u)));
}

// The title's legacy multiplies preserve zero even for an infinite scale.
// An ordinary product here can poison the atlas coordinates of flat impostors.
float3 scale_basis(float3 v, float s)
{
#ifdef VODKA_FOLIAGE_V2
    // Flat impostors can supply an infinite scale. Mask both signs of
    // zero by bits, so the zero result doesn't depend on a fast FP compare.
    uint3 bits = asuint(v);
    uint3 product = asuint(v * s);
    return asfloat(uint3((bits.x << 1) ? product.x : 0u,
                         (bits.y << 1) ? product.y : 0u,
                         (bits.z << 1) ? product.z : 0u));
#else
    precise float3 scaled = v * s;
    return float3(v.x == 0 ? 0 : scaled.x, v.y == 0 ? 0 : scaled.y, v.z == 0 ? 0 : scaled.z);
#endif
}

#ifdef VODKA_FOLIAGE_V2
// PengVIn's second foliage experiment. Only broadcast values shared by
// the entire dispatch. The instance index and matrix remain lane-local.
#define SHARED_VALUE(value) WaveReadLaneFirst(value)
float inverse_scale(float scale, float lengthScale)
{
    bool zero = (asuint(scale) << 1) == 0u;
    float inv = WaveReadLaneFirst(rcp(zero ? 1.0f : scale));
    return zero ? asfloat(0x7f800000u) : lengthScale * inv;
}
#else
#define SHARED_VALUE(value) (value)
float inverse_scale(float scale, float lengthScale)
{
    precise float divisor = scale * rcp(lengthScale);
    return scale == 0 ? asfloat(0x7f800000u) : rcp(divisor);
}
#endif

[WaveSize(32)]
[numthreads(32, 1, 1)]
void main(uint3 gid : SV_GroupID, uint3 gtid : SV_GroupThreadID)
{
    const uint tid = ((gid.x + ud[2].w) << 5u) + gtid.x;
    const uint packedInfo = ud[1].w;
    const uint count = (packedInfo >> 16u) & 0x7FFFu;
    if (tid >= count)
    {
        return;
    }

    const uint tab0 = ud[1].x;
    const uint tab1 = ud[1].y;
    const uint bases = ud[1].z;
    const uint scalePacked = ud[2].x;
    const bool useOctahedral = ((packedInfo >> 31u) == 0u);

    // 1. Uniform descriptor lookups (wave-invariant).
    const uint wIdx  = WaveReadLaneFirst(table_word(tab1, 32u));
    const uint wOut  = WaveReadLaneFirst(table_word(tab1, 64u));
    const uint wOrig = WaveReadLaneFirst(table_word(tab1, 96u));
    const uint wClus = WaveReadLaneFirst(table_word(tab0, 0u));

    uint idxBase, origBase, clusBase, outBase;
    ByteAddressBuffer   idxBuf  = open_raw(wIdx,  idxBase);
    ByteAddressBuffer   origBuf = open_cbv(wOrig, origBase);
    ByteAddressBuffer   clusBuf = open_raw(wClus, clusBase);
    RWByteAddressBuffer outBuf  = open_uav(wOut,  outBase);
#ifdef VODKA_FOLIAGE_V2
    idxBase = WaveReadLaneFirst(idxBase);
    origBase = WaveReadLaneFirst(origBase);
    clusBase = WaveReadLaneFirst(clusBase);
    outBase = WaveReadLaneFirst(outBase);
#endif

    // 2. Per-thread 16-bit instance index.
    const uint srcElem = (bases >> 16u) + tid;
    const uint idxWord = idxBuf.Load(raw_off(idxBase, (srcElem << 1u) & ~3u));
    const uint instIdx = ((srcElem & 1u) != 0u) ? (idxWord >> 16u) : (idxWord & 0xFFFFu);

    // 3. Wave-uniform cluster bounds, mode, and origin cell.
    const uint clusByteOff = (packedInfo & 0xFFFFu) << 6u;
    const float4 clusVec = SHARED_VALUE(asfloat(clusBuf.Load4(min(clusBase + clusByteOff, RAW_MAX_OFFSET))));
    const uint clusFlags = SHARED_VALUE(clusBuf.Load(min(clusBase + (clusByteOff | 24u), RAW_MAX_OFFSET)));
    const uint mode = (clusFlags >> 16u) & 0xFFu;

    const uint4 origRaw = SHARED_VALUE(origBuf.Load4(origBase + 208u));
    const float3 origPos = asfloat(origRaw.xyz);
    const int origCellX = (asint(origRaw.w << 16u) >> 16);
    const int origCellY = (asint(origRaw.w) >> 16);

    // 4. Instance 3x4 matrix + two scale floats from heap slot ud[2].y (3x Load4 + Load3).
    const uint matSlot = min(ud[2].y & 0x07FFFFFFu, TITLE_LIMIT);
    const uint matStride = SHARED_VALUE(t_strides.Load(matSlot << 2u) & 0x3FFFFFFFu);
    const uint matShift  = SHARED_VALUE(t_shifts.Load(matSlot << 2u));
    ByteAddressBuffer matBuf = ResourceDescriptorHeap[matSlot];

    const uint matOff = instIdx * matStride;
    const float4 row0 = asfloat(matBuf.Load4(raw_off(matShift, matOff)));
    const float4 row1 = asfloat(matBuf.Load4(raw_off(matShift, matOff + 16u)));
    const float4 row2 = asfloat(matBuf.Load4(raw_off(matShift, matOff + 32u)));
    const float3 row3 = asfloat(matBuf.Load3(raw_off(matShift, matOff + 48u)));

    // Transform cluster center by instance 3x4 matrix and wrap relative to 32m cell origin.
#ifdef VODKA_FOLIAGE_V2
    const float3 worldPos = mad(clusVec.z, row2.xyz, mad(clusVec.y, row1.xyz, clusVec.x * row0.xyz))
                          + float3(row0.w, row1.w, row2.w);
#else
    const float3 worldPos = float3(
        clusVec.x * row0.x + clusVec.y * row1.x + clusVec.z * row2.x + row0.w,
        clusVec.x * row0.y + clusVec.y * row1.y + clusVec.z * row2.y + row1.w,
        clusVec.x * row0.z + clusVec.y * row1.z + clusVec.z * row2.z + row2.w
    );
#endif
    const float2 cell = trunc(worldPos.xy * 0.03125f);
    const float3 relPos = float3(
        (worldPos.x - origPos.x) - 32.0f * cell.x + 32.0f * (cell.x - float(origCellX)),
        (worldPos.y - origPos.y) - 32.0f * cell.y + 32.0f * (cell.y - float(origCellY)),
        worldPos.z - origPos.z
    );

    const float3 axis0 = safe_norm(row0.xyz);
    const float3 axis1 = safe_norm(row1.xyz);
    const float3 axis2 = safe_norm(row2.xyz);

    float3 refAxis;
    if (mode == 0u)      refAxis = axis0;
    else if (mode == 1u) refAxis = axis1;
    else if (mode == 2u) refAxis = axis2;
    else                 refAxis = relPos;

    const float diam = clusVec.w + clusVec.w;
    const float invSX = inverse_scale(f16tof32(scalePacked & 0xFFFFu) * diam, row3.x);
    const float invSY = inverse_scale(f16tof32(scalePacked >> 16u) * diam, row3.z);

    // 5. Select 8x8 octahedral impostor cell (cellU, cellV in 0..7).
    float cellU = (mode == 1u) ? 7.0f : 0.0f;
    float cellV = 0.0f;
    if (useOctahedral)
    {
        const uint wCam = WaveReadLaneFirst(table_word(tab1, 0u));
        uint camBase;
        ByteAddressBuffer camBuf = open_raw(wCam, camBase);
        const float3 camDir = SHARED_VALUE(asfloat(camBuf.Load3(SHARED_VALUE(camBase) + 272u)));

        const float lx = -dot(axis0, camDir);
        const float ly = -dot(axis1, camDir);
        const float lz = saturate((-dot(axis2, camDir) + asfloat(0x3D924925u)) * asfloat(0x3F6EEEEFu));
        const float3 local = float3(lx, ly, lz);
        const float3 lv = scale_basis(local, rsqrt(dot(local, local)));
        const float l1 = rcp(abs(lv.x) + abs(lv.y) + lv.z);
        const float u = saturate(0.5f * ((lv.x * l1 + 1.0f) + lv.y * l1));
        const float v = saturate(0.5f * ((1.0f - lv.x * l1) + lv.y * l1));

        const float fu = floor(u * 7.0f);
        const float fv = floor(v * 7.0f);
        const float fu1 = fu + 1.0f;
        const float fv1 = fv + 1.0f;
        const float du = u * 7.0f - fu;
        const float dv = v * 7.0f - fv;

        // Keep the original atlas diagonal and tie order. For example,
        // du=1/4 and dv=1/8 choose (fu+1,fv). Testing du+dv<=1 instead
        // would select (fu,fv) and can pop between tree images in motion.
        const float midU = 0.5f * (fu + fu1);
        const float midV = 0.5f * (fv + fv1);
        const float halfU = fu1 - midU;
        const float halfV = fv - midV;
        const float side = (u * 7.0f - midU) * (-halfU) + (v * 7.0f - midV) * halfV;

        const bool upper = (side >= 0.0f);
        const float b0 = upper ? dv : du;
        const float b1 = upper ? du : dv;
        const float w0 = (side < 0.0f) ? (1.0f - b0) : b0;
        const float w1 = (side < 0.0f) ? (1.0f - b1) : b1;
        const float w2 = 1.0f - (w0 + w1);
        const float wMax = max(max(w1, w2), max(0.0f, w0));

        const float diagU = midU + ((side < 0.0f) ? halfU : -halfU);
        const float diagV = midV + ((side < 0.0f) ? -halfV : halfV);

        if (w1 == wMax)      { cellU = fu1;   cellV = fv;    }
        else if (w0 == wMax) { cellU = fu;    cellV = fv1;   }
        else                 { cellU = diagU; cellV = diagV; }
    }

    // 6. Reconstruct impostor billboard tangent basis & write 2x float4 (32 bytes) to output UAV.
    const float octX = (cellU - cellV) * asfloat(0x3E124925u);
    const float octY = (cellU + cellV) * asfloat(0x3E124925u) - 1.0f;
    const float octZ = (1.0f - (abs(octX) + abs(octY))) * asfloat(0x3F924925u) + asfloat(0xBE124925u);
    const float3 octDir = safe_norm(float3(octX, octY, octZ));

#ifdef VODKA_FOLIAGE_V2
    const float3 viewFwd   = mad(octDir.z, axis2, mad(octDir.y, axis1, octDir.x * axis0));
#else
    const float3 viewFwd   = octDir.x * axis0 + octDir.y * axis1 + octDir.z * axis2;
#endif
    const float3 rightNorm = safe_norm(cross(refAxis, viewFwd));
    const float3 rightV    = scale_basis(rightNorm, invSX);
    const float3 upV       = scale_basis(cross(rightNorm, viewFwd), invSY);

    const int cellIdx = int(cellV * 8.0f + cellU);
    const float tileX = float(cellIdx & 7) + 0.5f;
    const float tileY = float(cellIdx >> 3) + 0.5f;

    const float4 out0 = float4(rightV.x, rightV.y, rightV.z, tileX - dot(relPos, rightV)) * 0.125f;
    const float4 out1 = float4(upV.x,    upV.y,    upV.z,    tileY - dot(relPos, upV))    * 0.125f;

    const uint outByte = ((bases & 0xFFFFu) + instIdx) << 5u;
    outBuf.Store4(min(outBase + outByte,        RAW_MAX_OFFSET), asuint(out0));
    outBuf.Store4(min(outBase + (outByte | 16u), RAW_MAX_OFFSET), asuint(out1));
}
