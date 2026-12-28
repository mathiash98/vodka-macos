// SPDX-License-Identifier: GPL-3.0-or-later
// From HybridMac by bobaknabe (https://github.com/TheHandsomeShr3k/HybridMac, fd14518). Changed for vodka-macos (28 December 2026): names of the settings.
// Makes the pictures in between of AMD's ML Frame Generation ("Redstone") from the folder that Setup makes on this Mac out of AMD's own file
// (tools/macos/redstone/). Nothing of AMD's is in here: the folder's plan.json says which program runs when, on what and how often, and this
// file reads it, checks it and puts the steps into a command buffer. Not a header for others: redstone-glue.h, the short test
// (tools/macos/redstone/smoke.sh) and the test without a graphics chip (tools/macos/tests/redstone-net.sh) include it, each as Objective-C++.
#pragma once
#import <CommonCrypto/CommonDigest.h>
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <algorithm>
#include <cmath>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>
#include <memory>
#include <mutex>
#include <string>
#include <vector>

struct RSNet;
// What is shown, and what is rendered, which is the size of depth and motion. The plan says which sizes shown there are; rendered is any from a third of
// that up to all of it.
typedef struct { unsigned shown_w, shown_h, render_w, render_h; } RSSize;
// The camera of a picture, in the world. Only looked at where `RSInput::camera` is nil. jitter: render pixels; motion_scale: makes render pixels of the
// motion texture's numbers; fov_y: radians; frame: counts pictures, 0 where nobody counts them (a gap begins a new history).
typedef struct { float position[3], right[3], up[3], forward[3], jitter[2], motion_scale[2], near_plane, fov_y; bool cancel_jitter, reset; uint64_t frame; } RSFrame;
typedef struct {
    id<MTLTexture> color, color_before, depth, depth_before, motion, output;
    id<MTLBuffer> camera;
    id<MTLFence> fence;
    void (^prelude)(id<MTLComputeCommandEncoder>);
} RSInput;
// color, color_before, output: size and format shown. depth (R32Float, near / distance) and motion (RG16Float, from now to before): render size.
// color_before: the color of the last call that did not return -1, unchanged since; nil: a copy is kept here. depth_before: that call's depth; nil: AMD's own
// last step instead of ours. It is AMD's as well at every size ours is not for (rs_own_last). camera: 208 bytes, three float4x4 by columns with the size shown
// (two uint) behind the second: before -> now, before -> the one before that, and at 144 now -> before. fence: waited for before all of it, updated behind it.
// prelude: the caller's own work first, in the same encoder.

