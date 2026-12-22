//! The photo library: scanning `~/Pictures` for pictures, album grouping,
//! and the disk-cached thumbnails the grid and the viewer show while a full
//! picture decodes.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const SUPPORTED: [&str; 8] = ["jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff"];
/// Longest folder branch looked into; keeps a stray mount or deep tree from
/// stalling the scan.
const MAX_DEPTH: usize = 8;
const MAX_PHOTOS: usize = 5000;
/// Thumbnails fit this square, larger than Files' list thumbnails because
/// Gallery shows them as tiles.
const THUMB: u32 = 480;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Photo {
    pub path: PathBuf,
    pub name: String,
    /// The top-level folder in Pictures, or `Pictures` for photos right in
    /// the root.
    pub album: String,
    pub size: u64,
    /// Seconds since the Unix epoch.
    pub modified: Option<u64>,
    /// Where a trashed photo came from, when it is in the trash.
    pub original: Option<PathBuf>,
    /// The `DeletionDate` text from a `.trashinfo` entry.
    pub deleted: Option<String>,
}

impl Photo {
    pub fn id(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }
}

pub struct Album {
    pub name: String,
    pub count: usize,
}

pub struct Library {
    pub photos: Vec<Photo>,
    pub albums: Vec<Album>,
    pub pictures: PathBuf,
    pub error: Option<String>,
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn is_supported(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| !name.starts_with('.') && SUPPORTED.contains(&extension(name).as_str()))
}

pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub fn pictures_dir() -> PathBuf {
    home()
        .map(|home| home.join("Pictures"))
        .filter(|dir| dir.is_dir())
        .or_else(home)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn cache_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|home| home.join(".cache")))
}

fn cache_dir() -> Option<PathBuf> {
    cache_home().map(|dir| dir.join("gallery/thumbnails"))
}

fn hash(photo: &Photo) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |byte: u8| {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for byte in photo.id().bytes() {
        eat(byte);
    }
    for byte in photo.modified.unwrap_or(0).to_le_bytes() {
        eat(byte);
    }
    for byte in photo.size.to_le_bytes() {
        eat(byte);
    }
    drop(eat);
    hash
}

/// Where `photo`'s thumbnail lives, whether or not it has been made yet.
pub fn thumb_path(photo: &Photo) -> Option<PathBuf> {
    cache_dir().map(|dir| dir.join(format!("{:016x}.png", hash(photo))))
}

fn walk(
    dir: &Path,
    root_album: &str,
    album: &str,
    depth: usize,
    out: &mut Vec<Photo>,
    albums: &mut BTreeMap<String, (usize, u64)>,
) {
    if depth > MAX_DEPTH || out.len() >= MAX_PHOTOS {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_PHOTOS {
            return;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            let next_album = if depth == 0 {
                name.clone()
            } else {
                album.to_owned()
            };
            walk(&path, root_album, &next_album, depth + 1, out, albums);
        } else if file_type.is_file() && is_supported(&path) {
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let modified = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|age| age.as_secs());
            let photo = Photo {
                path,
                name,
                album: album.to_owned(),
                size: metadata.len(),
                modified,
                original: None,
                deleted: None,
            };
            let bucket = albums.entry(photo.album.clone()).or_insert((0, 0));
            bucket.0 += 1;
            bucket.1 = bucket.1.max(photo.modified.unwrap_or(0));
            out.push(photo);
        }
    }
}

/// The album name for pictures directly in `root`.
pub fn root_album(root: &Path) -> String {
    root.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("Pictures")
        .to_owned()
}

/// The folder for an album under `root`.
pub fn album_dir(root: &Path, album: &str) -> PathBuf {
    if album == root_album(root) {
        root.to_path_buf()
    } else {
        root.join(album)
    }
}

