// SPDX-License-Identifier: GPL-3.0-or-later
// What lies between the steps of AMD Redstone's first network when that runs on the Neural Engine (redstone-neural.h): the way found so far is made as fine as the next step
// needs it, and both pictures with their features are moved along it. On the graphics chip these are the steps 54, 83, 112 and 149 of the plan. There each of them would be
// a trip from one chip to the other and back in the middle of a picture. On the processor all of them together take less than half a millisecond at 1920x1080 (M5 Pro), and the
// numbers lie in memory both can reach. Only sums and products of FP16, on a few threads. Neither a program of AMD's nor a number of its network is in here.
#pragma once
#include <arm_neon.h>
#include <atomic>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <mach/semaphore.h>
#include <type_traits>
#include <vector>
#include "redstone-deadline.h"

namespace rsneural {

// Who calls and a few helpers do the parts of one job together. The helpers have a deadline (redstone-deadline.h), or each of the five moves of a picture would wait for the slowest of them. They sleep
// in between. One that cannot be made is not missed: the others do its share.
class Crew {
public:
    explicit Crew(unsigned threads)
    {
        if (threads < 2 || semaphore_create(mach_task_self(), &through, SYNC_POLICY_FIFO, 0)) return;
        helpers.reserve(threads - 1);
        while (helpers.size() < threads - 1) {
            Helper h{ this, 0, {} };
            if (semaphore_create(mach_task_self(), &h.begins, SYNC_POLICY_FIFO, 0)) break;
            helpers.push_back(h);                   // where it is now it stays: there is room for all of them
            if (!pthread_create(&helpers.back().thread, nullptr, works, &helpers.back())) continue;
            semaphore_destroy(mach_task_self(), h.begins);
            helpers.pop_back();
            break;
        }
    }
    ~Crew()
    {
        ends = true;
        for (Helper &h : helpers) semaphore_signal(h.begins);
        for (Helper &h : helpers) { pthread_join(h.thread, nullptr); semaphore_destroy(mach_task_self(), h.begins); }
        if (through) semaphore_destroy(mach_task_self(), through);
    }
    Crew(const Crew &) = delete;
    Crew &operator=(const Crew &) = delete;

    // what(0) to what(n - 1), each of them once, and back when all are done
    template <typename F> void all(unsigned n, F &&what)
    {
        job = [](void *of, unsigned i) { (*static_cast<std::remove_reference_t<F> *>(of))(i); };
        with = &what;
        parts = n;
        next = 0;
        for (Helper &h : helpers) semaphore_signal(h.begins);
        take();
        // Not only until the last part is done: a helper that wakes up later would take one of the next job by the numbers of this one.
        for (size_t i = 0; i < helpers.size(); i++) while (semaphore_wait(through) == KERN_ABORTED) { }
        (void)next.load();                          // all that they wrote can be read from here on
    }

private:
    struct Helper { Crew *of; semaphore_t begins; pthread_t thread; };
    std::vector<Helper> helpers;
    semaphore_t through = 0;
    std::atomic<unsigned> next{0}, parts{0};
    std::atomic<bool> ends{false};
    void (*job)(void *, unsigned) = nullptr;
    void *with = nullptr;

    void take() { for (unsigned i; (i = next.fetch_add(1)) < parts;) job(with, i); }
    static void *works(void *it)
    {
        const Helper &h = *static_cast<Helper *>(it);
        pthread_setname_np("winmac-neural-moves");
        if (!rs_deadline(1, 4)) pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
        for (;;) {
            while (semaphore_wait(h.begins) == KERN_ABORTED) { }
            if (h.of->ends) return nullptr;
            h.of->take();
            semaphore_signal(h.of->through);
        }
    }
};

// A field of FP16: channel after channel, row after row. row: numbers from one row to the next
struct Rows {
    __fp16 *at;
    size_t row;
    unsigned w, h;
    __fp16 *line(unsigned channel, unsigned y) const { return at + (size_t(channel) * h + y) * row; }
};

class Moves {
public:
    // w, h: the finest field of the first network, an eighth of the picture in whole squares of 32 points
    Moves(unsigned w, unsigned h, unsigned threads = 4) : W(w), H(h), strips(threads), crew(threads), flow(size_t(w) * h * 4), rooms(size_t(threads) * w * 18)
    {
        for (int i = 0; i < 2; i++) { eight[i].resize(size_t(w) * h * 8); ninth[i].resize(size_t(w) * h); }
    }