namespace rsnet {

enum { SLOTS = 32, STEPS = 512, SMALL = 4096, SIDE = 4096, ROOM = 256 << 20 };
enum Kind : uint8_t { Buffer, Texture, Sampler, Const, Frame };
enum When : uint8_t { Always, History, First };
enum How : uint8_t { Groups, Grid, Indirect };
// What comes from outside has the first numbers, what the plan names the ones behind.
enum { Weights, Camera, OwnBuffers };
enum { Color, ColorBefore, Depth, DepthBeforeFull, Motion, Output, OwnTextures };

struct Bind { Kind kind; uint8_t slot; uint16_t which; uint32_t offset; };
struct Step {
    std::string at;
    int run = -1, jitter = -1;                   // which pipeline; the second for pictures whose jitter is taken out of the motion
    How how = Groups;
    MTLSize groups{0, 0, 0}, threads{0, 0, 0};
    uint16_t lists = 0;
    uint32_t lists_at = 0;
    When when = Always;
    bool free = false, any_width = false;
    std::vector<Bind> binds;
};
struct Numbers { std::vector<uint8_t> start; int jitter_fix = -1, motion_scale = -1, reset = -1; };
struct Picture { std::string name; MTLPixelFormat format; unsigned w, h, bytes; bool atomic; };
struct Room { std::string name; unsigned bytes; };
struct Program { std::string source, kernel; unsigned threads; bool any_width; };
struct Source { std::string file; unsigned major = 0, minor = 0; bool fast = false; };
struct Way {
    std::string name, weights, check_source, check_kernel;
    unsigned family = 0;
    std::vector<Step> steps;
    std::vector<Program> programs;
};
struct Plan {
    unsigned rw = 0, rh = 0, w = 0, h = 0;
    bool own_last = false;                       // the steps "history" are for this size: a last step of ours in place of AMD's
    std::map<std::string, Source> sources;
    std::vector<Room> buffers;
    std::vector<Picture> textures;
    std::vector<std::string> const_names, frame_names;
    std::vector<std::vector<uint8_t>> consts;
    std::vector<Numbers> frames;
    std::vector<std::pair<uint16_t, uint16_t>> swaps;
    std::map<std::string, Way> ways;
};

inline std::string text(const char *form, ...) __attribute__((format(printf, 1, 2)));
inline std::string text(const char *form, ...)
{
    char line[400];
    va_list more;
    va_start(more, form);
    vsnprintf(line, sizeof line, form, more);
    va_end(more);
    return line;
}
inline void say(char *why, size_t n, const std::string &what) { if (why && n) snprintf(why, n, "%s", what.c_str()); }
inline std::string string_of(NSError *error) { return error.localizedDescription.UTF8String ?: "no reason given"; }
inline bool turned_off(const char *name) { const char *e = getenv(name); return e && !strcmp(e, "0"); }

// Reads JSON without trusting it. The first thing wrong is kept, and what is read after it is empty.
struct Reader {
    std::string wrong;
    bool good() const { return wrong.empty(); }
    void bad(const std::string &what) { if (wrong.empty()) wrong = what; }
    NSDictionary *dict(id x, const char *what) { if ([x isKindOfClass:NSDictionary.class]) return x; bad(text("%s is no list of names", what)); return @{}; }
    NSArray *list(id x, const char *what, size_t least, size_t most)
    {
        if ([x isKindOfClass:NSArray.class] && [x count] >= least && [x count] <= most) return x;
        bad(text("%s is no list of %zu to %zu", what, least, most));
        return @[];
    }
    std::string word(id x, const char *what)
    {
        const char *s = [x isKindOfClass:NSString.class] ? [x UTF8String] : nullptr;
        const size_t n = s ? strlen(s) : 0;
        if (n > 0 && n < 100 && n == [x lengthOfBytesUsingEncoding:NSUTF8StringEncoding]) return s;
        bad(text("%s is no name", what));
        return "";
    }
    unsigned number(id x, const char *what, unsigned least, unsigned most)
    {
        if ([x isKindOfClass:NSNumber.class]) {
            const double v = [x doubleValue];
            if (v >= least && v <= most && v == std::floor(v)) return unsigned(v);
        }
        bad(text("%s is no number from %u to %u", what, least, most));
        return least;
    }
    MTLSize size(id x, const char *what, unsigned most)
    {
        NSArray *a = list(x, what, 3, 3);
        return a.count == 3 ? MTLSizeMake(number(a[0], what, 1, most), number(a[1], what, 1, most), number(a[2], what, 1, most)) : MTLSizeMake(1, 1, 1);
    }
    bool flag(id x, const char *what) { return x && number(x, what, 0, 1); }
    // A file right in the folder: nothing leads out of it.
    std::string file(id x, const char *what)
    {
        const std::string s = word(x, what);
        if (s.find('/') == std::string::npos && s.find('\\') == std::string::npos && (s.empty() || s[0] != '.')) return s;
        bad(text("%s leads out of the folder", what));
        return "";
    }
    std::vector<uint8_t> bytes(id x, const char *what)
    {
        const char *s = [x isKindOfClass:NSString.class] ? [x UTF8String] : nullptr;
        const size_t n = s ? strlen(s) : 0;
        std::vector<uint8_t> out;
        const auto digit = [](char c) { return c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : -1; };
        bool fine = n >= 8 && n % 8 == 0 && n <= 2 * SMALL;
        for (size_t i = 0; fine && i < n; i += 2) {
            const int a = digit(s[i]), b = digit(s[i + 1]);
            fine = a >= 0 && b >= 0;
            out.push_back(uint8_t(a * 16 + b));
        }
        if (fine) return out;
        bad(text("%s is not up to %d bytes as hex digits", what, SMALL));
        return std::vector<uint8_t>(16);
    }
};

inline bool format_of(const std::string &name, MTLPixelFormat &format, unsigned &bytes)
{
    static const struct { const char *name; MTLPixelFormat format; unsigned bytes; } all[] = {
        { "RG8Unorm", MTLPixelFormatRG8Unorm, 2 }, { "RGBA8Unorm", MTLPixelFormatRGBA8Unorm, 4 }, { "RG16Float", MTLPixelFormatRG16Float, 4 },
        { "RGBA16Float", MTLPixelFormatRGBA16Float, 8 }, { "R32Float", MTLPixelFormatR32Float, 4 }, { "RG32Uint", MTLPixelFormatRG32Uint, 8 } };
    for (const auto &f : all) if (name == f.name) { format = f.format; bytes = f.bytes; return true; }
    return false;
}
inline int find(const std::vector<std::string> &names, const std::string &name)
{
    const auto at = std::find(names.begin(), names.end(), name);
    return at == names.end() ? -1 : int(at - names.begin());
}
inline std::vector<std::string> buffer_names(const Plan &p)
{
    std::vector<std::string> names{ "weights", "camera" };
    for (const auto &b : p.buffers) names.push_back(b.name);
    return names;
}
inline std::vector<std::string> texture_names(const Plan &p)
{
    std::vector<std::string> names{ "color", "color_before", "depth", "depth_before_full", "motion", "output" };
    for (const auto &t : p.textures) names.push_back(t.name);
    return names;
}
inline NSArray *in_order(NSDictionary *d) { return [d.allKeys sortedArrayUsingSelector:@selector(compare:)]; }

inline void read_step(Reader &r, const Plan &p, Way &way, NSDictionary *s, const std::vector<std::string> &buffers, const std::vector<std::string> &textures)
{
    Step step;
    step.at = r.word(s[@"at"], "a step's name");
    const std::string here = "step " + step.at;
    const char *me = here.c_str();
    const std::string source = r.word(s[@"source"], me);
    if (r.good() && !p.sources.count(source)) r.bad(here + ": no source " + source);
    step.threads = r.size(s[@"threads"], me, 1024);
    const unsigned crew = unsigned(step.threads.width * step.threads.height * step.threads.depth);
    if (crew > 1024) r.bad(here + ": too many threads");
    step.any_width = r.flag(s[@"any_width"], me);
    const auto program = [&](const std::string &kernel) {
        for (size_t i = 0; i < way.programs.size(); i++) {
            Program &have = way.programs[i];
            if (have.source != source || have.kernel != kernel) continue;
            have.threads = std::max(have.threads, crew);
            have.any_width = have.any_width && step.any_width;
            return int(i);
        }
        way.programs.push_back({ source, kernel, crew, step.any_width });
        return int(way.programs.size()) - 1;
    };
    step.run = program(r.word(s[@"kernel"], me));
    if (s[@"jitter"]) step.jitter = program(r.word(s[@"jitter"], me));
    if ((s[@"groups"] != nil) + (s[@"grid"] != nil) + (s[@"indirect"] != nil) != 1) r.bad(here + ": not one size");
    if (s[@"groups"]) step.groups = r.size(s[@"groups"], me, 65536);
    if (s[@"grid"]) { step.how = Grid; step.groups = r.size(s[@"grid"], me, 65536); }
    if (s[@"indirect"]) {
        NSArray *a = r.list(s[@"indirect"], me, 2, 2);
        step.how = Indirect;
        if (a.count == 2) {
            const int b = find(buffers, r.word(a[0], me));
            step.lists_at = r.number(a[1], me, 0, ROOM);
            if (b < OwnBuffers || step.lists_at % 4 || step.lists_at + 12 > p.buffers[size_t(b - OwnBuffers)].bytes) r.bad(here + ": its size is nowhere");
            else step.lists = uint16_t(b);
        }
    }
    const std::string when = s[@"when"] ? r.word(s[@"when"], me) : "always";
    if (when == "history") step.when = History;
    else if (when == "first") step.when = First;
    else if (when != "always") r.bad(here + ": unknown when");
    step.free = r.flag(s[@"free"], me);
    for (id x in r.list(s[@"bind"], me, 0, 48)) {
        NSArray *a = r.list(x, me, 3, 4);
        if (a.count < 3) return;
        const std::string kind = r.word(a[0], me), name = r.word(a[2], me);
        Bind b{ Buffer, uint8_t(r.number(a[1], me, 0, SLOTS - 2)), 0, 0 };
        int which = -1;
        if (kind == "buffer") which = find(buffers, name);
        else if (kind == "texture") { b.kind = Texture; which = find(textures, name); }
        else if (kind == "sampler") { b.kind = Sampler; which = b.slot > 15 ? -1 : name == "nearest" ? 0 : name == "color" ? 1 : -1; }
        else if (kind == "const") { b.kind = Const; which = find(p.const_names, name); }
        else if (kind == "frame") { b.kind = Frame; which = find(p.frame_names, name); }
        if (which < 0) { r.bad(here + ": no " + kind + " " + name); return; }
        b.which = uint16_t(which);
        if (a.count == 4) {
            b.offset = r.number(a[3], me, 0, ROOM);
            const bool own = b.kind == Buffer && which >= OwnBuffers;
            if (b.offset % 256 || (b.kind != Buffer) || which == Camera || (own && b.offset >= p.buffers[size_t(which - OwnBuffers)].bytes)) r.bad(here + ": wrong offset");
        }
        for (const Bind &other : step.binds)
            if (other.slot == b.slot && (other.kind == b.kind || (other.kind != Texture && other.kind != Sampler && b.kind != Texture && b.kind != Sampler)))
                r.bad(here + text(": slot %u twice", b.slot));
        step.binds.push_back(b);
    }
    way.steps.push_back(std::move(step));
}

// plan.json as this file uses it, for one size. Every name is looked up and every size checked here, none of it while pictures are made.
inline bool read_plan(NSData *data, const RSSize &size, Plan &p, std::string &why)
{
    Reader r;
    NSError *error = nil;
    id read = data.length ? [NSJSONSerialization JSONObjectWithData:data options:0 error:&error] : nil;
    if (!read) { why = "plan.json cannot be read: " + string_of(error); return false; }
    NSDictionary *root = r.dict(read, "plan.json");
    if (r.good()) r.number(root[@"v"], "the plan's version", 2, 2);
    const auto two = [&](id x, const char *what, unsigned &a, unsigned &b) {
        NSArray *l = r.list(x, what, 2, 2);
        if (l.count == 2) { a = r.number(l[0], what, 1, SIDE); b = r.number(l[1], what, 1, SIDE); }
    };
    // A whole plan for each size shown. The sources are the same for all: they are told the size when they are compiled.
    p.w = size.shown_w; p.h = size.shown_h; p.rw = size.render_w; p.rh = size.render_h;
    id mine = r.dict(root[@"displays"], "displays")[@(text("%ux%u", p.w, p.h).c_str())];
    if (r.good() && !mine) r.bad(text("no pictures of %ux%u are made", p.w, p.h));
    if (p.rw > p.w || p.rh > p.h || 3ull * p.rw < p.w || 3ull * p.rh < p.h) r.bad(text("no pictures of %ux%u are made out of %ux%u", p.w, p.h, p.rw, p.rh));
    NSDictionary *d = r.dict(mine, "the plan of a size");
    if (d[@"clean"]) {
        unsigned w = 0, h = 0;
        two(d[@"clean"], "clean", w, h);
        p.own_last = w == p.rw && h == p.rh;
    }
    NSDictionary *sources = r.dict(root[@"sources"], "sources");
    for (id name in in_order(sources)) {
        NSDictionary *s = r.dict(sources[name], "a source");
        Source one;
        one.file = r.file(s[@"file"], "a source's file");
        two(s[@"std"], "a source's std", one.major, one.minor);
        if (one.major < 2 || one.major > 4 || one.minor > 9) r.bad("a source's std is unknown");
        const std::string functions = s[@"functions"] ? r.word(s[@"functions"], "a source's functions") : "precise";
        if (functions != "fast" && functions != "precise") r.bad("a source's functions are neither fast nor precise");
        one.fast = functions == "fast";
        p.sources[r.word(name, "a source's name")] = one;
    }
    NSDictionary *buffers = r.dict(d[@"buffers"], "buffers"), *textures = r.dict(d[@"textures"], "textures");
    uint64_t all = 0;
    for (id name in in_order(buffers)) {
        p.buffers.push_back({ r.word(name, "a buffer's name"), r.number(buffers[name], "a buffer's size", 16, ROOM) });
        all += p.buffers.back().bytes;
    }
    for (id name in in_order(textures)) {
        NSDictionary *t = r.dict(textures[name], "a texture");
        Picture one{ r.word(name, "a texture's name"), MTLPixelFormatInvalid, 0, 0, 0, r.flag(t[@"atomic"], "atomic") };
        two(t[@"size"], "a texture's size", one.w, one.h);
        if (!format_of(r.word(t[@"format"], "a texture's format"), one.format, one.bytes) || (one.atomic && one.format != MTLPixelFormatRG32Uint)) r.bad("a texture's format is unknown");
        all += uint64_t(one.w) * one.h * one.bytes;
        p.textures.push_back(one);
    }
    if (all > ROOM || p.buffers.size() > 64 || p.textures.size() > 64) r.bad("the plan asks for too much memory");
    NSDictionary *consts = r.dict(d[@"constants"], "constants"), *frames = r.dict(d[@"frame"], "frame");
    for (id name in in_order(consts)) { p.const_names.push_back(r.word(name, "a constant's name")); p.consts.push_back(r.bytes(consts[name], "a constant")); }
    for (id name in in_order(frames)) {
        NSDictionary *f = r.dict(frames[name], "numbers of a picture"), *fields = r.dict(f[@"fields"], "fields");
        Numbers n;
        n.start = r.bytes(f[@"start"], "numbers of a picture");
        const unsigned size = r.number(f[@"bytes"], "their size", 4, SMALL);
        if (size != n.start.size()) r.bad("numbers of a picture have another size than told");
        for (id key in in_order(fields)) {
            const std::string field = r.word(key, "a field");
            const unsigned at = r.number(fields[key], "a field's place", 0, SMALL), need = field == "reset" ? 4 : 8;
            int *to = field == "jitter_fix" ? &n.jitter_fix : field == "motion_scale" ? &n.motion_scale : field == "reset" ? &n.reset : nullptr;
            if (!to || at % 4 || at + need > size) r.bad("unknown field " + field);
            else *to = int(at);
        }
        p.frame_names.push_back(r.word(name, "a name of numbers"));
        p.frames.push_back(n);
    }
    const std::vector<std::string> bs = buffer_names(p), ts = texture_names(p);
    for (const auto *names : { &bs, &ts }) for (size_t i = 0; i < names->size(); i++) if (find(*names, (*names)[i]) != int(i)) r.bad("a name of ours is taken: " + (*names)[i]);
    for (id x in r.list(d[@"swap"], "swap", 0, 16)) {
        NSArray *l = r.list(x, "swap", 2, 2);
        if (l.count != 2) break;
        const int a = find(ts, r.word(l[0], "swap")), b = find(ts, r.word(l[1], "swap"));
        if (a < OwnTextures || b < OwnTextures || a == b) { r.bad("swap names no two textures of the plan"); break; }
        const Picture &one = p.textures[size_t(a - OwnTextures)], &other = p.textures[size_t(b - OwnTextures)];
        if (one.w != other.w || one.h != other.h || one.format != other.format || one.atomic != other.atomic) r.bad("swap names two textures that differ");
        p.swaps.push_back({ uint16_t(a), uint16_t(b) });
    }
    NSDictionary *ways = r.dict(d[@"ways"], "ways");
    for (id name in in_order(ways)) {
        NSDictionary *w = r.dict(ways[name], "a way");
        Way way;
        way.name = r.word(name, "a way's name");
        way.family = r.number(w[@"family"], "a way's family", 1, 30);
        way.weights = r.file(w[@"weights"], "a way's weights");
        if (w[@"check"]) {
            NSArray *check = r.list(w[@"check"], "a way's check", 2, 2);
            if (check.count == 2) { way.check_source = r.word(check[0], "a way's check"); way.check_kernel = r.word(check[1], "a way's check"); }
            if (r.good() && !p.sources.count(way.check_source)) r.bad("a way's check is nowhere");
        }
        for (id s in r.list(w[@"steps"], "a way's steps", 1, STEPS)) {
            NSDictionary *step = r.dict(s, "a step");
            if (r.good() && (p.own_last || ![step[@"when"] isEqual:@"history"])) read_step(r, p, way, step, bs, ts);
        }
        if (way.steps.empty()) r.bad("a way has no step");
        p.ways[way.name] = std::move(way);
    }
    if (p.ways.empty()) r.bad("the plan has no way");
    why = r.wrong;
    return r.good();
}

// The files of the folder, each read once and held against its sum in redstone.json.
struct Folder {
    NSString *path = nil;
    std::map<std::string, std::string> sums;
    static NSData *read(NSString *file, size_t most)
    {
        NSNumber *size = [NSFileManager.defaultManager attributesOfItemAtPath:file.stringByResolvingSymlinksInPath error:nil][NSFileSize];
        return size && size.unsignedLongLongValue <= most ? [NSData dataWithContentsOfFile:file] : nil;
    }
    bool open(NSString *folder, std::string &why)
    {
        path = folder;
        Reader r;
        NSData *data = folder.length ? read([folder stringByAppendingPathComponent:@"redstone.json"], 1 << 20) : nil;
        id root = data.length ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
        if (!root) { why = "redstone.json is not there or cannot be read"; return false; }
        NSDictionary *d = r.dict(root, "redstone.json"), *files = r.dict(d[@"files"], "files of redstone.json");
        if (r.good()) r.number(d[@"v"], "the version of redstone.json", 1, 1);
        for (id name in in_order(files)) sums[r.word(name, "a file of redstone.json")] = r.word(files[name], "a sum of redstone.json");
        why = r.wrong;
        return r.good();
    }
    NSData *get(const std::string &name, std::string &why) const
    {
        const auto sum = sums.find(name);
        if (sum == sums.end()) { why = name + " has no sum in redstone.json"; return nil; }
        NSData *data = read([path stringByAppendingPathComponent:@(name.c_str())], 64 << 20);
        if (!data.length) { why = name + " is not there or cannot be read"; return nil; }
        unsigned char digest[CC_SHA256_DIGEST_LENGTH];
        char hex[2 * sizeof digest + 1];
        CC_SHA256(data.bytes, CC_LONG(data.length), digest);
        for (size_t i = 0; i < sizeof digest; i++) snprintf(hex + 2 * i, 3, "%02x", digest[i]);
        if (sum->second == hex) return data;
        why = name + " is not the file that was made here";
        return nil;
    }
};

// Whether this macOS knows the language a source is written in.
inline bool speaks(const Source &s)
{
    const unsigned v = s.major * 10 + s.minor;
    if (v <= 32) return true;
    if (@available(macOS 27.0, *)) return v <= 41;
    if (@available(macOS 26.0, *)) return v <= 40;
    return false;
}

inline bool pose_good(const RSFrame &f)
{
    const auto dot = [](const float *a, const float *b) { return double(a[0]) * b[0] + double(a[1]) * b[1] + double(a[2]) * b[2]; };
    const float *const axes[3] = { f.right, f.up, f.forward };
    for (int i = 0; i < 3; i++) {
        if (!std::isfinite(f.position[i])) return false;
        for (int k = 0; k <= i; k++) if (!(std::abs(dot(axes[i], axes[k]) - (i == k)) < 0.002)) return false;
    }
    return f.near_plane > 0 && std::isfinite(f.near_plane) && f.fov_y > 0 && f.fov_y < 3.141592653589793;
}
// From the picture of one camera to that of another, by columns: x and y from -1 to 1, near / distance, 1. Nil: a camera that was never told, which has
// no turn, no step and no lens.
inline bool carry(float out[16], const RSFrame *from, const RSFrame *to, double aspect)
{
    double m[4][4] = {};
    if (from) {
        const double y = 1.0 / std::tan(0.5 * double(from->fov_y)), x = y / aspect;
        for (int j = 0; j < 3; j++) {
            m[0][j] = from->right[j] / x;
            m[1][j] = from->up[j] / y;
            m[2][j] = (double(from->position[j]) - (to ? to->position[j] : 0.0)) / from->near_plane;      // their difference first: the world is large
            m[3][j] = from->forward[j];
        }
        m[2][3] = 1.0 / from->near_plane;
    } else {
        for (int i = 0; i < 4; i++) m[i][i] = 1;
        for (int j = 0; to && j < 3; j++) m[3][j] = -double(to->position[j]);
    }
    for (int i = 0; i < 4; i++) {
        double *c = m[i];
        if (to) {
            const double y = 1.0 / std::tan(0.5 * double(to->fov_y)), x = y / aspect;
            const auto along = [c](const float *axis) { return c[0] * axis[0] + c[1] * axis[1] + c[2] * axis[2]; };
            const double a = along(to->right) * x, b = along(to->up) * y, z = to->near_plane * c[3], w = along(to->forward);
            c[0] = a; c[1] = b; c[2] = z; c[3] = w;
        }
        for (int j = 0; j < 4; j++) { out[4 * i + j] = float(c[j]); if (!std::isfinite(out[4 * i + j])) return false; }
    }
    return true;
}
// The first 144 bytes of `RSInput::camera`, for a caller that knows the cameras.
struct Cameras { float to_now[16], to_older[16]; uint32_t shown[4]; };

} // namespace rsnet

