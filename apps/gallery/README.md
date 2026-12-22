# Gallery

A photo gallery for Denial phones, drawn with GPUI and Denial's mobile
materials.

<img src="../../docs/icons/gallery.png" width="72" alt="Gallery icon">

- Browses the pictures in `~/Pictures` as a touch grid with albums, favorites,
  a search field and a draggable row of filter chips.
- Full-screen viewer with pinch zoom, double-tap zoom, swipes between photos
  and a favorite toggle.
- Hold-to-select mode for favoriting, copying, moving and trashing photos.
- Edit button in the viewer opens the system app chooser through the Desktop
  Portal, so you can pick an installed external editor for the picture.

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