/// Reads `root` for pictures. Photos are ordered newest first; albums are
/// the top-level folders (plus the root itself) ordered by their latest
/// photo.
pub fn scan(root: &Path) -> Library {
    let mut photos = Vec::new();
    let mut albums = BTreeMap::new();
    let root_album = root_album(root);
    let mut error = None;
    if !root.is_dir() {
        error = Some(format!("{} is not a folder", root.display()));
    } else {
        walk(root, &root_album, &root_album, 0, &mut photos, &mut albums);
    }
    photos.sort_by(|a, b| {
        b.modified
            .unwrap_or(0)
            .cmp(&a.modified.unwrap_or(0))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let mut album_list: Vec<(String, usize, u64)> = albums
        .into_iter()
        .map(|(name, (count, latest))| (name, count, latest))
        .collect();
    album_list.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
    });
    Library {
        photos,
        albums: album_list
            .into_iter()
            .map(|(name, count, _)| Album { name, count })
            .collect(),
        pictures: root.to_path_buf(),
        error,
    }
}

/// The albums of `photos`, ordered by their latest photo, then by name.
pub fn albums_for(photos: &[Photo]) -> Vec<Album> {
    let mut albums: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    for photo in photos {
        let bucket = albums.entry(photo.album.clone()).or_insert((0, 0));
        bucket.0 += 1;
        bucket.1 = bucket.1.max(photo.modified.unwrap_or(0));
    }
    let mut list: Vec<(String, usize, u64)> = albums
        .into_iter()
        .map(|(name, (count, latest))| (name, count, latest))
        .collect();
    list.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
    });
    list.into_iter()
        .map(|(name, count, _)| Album { name, count })
        .collect()
}

/// Moves `photos` into `destination`, renaming if a file of the same name is
/// already there. Returns how many actually moved. Blocks; call from the
/// background executor.
pub fn move_to_album(photos: &[Photo], destination: &Path) -> Result<usize, String> {
    fs::create_dir_all(destination)
        .map_err(|error| format!("{}: {error}", destination.display()))?;
    let mut moved = 0;
    let mut first_error = None;
    for photo in photos {
        if photo.path.parent() == Some(destination) {
            continue;
        }
        let mut target = destination.join(&photo.name);
        if target.exists() {
            let stem = Path::new(&photo.name)
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("photo");
            let ext = Path::new(&photo.name)
                .extension()
                .and_then(|name| name.to_str())
                .map(|ext| format!(".{ext}"))
                .unwrap_or_default();
            for number in 1.. {
                let candidate = destination.join(format!("{stem} ({number}){ext}"));
                if !candidate.exists() {
                    target = candidate;
                    break;
                }
            }
        }
        let result = match fs::rename(&photo.path, &target) {
            Ok(()) => Ok(()),
            Err(error) if error.raw_os_error() == Some(18) => fs::copy(&photo.path, &target)
                .and_then(|_| fs::remove_file(&photo.path))
                .map(|_| ()),
            Err(error) => Err(error),
        };
        match result {
            Ok(()) => moved += 1,
            Err(error) => {
                first_error.get_or_insert_with(|| format!("{}: {error}", target.display()));
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(moved),
    }
}

pub fn dimensions(path: &Path) -> Option<(u32, u32)> {
    image::image_dimensions(path).ok()
}

/// Makes (or finds) the cached thumbnail for `photo`. Blocks; call it from
/// the background executor.
pub fn generate_thumb(photo: &Photo) -> Result<PathBuf, String> {
    let target = thumb_path(photo).ok_or("No cache folder")?;
    if target.is_file() {
        return Ok(target);
    }
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let decoded = image::open(&photo.path).map_err(|error| error.to_string())?;
    let small = decoded.thumbnail(THUMB, THUMB);
    let temp = target.with_extension(format!("{}.tmp", std::process::id()));
    small
        .save_with_format(&temp, image::ImageFormat::Png)
        .map_err(|error| error.to_string())?;
    fs::rename(&temp, &target).map_err(|error| error.to_string())?;
    Ok(target)
}
