// The x64 process hands over whole batches, never one translated call per
// block or descriptor. Pointers are borrowed until return, no staging copy.
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include "libdeflate.h"

#define EXPORT __declspec(dllexport)

// Adapted from PengVIn's descriptor kernels. One translated call snapshots
// up to 32 live slots. Rust owns retries (including parking behind a writer)
// and handles unaligned slots, so neither case needs a native spin loop.
typedef uint64_t record_pair __attribute__((vector_size(16), may_alias));
EXPORT uint32_t vodka_snapshot_v1(const void *input, uint64_t base, uint32_t index_mask,
                                  uint64_t *out, size_t n, const uint8_t *stripes) {
    const uint64_t *seq[32];
    uint64_t before[32];
    uint32_t retry = 0;
    if (n > 32) return UINT32_MAX;
    for (size_t i = 0; i < n; ++i) {
        uint64_t h;
        if (base) {
            uint64_t delta = (uint64_t)(((const uint32_t *)input)[i] & index_mask) << 5;
            h = base + delta;
            if (h < base) h = 0;
        } else {
            h = ((const uint64_t *)input)[i];
        }
        seq[i] = NULL;
        if (!h || h > UINT64_MAX - 31) {
            memset(out + 4*i, 0, 32);
            continue;
        }
        uint64_t slot = h >> 5;
        size_t stripe = (slot ^ (slot >> 12) ^ (slot >> 24)) & 4095;
        const uint64_t *counter = (const uint64_t *)(stripes + stripe * 128);
        uint64_t stamp = __atomic_load_n(counter, __ATOMIC_ACQUIRE);
        if ((h & 15) || (stamp & 0xffff)) {
            retry |= 1u << i;
            continue;
        }
        seq[i] = counter;
        before[i] = stamp;
        // Preserve the two whole, volatile loads of read_words::<8>.
        // Treat the guest payload as externally modified memory, never as a
        // stable C object. Do not let the optimizer split or hoist either load.
        record_pair words[2];
        __asm__ volatile("ldr %q0, [%2]\n\tldr %q1, [%2, #16]"
                         : "=&w"(words[0]), "=&w"(words[1]) : "r"(h) : "memory");
        memcpy(out + 4*i, words, sizeof(words));
    }
    __atomic_thread_fence(__ATOMIC_ACQUIRE);
    for (size_t i = 0; i < n; ++i) {
        if (seq[i] && __atomic_load_n(seq[i], __ATOMIC_RELAXED) != before[i])
            retry |= 1u << i;
    }
    return retry;
}

EXPORT uint64_t vodka_table_hash_v1(uint64_t layout, uint32_t count, const uint32_t *entries,
                                     const uint64_t *records, size_t n, uint32_t shape) {
    uint64_t h = layout ^ count;
    const uint64_t k = 0x9e3779b97f4a7c15ULL;
    for (size_t i = 0; i < n; ++i) {
        h = (h ^ (entries[i] & shape)) * k;
        for (size_t j = 0; j < 4; ++j) h = (h ^ records[4*i + j]) * k;
    }
    return h ^ (h >> 32);
}

EXPORT void *vodka_alloc_v1(void) { return libdeflate_alloc_decompressor(); }
EXPORT void vodka_free_v1(void *d) { libdeflate_free_decompressor(d); }
EXPORT int vodka_zlib_v1(void *d, const void *src, size_t n, void *dst, size_t cap,
                         size_t *written) {
    size_t consumed;
    return libdeflate_zlib_decompress_ex(d, src, n, dst, cap, &consumed, written);
}

// Decode immutable descriptor layouts a run at a time. The largest
// index tells the caller whether to use its malformed-layout fallback.
EXPORT uint32_t vodka_decode_v1(const uint8_t *words, uint32_t *dst,
                                size_t a, size_t b, size_t c) {
    const size_t sizes[] = {a, b, c};
    uint32_t highest = 0;
    for (unsigned kind = 0; kind < 3; ++kind) {
        for (size_t i = 0; i < sizes[kind]; ++i) {
            uint32_t word;
            memcpy(&word, words + 4*i, 4);
            uint32_t index = (word >> 16) & 0x3ff;
            highest = index > highest ? index : highest;
            dst[i] = index | (kind << 16);
        }
        words += sizes[kind] * 4;
        dst += sizes[kind];
    }
    return highest;
}

