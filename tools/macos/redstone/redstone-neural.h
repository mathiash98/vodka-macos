// SPDX-License-Identifier: GPL-3.0-or-later
// AMD Redstone's two networks on the Neural Engine, for the Macs whose graphics chip has no neural cores of its own (M3, M4). The five models are made on this Mac by
// tools/macos/redstone/neural.py. This file compiles them, opens them, holds the memory their numbers go in and out by, and runs them. A picture takes two calls: first() finds
// the way between the two pictures, with redstone-moves.h between its four models, and second() says how much of what each point gets. What lies before, between and after
// the two calls is for the graphics chip (tools/macos/redstone/neural_text.py), which this file has nothing to do with.
// tools/macos/redstone/neural.sh includes it, as Objective-C++ with ARC. For everybody else it is a library of its own (tools/macos/redstone/engine.sh), which is opened by
// redstone-engine.h: so whoever does not use this way does not load Core ML either.
//
// For arm64 alone: Core ML gives the Neural Engine to no program that runs under Rosetta, there everything would run on the processor.
// Idea and first working version: 6e656f73, issue 73.
#pragma once
#import <CoreML/CoreML.h>
#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>
#import <IOSurface/IOSurface.h>
#include <cstdint>
#include <cstdio>
#include <memory>
#include <string>
#include <sys/sysctl.h>
#include <vector>
#include "redstone-engine.h"
#include "redstone-moves.h"
#include "redstone-spare.h"

