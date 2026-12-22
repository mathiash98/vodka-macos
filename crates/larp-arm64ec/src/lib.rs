//! Optional ARM64EC operations for the translated x64 executable. Only the
//! CrossArch launcher opts in. Keep all memory ownership on the calling side.
use std::ffi::c_void;

pub struct Kernels {
    pub record_uploads: Option<RecordUploads>,
    scatter: Option<Scatter>,
    diff: Option<Diff>,
    pub descriptors: Option<DescriptorKernels>,
    pub alloc: unsafe extern "C" fn() -> *mut c_void,
    pub free: unsafe extern "C" fn(*mut c_void),
    pub zlib:
        unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut u8, usize, *mut usize) -> i32,
    decode: unsafe extern "C" fn(*const u8, *mut u32, usize, usize, usize) -> u32,
    strips: unsafe extern "C" fn(
        *const u8,
        *mut u8,
        usize,
        usize,
        usize,
        usize,
        *const u16,
        *const u32,
        u32,
    ),
}

/// One borrowed D3D12 copy. Only the command data crosses the ABI. The
/// resources themselves remain owned by the host through fence retirement.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Upload {
    pub to: usize,
    pub from: usize,
    pub at: u64,
    pub offset: u64,
    pub len: u64,
    pub class: usize,
}

/// The native renderer borrows an open graphics command list and the
/// resource interfaces for the duration of this call. Zero means rejected
/// before recording any command. Counts are (regions, bytes) by copy class.
pub type RecordUploads =
    unsafe extern "C" fn(*mut c_void, *const Upload, usize, *mut [u64; 8]) -> i32;

/// Destination offsets are inside a single private mapped cut. Borrowing
/// the source prevents the caller from moving or reusing a scratch vector
/// before the native call has returned.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CopySpan<'a> {
    source: *const u8,
    offset: usize,
    bytes: usize,
    lifetime: std::marker::PhantomData<&'a [u8]>,
}

impl<'a> CopySpan<'a> {
    pub fn new(offset: usize, source: &'a [u8]) -> Self {
        Self {
            source: source.as_ptr(),
            offset,
            bytes: source.len(),
            lifetime: std::marker::PhantomData,
        }
    }
}