struct RSNet {
    rsnet::Plan plan;
    rsnet::Way way;
    __strong id<MTLDevice> device = nil;
    __strong id<MTLCommandQueue> queue = nil;    // the caller's, from the first picture on
    MTLPixelFormat format = MTLPixelFormatInvalid;
    std::vector<__strong id<MTLComputePipelineState>> programs;
    std::vector<__strong id<MTLBuffer>> buffers, consts;
    std::vector<__strong id<MTLTexture>> textures;
    __strong id<MTLSamplerState> samplers[2] = { nil, nil };
    __strong id<MTLTexture> copy = nil;          // the last color, for a caller that does not keep it
    bool copied = false;
    unsigned history = 0;                        // how many pictures are behind the next one, 2 at most
    RSFrame last = {}, older = {};
};

namespace rsnet {

// The programs of a way: every source as soon as there is room, and its programs when it is done. Never more than half of the cores: a title is running.
inline bool compile(RSNet &net, const Folder &folder, id<MTLComputePipelineState> __strong *check, std::string &why)
{
    std::vector<Program> &list = net.way.programs;
    const bool checked = !net.way.check_kernel.empty();
    std::vector<Program> all = list;
    if (checked) all.push_back({ net.way.check_source, net.way.check_kernel, 32, false });
    NSOperationQueue *work = [NSOperationQueue new];
    work.maxConcurrentOperationCount = NSInteger(std::max<NSUInteger>(NSProcessInfo.processInfo.activeProcessorCount / 2, 1));
    work.qualityOfService = NSQualityOfServiceUtility;
    struct Shared { std::mutex lock; std::string wrong; std::map<std::string, __strong id<MTLLibrary>> libraries; std::vector<__strong id<MTLComputePipelineState>> made; };
    auto shared = std::make_shared<Shared>();
    shared->made.resize(all.size());
    id<MTLDevice> device = net.device;
    // The numbers of this size, for every text. RS_PQ: the only pictures of 16 bits are the PQ codes of HDR (hdr-fg.h).
    NSMutableDictionary *macros = [@{ @"RS_W": @(net.plan.w), @"RS_H": @(net.plan.h), @"RS_RW": @(net.plan.rw), @"RS_RH": @(net.plan.rh) } mutableCopy];
    if (net.format == MTLPixelFormatRGBA16Float) macros[@"RS_PQ"] = @1;
    const auto fail = [shared](const std::string &what) { std::lock_guard<std::mutex> hold(shared->lock); if (shared->wrong.empty()) shared->wrong = what; };
    const auto failed = [shared] { std::lock_guard<std::mutex> hold(shared->lock); return !shared->wrong.empty(); };
    std::map<std::string, __strong NSOperation *> parts;
    for (const Program &p : all) {
        if (parts.count(p.source)) continue;
        const std::string name = p.source;
        const Source source = net.plan.sources[name];
        if (!speaks(source)) { why = text("this macOS does not know Metal %u.%u", source.major, source.minor); return false; }
        NSData *data = folder.get(source.file, why);
        NSString *words = data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : nil;
        if (!words) { if (data) why = source.file + " is no text"; return false; }
        parts[name] = [NSBlockOperation blockOperationWithBlock:^{
            if (failed()) return;
            @autoreleasepool {
                MTLCompileOptions *options = [MTLCompileOptions new];
                options.languageVersion = MTLLanguageVersion((source.major << 16) + source.minor);
                options.mathMode = MTLMathModeSafe;
                options.preprocessorMacros = macros;
                options.mathFloatingPointFunctions = source.fast ? MTLMathFloatingPointFunctionsFast : MTLMathFloatingPointFunctionsPrecise;
                NSError *error = nil;
                id<MTLLibrary> library = [device newLibraryWithSource:words options:options error:&error];
                if (!library) { fail(source.file + " was not compiled: " + string_of(error)); return; }
                std::lock_guard<std::mutex> hold(shared->lock);
                shared->libraries[name] = library;
            }
        }];
    }
    for (const auto &part : parts) [work addOperation:part.second];
    for (size_t i = 0; i < all.size(); i++) {
        const Program p = all[i];
        NSBlockOperation *one = [NSBlockOperation blockOperationWithBlock:^{
            if (failed()) return;
            @autoreleasepool {
                id<MTLLibrary> library = nil;
                { std::lock_guard<std::mutex> hold(shared->lock); library = shared->libraries[p.source]; }
                id<MTLFunction> function = [library newFunctionWithName:@(p.kernel.c_str())];
                NSError *error = nil;
                id<MTLComputePipelineState> made = function ? [device newComputePipelineStateWithFunction:function error:&error] : nil;
                if (!made) fail(p.kernel + ": " + (function ? string_of(error) : "not in " + p.source));
                else if (made.maxTotalThreadsPerThreadgroup < p.threads) fail(p.kernel + text(": this chip runs %lu threads at once, not %u", (unsigned long)made.maxTotalThreadsPerThreadgroup, p.threads));
                else if (!p.any_width && made.threadExecutionWidth != 32) fail(p.kernel + text(": this chip runs it %lu wide, not 32", (unsigned long)made.threadExecutionWidth));
                else { std::lock_guard<std::mutex> hold(shared->lock); shared->made[i] = made; }
            }
        }];
        [one addDependency:parts[p.source]];
        [work addOperation:one];
    }
    [work waitUntilAllOperationsAreFinished];
    why = shared->wrong;
    if (!why.empty()) return false;
    if (checked) { *check = shared->made.back(); shared->made.pop_back(); }
    net.programs = shared->made;
    return true;
}

// All memory of the plan, for the graphics chip alone and 0 to begin with, and the test of a way that depends on how the chip hands out its registers.
inline bool prepare(RSNet &net, const Folder &folder, id<MTLComputePipelineState> check, std::string &why)
{
    id<MTLDevice> device = net.device;
    NSData *weights = folder.get(net.way.weights, why);
    if (!weights) return false;
    for (const Step &s : net.way.steps) for (const Bind &b : s.binds)
        if (b.kind == Buffer && b.which == Weights && b.offset >= weights.length) { why = "step " + s.at + ": beyond the weights"; return false; }
    why = "no memory for the frame generation";
    net.buffers = { [device newBufferWithBytes:weights.bytes length:weights.length options:MTLResourceStorageModeShared], nil };
    if (!net.buffers[Weights]) return false;
    net.buffers[Weights].label = @"Redstone weights";
    NSUInteger most = 16;
    for (const Room &room : net.plan.buffers) {
        id<MTLBuffer> b = [device newBufferWithLength:room.bytes options:MTLResourceStorageModePrivate];
        if (!b) return false;
        b.label = [@"Redstone " stringByAppendingString:@(room.name.c_str())];
        net.buffers.push_back(b);
    }
    net.textures.assign(OwnTextures, nil);
    for (const Picture &p : net.plan.textures) {
        MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:p.format width:p.w height:p.h mipmapped:NO];
        d.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite | (p.atomic ? MTLTextureUsageShaderAtomic : 0);
        d.storageMode = MTLStorageModePrivate;
        id<MTLTexture> t = [device newTextureWithDescriptor:d];
        if (!t) return false;
        t.label = [@"Redstone " stringByAppendingString:@(p.name.c_str())];
        net.textures.push_back(t);
        most = std::max<NSUInteger>(most, NSUInteger(p.w) * p.h * p.bytes);
    }
    for (const auto &c : net.plan.consts) {
        id<MTLBuffer> b = [device newBufferWithBytes:c.data() length:c.size() options:MTLResourceStorageModeShared];
        if (!b) return false;
        net.consts.push_back(b);
    }
    MTLSamplerDescriptor *s = [MTLSamplerDescriptor new];
    s.sAddressMode = s.tAddressMode = MTLSamplerAddressModeClampToEdge;
    s.minFilter = s.magFilter = MTLSamplerMinMagFilterNearest;
    net.samplers[0] = [device newSamplerStateWithDescriptor:s];
    // Colors are read between the pixels: closer to the real picture than the nearest one, and it costs nothing.
    if (!turned_off("VODKA_REDSTONE_LINEAR")) s.minFilter = s.magFilter = MTLSamplerMinMagFilterLinear;
    net.samplers[1] = [device newSamplerStateWithDescriptor:s];
    id<MTLBuffer> zero = [device newBufferWithLength:most options:MTLResourceStorageModePrivate];
    id<MTLBuffer> flags = [device newBufferWithLength:32 * sizeof(uint32_t) options:MTLResourceStorageModeShared];
    id<MTLCommandQueue> queue = [device newCommandQueue];
    id<MTLCommandBuffer> commands = [queue commandBuffer];
    if (!net.samplers[0] || !net.samplers[1] || !zero || !flags || !commands) return false;
    memset(flags.contents, 0xff, flags.length);
    id<MTLBlitCommandEncoder> blit = [commands blitCommandEncoder];
    [blit fillBuffer:zero range:NSMakeRange(0, most) value:0];
    for (size_t i = OwnBuffers; i < net.buffers.size(); i++) [blit fillBuffer:net.buffers[i] range:NSMakeRange(0, net.buffers[i].length) value:0];
    for (size_t i = 0; i < net.plan.textures.size(); i++) {
        const Picture &p = net.plan.textures[i];
        [blit copyFromBuffer:zero sourceOffset:0 sourceBytesPerRow:NSUInteger(p.w) * p.bytes sourceBytesPerImage:NSUInteger(p.w) * p.h * p.bytes sourceSize:MTLSizeMake(p.w, p.h, 1)
                   toTexture:net.textures[OwnTextures + i] destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(0, 0, 0)];
    }
    [blit endEncoding];
    if (check) {
        id<MTLComputeCommandEncoder> e = [commands computeCommandEncoder];
        [e setComputePipelineState:check];
        [e setBuffer:flags offset:0 atIndex:0];
        [e dispatchThreadgroups:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(32, 1, 1)];
        [e endEncoding];
    }
    [commands commit];
    [commands waitUntilCompleted];
    if (commands.status != MTLCommandBufferStatusCompleted) { why = "the graphics chip did not prepare the memory: " + string_of(commands.error); return false; }
    const uint32_t *flag = static_cast<const uint32_t *>(flags.contents);
    for (int i = 0; check && i < 32; i++) if (flag[i]) { why = "this chip hands out its registers another way"; return false; }
    why.clear();
    return true;
}

