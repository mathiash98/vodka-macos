//! Something of ours done right after one call in the title's code returns,
//! whatever the function called takes and returns.
//!
//! The call (`E8 rel32`) is aimed at a stub that names the site and jumps
//! to a thunk. The thunk keeps the return address aside, puts its own
//! second half in its place and jumps to the function the title called,
//! which so runs with the argument registers (rcx, rdx, r8, r9, r10, xmm0
//! to xmm3) and the stack exactly as the title set them. When it returns, the thunk calls what was asked for, with the
//! first argument (rcx) the function was called with, and returns to the
//! title with the function's rax and xmm0. While the function runs, a walk
//! of the thread's stack is wrong above it: the address it returns to is
//! no function's.

use std::cell::RefCell;
use std::sync::Mutex;

use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READWRITE, VirtualAlloc, VirtualProtect};

use crate::detour::{DetourError, call_site};

/// A site: the function its call named, and what runs after it (with the
/// call's rcx and the site's cookie).
#[derive(Clone, Copy)]
struct Site {
    callee: usize,
    after: fn(usize, usize),
    cookie: usize,
}

static SITES: Mutex<Vec<Site>> = Mutex::new(Vec::new());

thread_local! {
    /// The calls under way on this thread: site, return address, rcx.
    static UNDER_WAY: RefCell<Vec<(usize, usize, usize)>> = const { RefCell::new(Vec::new()) };
}

#[cfg_attr(target_arch = "arm64ec", unsafe(export_name = "vodka_ec_after_enter"))]
extern "C" fn enter(site: usize, back: usize, first: usize) -> usize {
    UNDER_WAY.with_borrow_mut(|calls| calls.push((site, back, first)));
    SITES.lock().unwrap_or_else(|e| e.into_inner())[site].callee
}

#[cfg_attr(target_arch = "arm64ec", unsafe(export_name = "vodka_ec_after_leave"))]
extern "C" fn leave() -> usize {
    let (site, back, first) = UNDER_WAY.with_borrow_mut(|calls| calls.pop()).expect("a call that was entered");
    let site = SITES.lock().unwrap_or_else(|e| e.into_inner())[site];
    (site.after)(first, site.cookie);
    back
}

unsafe extern "C" {
    fn larp_after_thunk();
}

#[cfg(not(target_arch = "arm64ec"))]
std::arch::global_asm!(
    include_str!("after_x64.s"),
    enter = sym enter,
    leave = sym leave,
);

/// Makes the call at `target` (the bytes `old`, `E8 rel32`) run `after`
/// when the function it names has returned, with the rcx that function
/// was called with and `cookie`.
///
/// # Safety
/// `target` is a call instruction of mapped title code with the bytes
/// `old`; the function it names returns to its caller (no jump out past
/// it, no exception through it); no title code runs yet.
pub unsafe fn call_after(target: usize, old: &[u8; 5], after: fn(usize, usize), cookie: usize) -> Result<(), DetourError> {
    const STUB: usize = 24;
    let callee = (target + 5).wrapping_add_signed(i32::from_le_bytes([old[1], old[2], old[3], old[4]]) as isize);
    let site = {
        let mut sites = SITES.lock().unwrap_or_else(|e| e.into_inner());
        sites.push(Site { callee, after, cookie });
        sites.len() - 1
    };
    // `mov r11, site; mov rax, thunk; jmp rax`, in a page of its own.
    let mut code = [0xCCu8; STUB];
    code[..2].copy_from_slice(&[0x49, 0xBB]);
    code[2..10].copy_from_slice(&(site as u64).to_le_bytes());
    code[10..12].copy_from_slice(&[0x48, 0xB8]);
    code[12..20].copy_from_slice(&(larp_after_thunk as *const () as u64).to_le_bytes());
    code[20..22].copy_from_slice(&[0xFF, 0xE0]);
    // SAFETY: a fresh allocation of ours, written and then made executable;
    // the call is replaced as `call_site` requires, by contract.
    unsafe {
        let stub = VirtualAlloc(std::ptr::null(), STUB, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as usize;
        if stub == 0 {
            return Err(DetourError::NoRoom(target));
        }
        std::ptr::copy_nonoverlapping(code.as_ptr(), stub as *mut u8, STUB);
        let mut was = 0u32;
        VirtualProtect(stub as *const _, STUB, PAGE_EXECUTE_READ, &mut was);
        call_site(target, old, stub)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest_test::invoke;

    thread_local! {
        static EVENTS: RefCell<Vec<(usize, usize)>> = const { RefCell::new(Vec::new()) };
    }

    fn callback(first: usize, cookie: usize) {
        EVENTS.with_borrow_mut(|events| events.push((first, cookie)));
    }

    extern "C" fn original(
        site: usize, _: unsafe extern "C" fn(), value: f64, n: u64,
        a: u64, b: u64, c: u64, d: u64, e: u64, f: u64, g: u64, h: u64,
    ) -> f64 {
        if [n, a, b, c, d, e, f, g, h] != [4, 5, 6, 7, 8, 9, 10, 11, 12] {
            return -1.0;
        }
        let depth = UNDER_WAY.with_borrow(Vec::len);
        EVENTS.with_borrow_mut(|events| events.push((site, depth)));
        if depth == 1 {
            // SAFETY: The caller reserved two consecutive sites with this signature.
            let nested = unsafe { invoke(site + 1, larp_after_thunk, 0.25, 4, 5, 6, 7, 8, 9, 10, 11, 12) };
            return value + nested;
        }
        value
    }

    #[test]
    fn after_thunk_preserves_nested_arguments_returns_and_cookies() {
        let first = {
            let mut sites = SITES.lock().unwrap();
            let first = sites.len();
            for cookie in [101, 202] {
                sites.push(Site { callee: original as *const () as usize, after: callback, cookie });
            }
            first
        };
        // SAFETY: invoke uses the Win64 signature of original. The test stub
        // sends the site index in both r11 and rcx so we can verify both.
        let result = unsafe { invoke(first, larp_after_thunk, 2.5, 4, 5, 6, 7, 8, 9, 10, 11, 12) };
        assert_eq!(result, 2.75);
        assert_eq!(EVENTS.take(), [(first, 1), (first + 1, 2), (first + 1, 202), (first, 101)]);
        assert!(UNDER_WAY.with_borrow(Vec::is_empty));
    }
}