namespace rsneural {

// In the order they run. Look: both pictures at an eighth of their size -> their features and the first guess of the way between them. Flow2 to Flow4: the pictures moved by
// what is known so far -> a better guess. Blend: the second network, what goes into it at a quarter -> five shares for every point.
enum Part : int { Look, Flow2, Flow3, Flow4, Blend, PARTS };
struct Shape { unsigned channels, height, width; };
struct Told { const char *name, *in, *out[2]; };                      // of a model and of its fields
inline const Told &told(int part)
{
    static const Told all[PARTS] = { { "look", "pictures", { "features", "found" } }, { "flow2", "warped", { "found", nullptr } }, { "flow3", "warped", { "found", nullptr } },
                                     { "flow4", "warped", { "found", nullptr } }, { "blend", "warped", { "shares", nullptr } } };
    return all[part];
}
// The first network works in squares of 256 pixels shown, the second in squares of 16 (tools/macos/redstone/layout.py). field: 0 goes in, 1 and 2 come out
constexpr Shape shape(int part, int field, unsigned w, unsigned h)
{
    const unsigned x = (w + 255) / 256, y = (h + 255) / 256, u = (w + 15) / 16, v = (h + 15) / 16, each = part == Flow2 ? 16 : 32;
    if (part == Look) return field == 0 ? Shape{ 6, 32 * y, 32 * x } : field == 1 ? Shape{ 12, 32 * y, 32 * x } : Shape{ 13, 8 * y, 8 * x };
    if (part == Blend) return { field ? 5u : 24u, 4 * v, 4 * u };
    return { field ? 13u : 32u, each * y, each * x };
}

// A field: numbers in FP16, a surface as wide as the field, one channel's rows below the other's. The graphics chip takes the same surface as a texture of one FP16 channel
// or as memory; nothing is copied by the processor.
struct Field {
    Shape shape = {};
    CVPixelBufferRef pixels = nullptr;
    __strong MLMultiArray *numbers = nil;
    IOSurfaceRef surface() const { return CVPixelBufferGetIOSurface(pixels); }
    size_t row() const { return CVPixelBufferGetBytesPerRow(pixels); }
    size_t bytes() const { return CVPixelBufferGetDataSize(pixels); }
    Field() = default;
    Field(const Field &) = delete;
    Field &operator=(const Field &) = delete;
    ~Field() { if (pixels) CVPixelBufferRelease(pixels); }
    bool make(const Shape &s)
    {
        NSDictionary *how = @{ (id)kCVPixelBufferIOSurfacePropertiesKey : @{}, (id)kCVPixelBufferMetalCompatibilityKey : @YES };
        if (CVPixelBufferCreate(nullptr, s.width, size_t(s.channels) * s.height, kCVPixelFormatType_OneComponent16Half, (__bridge CFDictionaryRef)how, &pixels)) return false;
        shape = s;
        numbers = [[MLMultiArray alloc] initWithPixelBuffer:pixels shape:@[ @1, @(s.channels), @(s.height), @(s.width) ]];
        if (!numbers || CVPixelBufferLockBaseAddress(pixels, 0)) return false;
        memset(CVPixelBufferGetBaseAddress(pixels), 0, bytes());
        return !CVPixelBufferUnlockBaseAddress(pixels, 0);
    }
};

// A field while the processor reads or writes it
struct Held {
    Field &field;
    CVPixelBufferLockFlags how;
    Rows rows;
    Held(Field &f, bool write) : field(f), how(write ? 0 : kCVPixelBufferLock_ReadOnly)
    {
        const bool open = !CVPixelBufferLockBaseAddress(f.pixels, how);
        rows = { open ? static_cast<__fp16 *>(CVPixelBufferGetBaseAddress(f.pixels)) : nullptr, f.row() / sizeof(__fp16), f.shape.width, f.shape.height };
    }
    Held(const Held &) = delete;
    Held &operator=(const Held &) = delete;
    ~Held() { if (rows.at) CVPixelBufferUnlockBaseAddress(field.pixels, how); }
};

inline std::string text_of(NSError *e) { return e.localizedDescription.UTF8String ?: "no reason given"; }

// macOS translates the models for the chip, and it has translated one of them wrongly before: it was opened and ran, but every second square of its numbers was wrong. So Setup
// holds each model against the processor (neural.sh), and that counts for this chip and this macOS alone. Without it the way over the Neural Engine is not taken.
inline std::string told_by(const char *name)
{
    char text[128] = "";
    size_t n = sizeof text - 1;
    return sysctlbyname(name, text, &n, nullptr, 0) ? "" : text;
}
inline bool proven(NSString *folder, std::string &why)
{
    NSData *data = [NSData dataWithContentsOfFile:[folder stringByAppendingPathComponent:@"redstone.json"]];
    id all = data.length ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil, tested = [all isKindOfClass:NSDictionary.class] ? all[@"tested"] : nil;
    if (![tested isKindOfClass:NSDictionary.class] || ![tested count]) { why = "Setup has not tested the models yet"; return false; }
    if (![tested[@"ok"] isEqual:@YES]) { why = "the models did not pass Setup's test on this Mac"; return false; }
    const std::string chip = told_by("machdep.cpu.brand_string"), build = told_by("kern.osversion");
    if (chip.empty() || build.empty() || ![tested[@"chip"] isEqual:@(chip.c_str())] || ![tested[@"build"] isEqual:@(build.c_str())]) {
        why = "the models were tested on another chip or another macOS";
        return false;
    }
    return true;
}

// And what Setup's test makes of what it saw (neural.sh): why the title is not to use the Neural Engine on this Mac, or nothing. square: how far off the worst square of a model is (%). ms, processor: what
// a picture takes one after the other, and how long the processor worked for it. Where a chip or its macOS cannot do a model, Core ML does not refuse it: it hands it to the processor without a word, the
// numbers are right, and the title would share its processor with two networks. paced: what a picture takes at the pace of a title. How fast that may be is seen with every picture (redstone-turn.h);
// here it has to be in time for the slowest worth playing, of 15 a second.
inline std::string refused(double square, double ms, double processor, double paced)
{
    char text[160] = "";
    const double most = rs_spare(1 / 15.0) * 1e3;
    if (!(square < 8)) return "the numbers are too far off";                    // up to 3.3 on an M5 Pro, 24 with the model that was translated wrongly
    if (processor > 0.8 * ms) return "macOS calculates them on the processor";  // a third of it on an M5 Pro and on an iPhone 15 Pro, where the processor only moves the pictures between the models
    if (!(paced < most)) snprintf(text, sizeof text, "both take %.1f ms for a picture, and even at 15 frames a second there is only time for %.1f", paced, most);
    return text;
}

class Networks {
public:
    // folder: where neural.py wrote the packages of this size. The first time macOS compiles them, and they stay beside the packages as .mlmodelc. Takes a second or two: not
    // on a thread somebody waits for. on_processor: for tests alone.
    bool open(NSString *folder, unsigned w, unsigned h, std::string &why, bool on_processor = false)
    {
        for (int p = 0; p < PARTS; p++) {
            @autoreleasepool {
                if (!one(p, folder, w, h, on_processor, why)) { why = std::string(told(p).name) + ": " + why; return false; }
            }
        }
        const Shape s = shape(Look, 0, w, h);
        moves = std::make_unique<Moves>(s.width, s.height);
        if (!found.make({ 4, s.height, s.width })) { why = "no memory"; return false; }
        return true;
    }