inline bool texture_fits(id<MTLTexture> t, id<MTLDevice> device, MTLPixelFormat format, unsigned w, unsigned h, MTLTextureUsage use)
{
    return t && t.device == device && t.textureType == MTLTextureType2D && t.width == w && t.height == h && t.pixelFormat == format && !t.framebufferOnly &&
           t.storageMode != MTLStorageModeMemoryless && (t.usage == MTLTextureUsageUnknown || (t.usage & use) == use);
}

} // namespace rsnet

// The camera that never moved, one unit for one render pixel.
inline RSFrame rs_frame(void) { return { {0, 0, 0}, {1, 0, 0}, {0, 1, 0}, {0, 0, 1}, {0, 0}, {1, 1}, 0.1f, 1.0471975512f, false, false, 0 }; }

// Reads and checks the folder and makes everything: seconds the first time, so never where pictures are waited for. way: nil for the best this chip can do.
inline RSNet *rs_open(id<MTLDevice> device, NSString *folder, MTLPixelFormat format, RSSize size, const char *way, char *why, size_t n)
{
    using namespace rsnet;
    @autoreleasepool {
        std::string wrong;
        Folder files;
        Plan plan;
        const auto refuse = [&](const std::string &what) -> RSNet * { say(why, n, what); return nullptr; };
        if (!device) return refuse("no graphics chip");
        if (format != MTLPixelFormatRGBA8Unorm && format != MTLPixelFormatBGRA8Unorm && format != MTLPixelFormatRGBA16Float) return refuse("pictures of this format are not made");
        if (!files.open(folder, wrong)) return refuse(wrong);
        NSData *data = files.get("plan.json", wrong);
        if (!data || !read_plan(data, size, plan, wrong)) return refuse(wrong);
        std::vector<const Way *> tries;
        if (way) {
            const auto asked = plan.ways.find(way);
            if (asked == plan.ways.end()) return refuse(std::string("the plan has no way ") + way);
            tries.push_back(&asked->second);
        } else for (const auto &w : plan.ways) tries.push_back(&w.second);
        tries.erase(std::remove_if(tries.begin(), tries.end(), [&](const Way *w) { return ![device supportsFamily:MTLGPUFamily(1000 + w->family)]; }), tries.end());
        std::sort(tries.begin(), tries.end(), [](const Way *a, const Way *b) { return a->family > b->family; });
        if (tries.empty()) return refuse("this graphics chip is too old for it");
        if (tries.size() > 2) tries.resize(2);
        std::string first;
        for (const Way *one : tries) {
            auto net = std::make_unique<RSNet>();
            net->plan = plan;
            net->way = *one;
            net->device = device;
            net->format = format;
            id<MTLComputePipelineState> check = nil;
            if (compile(*net, files, &check, wrong) && prepare(*net, files, check, wrong)) {
                if (!first.empty()) fprintf(stderr, "vodka-redstone: AMD Redstone takes the way %s, for %s\n", one->name.c_str(), first.c_str());
                say(why, n, "");
                return net.release();
            }
            first += (first.empty() ? "" : "; ") + one->name + ": " + wrong;
        }
        return refuse(first);
    }
}