    // The two pictures (three channels each) and what Look has found in each of them (six channels each), kept for all three moves
    void take(const Rows &pictures, const Rows &features)
    {
        in_rows(H, [&](unsigned y, __fp16 *) {
            for (unsigned i = 0; i < 2; i++) {
                const __fp16 *c[9];
                for (unsigned k = 0; k < 9; k++) c[k] = k < 3 ? pictures.line(3 * i + k, y) : features.line(6 * i + k - 3, y);
                __fp16 *to = &eight[i][size_t(y) * W * 8];
                for (unsigned x = 0; x < W; x += 8) {
                    float16x8_t v[8];
                    for (int k = 0; k < 8; k++) v[k] = vld1q_f16(c[k] + x);
                    turn(v);
                    for (int k = 0; k < 8; k++) vst1q_f16(to + (x + unsigned(k)) * 8, v[k]);
                }
                memcpy(&ninth[i][size_t(y) * W], c[8], W * sizeof(__fp16));
            }
        });
    }

    // found: what Look gave, a quarter as wide and high as the field here. to: half as wide and high, every point the mean of the four it stands for
    void half(const Rows &found, const Rows &to)
    {
        in_rows(H / 2, [&](unsigned y, __fp16 *room) {
            for (unsigned k = 0; k < 2; k++) {
                for (unsigned c = 0; c < 4; c++) larger<4>(found, c, 2 * y + k, 4, way(c, 2 * y + k));
                __fp16 *moved[18];
                for (unsigned c = 0; c < 18; c++) moved[c] = &room[size_t(c) * W];
                move(2 * y + k, moved);
                for (unsigned c = 0; c < 18; c++) {
                    __fp16 *out = to.line(c, y);
                    for (unsigned x = 0; x < W / 2; x += 8) {
                        const float16x8_t sum = vmulq_n_f16(vpaddq_f16(vld1q_f16(moved[c] + 2 * x), vld1q_f16(moved[c] + 2 * x + 8)), 0.25f);
                        vst1q_f16(out + x, k ? vaddq_f16(vld1q_f16(out + x), sum) : sum);
                    }
                }
            }
            // The mean of four points of the finest field is the value half way between them.
            beside<2>(found, 1, y, to);
            for (unsigned c = 0; c < 4; c++) larger<2>(found, c, y, 2, to.line(28 + c, y));
        });
    }
    // found: what Flow2 gave, half as wide and high
    void full(const Rows &found, const Rows &to)
    {
        in_rows(H, [&](unsigned y, __fp16 *more) {
            for (unsigned c = 0; c < 4; c++) { larger<2>(found, c, y, 2, more); add(way(c, y), more); }
            along(y, to);
            beside<2>(found, 1, y, to);
        });
    }
    // found: what Flow3 gave
    void again(const Rows &found, const Rows &to)
    {
        in_rows(H, [&](unsigned y, __fp16 *) {
            for (unsigned c = 0; c < 4; c++) add(way(c, y), found.line(c, y));
            along(y, to);
            for (unsigned c = 0; c < 9; c++) memcpy(to.line(19 + c, y), found.line(4 + c, y), W * sizeof(__fp16));
        });
    }
    // found: what Flow4 gave. to: the way from the middle to the picture before (x, y) and to the one behind (x, y), in points of this field
    void last(const Rows &found, const Rows &to)
    {
        in_rows(H, [&](unsigned y, __fp16 *) {
            for (unsigned c = 0; c < 4; c++) { add(way(c, y), found.line(c, y)); memcpy(to.line(c, y), way(c, y), W * sizeof(__fp16)); }
        });
    }

private:
    unsigned W, H, strips;
    Crew crew;
    std::vector<__fp16> flow, eight[2], ninth[2];                       // eight: the first eight channels of a point beside each other
    std::vector<__fp16> rooms;                                          // 18 rows for each part of a job: its thread has a deadline and must not wait for memory

    __fp16 *way(unsigned c, unsigned y) { return &flow[(size_t(c) * H + y) * W]; }
    void add(__fp16 *to, const __fp16 *more) const { for (unsigned x = 0; x < W; x += 8) vst1q_f16(to + x, vaddq_f16(vld1q_f16(to + x), vld1q_f16(more + x))); }

