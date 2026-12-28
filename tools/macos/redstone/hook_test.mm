// SPDX-License-Identifier: GPL-3.0-or-later
// Drives the hook the way D3DMetal does: through a MetalFX frame interpolator. A wall and a box go by, and every generated frame is held
// against the picture that belongs there. usage: hook-test WIDTH HEIGHT RENDER_WIDTH RENDER_HEIGHT [HOOK.dylib]
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <MetalFX/MetalFX.h>
#include <dlfcn.h>
#include <cstdio>
#include <cstdlib>
#include <vector>
static int W, H, SW, SH;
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
int main(int argc, char **argv)
{
    @autoreleasepool {
        if (argc < 5) return 2;
        W = atoi(argv[1]); H = atoi(argv[2]); SW = atoi(argv[3]); SH = atoi(argv[4]);
        if (argc > 5 && !dlopen(argv[5], RTLD_NOW)) { fprintf(stderr, "%s\n", dlerror()); return 2; }
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        id<MTLCommandQueue> queue = [device newCommandQueue];
        const auto texture = [&](MTLPixelFormat f, int w, int h, MTLTextureUsage use, bool priv = true) {
            MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:f width:NSUInteger(w) height:NSUInteger(h) mipmapped:NO];
            d.usage = use;
            d.storageMode = priv ? MTLStorageModePrivate : MTLStorageModeShared;
            d.hazardTrackingMode = MTLHazardTrackingModeUntracked;
            return [device newTextureWithDescriptor:d];
        };
        const MTLTextureUsage all = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite | MTLTextureUsageRenderTarget;
        id<MTLTexture> colors[2], depth = texture(MTLPixelFormatDepth32Float_Stencil8, SW, SH, MTLTextureUsageShaderRead | MTLTextureUsageRenderTarget);
        for (auto &c : colors) c = texture(MTLPixelFormatRGBA8Unorm, W, H, all, false);
        id<MTLTexture> motion = texture(MTLPixelFormatRG16Float, SW, SH, all, false), out = texture(MTLPixelFormatRGBA8Unorm, W, H, all), seen = texture(MTLPixelFormatRGBA8Unorm, W, H, all, false);
        MTLFXFrameInterpolatorDescriptor *d = [MTLFXFrameInterpolatorDescriptor new];
        d.colorTextureFormat = d.outputTextureFormat = MTLPixelFormatRGBA8Unorm;
        d.depthTextureFormat = depth.pixelFormat;
        d.motionTextureFormat = MTLPixelFormatRG16Float;
        d.inputWidth = NSUInteger(SW); d.inputHeight = NSUInteger(SH); d.outputWidth = NSUInteger(W); d.outputHeight = NSUInteger(H);
        id<MTLFXFrameInterpolator> fg = [d newFrameInterpolatorWithDevice:device];
        if (!fg) { fprintf(stderr, "no interpolator\n"); return 2; }
        fg.fence = [device newFence];
        fg.nearPlane = 0.1f; fg.farPlane = 1000; fg.fieldOfView = 60; fg.aspectRatio = float(W) / float(H); fg.deltaTime = 1 / 30.0f; fg.depthReversed = YES;
        fg.motionVectorScaleX = float(SW) / float(W); fg.motionVectorScaleY = float(SH) / float(H);
        id<MTLBuffer> z = [device newBufferWithLength:NSUInteger(SW * SH) * 4 options:MTLResourceStorageModeShared];
        // At 3x the interpolator's own output is the picture at one third or two thirds, not halfway. HOOK_TEST_PART
        // names it. The other one only goes to the screen, so this test does not see it.
        const char *part = getenv("HOOK_TEST_PART");
        const int step = part ? 3 : 2, back = part ? 3 - atoi(part) : 1;
        double worst = 0, sum = 0, still = 0, glass = 0;
        int counted = 0;
        for (int k = 0; k < 16; k++) @autoreleasepool {
            const int warm = 8;                  // Redstone is made ready while Apple goes on; then nothing is late any more
            if (k == 2) [NSThread sleepForTimeInterval:6];
            std::vector<__fp16> v(size_t(SW * SH * 2));
            for (int y = 0; y < SH; y++) for (int x = 0; x < SW; x++) {
                const bool b = box((2 * x + 1) * W / (2 * SW), (2 * y + 1) * H / (2 * SH), step * k);
                static_cast<float *>(z.contents)[y * SW + x] = b ? 0.03125f : 0.015625f;
                v[size_t(y * SW + x) * 2] = __fp16((b ? 10 : 5) * step);
                v[size_t(y * SW + x) * 2 + 1] = 0;
            }
            [colors[k & 1] replaceRegion:MTLRegionMake2D(0, 0, NSUInteger(W), NSUInteger(H)) mipmapLevel:0 withBytes:color(step * k).data() bytesPerRow:NSUInteger(W) * 4];
            [motion replaceRegion:MTLRegionMake2D(0, 0, NSUInteger(SW), NSUInteger(SH)) mipmapLevel:0 withBytes:v.data() bytesPerRow:NSUInteger(SW) * 4];
            id<MTLCommandBuffer> c = [queue commandBufferWithUnretainedReferences];
            id<MTLBlitCommandEncoder> blit = [c blitCommandEncoder];
            [blit copyFromBuffer:z sourceOffset:0 sourceBytesPerRow:NSUInteger(SW) * 4 sourceBytesPerImage:NSUInteger(SW * SH) * 4 sourceSize:MTLSizeMake(NSUInteger(SW), NSUInteger(SH), 1)
                       toTexture:depth destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(0, 0, 0) options:MTLBlitOptionDepthFromDepthStencil];
            [blit updateFence:fg.fence];
            [blit endEncoding];
            fg.colorTexture = colors[k & 1]; fg.prevColorTexture = colors[!(k & 1)]; fg.depthTexture = depth; fg.motionTexture = motion; fg.outputTexture = out;
            fg.shouldResetHistory = k == 0;
            [fg encodeToCommandBuffer:c];
            blit = [c blitCommandEncoder];
            [blit waitForFence:fg.fence];
            [blit copyFromTexture:out toTexture:seen];
            [blit endEncoding];
            [c commit];
            [c waitUntilCompleted];
            if (c.status != MTLCommandBufferStatusCompleted) { fprintf(stderr, "command buffer: %s\n", c.error.localizedDescription.UTF8String); return 1; }
            if (k < warm) continue;
            std::vector<uint8_t> got(size_t(W * H * 4)), want = color(step * k - back), now = color(step * k);
            [seen getBytes:got.data() bytesPerRow:NSUInteger(W) * 4 fromRegion:MTLRegionMake2D(0, 0, NSUInteger(W), NSUInteger(H)) mipmapLevel:0];
            uint64_t off = 0, n = 0, same = 0, in = 0, ins = 0;
            for (int y = 32; y < H - 32; y++) for (int x = 32; x < W - 32; x++) for (int i = 0; i < 3; i++, n++) { const size_t at = size_t(y * W + x) * 4 + size_t(i); const uint64_t e = uint64_t(abs(got[at] - want[at])); off += e; same += uint64_t(abs(now[at] - want[at])); if (mirror(x, y) && !box(x, y, 2 * k - 1)) { in += e; ins++; } }
            const double one = double(off) / double(n);
            worst = one > worst ? one : worst; sum += one; counted++; still += double(same) / double(n); glass += double(in) / double(ins);
        }
        printf("%dx%d from %dx%d: %.2f of 255 off on average, %.2f at worst, %.2f in the mirror; the real frame shown again: %.2f\n", W, H, SW, SH, sum / counted, worst, glass / counted, still / counted);
        return sum / counted < still / counted / 4 ? 0 : 1;
    }
}
