//! Handing a picture to the system app chooser for editing.
//!
//! `org.freedesktop.portal.OpenURI.OpenFile` takes a file descriptor and
//! routes the request through xdg-desktop-portal to Denial's app chooser.
//! `ask` makes the chooser appear instead of opening the default handler,
//! and `writable` tells the portal the chosen editor may save changes.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::fd::AsFd;
use std::path::Path;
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
    options.insert("ask", Value::from(true));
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
