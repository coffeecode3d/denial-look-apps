# Gallery

A photo gallery for Denial phones, drawn with GPUI and Denial's mobile
materials.

<img src="../../docs/icons/gallery.png" width="72" alt="Gallery icon">

- Browses the pictures in `~/Pictures` starting with an album grid built from
  the folders that contain pictures, plus All, Favorites and Trash views with
  a draggable row of filter chips.
- Full-screen viewer with pinch zoom, double-tap zoom, swipes between photos
  and a favorite toggle.
- Hold-to-select mode in any album or in Trash: select several photos at once
  to move them to other albums, move them to Trash, or restore or permanently
  delete several trashed photos.
- Hold-to-select mode on the album grid: hide or unhide albums, or delete an
  album's photos while leaving its folder in `~/Pictures`.
- Trash view shows recently deleted pictures with an Empty Trash action; the
  Trash album itself cannot be selected on the album grid.
- Edit button in the viewer opens the system app chooser through the Desktop
  Portal, so you can pick an installed external editor for the picture.
- Options next to Favorites can reset the remembered default edit app, show
  hidden albums (optionally protected by a 4-digit PIN), and set, change or
  remove that PIN.

![Gallery](../../docs/screenshots/gallery.png)

## Installing on a phone

```sh
install -Dm755 target/release/gallery-gpui /usr/lib/gallery/gallery-gpui
install -Dm644 packaging/io.github.coffeecode3d.Gallery.desktop \
  /usr/share/applications/io.github.coffeecode3d.Gallery.desktop
install -Dm644 packaging/io.github.coffeecode3d.Gallery.png \
  /usr/share/icons/hicolor/512x512/apps/io.github.coffeecode3d.Gallery.png
gtk-update-icon-cache -f /usr/share/icons/hicolor
update-desktop-database /usr/share/applications
```

On Arch Linux ARM, `denial-look-apps` in `packaging/arch/` packages this and
the other apps into a pacman repository (see the top-level README).
