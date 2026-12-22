//! Handing a picture to the system app chooser for editing.
//!
//! `org.freedesktop.portal.OpenURI.OpenFile` takes a file descriptor and
//! routes the request through xdg-desktop-portal to Denial's app chooser.
//! We deliberately leave `ask` off: the first edit still shows the chooser,
//! but an "Always" choice becomes the remembered default and opens directly
//! next time. `writable` tells the portal the chosen editor may save changes.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::os::fd::AsFd;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use futures_lite::StreamExt;
use zbus::zvariant::{Fd, OwnedValue, Value};

const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const OPEN_URI: &str = "org.freedesktop.portal.OpenURI";
const REQUEST: &str = "org.freedesktop.portal.Request";

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

/// Asks the system to let the user pick an app to edit `path`. Keeps the
/// bus connection alive until the chooser closes so the request is not
/// cancelled behind it. Cancelling the chooser is not an error.
pub async fn open_in_editor(path: &Path) -> Result<(), String> {
    // Editors need to save back to the picture. If the file is read-only,
    // still let the user open it, just not as a writable export.
    let (file, writable) = match OpenOptions::new().read(true).write(true).open(path) {
        Ok(file) => (file, true),
        Err(_) => (File::open(path).map_err(|error| format!("{error}"))?, false),
    };

    let connection = zbus::Connection::session()
        .await
        .map_err(|error| format!("no system portal: {error}"))?;

    let sender = connection
        .unique_name()
        .map(|name| name.as_str().trim_start_matches(':').replace('.', "_"))
        .unwrap_or_default();
    let token = format!(
        "gallery_edit_{}",
        NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
    );
    let request_path = format!("{PORTAL_PATH}/request/{sender}/{token}");
    let request = zbus::Proxy::new(&connection, DESTINATION, request_path.as_str(), REQUEST)
        .await
        .map_err(|error| format!("portal request: {error}"))?;
    let mut responses = request
        .receive_signal("Response")
        .await
        .map_err(|error| format!("portal response: {error}"))?;

    let mut options: HashMap<&str, Value<'_>> = HashMap::new();
    options.insert("handle_token", Value::from(token.as_str()));
    if writable {
        options.insert("writable", Value::from(true));
    }

    let fd = Fd::from(file.as_fd());
    connection
        .call_method(
            Some(DESTINATION),
            PORTAL_PATH,
            Some(OPEN_URI),
            "OpenFile",
            &("", fd, options),
        )
        .await
        .map_err(|error| format!("open dialog: {error}"))?;

    while let Some(message) = responses.next().await {
        let Ok((response, _)) = message
            .body()
            .deserialize::<(u32, HashMap<String, OwnedValue>)>()
        else {
            return Err("the portal sent an unexpected response".into());
        };
        return match response {
            // 0: an app was launched, 1: the user cancelled.
            0 | 1 => Ok(()),
            _ => Err("the system couldn't open an editor".into()),
        };
    }
    Err("the system portal closed without answering".into())
}

/// The image MIME types Gallery can hand to an editor.
const IMAGE_TYPES: [&str; 8] = [
    "image/jpeg",
    "image/png",
    "image/gif",
    "image/webp",
    "image/bmp",
    "image/tiff",
    "image/heic",
    "image/avif",
];

fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(dir));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))
}

fn clear_image_defaults() -> Result<(), String> {
    let Some(dir) = config_dir() else {
        return Ok(());
    };
    let path = dir.join("mimeapps.list");
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let mut out = String::with_capacity(text.len());
    let mut section = String::new();
    let mut changed = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed.trim_matches(['[', ']']).to_owned();
            out.push_str(line);
            out.push('\n');
            continue;
        }
        if section == "Default Applications"
            && trimmed
                .split_once('=')
                .is_some_and(|(key, _)| key.trim().starts_with("image/"))
        {
            changed = true;
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    if !changed {
        return Ok(());
    }
    fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let temp = dir.join(format!("mimeapps.list.gallery-{}", std::process::id()));
    fs::write(&temp, out).map_err(|error| format!("{}: {error}", temp.display()))?;
    fs::rename(&temp, &path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(())
}

/// Clears the remembered external editor for images: removes image types from
/// the `[Default Applications]` section of `mimeapps.list` and deletes the
/// portal's `desktop-used-apps` choices so the next Edit shows Open with.
pub async fn reset_default_editor() -> Result<(), String> {
    clear_image_defaults()?;
    if let Ok(connection) = zbus::Connection::session().await {
        for mime in IMAGE_TYPES {
            let _ = connection
                .call_method(
                    Some("org.freedesktop.impl.portal.PermissionStore"),
                    "/org/freedesktop/impl/portal/PermissionStore",
                    Some("org.freedesktop.impl.portal.PermissionStore"),
                    "DeletePermission",
                    &("desktop-used-apps", mime, ""),
                )
                .await;
        }
    }
    Ok(())
}