    // The first network. in(Look) holds both pictures; way() then holds the way from the middle to the picture before (x, y) and to the one behind (x, y), in points of its own
    // size. The graphics chip has to be done with in(Look) before, and may read way() after.
    bool first(std::string &why)
    {
        if (!run(Look, why)) return false;
        const auto between = [&](Field &from, Field &to, auto what) {
            Held a(from, false), b(to, true);
            if (!a.rows.at || !b.rows.at) { why = "the memory of a field was not opened"; return false; }
            what(a.rows, b.rows);
            return true;
        };
        return between(in(Look), out(Look, 0), [&](const Rows &a, const Rows &b) { moves->take(a, b); }) &&
               between(out(Look, 1), in(Flow2), [&](const Rows &a, const Rows &b) { moves->half(a, b); }) && run(Flow2, why) &&
               between(out(Flow2), in(Flow3), [&](const Rows &a, const Rows &b) { moves->full(a, b); }) && run(Flow3, why) &&
               between(out(Flow3), in(Flow4), [&](const Rows &a, const Rows &b) { moves->again(a, b); }) && run(Flow4, why) &&
               between(out(Flow4), found, [&](const Rows &a, const Rows &b) { moves->last(a, b); });
    }
    Field &way() { return found; }
    // The second network: from in(Blend) to out(Blend)
    bool second(std::string &why) { return run(Blend, why); }

    Field &in(int part) { return model[part].in; }
    Field &out(int part, int i = 0) { return model[part].out[i]; }

    // One model, and back when its numbers are in out(). One call at a time for each model. The graphics chip has to be done with in() before, and may read out() after.
    bool run(int part, std::string &why)
    {
        @autoreleasepool {
            One &m = model[part];
            NSError *e = nil;
            id<MLFeatureProvider> got = [m.net predictionFromFeatures:m.given options:m.how error:&e];
            if (!got) { why = std::string(told(part).name) + ": " + text_of(e); return false; }
            for (int i = 0; i < 2 && told(part).out[i]; i++)
                if ([got featureValueForName:@(told(part).out[i])].multiArrayValue != m.out[i].numbers) { why = std::string(told(part).name) + ": Core ML put the numbers somewhere else"; return false; }
            return true;
        }
    }

private:
    struct One {
        __strong MLModel *net = nil;
        __strong id<MLFeatureProvider> given = nil;
        __strong MLPredictionOptions *how = nil;
        Field in, out[2];
    } model[PARTS];
    std::unique_ptr<Moves> moves;
    Field found;

    static bool fits(MLFeatureDescription *d, const Shape &s, std::string &why)
    {
        MLMultiArrayConstraint *c = d.multiArrayConstraint;
        if (c && c.dataType == MLMultiArrayDataTypeFloat16 && [c.shape isEqualToArray:@[ @1, @(s.channels), @(s.height), @(s.width) ]]) return true;
        why = "the model is not the one for this size";
        return false;
    }

