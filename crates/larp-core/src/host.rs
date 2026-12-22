//! Detect the host of a Windows build. Adapted from larp-macos c97f36cc.
//!
//! The layer is a Windows program. Besides Windows it runs under Wine: on
//! Linux (Proton, D3D12 by vkd3d-proton), and on macOS on Apple silicon
//! (`docs/macos.md`), where Rosetta or CrossArch translates x86-64 code,
//! the title's with it, and D3D12 is Apple's D3DMetal.
//!
//! Wine says so itself: its ntdll exports `wine_get_version` and
//! `wine_get_host_version`, which names the system underneath. Rosetta shows
//! in the processor's name (`VirtualApple`).

use std::sync::OnceLock;

/// Pointer fields shared by the x64 and ARM64EC Windows TEB layouts.
/// Only the host instruction changes. Code in the guest object still uses GS.
#[cfg(windows)]
#[inline(always)]
fn teb_pointer<const OFFSET: usize>() -> usize {
    let ptr;
    // SAFETY: Windows reserves x18 (EC) or GS (x64) for this thread's TEB.
    // Callers below read only the two pointer-sized fields in that header.
    unsafe {
        #[cfg(target_arch = "arm64ec")]
        std::arch::asm!("ldr {}, [x18, #{offset}]", out(reg) ptr, offset = const OFFSET, options(nostack, readonly, preserves_flags));
        #[cfg(not(target_arch = "arm64ec"))]
        std::arch::asm!("mov {}, gs:[{offset}]", out(reg) ptr, offset = const OFFSET, options(nostack, readonly, preserves_flags));
    }
    ptr
}

#[cfg(windows)]
#[inline(always)]
pub fn thread_tls_array() -> usize {
    teb_pointer::<0x58>()
}

#[cfg(windows)]
#[inline(always)]
pub fn process_environment_block() -> usize {
    teb_pointer::<0x60>()
}

/// The Wine the process runs under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wine {
    /// Wine's version, as `wine --version` prints it without the `wine-`.
    pub version: String,
    /// The system underneath, as `uname -s` names it: `Linux`, `Darwin`.
    pub system: String,
    /// That system's release, as `uname -r` gives it.
    pub release: String,
}

/// The Wine the process runs under; `None` on Windows (and on any host that
/// is not Windows, where nothing of this is asked).
pub fn wine() -> Option<&'static Wine> {
    static WINE: OnceLock<Option<Wine>> = OnceLock::new();
    WINE.get_or_init(imp::wine).as_ref()
}

/// Same test as the GPU layer's original ntdll export lookup.
pub fn on_wine() -> bool {
    wine().is_some()
}

/// Whether the process runs under Wine on macOS: D3D12 is then Apple's
/// D3DMetal, on Metal, whatever vendor its adapter names.
pub fn on_macos() -> bool {
    wine().is_some_and(|w| w.system == "Darwin")
}

/// Check the loaded Wine x64 translation client before trusting CPUID.
/// The registry only tells us which client Wine was asked to load.
pub fn on_crossarch() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleA;
        static CROSSARCH: OnceLock<bool> = OnceLock::new();
        *CROSSARCH.get_or_init(|| {
            // SAFETY: NUL-terminated static name. We only test the borrowed handle.
            unsafe { !GetModuleHandleA(c"libcrossarchitecture.dll".as_ptr().cast()).is_null() }
        })
    }
    #[cfg(not(windows))]
    false
}

/// Whether Rosetta 2 translates the process.
pub fn on_rosetta() -> bool {
    static ROSETTA: OnceLock<bool> = OnceLock::new();
    *ROSETTA.get_or_init(|| !on_crossarch() && processor_name().contains("VirtualApple"))
}

/// The processor's name (CPUID's brand string), trimmed; empty where the
/// processor has none.
pub fn processor_name() -> String {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::__cpuid;
        if __cpuid(0x8000_0000).eax < 0x8000_0004 {
            return String::new();
        }
        let mut bytes = Vec::with_capacity(48);
        for leaf in 0x8000_0002..=0x8000_0004u32 {
            let r = __cpuid(leaf);
            for word in [r.eax, r.ebx, r.ecx, r.edx] {
                bytes.extend(word.to_le_bytes());
            }
        }
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..end]).trim().to_owned()
    }
    #[cfg(not(target_arch = "x86_64"))]
    String::new()
}

/// One line for a log's start: `Windows`, or the Wine, its system and what
/// follows from them.
pub fn describe() -> String {
    match wine() {
        None => std::env::consts::OS.to_owned(),
        Some(w) => {
            let mut text = format!("Wine {} on {} {}", w.version, w.system, w.release);
            if on_macos() {
                text.push_str(if on_crossarch() {
                    " (CrossArch, D3DMetal)"
                } else if on_rosetta() {
                    " (Rosetta 2, D3DMetal)"
                } else {
                    " (D3DMetal)"
                });
            }
            text
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::{CStr, c_char};

    use super::Wine;

    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};

    pub(super) fn wine() -> Option<Wine> {
        // SAFETY: plain lookups in ntdll, always loaded; Wine's two functions take no
        // argument and two out pointers, and return and fill pointers to strings of its own.
        unsafe {
            let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
            if ntdll.is_null() {
                return None;
            }
            let version = GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast())?;
            let version: unsafe extern "C" fn() -> *const c_char = std::mem::transmute(version);
            let text = |p: *const c_char| {
                if p.is_null() {
                    String::new()
                } else {
                    CStr::from_ptr(p).to_string_lossy().into_owned()
                }
            };
            let (mut system, mut release) = (std::ptr::null(), std::ptr::null());
            if let Some(host) = GetProcAddress(ntdll, c"wine_get_host_version".as_ptr().cast()) {
                let host: unsafe extern "C" fn(*mut *const c_char, *mut *const c_char) =
                    std::mem::transmute(host);
                host(&mut system, &mut release);
            }
            Some(Wine {
                version: text(version()),
                system: text(system),
                release: text(release),
            })
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub(super) fn wine() -> Option<super::Wine> {
        None
    }
}

/// D3DMetal can present an AMD compatibility ID on Apple silicon.
/// PC driver workarounds must ignore this synthetic vendor.
pub fn pc_vendor(vendor: u32) -> Option<u32> {
    pc_vendor_for(on_macos(), vendor)
}

fn pc_vendor_for(macos: bool, vendor: u32) -> Option<u32> {
    (!macos).then_some(vendor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_description_matches_runtime() {
        let line = describe();
        println!("host: {line}, processor: {}", processor_name());
        assert!(!(on_crossarch() && on_rosetta()));
        assert_eq!(line.contains("CrossArch"), on_macos() && on_crossarch());
        match wine() {
            None => {
                assert_eq!(line, std::env::consts::OS);
                assert!(!on_macos());
            }
            Some(w) => {
                assert!(on_wine());
                assert!(!w.version.is_empty());
                assert!(line.starts_with("Wine "));
                assert_eq!(on_macos(), w.system == "Darwin");
            }
        }
    }

    #[test]
    fn compatibility_adapter_is_neither_amd_nor_nvidia() {
        for vendor in [0x1002, 0x10de] {
            assert_eq!(pc_vendor_for(true, vendor), None);
            assert_eq!(pc_vendor_for(false, vendor), Some(vendor));
        }
    }
}
