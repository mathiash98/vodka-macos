//! The end of an object of ours that a host object holds as private data.
//!
//! The host drops its reference when it destroys the object, on whichever
//! thread let that object go last. With D3DMetal that can be the thread
//! Metal reports finished work on: a macOS thread Wine did not make. There
//! GS has no base, so any read of the Windows thread block (`gs:[0x30]`)
//! faults, even one that only asks whether there is a block. The allocator
//! (`mi_free`), locks and thread locals all read it, and Wine's handler,
//! which wants the block too, does not come back from the fault. The
//! queue's completions stop with that thread, and every wait for the card
//! with them ("card wait for the relay exceeded").
//!
//! So on macOS a last release, whatever its thread, only puts the object on
//! a list, with atomics alone, and the next submission ends it ([`drain`]).
//! Elsewhere the object ends at once.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

/// What ends an object whose last reference is gone: takes the object back.
pub(crate) type Finish = unsafe extern "C" fn(*mut c_void);

/// An object's place in the list: a field of the object, so that putting it
/// there takes no memory. Only [`end`] and [`drain`] read or write it.
#[repr(C)]
pub(crate) struct Link {
    next: *mut Link,
    this: *mut c_void,
    finish: Option<Finish>,
}

impl Link {
    pub(crate) const fn new() -> Self {
        Self {
            next: std::ptr::null_mut(),
            this: std::ptr::null_mut(),
            finish: None,
        }
    }
}

static LATE: AtomicPtr<Link> = AtomicPtr::new(std::ptr::null_mut());
/// Whether last releases wait for [`drain`]. Set by [`start`]: the thread
/// this is about can ask nothing.
static ASIDE: AtomicBool = AtomicBool::new(false);

/// Before the first object is given to the host.
pub(crate) fn start() {
    ASIDE.store(larp_core::host::on_macos(), Ordering::Relaxed);
}

/// Ends `this`, whose last reference the caller just gave up, now or in
/// [`drain`].
///
/// # Safety
/// `this` is what `finish` takes, `link` a field of it, and no one else
/// has either.
pub(crate) unsafe fn end(this: *mut c_void, link: *mut Link, finish: Finish) {
    // SAFETY: the caller's.
    unsafe { end_in(&LATE, ASIDE.load(Ordering::Relaxed), this, link, finish) }
}

/// # Safety
/// As [`end`].
unsafe fn end_in(
    list: &AtomicPtr<Link>,
    aside: bool,
    this: *mut c_void,
    link: *mut Link,
    finish: Finish,
) {
    if aside {
        put(list, this, link, finish);
    } else {
        // SAFETY: the caller's.
        unsafe { finish(this) }
    }
}

/// [`end`], for the texture allocator's pieces (`d3d12ma/shim.cpp`).
#[unsafe(no_mangle)]
unsafe extern "C" fn larp_last_release(this: *mut c_void, link: *mut Link, finish: Finish) {
    // SAFETY: the caller's, as `end` asks.
    unsafe { end(this, link, finish) }
}

fn put(list: &AtomicPtr<Link>, this: *mut c_void, link: *mut Link, finish: Finish) {
    let mut head = list.load(Ordering::Relaxed);
    loop {
        // SAFETY: the object is the caller's alone until the exchange.
        unsafe {
            link.write(Link {
                next: head,
                this,
                finish: Some(finish),
            })
        };
        match list.compare_exchange_weak(head, link, Ordering::Release, Ordering::Relaxed) {
            Ok(_) => return,
            Err(now) => head = now,
        }
    }
}

/// Ends the objects [`end`] put aside. One atomic load where there are none.
pub(crate) fn drain() {
    take(&LATE);
}

fn take(list: &AtomicPtr<Link>) -> u64 {
    if list.load(Ordering::Relaxed).is_null() {
        return 0;
    }
    let mut at = list.swap(std::ptr::null_mut(), Ordering::Acquire);
    let mut count = 0;
    while !at.is_null() {
        // SAFETY: put there by `put`, and ours alone since the exchange;
        // read before `finish` takes the object with it.
        unsafe {
            let Link { next, this, finish } = at.read();
            if let Some(finish) = finish {
                finish(this);
            }
            at = next;
        }
        count += 1;
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[repr(C)]
    struct Thing {
        ended: &'static AtomicUsize,
        link: Link,
    }

    unsafe extern "C" fn finish(this: *mut c_void) {
        // SAFETY: a `Box<Thing>` of the tests.
        let thing = unsafe { Box::from_raw(this.cast::<Thing>()) };
        thing.ended.fetch_add(1, Ordering::Relaxed);
    }

    fn thing(ended: &'static AtomicUsize) -> *mut Thing {
        Box::into_raw(Box::new(Thing {
            ended,
            link: Link::new(),
        }))
    }

    #[test]
    fn an_object_ends_at_once_or_with_the_list() {
        static N: AtomicUsize = AtomicUsize::new(0);
        static LIST: AtomicPtr<Link> = AtomicPtr::new(std::ptr::null_mut());
        let t = thing(&N);
        // SAFETY: ours alone.
        unsafe { end_in(&LIST, false, t.cast(), &raw mut (*t).link, finish) };
        assert_eq!((N.load(Ordering::Relaxed), take(&LIST)), (1, 0));
        let t = thing(&N);
        // SAFETY: ours alone.
        unsafe { end_in(&LIST, true, t.cast(), &raw mut (*t).link, finish) };
        assert_eq!(N.load(Ordering::Relaxed), 1);
        assert_eq!((take(&LIST), N.load(Ordering::Relaxed)), (1, 2));
    }

    #[test]
    fn objects_put_aside_by_many_threads_all_end_once() {
        static N: AtomicUsize = AtomicUsize::new(0);
        static LIST: AtomicPtr<Link> = AtomicPtr::new(std::ptr::null_mut());
        let mut taken = 0;
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    for _ in 0..1000 {
                        let t = thing(&N);
                        // SAFETY: ours alone.
                        put(&LIST, t.cast(), unsafe { &raw mut (*t).link }, finish);
                    }
                });
            }
            for _ in 0..100 {
                taken += take(&LIST);
            }
        });
        taken += take(&LIST);
        assert_eq!((taken, N.load(Ordering::Relaxed)), (4000, 4000));
        assert_eq!(take(&LIST), 0);
    }
}
