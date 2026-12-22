//! Shared input path for the PE worker queue and Apple Silicon scanner.
//! Keep container selection, order, hashing and output-directory pruning in sync.

use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Result;

use super::MAX_FILE;

// Adapted from @fantastic-candy (#3028). Resolve only the explicit roots.
// WalkDir still owns link traversal and reports entries in the original spelling.
fn input_files<'a>(paths: &'a [PathBuf], cache: Option<&Path>) -> impl Iterator<Item = walkdir::DirEntry> + 'a {
    let cache = cache.and_then(|dir| dir.canonicalize().ok());
    paths.iter().flat_map(move |root| {
        let skip = cache.as_ref().and_then(|cache| nested_output(root, cache));
        walkdir::WalkDir::new(root).into_iter().filter_entry(move |entry| {
            entry.depth() == 0 || !entry.file_type().is_dir() || skip.as_ref().is_none_or(|skip| {
                let mut parts = skip.components();
                !entry.path().components().all(|part| parts.next().is_some_and(|p| same_component(part, p)))
                    || parts.next().is_some()
            })
        })
    }).filter_map(Result::ok).filter(|entry| {
        entry.file_type().is_file() && entry.metadata().is_ok_and(|m| m.len() <= MAX_FILE)
    })
}

pub(super) fn nested_output(root: &Path, resolved_cache: &Path) -> Option<PathBuf> {
    let canonical = root.canonicalize().ok()?;
    let mut tail = resolved_cache.components();
    for part in canonical.components() {
        if !same_component(part, tail.next()?) {
            return None;
        }
    }
    let tail = tail.as_path();
    (!tail.as_os_str().is_empty()).then(|| root.join(tail))
}

fn same_component(a: std::path::Component<'_>, b: std::path::Component<'_>) -> bool {
    #[cfg(not(windows))]
    { a == b }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let (a, b) = (a.as_os_str(), b.as_os_str());
        if a == b || (a.is_ascii() && b.is_ascii()) {
            return a.eq_ignore_ascii_case(b);
        }
        unsafe extern "system" {
            fn CompareStringOrdinal(a: *const u16, na: i32, b: *const u16, nb: i32, ignore_case: i32) -> i32;
        }
        let a: Vec<_> = a.encode_wide().collect();
        let b: Vec<_> = b.encode_wide().collect();
        // SAFETY: both buffers cover the indicated counts of UTF-16 units.
        unsafe { CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1) == 2 }
    }
}

// An inaccessible game file is skippable. Running out of memory means
// preparation is incomplete and must surface to the launcher.
pub(super) fn check_read(path: &std::path::Path, result: std::io::Result<()>) -> Result<()> {
    if let Err(error) = result
        && error.kind() == std::io::ErrorKind::OutOfMemory
    {
        return Err(anyhow::Error::new(error)
            .context(format!("out of memory scanning shaders in {}", path.display())));
    }
    Ok(())
}

pub(super) fn scan_with_interval(
    paths: &[PathBuf],
    cache: Option<&Path>,
    report_interval: Duration,
    submit: impl FnMut(Vec<u8>, blake3::Hash, &mut dyn FnMut()) -> Result<()>,
    report: impl FnMut(usize, usize),
) -> Result<(usize, Duration)> {
    resume_scan(HashSet::new(), paths, cache, report_interval, submit, report)
}

fn resume_scan(
    mut seen: HashSet<blake3::Hash>,
    paths: &[PathBuf],
    cache: Option<&Path>,
    report_interval: Duration,
    mut submit: impl FnMut(Vec<u8>, blake3::Hash, &mut dyn FnMut()) -> Result<()>,
    mut report: impl FnMut(usize, usize),
) -> Result<(usize, Duration)> {
    let mut hashing = Duration::ZERO;
    let mut last = Instant::now();
    for (i, entry) in input_files(paths, cache).enumerate() {
        let files = i + 1;
        let mut tick = |unique| {
            if last.elapsed() >= report_interval {
                report(files, unique);
                last = Instant::now();
            }
        };
        // Keep skipping unreadable files. A stopped worker queue, however,
        // must interrupt this file and propagate its original error.
        let mut submitted = Ok(());
        let read = super::discovery::visit(entry.path(), |bytes| {
            let before = Instant::now();
            let hash = blake3::hash(&bytes);
            let fresh = seen.insert(hash);
            hashing += before.elapsed();
            let unique = seen.len();
            if fresh {
                let mut on_wait = || tick(unique);
                submitted = submit(bytes.into_owned(), hash, &mut on_wait);
                if submitted.is_err() {
                    return false;
                }
            }
            tick(unique);
            true
        });
        submitted?;
        check_read(entry.path(), read)?;
        tick(seen.len());
    }
    Ok((seen.len(), hashing))
}

// Pipe only original container bytes. Never accept compiled data, cache keys,
// driver state or output paths from another process. A bounded record keeps a
// corrupt length from exhausting memory. Larger shaders use ordinary discovery.
const MAGIC: &[u8; 8] = b"VODKASC1";
const MAX_RECORD: usize = 64 << 20;

#[allow(dead_code)] // Producer lives in the native helper.
pub(super) fn write_stream(mut out: impl Write, paths: &[PathBuf], cache: &Path) -> Result<()> {
    out.write_all(MAGIC)?;
    let (unique, hashing) = scan_with_interval(
        paths,
        Some(cache),
        Duration::from_secs(2),
        |bytes, hash, _| {
            anyhow::ensure!((1..=MAX_RECORD).contains(&bytes.len()), "invalid native shader size");
            out.write_all(&(bytes.len() as u32).to_le_bytes())?;
            out.write_all(hash.as_bytes())?;
            out.write_all(&bytes)?;
            Ok(())
        },
        |files, unique| eprintln!("Native shader scan: {files} files, {unique} unique containers"),
    )?;
    // EOF by itself is not success. A failed producer must trigger a rescan
    // even when the last complete record was accepted by the PE worker.
    out.write_all(&0_u32.to_le_bytes())?;
    out.write_all(&u32::try_from(unique)?.to_le_bytes())?;
    out.flush()?;
    eprintln!("Native shader scan: {unique} unique containers, dedup_ms={}", hashing.as_millis());
    Ok(())
}

