// SPDX-License-Identifier: GPL-3.0-or-later
// Drives 2x the way D3DMetal does with Metal 3, presents included, and holds every generated picture that is shown against the one that
// belongs there. The pictures are those of hook_test.mm, with a HUD over them and a cut in the middle.
//   clang++ -std=c++20 -O2 -fobjc-arc present_test.mm -framework Foundation -framework Metal -framework MetalFX -framework QuartzCore -o present_test
// At 4K set SLOW=3. Set FSR4_FG=redstone and the FSR4_ paths as fsr4.py does, and FSR4_REDSTONE_ANE=1 with FSR4_REDSTONE_ENGINE_LIB for the Neural Engine.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <MetalFX/MetalFX.h>
#import <QuartzCore/QuartzCore.h>
#include <mutex>
#include <cmath>
#include <algorithm>
#include <dlfcn.h>
#include <cstdio>
#include <cstdlib>
#include <vector>
static int W, H, SW, SH;
static const double SLOW = getenv("SLOW") ? atof(getenv("SLOW")) : 1;    // at 4K the Neural Engine needs longer than a frame here lasts
static bool box(int x, int y, int t) { return x >= W / 2 - 10 * t && x < W / 2 + 300 - 10 * t && y >= H / 3 && y < H / 3 + 260; }
// Like a mirror: something moves in it that no motion vector tells of. Only a network can find the way.
static bool mirror(int x, int y) { return x >= W / 12 && x < W / 12 + 500 && y >= H / 2 && y < H / 2 + 360; }
static uint32_t dot(int x, int y) { uint32_t h = uint32_t(x) * 73856093u ^ uint32_t(y) * 19349663u; h ^= h >> 13; h *= 0x5bd1e995u; return (h ^ (h >> 15)) & 127; }
static int soft(int x, int y, int c)
{
    const int a = x / c, b = y / c, u = x % c, v = y % c;
    return int((dot(a, b) * uint32_t((c - u) * (c - v)) + dot(a + 1, b) * uint32_t(u * (c - v)) + dot(a, b + 1) * uint32_t((c - u) * v) + dot(a + 1, b + 1) * uint32_t(u * v)) / uint32_t(c * c));
}
static std::vector<uint8_t> color(int t)
{
    std::vector<uint8_t> p(size_t(W * H * 4));
    for (int y = 0; y < H; y++) for (int x = 0; x < W; x++) {
        const bool b = box(x, y, t);
        const bool r = !b && mirror(x, y);
        const int u = b ? x + 10 * t : r ? x - 3 * t + 640 : x + 5 * t + 64, n = soft(u, y, 9), m = soft(u, y, 37);
        uint8_t *c = &p[size_t(y * W + x) * 4];
        c[0] = uint8_t(b ? 90 + n : 20 + m); c[1] = uint8_t(b ? 30 + m : 40 + n); c[2] = uint8_t(60 + m); c[3] = 255;
    }
    return p;
}