// Puts one picture into `commands`. -1: nothing was put in and the history is as it was (`why`). 0: this picture begins a history. 1: `output` gets the picture
// between the last one and this one. One thread at a time, all command buffers of one queue, committed in this order.
inline int rs_encode(RSNet *net, id<MTLCommandBuffer> commands, const RSInput *in, const RSFrame *frame, char *why, size_t n)
{
    using namespace rsnet;
    const auto refuse = [&](const char *what) { say(why, n, what); return -1; };
    if (!net || !in || !frame || !commands || commands.device != net->device || commands.status >= MTLCommandBufferStatusCommitted ||
        (net->queue && commands.commandQueue != net->queue)) return refuse("no open command buffer of the queue the pictures began on");
    const Plan &plan = net->plan;
    id<MTLDevice> device = net->device;
    const MTLTextureUsage read = MTLTextureUsageShaderRead;
    if (in->color == in->output || !texture_fits(in->color, device, net->format, plan.w, plan.h, read) ||
        !texture_fits(in->output, device, net->format, plan.w, plan.h, MTLTextureUsageShaderWrite) ||
        !texture_fits(in->depth, device, MTLPixelFormatR32Float, plan.rw, plan.rh, read) || !texture_fits(in->motion, device, MTLPixelFormatRG16Float, plan.rw, plan.rh, read) ||
        (in->color_before && (in->color_before == in->output || !texture_fits(in->color_before, device, net->format, plan.w, plan.h, read))))
        return refuse("a picture of another size, format or use");
    if (in->camera && (in->camera.device != device || in->camera.length < sizeof(Cameras))) return refuse("the camera has too few bytes");
    const bool ours = plan.own_last && in->depth_before && in->camera;
    if (ours && (in->depth_before == in->depth || in->camera.length < sizeof(Cameras) + 64 || !texture_fits(in->depth_before, device, MTLPixelFormatR32Float, plan.rw, plan.rh, read)))
        return refuse("the last step needs the depth of the last picture and 208 bytes of camera");
    if (in->fence && in->fence.device != device) return refuse("a fence of another chip");
    for (int i = 0; i < 2; i++)
        if (!std::isfinite(frame->jitter[i]) || !std::isfinite(frame->motion_scale[i]) || frame->motion_scale[i] == 0) return refuse("jitter or the scale of motion is no number");
    if (!in->color_before && !net->copy) {
        MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:net->format width:plan.w height:plan.h mipmapped:NO];
        d.usage = read;
        d.storageMode = MTLStorageModePrivate;
        net->copy = [device newTextureWithDescriptor:d];
        if (!net->copy) return refuse("no memory for the last picture");
        net->copy.label = @"Redstone last color";
    }
    const bool reset = frame->reset || !net->history || (!in->color_before && !net->copied) || (frame->frame && net->last.frame && frame->frame != net->last.frame + 1);
    const bool own = ours && !reset;             // our last step in place of AMD's

    // Everything that can fail comes before the encoder: a command buffer that holds a fence must not be thrown away.
    Cameras cameras = {};
    if (!in->camera) {
        const double aspect = double(plan.rw) / plan.rh;
        const RSFrame *before = net->history >= 1 && pose_good(net->last) ? &net->last : nullptr, *older = before && net->history >= 2 && pose_good(net->older) ? &net->older : nullptr;
        if (!pose_good(*frame) || !carry(cameras.to_now, before, frame, aspect) || !carry(cameras.to_older, before, older, aspect)) return refuse("no camera can stand like this");
        cameras.shown[0] = plan.w;
        cameras.shown[1] = plan.h;
    }
    std::vector<std::vector<uint8_t>> numbers;
    numbers.reserve(plan.frames.size());
    for (const Numbers &f : plan.frames) {
        numbers.push_back(f.start);
        uint8_t *to = numbers.back().data();
        if (f.jitter_fix >= 0) {
            float fix[2] = { 0, 0 };
            for (int i = 0; frame->cancel_jitter && i < 2; i++) fix[i] = ((net->history ? net->last.jitter[i] : 0.0f) - frame->jitter[i]) / frame->motion_scale[i];
            if (!std::isfinite(fix[0]) || !std::isfinite(fix[1])) return refuse("jitter is no number");
            memcpy(to + f.jitter_fix, fix, sizeof fix);
        }
        if (f.motion_scale >= 0) memcpy(to + f.motion_scale, frame->motion_scale, 8);
        const uint32_t begins = reset;
        if (f.reset >= 0) memcpy(to + f.reset, &begins, 4);
    }
    bool jitter = false;
    for (const Step &s : net->way.steps) jitter = jitter || s.jitter >= 0;
    if (frame->cancel_jitter && !jitter) return refuse("the plan does not take jitter out of motion");
    id<MTLComputeCommandEncoder> e = [commands computeCommandEncoder];
    if (!e) return refuse("the command buffer takes no more work");

    // Nothing below may fail.
    e.label = @"Redstone";
    if (in->fence) [e waitForFence:in->fence];
    const MTLBarrierScope everything = MTLBarrierScopeBuffers | MTLBarrierScopeTextures;
    if (in->prelude) { in->prelude(e); [e memoryBarrierWithScope:everything]; }
    const auto texture = [&](unsigned i) -> id<MTLTexture> {
        switch (i) {
            case Color: return in->color;
            case ColorBefore: return in->color_before ?: net->copy;
            case Depth: return in->depth;
            case DepthBeforeFull: return in->depth_before;
            case Motion: return in->motion;
            case Output: return in->output;
            default: return net->textures[i];
        }
    };
    // What a slot holds stays there from step to step: only what changes is said. The prelude's own are not known here.
    const void *held[3][SLOTS] = {};
    uint32_t held_at[SLOTS] = {};
    const void *pipeline = nullptr;
    bool begun = false;                          // the last step's first part is on its way
    for (const Step &s : net->way.steps) {
        if (s.when == History ? !own : s.when == First ? own : false) continue;
        if (s.when == History && begun && !s.free) [e memoryBarrierWithScope:everything];
        begun = s.when == History;
        id<MTLComputePipelineState> run = net->programs[size_t(frame->cancel_jitter && s.jitter >= 0 ? s.jitter : s.run)];
        if (pipeline != (__bridge const void *)run) { [e setComputePipelineState:run]; pipeline = (__bridge const void *)run; }
        for (const Bind &b : s.binds) {
            id<MTLBuffer> buffer = nil;
            switch (b.kind) {
                case Texture: {
                    id<MTLTexture> t = texture(b.which);
                    if (held[1][b.slot] != (__bridge const void *)t) { [e setTexture:t atIndex:b.slot]; held[1][b.slot] = (__bridge const void *)t; }
                    continue;
                }
                case Sampler:
                    if (held[2][b.slot] != (__bridge const void *)net->samplers[b.which]) { [e setSamplerState:net->samplers[b.which] atIndex:b.slot]; held[2][b.slot] = (__bridge const void *)net->samplers[b.which]; }
                    continue;
                case Frame:
                    [e setBytes:numbers[b.which].data() length:numbers[b.which].size() atIndex:b.slot];
                    held[0][b.slot] = nullptr;
                    continue;
                case Const: buffer = net->consts[b.which]; break;
                case Buffer:
                    if (b.which == Camera && !in->camera) { [e setBytes:&cameras length:sizeof cameras atIndex:b.slot]; held[0][b.slot] = nullptr; continue; }
                    buffer = b.which == Camera ? in->camera : net->buffers[b.which];
                    break;
            }
            const void *mine = (__bridge const void *)buffer;
            if (held[0][b.slot] != mine) [e setBuffer:buffer offset:b.offset atIndex:b.slot];
            else if (held_at[b.slot] != b.offset) [e setBufferOffset:b.offset atIndex:b.slot];
            held[0][b.slot] = mine;
            held_at[b.slot] = b.offset;
        }
        // One after the other: a serial encoder waits between two steps.
        if (s.how == Groups) [e dispatchThreadgroups:s.groups threadsPerThreadgroup:s.threads];
        else if (s.how == Grid) [e dispatchThreads:s.groups threadsPerThreadgroup:s.threads];
        else [e dispatchThreadgroupsWithIndirectBuffer:net->buffers[s.lists] indirectBufferOffset:s.lists_at threadsPerThreadgroup:s.threads];
    }
    if (in->fence) [e updateFence:in->fence];
    [e endEncoding];
    net->copied = false;
    if (!in->color_before) {
        // Without this encoder the next picture only begins a history again.
        if (id<MTLBlitCommandEncoder> blit = [commands blitCommandEncoder]) {
            if (in->fence) [blit waitForFence:in->fence];
            [blit copyFromTexture:in->color sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(plan.w, plan.h, 1)
                        toTexture:net->copy destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(0, 0, 0)];
            if (in->fence) [blit updateFence:in->fence];
            [blit endEncoding];
            net->copied = true;
        }
    }
    // This picture's motion and depth are the ones before of the next: no copy, they change places.
    for (const auto &pair : plan.swaps) std::swap(net->textures[pair.first], net->textures[pair.second]);
    net->queue = commands.commandQueue;
    net->older = net->last;
    net->last = *frame;
    net->history = std::min(net->history + 1, 2u);
    return reset ? 0 : 1;
}

inline const char *rs_way(const RSNet *net) { return net ? net->way.name.c_str() : ""; }
// Whether there is a last step of ours at this size. Without it `RSInput::depth_before` changes nothing.
inline bool rs_own_last(const RSNet *net) { return net && net->plan.own_last; }
// After the last command buffer with a picture of it is done.
inline void rs_close(RSNet *net) { delete net; }
