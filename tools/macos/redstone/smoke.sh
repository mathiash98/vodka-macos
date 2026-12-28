#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# From HybridMac by bobaknabe. Changed for vodka-macos (28 December 2026): the header lies beside this file.
# A short test of AMD Redstone's folder on this Mac's graphics chip, without a window and without a title:
#   tools/macos/redstone/smoke.sh FOLDER [--json] [--way NAME] [--size 2560x1440] [--render 1472x828]
# Six made-up pictures go through the same steps as in a title (redstone-net.h). Where the picture between two of them has to be is
# known, so every made one is held against it: a wrong number anywhere in the network shows. Takes a few seconds, the graphics chip works for about
# 20 ms of them on an M5. Shown are 1920x1080 and rendered 1280x720 unless told otherwise. 0: the folder works here. 1: it does not, and the line says why.
set -e
folder="$1"
[ -n "$folder" ] || { echo "usage: $0 FOLDER [--json] [--way NAME] [--size 2560x1440] [--render 1472x828]" >&2; exit 2; }
shift
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -r "$work"' EXIT
no() { if [ "$json" = 1 ]; then printf '{"ok":false,"way":"","ms":0,"build_s":0,"why":"%s"}\n' "$1"; else echo "AMD Redstone does not work here: $1"; fi; exit 1; }
json=0; case " $* " in *" --json "*) json=1 ;; esac
cat > "$work/smoke.mm" <<'MM'
#include "redstone-net.h"
#include <ctime>
enum { PICTURES = 6 };
static int W = 1920, H = 1080, SW = 1280, SH = 720;    // shown and rendered
static const double LONGEST = 100;               // of one command buffer, in ms: a chip that needs longer is not asked again
static double now() { return double(clock_gettime_nsec_np(CLOCK_UPTIME_RAW)) / 1e9; }
static std::string way_name;
static double open_s = 0;
static bool as_json = false;
[[noreturn]] static void end(bool ok, double ms, double ours, double net, bool same, const std::string &why)
{
    std::string clean;
    for (char c : why) clean += c == '"' || c == '\\' || (unsigned char)c < 32 ? ' ' : c;
    if (as_json) printf("{\"ok\":%s,\"way\":\"%s\",\"ms\":%.2f,\"build_s\":%.2f,\"off\":%.3f,\"off_net\":%.3f,\"exact\":%s,\"why\":\"%s\"}\n", ok ? "true" : "false", way_name.c_str(), ms, open_s, ours, net, same ? "true" : "false", clean.c_str());
    else if (ok) printf("AMD Redstone works here: the way %s, %.2f ms for a picture, made ready in %.1f s, %.2f and %.2f of 255 off%s\n", way_name.c_str(), ms, open_s, ours, net, same ? ", every byte as expected" : "");
    else printf("AMD Redstone does not work here: %s\n", clean.c_str());
    fflush(stdout);
    _exit(ok ? 0 : 1);
}
// A wall with a pattern goes by, a box before it goes its own way, and in a window something moves that no motion vector tells of, like a mirror: there
// only the network can find the way. t: in half pictures. Whole numbers only: the same picture on every Mac. Both are at the same place of a picture of any size, and
// everything moves by as many pixels shown.
static int part(int n) { return n * H / 1080; }
static bool in_box(int x, int y, int t) { return x >= part(1400) - 12 * t && x < part(1730) - 12 * t && y >= part(420) + 6 * t && y < part(680) + 6 * t; }
static bool in_window(int x, int y) { return x >= part(240) && x < part(880) && y >= part(560) && y < part(960); }
static uint32_t dot(int x, int y) { uint32_t h = uint32_t(x) * 73856093u ^ uint32_t(y) * 19349663u; h ^= h >> 13; h *= 0x5bd1e995u; return (h ^ (h >> 15)) & 63; }
static int soft(int x, int y, int cell)
{
    const int a = x / cell, b = y / cell, fx = x % cell, fy = y % cell;
    return int((dot(a, b) * uint32_t((cell - fx) * (cell - fy)) + dot(a + 1, b) * uint32_t(fx * (cell - fy)) + dot(a, b + 1) * uint32_t((cell - fx) * fy) + dot(a + 1, b + 1) * uint32_t(fx * fy)) / uint32_t(cell * cell));
}
static std::vector<uint8_t> color(int t)
{
    std::vector<uint8_t> p(size_t(W * H * 4));
    for (int y = 0; y < H; y++) for (int x = 0; x < W; x++) {
        const bool box = in_box(x, y, t);
        const bool window = !box && in_window(x, y);
        const int u = box ? x + 12 * t : window ? x - 3 * t + 640 : x + 6 * t + 64, v = box ? y - 6 * t : window ? y + 2 * t : y;
        const int n = soft(u, v, 7), m = soft(u, v, 40);
        uint8_t *c = &p[size_t(y * W + x) * 4];
        c[0] = uint8_t(box ? 20 + n : window ? 110 + 2 * m : 60 + n + m);
        c[1] = uint8_t(box ? 40 + 80 * ((u / 18 + v / 18) & 1) + n : 40 + n + 2 * m);
        c[2] = uint8_t(box ? 170 + n : 60 + 70 * ((u / 24 + v / 24) & 1) + n);
        c[3] = 255;
    }
    return p;
}
// How far off a picture is on average, of 255, without its edge: what comes in there nobody can know.
static double off(const std::vector<uint8_t> &a, const std::vector<uint8_t> &b)
{
    uint64_t sum = 0, n = 0;
    for (int y = 48; y < H - 48; y++) for (int x = 48; x < W - 48; x++) for (int i = 0; i < 3; i++) { const size_t at = size_t(y * W + x) * 4 + size_t(i); sum += uint64_t(abs(a[at] - b[at])); n++; }
    return double(sum) / double(n);
}
// A motion in pixels shown, 12 to the left for example, as motion vectors have it: 16-bit floats in rendered pixels, from now to before
static uint16_t vector_of(int shown, int rendered, int size) { const __fp16 v = __fp16(float(shown) * float(rendered) / float(size)); uint16_t bits; memcpy(&bits, &v, 2); return bits; }
int main(int argc, char **argv)
{
    @autoreleasepool {
        const char *way = nullptr;
        for (int i = 2; i < argc; i++) {
            if (!strcmp(argv[i], "--json")) as_json = true;
            else if (!strcmp(argv[i], "--way") && i + 1 < argc) way = argv[++i];
            else if (!strcmp(argv[i], "--size") && i + 1 < argc) { if (sscanf(argv[++i], "%dx%d", &W, &H) != 2) W = H = 0; }
            else if (!strcmp(argv[i], "--render") && i + 1 < argc) { if (sscanf(argv[++i], "%dx%d", &SW, &SH) != 2) SW = SH = 0; }
        }
        unsetenv("VODKA_REDSTONE_LINEAR");
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        id<MTLCommandQueue> queue = [device newCommandQueue];
        if (!queue) end(false, 0, 0, 0, false, "no graphics chip");
        char why[400] = "";
        const double began = now();
        RSNet *net = rs_open(device, @(argv[1]), MTLPixelFormatBGRA8Unorm, { unsigned(W), unsigned(H), unsigned(SW), unsigned(SH) }, way, why, sizeof why);
        open_s = now() - began;
        if (!net) end(false, 0, 0, 0, false, why);
        way_name = rs_way(net);
        const auto texture = [&](MTLPixelFormat format, int w, int h) {
            MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:format width:NSUInteger(w) height:NSUInteger(h) mipmapped:NO];
            d.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
            d.storageMode = MTLStorageModeShared;
            id<MTLTexture> t = [device newTextureWithDescriptor:d];
            if (!t) end(false, 0, 0, 0, false, "no memory");
            return t;
        };
        id<MTLTexture> colors[2], depths[2], motion = texture(MTLPixelFormatRG16Float, SW, SH), out = texture(MTLPixelFormatBGRA8Unorm, W, H);
        for (int i = 0; i < 2; i++) { colors[i] = texture(MTLPixelFormatBGRA8Unorm, W, H); depths[i] = texture(MTLPixelFormatR32Float, SW, SH); }
        // The camera goes sideways: a point at near / distance 1/64 moves by 12 pixels shown, as the wall does.
        id<MTLBuffer> camera = [device newBufferWithLength:208 options:MTLResourceStorageModeShared];
        id<MTLFence> fence = [device newFence];
        if (!camera || !fence) end(false, 0, 0, 0, false, "no memory");
        float *m = static_cast<float *>(camera.contents);
        memset(m, 0, 208);
        for (int k : { 0, 16, 36 }) for (int i = 0; i < 4; i++) m[k + 5 * i] = 1;
        const float step = 2 * 12.0f * 64 / float(W);
        m[8] = -step; m[16 + 8] = step; m[36 + 8] = step;
        const uint32_t shown[2] = { uint32_t(W), uint32_t(H) };
        memcpy(m + 32, shown, 8);

        std::vector<double> times;
        double ours = 0, plain = 0;
        CC_SHA256_CTX sum;
        CC_SHA256_Init(&sum);
        for (int k = 0; k < PICTURES; k++) @autoreleasepool {
            std::vector<float> z(size_t(SW * SH));
            std::vector<uint16_t> v(size_t(SW * SH * 2));
            for (int y = 0; y < SH; y++) for (int x = 0; x < SW; x++) {
                const bool box = in_box((2 * x + 1) * W / (2 * SW), (2 * y + 1) * H / (2 * SH), 2 * k);       // the pixel shown at the middle of this one
                const size_t at = size_t(y * SW + x);
                z[at] = box ? 0.0625f : 0.015625f;
                v[2 * at] = vector_of(box ? 24 : 12, SW, W);
                v[2 * at + 1] = vector_of(box ? -12 : 0, SH, H);
            }
            [colors[k & 1] replaceRegion:MTLRegionMake2D(0, 0, NSUInteger(W), NSUInteger(H)) mipmapLevel:0 withBytes:color(2 * k).data() bytesPerRow:NSUInteger(W) * 4];
            [depths[k & 1] replaceRegion:MTLRegionMake2D(0, 0, NSUInteger(SW), NSUInteger(SH)) mipmapLevel:0 withBytes:z.data() bytesPerRow:NSUInteger(SW) * 4];
            [motion replaceRegion:MTLRegionMake2D(0, 0, NSUInteger(SW), NSUInteger(SH)) mipmapLevel:0 withBytes:v.data() bytesPerRow:NSUInteger(SW) * 4];
            const bool own = k < 4;              // the last two with AMD's own last step, which takes the network's picture everywhere
            RSInput in = {};
            in.color = colors[k & 1];
            in.color_before = k ? colors[!(k & 1)] : nil;
            in.depth = depths[k & 1];
            in.depth_before = k && own ? depths[!(k & 1)] : nil;
            in.motion = motion;
            in.output = out;
            in.camera = camera;
            in.fence = fence;
            RSFrame frame = rs_frame();
            frame.reset = k == 0;
            id<MTLCommandBuffer> commands = [queue commandBuffer];
            const int got = rs_encode(net, commands, &in, &frame, why, sizeof why);
            if (got < 0) end(false, 0, 0, 0, false, why);
            [commands commit];
            [commands waitUntilCompleted];
            if (commands.status != MTLCommandBufferStatusCompleted) end(false, 0, 0, 0, false, "the graphics chip gave up: " + rsnet::string_of(commands.error));
            const double ms = (commands.GPUEndTime - commands.GPUStartTime) * 1e3;
            if (ms > LONGEST) end(false, ms, 0, 0, false, rsnet::text("a picture took %.0f ms", ms));
            if (got != (k > 0)) end(false, ms, 0, 0, false, "the history does not begin with the second picture");
            if (!k) continue;
            times.push_back(ms);
            std::vector<uint8_t> made(size_t(W * H * 4));
            [out getBytes:made.data() bytesPerRow:NSUInteger(W) * 4 fromRegion:MTLRegionMake2D(0, 0, NSUInteger(W), NSUInteger(H)) mipmapLevel:0];
            CC_SHA256_Update(&sum, made.data(), CC_LONG(made.size()));
            double &worst = own ? ours : plain;
            worst = std::max(worst, off(made, color(2 * k - 1)));
        }
        if (getenv("SMOKE_SUM")) {              // for whoever changes the pictures: how far off is it without a network, the mean of the two?
            const std::vector<uint8_t> a = color(2 * PICTURES - 4), b = color(2 * PICTURES - 2);
            std::vector<uint8_t> mean(a.size());
            for (size_t i = 0; i < a.size(); i++) mean[i] = uint8_t((a[i] + b[i]) / 2);
            fprintf(stderr, "the mean of two pictures: %.2f\n", off(mean, color(2 * PICTURES - 3)));
        }
        rs_close(net);
        unsigned char digest[CC_SHA256_DIGEST_LENGTH];
        CC_SHA256_Final(digest, &sum);
        char hex[2 * sizeof digest + 1] = "";
        for (size_t i = 0; i < sizeof digest; i++) snprintf(hex + 2 * i, 3, "%02x", digest[i]);
        std::sort(times.begin(), times.end());
        const double ms = times[times.size() / 2];
        // The pictures of each way, byte for byte, as an M5 Pro made them. Another chip may round differently: there the distance decides.
        static const struct { int w, sw; const char *m5, *simd; } known[] = {              // simd32 makes the same as simd
            { 1920, 1280, "e2e3e4f1fd11ac438b7ea49a5e4c5795bce59611e5473bbcbcecab20e72f0757", "79851ccbb11b1d41d7c374a7b302bd3cca062dd1cb3f2d480044dfe63dc62a78" },
            { 2560, 1280, "1cd89dfd3bdf3041831b9edf7452fe795d250e4aa64279b50b0490bef1a52751", "85aeb2704b3af280a4e4efec3f41cc0654b84fd87f3de4060f74574fb38d6041" },
            { 3840, 1920, "d794def31577cde61614893a0b7e3a92d12b7c531f7af5bc817081c8cf11e1a3", "779e0be9e4eb9a8fd571cbf2047631e3b4743b3629e6d2501fc403a9d14b4b5f" } };
        bool same = false;
        for (const auto &one : known) same = same || (W == one.w && 9 * W == 16 * H && SW == one.sw && 9 * SW == 16 * SH && !strcmp(way_name == "m5" ? one.m5 : one.simd, hex));
        if (getenv("SMOKE_SUM")) fprintf(stderr, "%s %s\n", way_name.c_str(), hex);
        const double most_ours = 1.4, most_net = 1.3;       // all three ways are 1.19 to 1.20 and 1.07 off on an M5 Pro, the mean of two pictures 12.8
        const bool good = ours <= most_ours && plain <= most_net;
        end(good, ms, ours, plain, same, good ? "" : rsnet::text("the pictures are %.2f and %.2f of 255 off, at most %.2f and %.2f are expected", ours, plain, most_ours, most_net));
    }
}
MM
/usr/bin/clang++ -arch arm64 -std=c++20 -mmacosx-version-min=15.0 -O2 -fobjc-arc -Wall -Wextra -I"$here" "$work/smoke.mm" -framework Metal -framework Foundation -o "$work/smoke" 2> "$work/said" ||
    { head -20 "$work/said" >&2; no "the test program was not built (are the Xcode command line tools there?)"; }
[ ! -s "$work/said" ] || cat "$work/said" >&2
"$work/smoke" "$folder" "$@"