    template <typename F> void in_rows(unsigned rows, F what)
    {
        const unsigned n = strips;
        crew.all(n, [&](unsigned i) { for (unsigned y = rows * i / n; y < rows * (i + 1) / n; y++) what(y, &rooms[size_t(i) * W * 18]); });
    }

    // Eight rows of eight become eight columns.
    static void turn(float16x8_t (&v)[8])
    {
        float16x8_t a[8], b[8];
        for (int i = 0; i < 8; i += 2) { a[i] = vtrn1q_f16(v[i], v[i + 1]); a[i + 1] = vtrn2q_f16(v[i], v[i + 1]); }
        for (int i = 0; i < 8; i += 4) for (int k = 0; k < 2; k++) {
            b[i + k] = vreinterpretq_f16_f32(vtrn1q_f32(vreinterpretq_f32_f16(a[i + k]), vreinterpretq_f32_f16(a[i + k + 2])));
            b[i + k + 2] = vreinterpretq_f16_f32(vtrn2q_f32(vreinterpretq_f32_f16(a[i + k]), vreinterpretq_f32_f16(a[i + k + 2])));
        }
        for (int i = 0; i < 4; i++) {
            v[i] = vreinterpretq_f16_f64(vtrn1q_f64(vreinterpretq_f64_f16(b[i]), vreinterpretq_f64_f16(b[i + 4])));
            v[i + 4] = vreinterpretq_f16_f64(vtrn2q_f64(vreinterpretq_f64_f16(b[i]), vreinterpretq_f64_f16(b[i + 4])));
        }
    }

    // Row y of a channel made N times as large (2 or 4), between the middles of the points, times `by`
    template <int N> static void larger(const Rows &from, unsigned c, unsigned y, float by, __fp16 *to)
    {
        const float at = std::fmax((float(y) + 0.5f) / N - 0.5f, 0.0f);
        const unsigned y0 = unsigned(at), y1 = y0 + 1 < from.h ? y0 + 1 : from.h - 1;
        const __fp16 *a = from.line(c, y0), *b = from.line(c, y1);
        const float below = (at - float(y0)) * by, above = by - below;
        __fp16 row[1024 + 16], *mid = row + 8;                          // a point more on both sides
        for (unsigned x = 0; x < from.w; x += 8) vst1q_f16(mid + x, vfmaq_n_f16(vmulq_n_f16(vld1q_f16(a + x), above), vld1q_f16(b + x), below));
        mid[-1] = mid[0];
        mid[from.w] = mid[from.w - 1];
        for (unsigned x = 0; x < from.w; x += 8) {
            const float16x8_t l = vld1q_f16(mid + x - 1), m = vld1q_f16(mid + x), r = vld1q_f16(mid + x + 1);
            if (N == 2) vst2q_f16(to + 2 * x, (float16x8x2_t{ { vfmaq_n_f16(vmulq_n_f16(m, 0.75f), l, 0.25f), vfmaq_n_f16(vmulq_n_f16(m, 0.75f), r, 0.25f) } }));
            else vst4q_f16(to + 4 * x, (float16x8x4_t{ { vfmaq_n_f16(vmulq_n_f16(m, 0.625f), l, 0.375f), vfmaq_n_f16(vmulq_n_f16(m, 0.875f), l, 0.125f),
                                                         vfmaq_n_f16(vmulq_n_f16(m, 0.875f), r, 0.125f), vfmaq_n_f16(vmulq_n_f16(m, 0.625f), r, 0.375f) } }));
        }
    }
    // Channels 18 to 27 of what goes in: that the picture is made half way, and nine that the step before leaves for this one
    template <int N> static void beside(const Rows &found, float by, unsigned y, const Rows &to)
    {
        for (unsigned c = 0; c < 9; c++) larger<N>(found, 4 + c, y, by, to.line(19 + c, y));
        half_way(y, to);
    }
    static void half_way(unsigned y, const Rows &to) { __fp16 *row = to.line(18, y); for (unsigned x = 0; x < to.w; x += 8) vst1q_f16(row + x, vdupq_n_f16(0.5f)); }