// Only complete thin macro-tiles reach here. The validated layout supplies
// the per-axis byte offsets. Specialize fixed-width loads and stores so
// clang can use NEON without assuming alignment on the upload buffer.
#define DEFINE_STRIPS(name, rows, width, reverse)                                 \
static void name(const uint8_t *src, uint8_t *dst, size_t pitch, size_t tiles,    \
                 size_t columns, size_t height, const uint16_t *x, const uint32_t *y) { \
    const size_t strip = (rows) * (width);                                        \
    const size_t block = columns * height * (width);                              \
    for (size_t t = 0; t < tiles; ++t) {                                         \
        for (size_t r = 0; r < height; r += (rows)) {                           \
            for (size_t c = 0; c < columns; ++c) {                               \
                const size_t off = t * block + (y[r] | (size_t)x[c] * strip);    \
                const size_t lin = r * pitch + (t * columns + c) * (width);       \
                for (unsigned k = 0; k < (rows); ++k) {                          \
                    if (reverse) memcpy(dst + off + k*(width), src + lin + k*pitch, width); \
                    else memcpy(dst + lin + k*pitch, src + off + k*(width), width); \
                }                                                                \
            }                                                                    \
        }                                                                        \
    }                                                                            \
}
DEFINE_STRIPS(read4, 4, 16, 0)
DEFINE_STRIPS(read2, 2, 16, 0)
DEFINE_STRIPS(read32, 2, 32, 0)
DEFINE_STRIPS(write4, 4, 16, 1)
DEFINE_STRIPS(write2, 2, 16, 1)
DEFINE_STRIPS(write32, 2, 32, 1)

EXPORT void vodka_strips_v1(const uint8_t *src, uint8_t *dst, size_t pitch, size_t tiles,
                            size_t columns, size_t height, const uint16_t *x, const uint32_t *y,
                            uint32_t mode) {
    typedef void (*kernel)(const uint8_t *, uint8_t *, size_t, size_t, size_t, size_t,
                           const uint16_t *, const uint32_t *);
    static kernel const ops[] = {read4, read2, read32, write4, write2, write32};
    ops[mode](src, dst, pitch, tiles, columns, height, x, y);
}

// Borrow only immutable snapshots, never faultable title addresses. Adapted
// from PengVIn's NEON batch prototype. The destination is one mapped cut.
#include <arm_neon.h>
typedef struct {
    const uint8_t *src;
    size_t offset, len;
} VodkaSpan;

EXPORT int vodka_scatter_copy_v1(uint8_t *dst, size_t capacity, const VodkaSpan *spans, size_t count) {
    size_t end = 0;
    for (size_t i = 0; i < count; ++i) {
        VodkaSpan s = spans[i];
        if (s.offset < end || s.offset > capacity || s.len > capacity - s.offset) return 0;
        end = s.offset + s.len;
    }
    for (size_t i = 0; i < count; ++i) {
        VodkaSpan s = spans[i];
        uint8_t *out = dst + s.offset;
        while (s.len >= 64) {
            uint8x16_t a = vld1q_u8(s.src), b = vld1q_u8(s.src + 16);
            uint8x16_t c = vld1q_u8(s.src + 32), d = vld1q_u8(s.src + 48);
            vst1q_u8(out, a);
            vst1q_u8(out + 16, b);
            vst1q_u8(out + 32, c);
            vst1q_u8(out + 48, d);
            s.src += 64;
            out += 64;
            s.len -= 64;
        }
        if (s.len) memcpy(out, s.src, s.len);
    }
    return 1;
}

// Preserve byte ownership. Coarsening to a 16-byte dirty mask would
// overwrite CPU edits to the unchanged bytes between two GPU writes.
EXPORT size_t vodka_diff_runs_v1(const uint8_t *a, const uint8_t *b, size_t len,
                                 size_t (*runs)[2], size_t cap) {
    size_t pos = 0, count = 0;
    while (pos < len) {
        while (len - pos >= 64) {
            uint8x16_t diff = vdupq_n_u8(0);
            for (size_t k = 0; k < 64; k += 16)
                diff = vorrq_u8(diff, veorq_u8(vld1q_u8(a + pos + k), vld1q_u8(b + pos + k)));
            if (vmaxvq_u32(vreinterpretq_u32_u8(diff))) break;
            pos += 64;
        }
        while (pos < len && a[pos] == b[pos]) ++pos;
        if (pos == len) break;
        if (count == cap) return cap + 1;
        const size_t first = pos;
        while (pos < len && a[pos] != b[pos]) ++pos;
        runs[count][0] = first;
        runs[count++][1] = pos - first;
    }
    return count;
}