    bool one(int p, NSString *folder, unsigned w, unsigned h, bool on_processor, std::string &why)
    {
        NSError *e = nil;
        NSFileManager *files = NSFileManager.defaultManager;
        NSString *base = [folder stringByAppendingPathComponent:@(told(p).name)], *compiled = [base stringByAppendingPathExtension:@"mlmodelc"];
        if (![files fileExistsAtPath:compiled]) {
            NSURL *made = [MLModel compileModelAtURL:[NSURL fileURLWithPath:[base stringByAppendingPathExtension:@"mlpackage"]] error:&e];
            if (!made) { why = "not compiled: " + text_of(e); return false; }
            if (![files moveItemAtURL:made toURL:[NSURL fileURLWithPath:compiled] error:&e] && ![files fileExistsAtPath:compiled]) { why = "not kept: " + text_of(e); return false; }
        }
        One &m = model[p];
        MLModelConfiguration *with = [MLModelConfiguration new];
        with.computeUnits = on_processor ? MLComputeUnitsCPUOnly : MLComputeUnitsCPUAndNeuralEngine;
        m.net = [MLModel modelWithContentsOfURL:[NSURL fileURLWithPath:compiled] configuration:with error:&e];
        if (!m.net) { why = "not opened: " + text_of(e); return false; }
        NSString *in = @(told(p).in);
        const Shape s = shape(p, 0, w, h);
        if (!fits(m.net.modelDescription.inputDescriptionsByName[in], s, why)) return false;
        if (!m.in.make(s)) { why = "no memory"; return false; }
        NSMutableDictionary *back = [NSMutableDictionary dictionary];
        for (int i = 0; i < 2 && told(p).out[i]; i++) {
            const Shape o = shape(p, p == Look ? i + 1 : 1, w, h);
            if (!fits(m.net.modelDescription.outputDescriptionsByName[@(told(p).out[i])], o, why)) return false;
            if (!m.out[i].make(o)) { why = "no memory"; return false; }
            back[@(told(p).out[i])] = m.out[i].numbers;
        }
        m.how = [MLPredictionOptions new];
        m.how.outputBackings = back;
        m.given = [[MLDictionaryFeatureProvider alloc] initWithDictionary:@{ in : [MLFeatureValue featureValueWithMultiArray:m.in.numbers] } error:&e];
        if (!m.given) { why = text_of(e); return false; }
        return run(p, why);                                             // the first call takes longest
    }
};

} // namespace rsneural

#ifdef REDSTONE_ENGINE
// The library: nothing in here throws, and every pointer it takes was checked by redstone-engine.h.
#define RS_ENGINE_API extern "C" __attribute__((visibility("default")))
RS_ENGINE_API int rs_engine_version(void) { return rsengine::VERSION; }
RS_ENGINE_API void *rs_engine_open(const char *folder, unsigned w, unsigned h, int untested, char *why, size_t n)
{
    @autoreleasepool {
        std::string wrong;
        auto made = std::make_unique<rsneural::Networks>();
        if ((untested || rsneural::proven(@(folder), wrong)) && made->open(@(folder), w, h, wrong)) return made.release();
        snprintf(why, n, "%s", wrong.c_str());
        return nullptr;
    }
}
RS_ENGINE_API void rs_engine_close(void *it) { @autoreleasepool { delete static_cast<rsneural::Networks *>(it); } }
RS_ENGINE_API IOSurfaceRef rs_engine_surface(void *it, int which, unsigned *w, unsigned *h)
{
    auto &all = *static_cast<rsneural::Networks *>(it);
    const rsneural::Field &f = which == 0 ? all.in(rsneural::Look) : which == 1 ? all.way() : which == 2 ? all.in(rsneural::Blend) : all.out(rsneural::Blend);
    *w = f.shape.width;
    *h = f.shape.channels * f.shape.height;
    return f.surface();
}
RS_ENGINE_API int rs_engine_run(void *it, int which, char *why, size_t n)
{
    std::string wrong;
    auto &all = *static_cast<rsneural::Networks *>(it);
    if (which ? all.second(wrong) : all.first(wrong)) return 1;
    snprintf(why, n, "%s", wrong.c_str());
    return 0;
}
#endif