type Scatter = unsafe extern "C" fn(*mut u8, usize, *const CopySpan<'_>, usize) -> i32;
type Diff = unsafe extern "C" fn(*const u8, *const u8, usize, *mut [usize; 2], usize) -> usize;

impl Kernels {
    /// Older DLLs return false. Rejected batches leave the cut untouched.
    pub fn scatter(&self, dst: &mut [std::mem::MaybeUninit<u8>], spans: &[CopySpan<'_>]) -> bool {
        let Some(copy) = self.scatter else {
            return false;
        };
        if spans.is_empty() || dst.is_empty() {
            return false;
        }
        // SAFETY: the DLL validates every offset and length before storing.
        // All sources are borrowed for the duration of this call.
        unsafe {
            copy(
                dst.as_mut_ptr().cast(),
                dst.len(),
                spans.as_ptr(),
                spans.len(),
            ) == 1
        }
    }

    /// A fragmented result returns None so the caller can retry in Rust.
    pub fn differences(&self, a: &[u8], b: &[u8], runs: &mut [[usize; 2]]) -> Option<usize> {
        let diff = self.diff?;
        // SAFETY: read only the common prefix and write at most runs.len() pairs.
        let n = unsafe {
            diff(
                a.as_ptr(),
                b.as_ptr(),
                a.len().min(b.len()),
                runs.as_mut_ptr(),
                runs.len(),
            )
        };
        (n <= runs.len()).then_some(n)
    }
}

pub struct DescriptorKernels {
    snapshot: unsafe extern "C" fn(*const c_void, u64, u32, *mut u64, usize, *const u8) -> u32,
    hash: unsafe extern "C" fn(u64, u32, *const u32, *const u64, usize, u32) -> u64,
}

#[derive(Clone, Copy)]
pub enum Slots<'a> {
    Handles(&'a [u64]),
    Table {
        base: u64,
        entries: &'a [u32],
        mask: u32,
    },
}

impl DescriptorKernels {
    /// Each set bit identifies a slot to retry through the normal striped reader.
    ///
    /// # Safety
    /// Each valid non-null address names a live 32-byte record for the call.
    /// The stripe array contains 4096 live, 128-byte aligned counters with
    /// the writer protocol in larp-gpu's descriptor module.
    pub unsafe fn snapshot(
        &self,
        slots: Slots<'_>,
        out: &mut [[u64; 4]],
        stripes: *const u8,
    ) -> u32 {
        let (src, n, base, mask) = match slots {
            Slots::Handles(h) => (h.as_ptr().cast(), h.len(), 0, 0),
            Slots::Table {
                base,
                entries,
                mask,
            } => {
                assert_ne!(base, 0);
                (entries.as_ptr().cast(), entries.len(), base, mask)
            }
        };
        assert!(n <= 32 && n == out.len());
        // SAFETY: slice bounds checked above. Slot and stripe lifetimes are
        // the caller's preconditions. The kernel keeps no pointers.
        unsafe { (self.snapshot)(src, base, mask, out.as_mut_ptr().cast(), n, stripes) }
    }

    pub fn table_hash(
        &self,
        layout: u64,
        count: u32,
        entries: &[u32],
        records: &[[u64; 4]],
        shape: u32,
    ) -> u64 {
        let n = entries.len().min(records.len());
        // SAFETY: n entries, each paired with a complete record, as for zip.
        unsafe {
            (self.hash)(
                layout,
                count,
                entries.as_ptr(),
                records.as_ptr().cast(),
                n,
                shape,
            )
        }
    }
}

#[cfg(all(windows, any(target_arch = "arm64ec", all(target_arch = "x86_64", target_env = "gnu"))))]
static NATIVE: std::sync::OnceLock<Kernels> = std::sync::OnceLock::new();

#[inline]
pub fn kernels() -> Option<&'static Kernels> {
    #[cfg(all(windows, any(target_arch = "arm64ec", all(target_arch = "x86_64", target_env = "gnu"))))]
    return NATIVE.get();
    #[cfg(not(all(windows, any(target_arch = "arm64ec", all(target_arch = "x86_64", target_env = "gnu")))))]
    None
}

/// Called once, before starting workers. A requested experiment must never
/// silently report x64 timings for a missing DLL or a mismatched ABI.
#[cfg(all(windows, any(target_arch = "arm64ec", all(target_arch = "x86_64", target_env = "gnu"))))]
pub fn enable() -> std::io::Result<()> {
    use std::io::Error;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    let dll = std::env::current_exe()?.with_file_name("vodka_arm64ec.dll");
    let path: Vec<_> = dll.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: absolute NUL-terminated path next to this private executable.
    // Retain the module for process lifetime, including TLS destructors.
    let module = unsafe {
        LoadLibraryExW(
            path.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    if module.is_null() {
        return Err(Error::last_os_error());
    }
    macro_rules! export {
        ($symbol:literal) => {{
            // SAFETY: versioned exports in tools/macos/arm64ec/kernels.c
            // match the C ABI signatures in Kernels. Resolve all or none.
            unsafe {
                let addr = GetProcAddress(module, $symbol.as_ptr().cast())
                    .ok_or_else(Error::last_os_error)?;
                std::mem::transmute::<unsafe extern "system" fn() -> isize, _>(addr)
            }
        }};
    }
    macro_rules! optional {
        ($symbol:literal, $ty:ty) => {{
            // SAFETY: the versioned memory exports match the typedefs above.
            // A previously installed DLL simply keeps the scalar paths.
            unsafe {
                GetProcAddress(module, $symbol.as_ptr().cast()).map(|addr| {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(addr)
                })
            }
        }};
    }
    NATIVE
        .set(Kernels {
            record_uploads: optional!(c"vodka_record_uploads_v1", RecordUploads),
            scatter: optional!(c"vodka_scatter_copy_v1", Scatter),
            diff: optional!(c"vodka_diff_runs_v1", Diff),
            // Preserve compatibility with installed DLLs for ordinary play.
            descriptors: if std::env::var("LARP_MACOS_EC_RECORDS").as_deref() == Ok("1") {
                Some(DescriptorKernels {
                    snapshot: export!(c"vodka_snapshot_v1"),
                    hash: export!(c"vodka_table_hash_v1"),
                })
            } else {
                None
            },
            alloc: export!(c"vodka_alloc_v1"),
            free: export!(c"vodka_free_v1"),
            zlib: export!(c"vodka_zlib_v1"),
            decode: export!(c"vodka_decode_v1"),
            strips: export!(c"vodka_strips_v1"),
        })
        .map_err(|_| Error::other("ARM64EC already initialized"))
}

#[cfg(not(all(windows, any(target_arch = "arm64ec", all(target_arch = "x86_64", target_env = "gnu")))))]
pub fn enable() -> std::io::Result<()> {
    Err(std::io::Error::other(
        "ARM64EC kernels require a supported Windows cross build",
    ))
}

impl Kernels {
    /// On success initialize exactly one entry per word and return the highest index.
    pub fn decode(
        &self,
        words: &[[u8; 4]],
        [a, b, c]: [usize; 3],
        out: &mut [std::mem::MaybeUninit<u32>],
    ) -> Option<u32> {
        let n = a.checked_add(b)?.checked_add(c)?;
        if n == 0 || n != words.len() || n != out.len() {
            return None;
        }
        // SAFETY: disjoint slices of n words. The C side uses memcpy for
        // unaligned input and writes all n entries, including invalid ones.
        Some(unsafe { (self.decode)(words.as_ptr().cast(), out.as_mut_ptr().cast(), a, b, c) })
    }

    /// Copy one band of whole macro-tiles. Return false without writing for
    /// any unsupported geometry. Check the axis offsets once per band, never
    /// once per texel. Each axis contributes disjoint bits to the tile offset.
    #[allow(clippy::too_many_arguments)]
    pub fn band(
        &self,
        detile: bool,
        src: &[u8],
        dst: &mut [u8],
        pitch: usize,
        tiles: usize,
        width: usize,
        height: usize,
        rows: usize,
        bytes: usize,
        x: &[u16],
        y: &[u32],
    ) -> bool {
        let mode = match (rows, bytes) {
            (4, 16) => 0,
            (2, 16) => 1,
            (2, 32) => 2,
            _ => return false,
        };
        let Some(block) = width.checked_mul(height) else {
            return false;
        };
        let Some(total) = block.checked_mul(tiles) else {
            return false;
        };
        if total < 65536
            || !block.is_power_of_two()
            || !height.is_multiple_of(rows)
            || x.len().checked_mul(bytes) != Some(width)
            || y.len() < height
        {
            return false;
        }
        let row = total / height;
        let Some(needed) = (height - 1)
            .checked_mul(pitch)
            .and_then(|v| v.checked_add(row))
        else {
            return false;
        };
        let (tiled, linear) = if detile {
            (src.len(), dst.len())
        } else {
            (dst.len(), src.len())
        };
        let strip = rows * bytes;
        if pitch < row
            || tiled < total
            || linear < needed
            || x.iter().any(|&c| usize::from(c) >= block / strip)
            || y[..height]
                .iter()
                .step_by(rows)
                .any(|&off| off as usize >= block || !(off as usize).is_multiple_of(strip))
        {
            return false;
        }
        // SAFETY: aligned strip offsets below a power-of-two block remain
        // aligned and in range when ORed. The final linear row fits, and
        // neither the input nor the output can alias the other.
        unsafe {
            (self.strips)(
                src.as_ptr(),
                dst.as_mut_ptr(),
                pitch,
                tiles,
                x.len(),
                height,
                x.as_ptr(),
                y.as_ptr(),
                mode + if detile { 0 } else { 3 },
            );
        }
        true
    }
}