// Shows frames the way D3DMetal does with Metal 3: one command buffer makes the picture, the next shows it with a HUD, a later one the real picture.
// usage: present_test W H SW SH HOOK.dylib OUT.raw [FRAMES]
static NSString *const src = @R"(
#include <metal_stdlib>
using namespace metal;
struct V { float4 p [[position]]; };
vertex V vs(uint i [[vertex_id]]) { return { float4(float2((i << 1) & 2, i & 2) * 2 - 1, 0, 1) }; }
fragment float4 fs(V in [[stage_in]], texture2d<float> t [[texture(0)]]) {
    uint2 p = uint2(in.p.xy); float4 c = t.read(p); uint W = t.get_width(), H = t.get_height();
    if (p.x > W - 420 && p.x < W - 40 && p.y > 40 && p.y < 120) c.rgb = ((p.x / 6 + p.y / 6) & 1) ? float3(1) : float3(0.9, 0.8, 0.1);
    if (p.x > 40 && p.x < 340 && p.y > H - 240 && p.y < H - 40) c.rgb = mix(c.rgb, float3(0), 0.5);
    return float4(c.rgb, 1); }
)";
static bool hud(int x, int y) { return (x > W - 420 && x < W - 40 && y > 40 && y < 120); }
static bool glassy(int x, int y) { return x > 40 && x < 340 && y > H - 240 && y < H - 40; }
int main(int argc, char **argv)
{
    @autoreleasepool {
        if (argc < 7) return 2;
        W = atoi(argv[1]); H = atoi(argv[2]); SW = atoi(argv[3]); SH = atoi(argv[4]);
        if (!dlopen(argv[5], RTLD_NOW)) { fprintf(stderr, "%s\n", dlerror()); return 2; }
        const int N = argc > 7 ? atoi(argv[7]) : 60, CUT = N / 2;
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        id<MTLCommandQueue> queue = [device newCommandQueue];
        const auto texture = [&](MTLPixelFormat f, int w, int h, MTLTextureUsage use, bool priv = true) {
            MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:f width:NSUInteger(w) height:NSUInteger(h) mipmapped:NO];
            d.usage = use; d.storageMode = priv ? MTLStorageModePrivate : MTLStorageModeShared; d.hazardTrackingMode = MTLHazardTrackingModeUntracked;
            return [device newTextureWithDescriptor:d]; };
        const MTLTextureUsage all = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite | MTLTextureUsageRenderTarget;
        CAMetalLayer *layer = [CAMetalLayer layer];
        layer.device = device; layer.pixelFormat = MTLPixelFormatBGRA8Unorm; layer.drawableSize = CGSizeMake(W, H); layer.framebufferOnly = getenv("FB_ONLY") != nullptr; layer.displaySyncEnabled = NO; layer.maximumDrawableCount = 3;
        NSError *err = nil;
        id<MTLLibrary> lib = [device newLibraryWithSource:src options:nil error:&err];
        MTLRenderPipelineDescriptor *pd = [MTLRenderPipelineDescriptor new];
        pd.vertexFunction = [lib newFunctionWithName:@"vs"]; pd.fragmentFunction = [lib newFunctionWithName:@"fs"]; pd.colorAttachments[0].pixelFormat = layer.pixelFormat;
        id<MTLRenderPipelineState> pso = [device newRenderPipelineStateWithDescriptor:pd error:&err];
        if (!pso) { fprintf(stderr, "%s\n", err.description.UTF8String); return 2; }
        // a real frame's textures must live while the graphics chip is behind: three of each
        id<MTLTexture> colors[3], motions[3], outs[3], depths[3];
        for (int i = 0; i < 3; i++) { colors[i] = texture(MTLPixelFormatRGBA8Unorm, W, H, all, false); motions[i] = texture(MTLPixelFormatRG16Float, SW, SH, all, false);
            outs[i] = texture(MTLPixelFormatRGBA8Unorm, W, H, all); depths[i] = texture(MTLPixelFormatDepth32Float_Stencil8, SW, SH, MTLTextureUsageShaderRead | MTLTextureUsageRenderTarget); }
        MTLFXFrameInterpolatorDescriptor *d = [MTLFXFrameInterpolatorDescriptor new];
        d.colorTextureFormat = d.outputTextureFormat = MTLPixelFormatRGBA8Unorm; d.depthTextureFormat = depths[0].pixelFormat; d.motionTextureFormat = MTLPixelFormatRG16Float;
        d.inputWidth = NSUInteger(SW); d.inputHeight = NSUInteger(SH); d.outputWidth = NSUInteger(W); d.outputHeight = NSUInteger(H);
        id<MTLFXFrameInterpolator> fg = [d newFrameInterpolatorWithDevice:device];
        if (!fg) return 2;
        fg.fence = [device newFence];
        fg.nearPlane = 0.1f; fg.farPlane = 1000; fg.fieldOfView = 60; fg.aspectRatio = float(W) / float(H); fg.deltaTime = 1 / 30.0f; fg.depthReversed = YES;
        fg.motionVectorScaleX = float(SW) / float(W); fg.motionVectorScaleY = float(SH) / float(H);
        FILE *raw = fopen(argv[6], "wb");
        std::vector<id<MTLBuffer>> seen;
        std::vector<double> shownGen(size_t(N), 0), shownReal(size_t(N), 0);
        const auto tshown = [](std::vector<double> &to, int k) { double *at = &to[size_t(k)]; return ^(id<MTLDrawable> x) { *at = x.presentedTime; }; };
        double gpuTitle = 0;
        for (int k = 0; k < N; k++) @autoreleasepool {
            if (k == 2) [NSThread sleepForTimeInterval:9];
            const int at = k + (k >= CUT ? 40 : 0), q = k % 3;       // a cut in the middle
            std::vector<__fp16> v(size_t(SW * SH * 2));
            id<MTLBuffer> z = [device newBufferWithLength:NSUInteger(SW * SH) * 4 options:MTLResourceStorageModeShared];
            for (int y = 0; y < SH; y++) for (int x = 0; x < SW; x++) {
                const bool b = box((2 * x + 1) * W / (2 * SW), (2 * y + 1) * H / (2 * SH), 2 * at);
                static_cast<float *>(z.contents)[y * SW + x] = b ? 0.03125f : 0.015625f;
                v[size_t(y * SW + x) * 2] = __fp16((b ? 10 : 5) * 2);
            }
            [colors[q] replaceRegion:MTLRegionMake2D(0, 0, NSUInteger(W), NSUInteger(H)) mipmapLevel:0 withBytes:color(2 * at).data() bytesPerRow:NSUInteger(W) * 4];
            [motions[q] replaceRegion:MTLRegionMake2D(0, 0, NSUInteger(SW), NSUInteger(SH)) mipmapLevel:0 withBytes:v.data() bytesPerRow:NSUInteger(SW) * 4];
            fg.colorTexture = colors[q]; fg.prevColorTexture = colors[(q + 2) % 3]; fg.depthTexture = depths[q]; fg.motionTexture = motions[q]; fg.outputTexture = outs[q];
            fg.shouldResetHistory = k == 0 || k == CUT;
            id<MTLCommandBuffer> a = [queue commandBuffer];
            id<MTLBlitCommandEncoder> bl = [a blitCommandEncoder];
            [bl copyFromBuffer:z sourceOffset:0 sourceBytesPerRow:NSUInteger(SW) * 4 sourceBytesPerImage:NSUInteger(SW * SH) * 4 sourceSize:MTLSizeMake(NSUInteger(SW), NSUInteger(SH), 1)
                     toTexture:depths[q] destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(0, 0, 0) options:MTLBlitOptionDepthFromDepthStencil];
            [bl updateFence:fg.fence]; [bl endEncoding];
            [fg encodeToCommandBuffer:a];
            [a commit];
            const auto show = [&](id<MTLTexture> what, void (^h)(id<MTLDrawable>)) {
                id<CAMetalDrawable> dr = [layer nextDrawable];
                if (!dr) { fprintf(stderr, "no drawable at %d\n", k); exit(3); }
                [dr addPresentedHandler:h];
                id<MTLCommandBuffer> c = [queue commandBuffer];
                MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
                rp.colorAttachments[0].texture = dr.texture; rp.colorAttachments[0].storeAction = MTLStoreActionStore;
                id<MTLRenderCommandEncoder> e = [c renderCommandEncoderWithDescriptor:rp];
                [e waitForFence:fg.fence beforeStages:MTLRenderStageFragment];
                [e setRenderPipelineState:pso]; [e setFragmentTexture:what atIndex:0]; [e drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3]; [e endEncoding];
                [c presentDrawable:dr]; [c commit];
                return dr; };
            id<CAMetalDrawable> gen = show(outs[q], tshown(shownGen, k));
            [NSThread sleepForTimeInterval:0.021 * SLOW];
            show(colors[q], tshown(shownReal, k));
            [NSThread sleepForTimeInterval:0.012 * SLOW];
            id<MTLBuffer> to = [device newBufferWithLength:NSUInteger(W * H * 4) options:MTLResourceStorageModeShared];
            if (!gen.texture.framebufferOnly) {
                id<MTLCommandBuffer> c = [device newCommandQueue].commandBuffer;
                bl = [c blitCommandEncoder];
                [bl copyFromTexture:gen.texture sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(NSUInteger(W), NSUInteger(H), 1) toBuffer:to destinationOffset:0 destinationBytesPerRow:NSUInteger(W) * 4 destinationBytesPerImage:NSUInteger(W * H) * 4];
                [bl endEncoding]; [c commit]; [c waitUntilCompleted];
            }
            [a waitUntilCompleted]; gpuTitle += k > 5 ? a.GPUEndTime - a.GPUStartTime : 0;
            seen.push_back(to);
        }
        [NSThread sleepForTimeInterval:0.2];
        double scene = 0, bar = 0, glass = 0, mir = 0, worst = 0; int n = 0; std::string odd;
        for (int k = 6; k < N; k++) {
            const int at = k + (k >= CUT ? 40 : 0);
            const uint8_t *p = static_cast<const uint8_t *>(seen[size_t(k)].contents);
            fwrite(p, 1, size_t(W * H * 4), raw);
            if (k >= CUT && k < CUT + 2) continue;
            const std::vector<uint8_t> want = color(2 * at - 1);
            double s[4] = {}; long c[4] = {};
            for (int y = 48; y < H - 48; y += 3) for (int x = 48; x < W - 48; x += 3) {
                const uint8_t *g = p + (y * W + x) * 4, *w = &want[size_t(y * W + x) * 4];
                const int kind = hud(x, y) ? 1 : glassy(x, y) ? 2 : mirror(x, y) ? 3 : 0;
                for (int i = 0; i < 3; i++) {
                    double t = w[2 - i];
                    if (kind == 1) { const bool on = ((x / 6 + y / 6) & 1); const double yel[3] = { 0.1, 0.8, 0.9 }; t = on ? 255 : 255 * yel[i]; }
                    if (kind == 2) t *= 0.5;
                    s[kind] += fabs(g[i] - t);
                }
                c[kind] += 3;
            }
            const double m = s[0] / double(c[0]); scene += m; bar += s[1] / double(c[1]); glass += s[2] / double(c[2]); mir += s[3] / double(c[3]); n++;
            if (m > 4) odd += " " + std::to_string(k) + ":" + std::to_string(m).substr(0, 4);
            worst = std::max(worst, m);
        }
        fclose(raw);
        std::vector<double> g1, g2;
        for (int k = 8; k + 1 < N; k++) if (shownGen[size_t(k)] > 0 && shownReal[size_t(k)] > 0 && shownGen[size_t(k + 1)] > 0) { g1.push_back(shownReal[size_t(k)] - shownGen[size_t(k)]); g2.push_back(shownGen[size_t(k + 1)] - shownReal[size_t(k)]); }
        std::sort(g1.begin(), g1.end()); std::sort(g2.begin(), g2.end());
        printf("off (of 255): scene %.2f, worst %.2f, HUD %.2f, see-through HUD %.2f, mirror %.2f over %d; title's queue %.2f ms a frame; odd:%s\n", scene / n, worst, bar / n, glass / n, mir / n, n, gpuTitle * 1e3 / (N - 6), odd.c_str());
        if (g1.size()) printf("shown: made to real %.1f ms, real to made %.1f ms (median of %zu)\n", g1[g1.size() / 2] * 1e3, g2[g2.size() / 2] * 1e3, g1.size());
        fflush(stdout); _exit(0);
    }
}
