//! Where photo mode's pictures go: the folder `LARP_PHOTO_DIR` names, else
//! `VODKA` in the user's Pictures folder, or `screenshots` in the data
//! directory when that cannot be used.

use std::path::{Path, PathBuf};

use larp_core::config::Config;
use larp_core::policy::ensure_outside_repo;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The folder to save a photo in, created if needed.
pub(super) fn photo_folder() -> Result<PathBuf> {
    // Set by the launcher. A folder that is gone (an unplugged drive) must not
    // cost the photo.
    if let Some(dir) = std::env::var_os("LARP_PHOTO_DIR").filter(|dir| !dir.is_empty()) {
        let dir = normalize_chosen(&dir.to_string_lossy());
        match chosen(&dir) {
            Ok(folder) => return Ok(folder),
            Err(e) => {
                tracing::warn!(error = %e, "screenshot: chosen photo folder not usable, saving in the Pictures folder");
            }
        }
    }
    match pictures().and_then(|pictures| in_pictures(&pictures)) {
        Ok(folder) => Ok(folder),
        Err(e) => {
            tracing::warn!(error = %e, "screenshot: Pictures folder not usable, saving in the data directory");
            Ok(Config::load()?.data_subdir("screenshots")?)
        }
    }
}

/// Under Wine (macOS/Linux), accept a host POSIX path like `/Users/foo/Desktop/Screenshots`
/// in `LARP_PHOTO_DIR` by mapping it through Wine's `Z:` drive (or `\\?\unix` if `WINEHOMEDIR`
/// uses the unix namespace). Native Windows paths are kept unchanged.
fn normalize_chosen(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed.starts_with('/') && !trimmed.starts_with("//") && (larp_core::host::on_macos() || std::env::var_os("WINEHOMEDIR").is_some()) {
        let root = std::env::var("WINEHOMEDIR")
            .ok()
            .and_then(|dir| wine_home(&dir))
            .is_some_and(|home| home.starts_with(r"\\?\unix\"));
        let prefix = if root { r"\\?\unix" } else { "Z:" };
        return PathBuf::from(format!("{prefix}{}", trimmed.replace('/', r"\")));
    }
    PathBuf::from(trimmed)
}

fn chosen(folder: &Path) -> Result<PathBuf> {
    if !folder.is_absolute() {
        return Err(format!("{} is not a full path", folder.display()).into());
    }
    ensure_outside_repo(folder)?;
    std::fs::create_dir_all(folder)?;
    Ok(folder.to_owned())
}

fn in_pictures(pictures: &Path) -> Result<PathBuf> {
    if !pictures.is_dir() {
        return Err(format!("{} is not a folder", pictures.display()).into());
    }
    let folder = pictures.join("VODKA");
    ensure_outside_repo(&folder)?;
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}

fn pictures() -> Result<PathBuf> {
    // Set by Wine only. Its own Pictures folder can be one inside the prefix
    // (always, under Proton), where nobody would look for a photo.
    if let Some(home) = std::env::var("WINEHOMEDIR").ok().and_then(|dir| wine_home(&dir)) {
        let user_dirs = std::fs::read_to_string(format!(r"{home}\.config\user-dirs.dirs")).ok();
        return Ok(host_pictures(&home, user_dirs.as_deref()));
    }
    known_pictures()
}

/// `WINEHOMEDIR` (an NT path: `\??\Z:\home\u`, or `\??\unix\home\u` without a
/// drive for it) as a path Win32 calls take.
fn wine_home(dir: &str) -> Option<String> {
    let path = dir.strip_prefix(r"\??\")?.trim_end_matches('\\');
    if path.starts_with(r"unix\") {
        return Some(format!(r"\\?\{path}"));
    }
    (path.as_bytes().get(1) == Some(&b':')).then(|| path.to_owned())
}

/// The host user's Pictures folder: `XDG_PICTURES_DIR` in `user-dirs.dirs`
/// (its name is translated on many Linux systems), else `~/Pictures` (standard on macOS).
fn host_pictures(home: &str, user_dirs: Option<&str>) -> PathBuf {
    let configured = user_dirs.and_then(|text| {
        let value = text
            .lines()
            .filter_map(|line| line.trim().strip_prefix("XDG_PICTURES_DIR="))
            .next_back()?
            .trim()
            .trim_matches('"');
        if let Some(below) = value.strip_prefix("$HOME/") {
            // `$HOME/` alone is how a user turns the folder off.
            let below = below.trim_matches('/');
            return (!below.is_empty()).then(|| format!(r"{home}\{}", below.replace('/', r"\")));
        }
        // Elsewhere on the host: only Z: is known to show all of it.
        let root = if home.starts_with(r"\\?\unix\") { r"\\?\unix" } else { "Z:" };
        (value.starts_with('/') && value.len() > 1)
            .then(|| format!("{root}{}", value.replace('/', r"\")))
    });
    configured.unwrap_or_else(|| format!(r"{home}\Pictures")).into()
}

fn known_pictures() -> Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Pictures, SHGetKnownFolderPath};

    let mut path = std::ptr::null_mut();
    // SAFETY: on success `path` is a terminated string; it is ours to free
    // either way.
    unsafe {
        let hr = SHGetKnownFolderPath(&FOLDERID_Pictures, 0, std::ptr::null_mut(), &mut path);
        let found = (hr >= 0 && !path.is_null()).then(|| {
            let len = (0..).take_while(|&i| *path.add(i) != 0).count();
            std::ffi::OsString::from_wide(std::slice::from_raw_parts(path, len)).into()
        });
        CoTaskMemFree(path.cast());
        found.ok_or_else(|| format!("no Pictures folder ({hr:#010x})").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_folder_reads_the_home_wine_reports() {
        assert_eq!(wine_home(r"\??\Z:\Users\locket").as_deref(), Some(r"Z:\Users\locket"));
        assert_eq!(wine_home(r"\??\Z:\home\u").as_deref(), Some(r"Z:\home\u"));
        assert_eq!(wine_home(r"\??\unix\home\u").as_deref(), Some(r"\\?\unix\home\u"));
        assert_eq!(wine_home(""), None);
        assert_eq!(wine_home("/home/u"), None);
    }

    #[test]
    fn photo_folder_follows_the_linux_user_dirs() {
        let at = |text| host_pictures(r"Z:\home\u", text);
        let default = Path::new(r"Z:\home\u\Pictures");
        assert_eq!(at(None), default);
        assert_eq!(at(Some("XDG_MUSIC_DIR=\"$HOME/Music\"\n")), default);
        assert_eq!(at(Some("XDG_PICTURES_DIR=\"$HOME/\"\n")), default);
        assert_eq!(
            at(Some("# comment\nXDG_PICTURES_DIR=\"$HOME/Media/Bilder\"\n")),
            Path::new(r"Z:\home\u\Media\Bilder")
        );
        assert_eq!(
            at(Some("XDG_PICTURES_DIR=\"/mnt/disk/Pictures\"\n")),
            Path::new(r"Z:\mnt\disk\Pictures")
        );
        assert_eq!(
            host_pictures(r"\\?\unix\home\u", Some("XDG_PICTURES_DIR=\"/mnt/p\"")),
            Path::new(r"\\?\unix\mnt\p")
        );
    }

    #[test]
    fn photo_folder_can_be_chosen() {
        let root = std::env::temp_dir().join(format!("vodka-photo-chosen-{}", std::process::id()));
        let folder = root.join("My photos");
        assert_eq!(chosen(&folder).unwrap(), folder);
        assert!(folder.is_dir());
        std::fs::write(root.join("file"), "").unwrap();
        assert!(chosen(&root.join("file")).is_err());
        assert!(chosen(Path::new("relative")).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn photo_folder_is_made_only_in_an_existing_pictures_folder() {
        let root = std::env::temp_dir().join(format!("vodka-photo-folder-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        assert!(in_pictures(&root.join("missing")).is_err());
        assert!(!root.join("missing").exists());
        let folder = in_pictures(&root).unwrap();
        assert!(folder.is_dir() && folder.ends_with("VODKA"));
        assert!(known_pictures().is_ok());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
