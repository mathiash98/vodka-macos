// SPDX-License-Identifier: GPL-3.0-or-later
// Opens the library that runs AMD Redstone's two networks on the Neural Engine (redstone-neural.h, built by tools/macos/redstone/engine.sh). Core ML hangs on that library alone:
// as long as nobody calls Engine::open, no model, no memory, no thread and no framework of it is there. C++ or Objective-C++; the caller needs nothing of Core ML.
// Idea and first working version: 6e656f73, issue 73.
#pragma once
#include <IOSurface/IOSurfaceRef.h>
#include <chrono>
#include <condition_variable>
#include <cstddef>
#include <cstdio>
#include <dispatch/dispatch.h>
#include <dlfcn.h>
#include <memory>
#include <mutex>
#include <pthread.h>
#include <string>

namespace rsengine {

enum { VERSION = 1 };

class Engine {
public:
    Engine() = default;
    Engine(const Engine &) = delete;
    Engine &operator=(const Engine &) = delete;
    // After the graphics chip has let go of the surfaces. The library itself stays: macOS does not unload Objective-C.
    ~Engine() { if (it) close(it); }

    // library: the whole path. folder: neural/WIDTHxHEIGHT in Redstone's folder. Takes seconds the first time, so never where somebody waits. untested: for the tests alone, a
    // title only takes models that passed Setup's test on this chip and this macOS.
    bool open(const char *library, const char *folder, unsigned w, unsigned h, bool untested, std::string &why)
    {
#ifndef __arm64__
        (void)library; (void)folder; (void)w; (void)h; (void)untested;
        why = "under Rosetta macOS gives the Neural Engine to nobody";
        return false;
#else
        if (it) { why = "it is open"; return false; }
        void *from = library && library[0] == '/' ? dlopen(library, RTLD_NOW | RTLD_LOCAL) : nullptr;
        if (!from) { const char *e = library && library[0] == '/' ? dlerror() : nullptr; why = std::string("its library is not there: ") + (e ? e : "no path"); return false; }
        const auto version = reinterpret_cast<int (*)()>(dlsym(from, "rs_engine_version"));
        const auto make = reinterpret_cast<void *(*)(const char *, unsigned, unsigned, int, char *, size_t)>(dlsym(from, "rs_engine_open"));
        close = reinterpret_cast<void (*)(void *)>(dlsym(from, "rs_engine_close"));
        look = reinterpret_cast<IOSurfaceRef (*)(void *, int, unsigned *, unsigned *)>(dlsym(from, "rs_engine_surface"));
        go = reinterpret_cast<int (*)(void *, int, char *, size_t)>(dlsym(from, "rs_engine_run"));
        if (!version || version() != VERSION || !make || !close || !look || !go) { why = "its library is of another version"; return false; }
        char said[400] = "no reason given";
        it = make(folder, w, h, untested, said, sizeof said);
        if (!it) why = said;
        return it;
#endif
    }
    explicit operator bool() const { return it; }
    // 0: both pictures, 1: the way between them, 2: what goes into the second network, 3: its shares. w, h: of the surface, a channel's rows below the other's
    IOSurfaceRef surface(int which, unsigned &w, unsigned &h) const { return look(it, which, &w, &h); }
    // The two calls of a picture: first() from surface 0 to 1, second() from 2 to 3. Each comes back when it is done. One at a time, and only when the graphics chip is through with
    // what goes in; it may have what comes out as soon as the call is back.
    bool first(std::string &why) { return run(0, why); }
    bool second(std::string &why) { return run(1, why); }

private:
    bool run(int which, std::string &why)
    {
        char said[400] = "no reason given";
        if (go(it, which, said, sizeof said)) return true;
        why = said;
        return false;
    }
    void *it = nullptr;
    void (*close)(void *) = nullptr;
    IOSurfaceRef (*look)(void *, int, unsigned *, unsigned *) = nullptr;
    int (*go)(void *, int, char *, size_t) = nullptr;
};

// One that is opened, for whoever shares it, or nothing and `why`. Core ML asks another program of macOS for that, and nobody can take a question back. So a thread of its own asks. Is there no answer
// after `seconds`, it goes on without the Neural Engine, and should the answer come after all, that thread closes what it got. To close one is a question as well, and the last to let go of it may be
// the title itself, or who hears that the graphics chip is through: so nobody who lets go waits for it either.
inline std::shared_ptr<Engine> opened(const char *library, const char *folder, unsigned w, unsigned h, bool untested, double seconds, std::string &why)
{
    struct Opening {
        std::string library, folder, why;
        unsigned w, h;
        bool untested, there, over;
        Engine engine;
        std::mutex lock;
        std::condition_variable comes;
    };
    using Shared = std::shared_ptr<Opening>;
    const Shared it = std::make_shared<Opening>();
    it->library = library ? library : "";
    it->folder = folder;
    it->w = w;
    it->h = h;
    it->untested = untested;
    it->there = it->over = false;
    pthread_t asks;
    Shared *const its = new Shared(it);
    if (pthread_create(&asks, nullptr, [](void *of) -> void * {
            const std::unique_ptr<Shared> mine(static_cast<Shared *>(of));
            Opening &o = **mine;
            pthread_setname_np("winmac-neural-opens");
            pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0);
            std::string said;
            const bool there = o.engine.open(o.library.c_str(), o.folder.c_str(), o.w, o.h, o.untested, said);
            const std::lock_guard<std::mutex> hold(o.lock);
            o.why = said;
            o.there = there;
            o.over = true;
            o.comes.notify_all();
            return nullptr;
        }, its)) {
        delete its;
        why = "there is no thread to open it";
        return nullptr;
    }
    pthread_detach(asks);
    std::unique_lock<std::mutex> hold(it->lock);
    if (!it->comes.wait_for(hold, std::chrono::duration<double>(seconds), [&] { return it->over; })) {
        char text[80];
        snprintf(text, sizeof text, "Core ML did not open it within %.0f s", seconds);
        why = text;
        return nullptr;
    }
    if (!it->there) { why = it->why; return nullptr; }
    // Its own hold on it, which it can hand on whole: a copy left behind here could be the last one, and then whoever let go would close it after all.
    return std::shared_ptr<Engine>(&it->engine, [it = Shared(it)](Engine *) mutable {
        static_assert(!std::is_const_v<decltype(it)>);
        dispatch_async_f(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), new Shared(std::move(it)), [](void *of) { delete static_cast<Shared *>(of); });
    });
}

} // namespace rsengine