fn read_record(reader: &mut impl Read, accepted: usize) -> io::Result<Option<(Vec<u8>, blake3::Hash)>> {
    let mut size = [0; 4];
    reader.read_exact(&mut size)?;
    let size = u32::from_le_bytes(size) as usize;
    if size == 0 {
        let mut count = [0; 4];
        reader.read_exact(&mut count)?;
        if u32::from_le_bytes(count) as usize != accepted || accepted == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        return Ok(None);
    }
    if size > MAX_RECORD {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut expected = [0; 32];
    reader.read_exact(&mut expected)?;
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes)?;
    let hash = blake3::hash(&bytes);
    if hash.as_bytes() != &expected {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some((bytes, hash)))
}

#[allow(dead_code)] // Consumer lives in the PE executable.
pub(super) fn scan_stream(
    mut reader: impl Read,
    paths: &[PathBuf],
    cache: Option<&Path>,
    interval: Duration,
    mut submit: impl FnMut(Vec<u8>, blake3::Hash, &mut dyn FnMut()) -> Result<()>,
    report: impl FnMut(usize, usize),
) -> Result<(usize, Duration)> {
    let mut seen = HashSet::new();
    let mut magic = [0; 8];
    if reader.read_exact(&mut magic).is_ok() && &magic == MAGIC {
        // The scanner reports file progress. Only a transport error permits
        // retry. A worker/queue failure must retain its original failure status.
        while let Ok(record) = read_record(&mut reader, seen.len()) {
            let Some((bytes, hash)) = record else {
                eprintln!("Received {} native shader containers", seen.len());
                return Ok((seen.len(), Duration::ZERO));
            };
            if seen.insert(hash) {
                submit(bytes, hash, &mut || {})?;
            }
        }
    }
    eprintln!("Incomplete native shader stream. Resuming discovery with Wine.");
    // Preserve accepted containers even if Wine cannot see their files.
    // A zero count would skip journal finalization and cache-write checks.
    resume_scan(seen, paths, cache, interval, submit, report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_stream_matches_packed_raw_and_capture_then_recovers_after_interrupt() -> Result<()> {
        let nonce = std::time::UNIX_EPOCH.elapsed()?.as_nanos();
        let root = std::env::temp_dir().join(format!("vodka-pipe-{}-{nonce}", std::process::id()));
        let cache = root.join("cache");
        std::fs::create_dir_all(cache.join("pipelines"))?;
        let history = cache.join("pipelines/created-shaders.bin");
        let raw = |id| {
            let mut bytes = vec![0; 32];
            bytes[..4].copy_from_slice(b"DXBC");
            bytes[4] = id;
            bytes[24] = 32;
            bytes
        };
        // Deflate record for raw(0), also present uncompressed in the capture.
        let mut data = raw(1);
        data.extend_from_slice(b"\x00\x32\x17\0\0\0\xe7\xdc\x0d\0\x17\0\0\0\x20\0\0\0\x73\x89\x70\x72\x66\xc0\x02\x14\xa0\x34\x00SGD5");
        std::fs::write(root.join("archive"), data)?;
        std::fs::write(cache.join("ignore"), raw(3))?;
        std::fs::write(&history, [raw(0), raw(2)].concat())?;
        let paths = [root.clone(), history];
        let mut stream = Vec::new();
        write_stream(&mut stream, &paths, &cache)?;

        let receive = |data: &[u8], fallback: &[PathBuf]| -> Result<()> {
            let mut ids = Vec::new();
            let (n, _) = scan_stream(
                data,
                fallback,
                Some(&cache),
                Duration::ZERO,
                |bytes, hash, _| {
                    assert_eq!(hash, blake3::hash(&bytes));
                    ids.push(bytes[4]);
                    Ok(())
                },
                |_, _| {},
            )?;
            assert_eq!(n, 3);
            assert_eq!(ids, [0, 1, 2]);
            Ok(())
        };
        receive(&stream, &[])?; // No second scan is possible.
        receive(&stream[..stream.len() - 9], &paths)?; // Interrupted in the final body.
        let (count, _) = scan_stream(
            &stream[..stream.len() - 9], &[], Some(&cache), Duration::ZERO,
            |_, _, _| Ok(()), |_, _| {},
        )?;
        assert_eq!(count, 2); // Both accepted containers disappeared from the fallback roots.
        stream[12] ^= 1;
        receive(&stream, &paths)?; // Mismatched hash.
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn native_stream_rejects_oversized_frames_and_preserves_worker_failure() {
        let mut record = ((MAX_RECORD + 1) as u32).to_le_bytes().as_slice().to_owned();
        assert_eq!(read_record(&mut record.as_slice(), 0).unwrap_err().kind(), io::ErrorKind::InvalidData);
        record.clear();
        record.extend_from_slice(MAGIC);
        record.extend_from_slice(&1_u32.to_le_bytes());
        record.extend_from_slice(blake3::hash(b"x").as_bytes());
        record.push(b'x');
        let error = scan_stream(
            record.as_slice(),
            &[],
            None,
            Duration::ZERO,
            |_, _, _| anyhow::bail!("worker failed"),
            |_, _| {},
        ).unwrap_err();
        assert_eq!(error.to_string(), "worker failed");
    }
}