    void along(unsigned y, const Rows &to)
    {
        __fp16 *moved[18];
        for (unsigned c = 0; c < 18; c++) moved[c] = to.line(c, y);
        move(y, moved);
        half_way(y, to);
        for (unsigned c = 0; c < 4; c++) memcpy(to.line(28 + c, y), way(c, y), W * sizeof(__fp16));
    }

    // Row y of both pictures from where the way leads, between four points; beyond the edge the edge goes on. to: color before, color now, features before, features now
    void move(unsigned y, __fp16 *const *to)
    {
        for (unsigned i = 0; i < 2; i++) {
            const __fp16 *dx = way(2 * i, y), *dy = way(2 * i + 1, y), *from = eight[i].data(), *more = ninth[i].data();
            __fp16 *out[9];
            for (unsigned k = 0; k < 9; k++) out[k] = k < 3 ? to[3 * i + k] : to[6 + 6 * i + k - 3];
            const int32x4_t right = vdupq_n_s32(int(W) - 1), down = vdupq_n_s32(int(H) - 1), none = vdupq_n_s32(0), one = vdupq_n_s32(1), wide = vdupq_n_s32(int(W));
            for (unsigned x = 0; x < W; x += 8) {
                int32_t p[4][8];
                float16x4_t fx[2], fy[2];
                for (unsigned k = 0; k < 2; k++) {
                    static const float steps[4] = { 0, 1, 2, 3 };
                    const float32x4_t u = vaddq_f32(vaddq_f32(vdupq_n_f32(float(x + 4 * k)), vld1q_f32(steps)), vcvt_f32_f16(vld1_f16(dx + x + 4 * k)));
                    const float32x4_t v = vaddq_f32(vdupq_n_f32(float(y)), vcvt_f32_f16(vld1_f16(dy + x + 4 * k)));
                    const float32x4_t fu = vrndmq_f32(u), fv = vrndmq_f32(v);
                    // Kept small before one is added: a way that is no number, or endless, stays inside too.
                    const int32x4_t lx = vminq_s32(vmaxq_s32(vcvtq_s32_f32(fu), vnegq_s32(one)), right), ly = vminq_s32(vmaxq_s32(vcvtq_s32_f32(fv), vnegq_s32(one)), down);
                    const int32x4_t x0 = vmaxq_s32(lx, none), x1 = vminq_s32(vaddq_s32(lx, one), right), y0 = vmulq_s32(vmaxq_s32(ly, none), wide), y1 = vmulq_s32(vminq_s32(vaddq_s32(ly, one), down), wide);
                    vst1q_s32(p[0] + 4 * k, vaddq_s32(y0, x0));
                    vst1q_s32(p[1] + 4 * k, vaddq_s32(y0, x1));
                    vst1q_s32(p[2] + 4 * k, vaddq_s32(y1, x0));
                    vst1q_s32(p[3] + 4 * k, vaddq_s32(y1, x1));
                    fx[k] = vcvt_f16_f32(vsubq_f32(u, fu));
                    fy[k] = vcvt_f16_f32(vsubq_f32(v, fv));
                }
                __fp16 sx[8], sy[8];
                vst1q_f16(sx, vcombine_f16(fx[0], fx[1]));
                vst1q_f16(sy, vcombine_f16(fy[0], fy[1]));
                float16x8_t v[8];
                for (int k = 0; k < 8; k++) {
                    const float16x8_t a = vld1q_f16(from + size_t(p[0][k]) * 8), b = vld1q_f16(from + size_t(p[1][k]) * 8), c = vld1q_f16(from + size_t(p[2][k]) * 8), d = vld1q_f16(from + size_t(p[3][k]) * 8);
                    const float16x8_t t = vfmaq_n_f16(a, vsubq_f16(b, a), sx[k]), u = vfmaq_n_f16(c, vsubq_f16(d, c), sx[k]);
                    v[k] = vfmaq_n_f16(t, vsubq_f16(u, t), sy[k]);
                    const float e = more[p[0][k]] + (more[p[1][k]] - more[p[0][k]]) * float(sx[k]), g = more[p[2][k]] + (more[p[3][k]] - more[p[2][k]]) * float(sx[k]);
                    out[8][x + unsigned(k)] = __fp16(e + (g - e) * float(sy[k]));
                }
                turn(v);
                for (int k = 0; k < 8; k++) vst1q_f16(out[k] + x, v[k]);
            }
        }
    }
};

} // namespace rsneural
