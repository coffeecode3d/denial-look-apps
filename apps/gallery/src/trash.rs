//! Moving photos to the freedesktop.org trash through GIO's `gio trash`, the
//! same trash Files browses and restores from.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::photos::{self, Photo};

fn encode(part: &str) -> String {
    let mut out = String::new();
    for byte in part.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn file_uri(path: &Path) -> String {
    let text = path.to_string_lossy();
    let mut out = String::from("file://");
    for (ix, part) in text.split('/').enumerate() {
        if ix > 0 {
            out.push('/');
        }
        out.push_str(&encode(part));
    }
    out
}

/// Moves `paths` to the user's trash. Blocks; call from the background
/// executor.
pub fn trash(paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    let uris: Vec<String> = paths.iter().map(|path| file_uri(path)).collect();
    let mut args = vec!["trash", "--"];
    args.extend(uris.iter().map(String::as_str));
    let out = Command::new("gio")
        .args(&args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("gio: {error}"))?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr);
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Couldn't move to Trash");
    Err(line.trim_start_matches("gio: ").to_owned())
}

fn data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| photos::home().map(|home| home.join(".local/share")))
}

fn decode(part: &str) -> String {
    let bytes = part.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut ix = 0;
    while ix < bytes.len() {
        if bytes[ix] == b'%' && ix + 2 < bytes.len() {
            let high = (bytes[ix + 1] as char).to_digit(16);
            let low = (bytes[ix + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                out.push((high * 16 + low) as u8);
                ix += 3;
                continue;
            }
        }
        out.push(bytes[ix]);
        ix += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Pictures currently in the freedesktop.org trash, newest deletion first.
pub fn list() -> Result<Vec<Photo>, String> {
    let Some(data) = data_home() else {
        return Ok(Vec::new());
    };
    let files = data.join("Trash/files");
    let info = data.join("Trash/info");
    let read = match fs::read_dir(&files) {
        Ok(read) => read,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", files.display())),
    };
    let mut photos = Vec::new();
    for child in read.flatten() {
        let path = child.path();
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if !metadata.is_file() || !photos::is_supported(&path) {
            continue;
        }
        let trashed_name = child.file_name().to_string_lossy().into_owned();
        let mut original = None;
        let mut deleted = None;
        if let Ok(text) = fs::read_to_string(info.join(format!("{trashed_name}.trashinfo"))) {
            for line in text.lines() {
                if let Some(value) = line.strip_prefix("Path=") {
                    original = Some(PathBuf::from(decode(value)));
                } else if let Some(value) = line.strip_prefix("DeletionDate=") {
                    deleted = Some(value.trim().to_owned());
                }
            }
        }
        let name = original
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .map(str::to_owned)
            .unwrap_or_else(|| trashed_name.clone());
        let album = original
            .as_ref()
            .and_then(|path| path.parent())
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
            .map(str::to_owned)
            .unwrap_or_else(|| "Trash".to_owned());
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|age| age.as_secs());
        photos.push(Photo {
            path,
            name,
            album,
            size: metadata.len(),
            modified,
            original,
            deleted,
        });
    }
    photos.sort_by(|a, b| {
        b.deleted
            .cmp(&a.deleted)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(photos)
}

/// Puts `photos` back where they came from, renaming on a conflict.
pub fn restore(photos: &[Photo]) -> Result<(), String> {
    let mut first_error = None;
    for photo in photos {
        if let Err(error) = restore_one(photo) {
            first_error.get_or_insert(error);
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn restore_one(photo: &Photo) -> Result<(), String> {
    let Some(data) = data_home() else {
        return Err("No trash folder".to_owned());
    };
    let original = photo
        .original
        .clone()
        .unwrap_or_else(|| photos::pictures_dir().join(&photo.name));
    let parent = original.parent().unwrap_or_else(|| Path::new("/"));
    fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    let mut destination = original.clone();
    if destination.exists() {
        let stem = original
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("photo");
        let ext = original
            .extension()
            .and_then(|name| name.to_str())
            .map(|ext| format!(".{ext}"))
            .unwrap_or_default();
        for number in 1.. {
            let candidate = parent.join(format!("{stem} ({number}){ext}"));
            if !candidate.exists() {
                destination = candidate;
                break;
            }
        }
    }
    match fs::rename(&photo.path, &destination) {
        Ok(()) => {}
        Err(error) if error.raw_os_error() == Some(18) => {
            fs::copy(&photo.path, &destination)
                .map_err(|error| format!("{}: {error}", destination.display()))?;
            fs::remove_file(&photo.path)
                .map_err(|error| format!("{}: {error}", photo.path.display()))?;
        }
        Err(error) => return Err(format!("{}: {error}", destination.display())),
    }
    if let Some(name) = photo.path.file_name().and_then(|name| name.to_str()) {
        let info = data.join("Trash/info").join(format!("{name}.trashinfo"));
        let _ = fs::remove_file(info);
    }
    Ok(())
}

/// Permanently deletes `photos` from the trash.
pub fn purge(photos: &[Photo]) -> Result<(), String> {
    let Some(data) = data_home() else {
        return Err("No trash folder".to_owned());
    };
    let mut first_error = None;
    for photo in photos {
        let info = photo
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| data.join("Trash/info").join(format!("{name}.trashinfo")));
        for path in std::iter::once(photo.path.clone()).chain(info) {
            if let Err(error) = remove_path(&path) {
                first_error.get_or_insert(error);
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn remove_path(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => {
            // Fall back to rm for names Rust's path APIs struggle with.
            let out = Command::new("rm")
                .args(["-rf", "--"])
                .arg(path)
                .stdin(Stdio::null())
                .status()
                .map_err(|rm| format!("{}: {error}; rm: {rm}", path.display()))?;
            if out.success() {
                Ok(())
            } else {
                Err(format!("{}: {error}", path.display()))
            }
        }
    }
}

/// Permanently empties the freedesktop.org trash.
pub fn empty() -> Result<(), String> {
    let Some(data) = data_home() else {
        return Err("No trash folder".to_owned());
    };
    let trash = data.join("Trash");
    let out = Command::new("rm")
        .args(["-rf", "--"])
        .arg(trash.join("files"))
        .arg(trash.join("info"))
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("rm: {error}"))?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr);
        let line = text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("Couldn't empty Trash");
        return Err(line.to_owned());
    }
    let _ = fs::create_dir_all(trash.join("files"));
    let _ = fs::create_dir_all(trash.join("info"));
    Ok(())
}
