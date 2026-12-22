//! Gallery for Linux phones: the pictures in `~/Pictures` as a grid of
//! albums, and a full-screen viewer with pinch zoom, swipes between photos
//! and the details of each one, drawn with GPUI and Denial's mobile
//! materials.

mod config;
mod icons;
mod photos;
mod portal;
mod trash;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use config::Settings;
use denial_look::mobile::{CONTENT_EDGE, GESTURE_INSET, GROUP_HEIGHT, ISLAND_GAP};
use denial_look::palette::DESTRUCTIVE;
use denial_look::{INSET, Look, Spring, Tween, ease_in, ease_out_cubic, lerp, motion, springs};
use denial_look_gpui::{
    Icon, Item, backing, chip, control_fill, glass_group, grid_row, grid_rows, icon, island,
    island_list, list_state, modal_layer, modal_sheet, say, solid,
};
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, DispatchPhase, Div, ElementId, Entity, Focusable,
    Font, FontWeight, Hsla, KeyBinding, ListState, ObjectFit, Pixels, Point, Render, SharedString,
    Stateful, Subscription, TitlebarOptions, TouchDragEvent, TouchPhase, Window,
    WindowBackgroundAppearance, WindowBounds, WindowOptions, actions, canvas, div, img, point,
    prelude::*, px, size,
};
use gpui_platform::application;
use photos::{Album, Photo};

use crate::icons::AppIcon;

const PAD: f32 = 14.0;
/// The album chips' row under the top group.
const CHIP_ROW: f32 = 34.0;
/// Between tiles.
const TILE_GAP: f32 = 6.0;
const TILE_RADIUS: f32 = 14.0;
/// Selection bar height, and how far it sinks while hidden.
const SELECT_BAR: f32 = 56.0;
/// A finger rests this long before the hold starts to fill in, so a quick
/// tap never starts the selection animation.
const HOLD_DELAY: f32 = 0.3;
/// From touch-down to selecting the photo.
const HOLD_TOTAL: f32 = 0.65;
/// How far a photo zooms on a double tap, and the most a pinch may go.
const ZOOM: f32 = 2.5;
const ZOOM_MAX: f32 = 4.0;
/// A swipe this share of the window's width commits to the next photo.
const SWIPE: f32 = 0.22;

actions!(gallery, [Back]);

/// A glyph to draw: one of the app's own, or one of Denial's.
#[derive(Clone, Copy)]
enum Glyph {
    App(AppIcon),
    Builtin(Icon),
}

/// The photo the details sheet is about, and the size its header gave.
#[derive(Clone)]
struct Info {
    photo: Photo,
    dimensions: Option<(u32, u32)>,
}

/// A touch dragging the photo in the viewer.
#[derive(Clone, Copy)]
struct Drag {
    start: (f32, f32),
    pan: (f32, f32),
}

/// A committed swipe: `slide` travels from `from` to `to` over `tween`,
/// then the viewer moves `dir` photos (1 previous, -1 next).
#[derive(Clone, Copy)]
struct Fling {
    from: f32,
    to: f32,
    tween: Tween,
    dir: i32,
}

#[derive(Clone, Debug)]
enum PinPurpose {
    UnlockHidden,
    SetPin,
    ConfirmSetPin(String),
    RemovePin,
    ChangeCurrent,
    ChangeNew,
    ChangeConfirm(String),
}

#[derive(Clone, Debug)]
struct PinPrompt {
    purpose: PinPurpose,
    entry: String,
    error: Option<&'static str>,
}

/// The full-screen photo viewer.
struct Viewer {
    /// The photo's place among the visible ones.
    index: usize,
    /// Where the tile was when it opened, for the zoom-open.
    source: Option<Bounds<Pixels>>,
    /// 1 is fit to the window; more is zoomed in.
    zoom: Spring,
    /// Pan while zoomed, in lp from the centre.
    pan: (f32, f32),
    /// Sideways travel in lp: the photo under the finger, and the swipes.
    slide: Spring,
    fling: Option<Fling>,
    drag: Option<Drag>,
    /// Whether the chrome should show, and its fade.
    controls: bool,
    controls_fade: Spring,
    /// When a single tap toggled the chrome, and whether it was showing
    /// before, so the first tap of a double tap can be undone.
    tap: Option<(Instant, bool)>,
}

impl Viewer {
    fn new(look: &Look, index: usize, source: Option<Bounds<Pixels>>) -> Self {
        Self {
            index,
            source,
            zoom: look.spring(springs::SETTLE, 1.0),
            pan: (0.0, 0.0),
            slide: look.spring(springs::SNAPPY, 0.0).pixels(),
            fling: None,
            drag: None,
            controls: true,
            controls_fade: look.spring(springs::SNAPPY, 1.0),
            tap: None,
        }
    }
}

pub struct GalleryApp {
    look: Look,
    font: Font,
    focus_handle: gpui::FocusHandle,
    status_top: f32,
    /// The window's size this frame, for gestures and the viewer.
    viewport: (f32, f32),

    settings: Settings,
    root: PathBuf,
    pictures: PathBuf,
    photos: Vec<Photo>,
    trash_photos: Vec<Photo>,
    albums: Vec<Album>,
    visible: Vec<usize>,
    loading: bool,
    error: Option<String>,
    generation: u64,
    trash_generation: u64,

    /// `None` shows every album.
    album: Option<String>,
    favorites_only: bool,
    viewing_trash: bool,
    /// The top-level grid of albums, shown first on launch.
    showing_albums: bool,

    list: ListState,
    /// Thumbnails made so far, by photo id, and the ones being made.
    thumbs: HashMap<String, PathBuf>,
    pending: HashSet<String>,
    /// Where each tile was painted this frame, for the viewer's opening.
    cell_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,

    viewer: Option<Viewer>,
    viewer_open: Option<Tween>,
    viewer_close: Option<Tween>,
    info: Option<Info>,
    /// The trash confirmation sheet is up.
    confirm_trash: bool,
    /// The empty-trash confirmation sheet is up.
    confirm_empty_trash: bool,
    /// The permanent-delete confirmation sheet is up.
    confirm_purge: bool,
    /// The delete-album-contents confirmation sheet is up.
    confirm_delete_albums: bool,
    /// The move-to-album sheet is up.
    move_open: bool,
    /// The options sheet is up.
    options_open: bool,
    /// Hidden albums are currently revealed for this session.
    show_hidden: bool,
    /// PIN prompt sheet, when one is up.
    pin_prompt: Option<PinPrompt>,
    overlay: Option<Tween>,
    closing: Option<Tween>,

    /// The album chip row's scroll position.
    chips_scroll: gpui::ScrollHandle,
    /// Selected photos while choosing several to trash, by photo id.
    selecting: bool,
    selection: HashSet<String>,
    /// Selected album names while choosing albums in the album grid.
    album_selection: HashSet<String>,
    /// The tile under a finger, and when it went down: holding it selects.
    press: Option<(String, Instant)>,
    /// The tile a hold already selected: its click is not an open.
    suppressed: Option<String>,
    /// Select mode arriving or leaving, for its little rise.
    select_spring: Spring,
    select_shown: bool,
    /// A short message over the grid, and when it went up.
    notice: Option<(SharedString, Instant)>,

    /// A photo named on the command line, opened once the scan finds it.
    pending_open: Option<PathBuf>,
    page_spring: Spring,
    /// Which way the current page slides in: into an album is 1, back is -1.
    nav_dir: f32,

    _subscriptions: Vec<Subscription>,
}

impl Focusable for GalleryApp {
    fn focus_handle(&self, _: &App) -> gpui::FocusHandle {
        self.focus_handle.clone()
    }
}

impl GalleryApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, initial: Option<String>) -> Self {
        let look = Look::load();
        let font = gpui::font(look.font_family(&cx.text_system().all_font_names()));
        let (status_top, insets) =
            denial_look_gpui::under_status_bar(window, cx, |this: &mut Self| &mut this.status_top);
        let subscriptions: Vec<Subscription> = insets.into_iter().collect();

        let mut root = photos::pictures_dir();
        let mut pending_open = None;
        if let Some(arg) = initial {
            let path = PathBuf::from(arg);
            if path.is_dir() {
                root = path;
            } else if path.is_file() {
                root = path
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| root.clone());
                pending_open = Some(path);
            }
        }

        let page_spring = look.spring(springs::GENTLE, 0.0);
        let select_spring = look.spring(springs::SNAPPY, 0.0);
        let mut view = Self {
            look,
            font,
            focus_handle: cx.focus_handle(),
            status_top,
            viewport: (0.0, 0.0),
            settings: Settings::load(),
            pictures: root.clone(),
            root,
            photos: Vec::new(),
            trash_photos: Vec::new(),
            albums: Vec::new(),
            visible: Vec::new(),
            loading: true,
            error: None,
            generation: 0,
            trash_generation: 0,
            album: None,
            favorites_only: false,
            viewing_trash: false,
            showing_albums: true,
            list: list_state(0),
            thumbs: HashMap::new(),
            pending: HashSet::new(),
            cell_bounds: Rc::new(RefCell::new(HashMap::new())),
            viewer: None,
            viewer_open: None,
            viewer_close: None,
            info: None,
            confirm_trash: false,
            confirm_empty_trash: false,
            confirm_purge: false,
            confirm_delete_albums: false,
            move_open: false,
            options_open: false,
            show_hidden: false,
            pin_prompt: None,
            overlay: None,
            closing: None,
            chips_scroll: gpui::ScrollHandle::new(),
            selecting: false,
            selection: HashSet::new(),
            album_selection: HashSet::new(),
            press: None,
            suppressed: None,
            select_spring,
            select_shown: false,
            notice: None,
            pending_open,
            page_spring,
            nav_dir: 0.0,
            _subscriptions: subscriptions,
        };
        window.focus(&view.focus_handle, cx);
        view.scan(cx);
        view.scan_trash(cx);
        view.page_spring.set_target(1.0, Instant::now());
        view
    }

    // ------------------------------------------------------------ state

    fn ink(&self) -> Hsla {
        solid(self.look.palette.foreground)
    }

    fn secondary(&self) -> Hsla {
        solid(self.look.palette.secondary)
    }

    fn accent(&self) -> Hsla {
        solid(self.look.accent)
    }

    fn error_color(&self) -> Hsla {
        solid(self.look.palette.error)
    }

    /// Where content starts under the top group.
    fn triple(&self) -> f32 {
        self.status_top + INSET + GROUP_HEIGHT + ISLAND_GAP
    }

    fn columns(&self) -> usize {
        3
    }

    fn album_columns(&self) -> usize {
        2
    }

    fn active_photos(&self) -> &[Photo] {
        if self.viewing_trash {
            &self.trash_photos
        } else {
            &self.photos
        }
    }

    fn photo_at(&self, visible_ix: usize) -> Option<&Photo> {
        self.visible
            .get(visible_ix)
            .and_then(|&index| self.active_photos().get(index))
    }

    /// Reads `~/Pictures` (or the folder given on the command line) in the
    /// background, then shows what it found.
    fn scan(&mut self, cx: &mut Context<Self>) {
        self.clear_selection();
        self.press = None;
        self.suppressed = None;
        self.generation += 1;
        let generation = self.generation;
        let root = self.root.clone();
        self.loading = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let library = cx
                .background_spawn(async move { photos::scan(&root) })
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                let photos::Library {
                    photos,
                    albums,
                    pictures,
                    error,
                } = library;
                this.loading = false;
                this.error = error;
                this.photos = photos;
                this.albums = albums;
                this.pictures = pictures;
                if let Some(album) = &this.album
                    && !this.showing_albums
                    && !this.viewing_trash
                    && !this.favorites_only
                    && !this.albums.iter().any(|candidate| &candidate.name == album)
                {
                    this.album = None;
                    this.showing_albums = true;
                    this.clear_selection();
                }
                this.refresh_visible();
                if let Some(path) = this.pending_open.take()
                    && let Some(index) = this.photos.iter().position(|photo| photo.path == path)
                {
                    this.showing_albums = false;
                    this.viewing_trash = false;
                    this.album = None;
                    this.favorites_only = false;
                    this.refresh_visible();
                    if let Some(visible_ix) = this.visible.iter().position(|&ix| ix == index) {
                        this.open_viewer(visible_ix, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn scan_trash(&mut self, cx: &mut Context<Self>) {
        self.trash_generation += 1;
        let generation = self.trash_generation;
        cx.spawn(async move |this, cx| {
            let listed = cx.background_spawn(async { trash::list() }).await;
            this.update(cx, |this, cx| {
                if this.trash_generation != generation {
                    return;
                }
                if let Ok(photos) = listed {
                    this.trash_photos = photos;
                    if this.viewing_trash {
                        this.refresh_visible();
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Rebuilds what the grid shows from the album and favorites filters.
    fn refresh_visible(&mut self) {
        if self.viewing_trash {
            self.visible = (0..self.trash_photos.len()).collect();
        } else if self.showing_albums {
            self.visible = self
                .albums
                .iter()
                .enumerate()
                .filter(|(_, album)| {
                    self.show_hidden || !self.settings.hidden_albums.contains(&album.name)
                })
                .map(|(index, _)| index)
                .collect();
            self.visible.push(self.albums.len());
        } else {
            let album = self.album.clone();
            let favorites_only = self.favorites_only;
            let favorites = &self.settings.favorites;
            self.visible = self
                .photos
                .iter()
                .enumerate()
                .filter(|(_, photo)| album.as_deref().is_none_or(|name| photo.album == name))
                .filter(|(_, photo)| !favorites_only || favorites.contains(&photo.id()))
                .map(|(index, _)| index)
                .collect();
        }
        let columns = if self.showing_albums && !self.viewing_trash {
            self.album_columns()
        } else {
            self.columns()
        };
        let rows = grid_rows(self.visible.len(), columns);
        self.list.reset(rows.max(1));
    }

    fn enter_page(&mut self, dir: f32) {
        let now = Instant::now();
        self.nav_dir = dir;
        self.page_spring.jump(0.0);
        self.page_spring.set_target(1.0, now);
    }

    fn show_albums(&mut self, cx: &mut Context<Self>) {
        self.enter_page(-1.0);
        self.showing_albums = true;
        self.viewing_trash = false;
        self.album = None;
        self.favorites_only = false;
        self.clear_selection();
        self.press = None;
        self.suppressed = None;
        self.refresh_visible();
        cx.notify();
    }

    fn select_album(&mut self, album: Option<String>, favorites: bool, cx: &mut Context<Self>) {
        self.enter_page(1.0);
        self.showing_albums = false;
        self.viewing_trash = false;
        self.album = album;
        self.favorites_only = favorites;
        self.clear_selection();
        self.press = None;
        self.suppressed = None;
        self.refresh_visible();
        cx.notify();
    }

    fn select_trash(&mut self, cx: &mut Context<Self>) {
        self.enter_page(1.0);
        self.showing_albums = false;
        self.viewing_trash = true;
        self.album = None;
        self.favorites_only = false;
        self.clear_selection();
        self.press = None;
        self.suppressed = None;
        self.refresh_visible();
        self.scan_trash(cx);
        cx.notify();
    }

    fn toggle_favorites(&mut self, cx: &mut Context<Self>) {
        self.enter_page(1.0);
        self.showing_albums = false;
        self.viewing_trash = false;
        self.favorites_only = !self.favorites_only;
        self.clear_selection();
        self.refresh_visible();
        cx.notify();
    }

    fn toggle_favorite(&mut self, photo: &Photo, cx: &mut Context<Self>) {
        let id = photo.id();
        if !self.settings.favorites.remove(&id) {
            self.settings.favorites.insert(id);
        }
        self.settings.save();
        if self.viewer.is_none() {
            self.refresh_visible();
        }
        cx.notify();
    }

    // -------------------------------------------------------- selection

    fn selection_mode(&self) -> bool {
        self.selecting || !self.selection.is_empty() || !self.album_selection.is_empty()
    }

    fn clear_selection(&mut self) {
        self.selection.clear();
        self.album_selection.clear();
        self.selecting = false;
    }

    fn toggle_selected(&mut self, id: &str) {
        if !self.selection.remove(id) {
            self.selection.insert(id.to_owned());
        }
        self.selecting = true;
    }

    fn visible_album_names(&self) -> Vec<String> {
        self.visible
            .iter()
            .filter_map(|&index| self.albums.get(index).map(|album| album.name.clone()))
            .collect()
    }

    fn selected_albums(&self) -> Vec<String> {
        self.albums
            .iter()
            .filter(|album| self.album_selection.contains(&album.name))
            .map(|album| album.name.clone())
            .collect()
    }

    fn album_selection_all_hidden(&self) -> bool {
        let names = self.selected_albums();
        !names.is_empty()
            && names
                .iter()
                .all(|name| self.settings.hidden_albums.contains(name))
    }

    fn toggle_album_selected(&mut self, name: &str) {
        if !self.album_selection.remove(name) {
            self.album_selection.insert(name.to_owned());
        }
        self.selecting = true;
    }

    fn tap_album(&mut self, name: &str, cx: &mut Context<Self>) {
        self.press = None;
        if self.suppressed.take().as_deref() == Some(name) {
            return;
        }
        if self.selection_mode() {
            self.toggle_album_selected(name);
            cx.notify();
        } else {
            self.select_album(Some(name.to_owned()), false, cx);
        }
    }

    fn selected_photos(&self) -> Vec<Photo> {
        self.active_photos()
            .iter()
            .filter(|photo| self.selection.contains(&photo.id()))
            .cloned()
            .collect()
    }

    fn tap_photo(&mut self, id: &str, index: usize, cx: &mut Context<Self>) {
        self.press = None;
        if self.suppressed.take().as_deref() == Some(id) {
            return;
        }
        if self.selection_mode() {
            self.toggle_selected(id);
            cx.notify();
        } else {
            self.open_viewer(index, cx);
        }
    }

    /// A finger went down at `position`: remember the tile under it and, if
    /// it rests there, enter selection mode with that photo chosen. The
    /// platform's own long press is unreliable on touch, so the app times the
    /// hold itself.
    fn press_at(&mut self, position: Point<gpui::Pixels>, cx: &mut Context<Self>) {
        self.suppressed = None;
        if self.sheet_open() || self.viewer.is_some() {
            self.press = None;
            return;
        }
        let id = self
            .cell_bounds
            .borrow()
            .iter()
            .find(|(_, bounds)| bounds.contains(&position))
            .map(|(id, _)| id.clone());
        let Some(id) = id else {
            self.press = None;
            return;
        };
        let album_mode = self.showing_albums;
        if album_mode {
            if !self.albums.iter().any(|album| album.name == id) {
                self.press = None;
                return;
            }
        } else if !self.active_photos().iter().any(|photo| photo.id() == id) {
            self.press = None;
            return;
        }
        self.press = Some((id.clone(), Instant::now()));
        cx.notify();
        let hold = Duration::from_millis((HOLD_TOTAL * 1000.0) as u64);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(hold).await;
            this.update(cx, |this, cx| {
                let exists = if album_mode {
                    this.showing_albums && this.albums.iter().any(|album| album.name == id)
                } else {
                    !this.showing_albums
                        && this.active_photos().iter().any(|photo| photo.id() == id)
                };
                if this
                    .press
                    .as_ref()
                    .is_some_and(|(pressed, _)| *pressed == id)
                    && exists
                {
                    this.press = None;
                    this.suppressed = Some(id.clone());
                    this.selecting = true;
                    if album_mode {
                        this.album_selection.insert(id);
                    } else {
                        this.selection.insert(id);
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn press_move(
        &mut self,
        start: Point<gpui::Pixels>,
        position: Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        let dx = f32::from(position.x - start.x);
        let dy = f32::from(position.y - start.y);
        if (dx * dx + dy * dy).sqrt() > 5.0 && self.press.take().is_some() {
            cx.notify();
        }
    }

    fn press_end(&mut self, cx: &mut Context<Self>) {
        if self.press.take().is_some() {
            cx.notify();
        }
    }

    fn cancel_press(&mut self, cx: &mut Context<Self>) {
        if self.press.take().is_some() {
            cx.notify();
        }
    }

    /// How far the hold under this tile got, 0 to 1, for its fill.
    fn press_progress(&self, id: &str) -> f32 {
        self.press
            .as_ref()
            .filter(|(pressed, _)| pressed == id)
            .map(|(_, started)| {
                let elapsed = started.elapsed().as_secs_f32();
                if elapsed <= HOLD_DELAY {
                    0.0
                } else {
                    ease_out_cubic(
                        ((elapsed - HOLD_DELAY) / (HOLD_TOTAL - HOLD_DELAY)).clamp(0.0, 1.0),
                    )
                }
            })
            .unwrap_or(0.0)
    }

    /// A canvas over the grid that listens to raw touch: down starts a hold,
    /// moving off cancels it, scrolling under a still finger cancels it, and
    /// lifting without the hold finishing still clicks the tile.
    fn press_layer(&self, view: Entity<Self>) -> impl IntoElement {
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let scroll_view = view.clone();
                let lifted = view.clone();
                window.on_mouse_event(move |event: &TouchDragEvent, phase, _, cx| {
                    if phase != DispatchPhase::Bubble {
                        return;
                    }
                    let _ = view.update(cx, |this, cx| match event.phase {
                        TouchPhase::Started => this.press_at(event.position, cx),
                        TouchPhase::Moved => {
                            this.press_move(event.start_position, event.position, cx)
                        }
                        TouchPhase::Ended | TouchPhase::Cancelled => this.press_end(cx),
                    });
                });
                // The grid scrolling under a still finger ends the hold too.
                window.on_mouse_event(move |_: &gpui::ScrollEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ = scroll_view.update(cx, |this, cx| this.cancel_press(cx));
                    }
                });
                // And a finger lifting always ends it, even if the touch's own
                // end went to a view that has since been rebuilt.
                window.on_mouse_event(move |_: &gpui::MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ = lifted.update(cx, |this, cx| this.cancel_press(cx));
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn ask_trash(&mut self, cx: &mut Context<Self>) {
        if self.selection.is_empty() || self.sheet_open() {
            return;
        }
        self.confirm_delete_albums = false;
        self.move_open = false;
        self.info = None;
        self.confirm_empty_trash = false;
        self.confirm_purge = false;
        self.confirm_trash = true;
        self.overlay = Some(self.look.tween(motion::IN));
        self.closing = None;
        cx.notify();
    }

    fn ask_empty_trash(&mut self, cx: &mut Context<Self>) {
        if self.trash_photos.is_empty() || self.sheet_open() {
            return;
        }
        self.confirm_delete_albums = false;
        self.move_open = false;
        self.info = None;
        self.confirm_trash = false;
        self.confirm_purge = false;
        self.confirm_empty_trash = true;
        self.overlay = Some(self.look.tween(motion::IN));
        self.closing = None;
        cx.notify();
    }

    fn ask_purge(&mut self, cx: &mut Context<Self>) {
        if self.selection.is_empty() || self.sheet_open() {
            return;
        }
        self.confirm_delete_albums = false;
        self.move_open = false;
        self.info = None;
        self.confirm_trash = false;
        self.confirm_empty_trash = false;
        self.confirm_purge = true;
        self.overlay = Some(self.look.tween(motion::IN));
        self.closing = None;
        cx.notify();
    }

    fn restore_selected(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected_photos();
        if selected.is_empty() {
            return;
        }
        let ids: HashSet<String> = selected.iter().map(Photo::id).collect();
        let count = ids.len();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { trash::restore(&selected) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.clear_selection();
                        this.press = None;
                        this.suppressed = None;
                        this.trash_photos.retain(|photo| !ids.contains(&photo.id()));
                        for id in &ids {
                            this.thumbs.remove(id);
                            this.pending.remove(id);
                        }
                        this.refresh_visible();
                        this.scan(cx);
                        this.scan_trash(cx);
                        this.flash(
                            format!(
                                "Restored {count} photo{}",
                                if count == 1 { "" } else { "s" }
                            ),
                            cx,
                        );
                    }
                    Err(error) => {
                        this.flash(format!("Couldn't restore: {error}"), cx);
                        this.scan_trash(cx);
                        this.scan(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn purge_selected(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected_photos();
        if selected.is_empty() {
            return;
        }
        if self.sheet_open() && self.closing.is_none() {
            self.closing = Some(self.look.tween(motion::OUT));
            self.overlay = None;
        }
        let ids: HashSet<String> = selected.iter().map(Photo::id).collect();
        let count = ids.len();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { trash::purge(&selected) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.clear_selection();
                        this.press = None;
                        this.suppressed = None;
                        this.trash_photos.retain(|photo| !ids.contains(&photo.id()));
                        for id in &ids {
                            this.thumbs.remove(id);
                            this.pending.remove(id);
                        }
                        this.refresh_visible();
                        this.flash(
                            format!(
                                "Deleted {count} photo{} permanently",
                                if count == 1 { "" } else { "s" }
                            ),
                            cx,
                        );
                    }
                    Err(error) => {
                        this.flash(format!("Couldn't delete: {error}"), cx);
                        this.scan_trash(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn open_options(&mut self, cx: &mut Context<Self>) {
        if self.sheet_open() {
            return;
        }
        self.options_open = true;
        self.overlay = Some(self.look.tween(motion::IN));
        self.closing = None;
        cx.notify();
    }

    fn reset_default_editor(&mut self, cx: &mut Context<Self>) {
        self.dismiss_sheet();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async { portal::reset_default_editor().await })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(()) => this.flash("Default edit app reset", cx),
                Err(error) => this.flash(format!("Couldn't reset: {error}"), cx),
            })
            .ok();
        })
        .detach();
    }

    fn dismiss_sheet(&mut self) {
        if self.sheet_open() && self.closing.is_none() {
            self.closing = Some(self.look.tween(motion::OUT));
            self.overlay = None;
        }
    }

    fn ask_delete_albums(&mut self, cx: &mut Context<Self>) {
        if self.album_selection.is_empty() || self.sheet_open() {
            return;
        }
        self.info = None;
        self.confirm_trash = false;
        self.confirm_empty_trash = false;
        self.confirm_purge = false;
        self.confirm_delete_albums = true;
        self.overlay = Some(self.look.tween(motion::IN));
        self.closing = None;
        cx.notify();
    }

    fn delete_selected_albums(&mut self, cx: &mut Context<Self>) {
        let albums = self.selected_albums();
        if albums.is_empty() {
            self.clear_selection();
            cx.notify();
            return;
        }
        let names: HashSet<String> = albums.iter().cloned().collect();
        let photos: Vec<Photo> = self
            .photos
            .iter()
            .filter(|photo| names.contains(&photo.album))
            .cloned()
            .collect();
        let paths: Vec<PathBuf> = photos.iter().map(|photo| photo.path.clone()).collect();
        let ids: HashSet<String> = photos.iter().map(Photo::id).collect();
        let photo_count = photos.len();
        let album_count = albums.len();
        self.dismiss_sheet();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { trash::trash(&paths) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.clear_selection();
                        this.press = None;
                        this.suppressed = None;
                        this.photos.retain(|photo| !ids.contains(&photo.id()));
                        for id in &ids {
                            this.thumbs.remove(id);
                            this.pending.remove(id);
                        }
                        this.albums = photos::albums_for(&this.photos);
                        this.refresh_visible();
                        this.scan_trash(cx);
                        this.flash(
                            format!(
                                "Moved {photo_count} photo{} from {album_count} album{} to Trash",
                                if photo_count == 1 { "" } else { "s" },
                                if album_count == 1 { "" } else { "s" }
                            ),
                            cx,
                        );
                    }
                    Err(error) => {
                        this.flash(format!("Couldn't delete album contents: {error}"), cx);
                        this.scan(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn toggle_hidden_selected(&mut self, cx: &mut Context<Self>) {
        let albums = self.selected_albums();
        if albums.is_empty() {
            return;
        }
        let unhide = self.album_selection_all_hidden();
        for album in &albums {
            if unhide {
                self.settings.hidden_albums.remove(album);
            } else {
                self.settings.hidden_albums.insert(album.clone());
            }
        }
        self.settings.save();
        self.clear_selection();
        self.press = None;
        self.suppressed = None;
        self.refresh_visible();
        let count = albums.len();
        self.flash(
            format!(
                "{} {count} album{}",
                if unhide { "Unhid" } else { "Hid" },
                if count == 1 { "" } else { "s" }
            ),
            cx,
        );
    }

    fn toggle_show_hidden(&mut self, cx: &mut Context<Self>) {
        if self.show_hidden {
            self.show_hidden = false;
            let current_hidden = self
                .album
                .as_ref()
                .is_some_and(|album| self.settings.hidden_albums.contains(album));
            if current_hidden {
                self.show_albums(cx);
            } else {
                self.clear_selection();
                self.refresh_visible();
            }
            self.dismiss_sheet();
            self.flash("Hidden albums hidden", cx);
            cx.notify();
            return;
        }
        if self.settings.album_pin.is_some() {
            self.open_pin(PinPurpose::UnlockHidden, cx);
            return;
        }
        self.show_hidden = true;
        self.clear_selection();
        self.refresh_visible();
        self.dismiss_sheet();
        self.flash("Hidden albums shown", cx);
        cx.notify();
    }

    fn open_pin(&mut self, purpose: PinPurpose, cx: &mut Context<Self>) {
        self.info = None;
        self.confirm_trash = false;
        self.confirm_empty_trash = false;
        self.confirm_purge = false;
        self.confirm_delete_albums = false;
        self.move_open = false;
        self.options_open = false;
        self.pin_prompt = Some(PinPrompt {
            purpose,
            entry: String::new(),
            error: None,
        });
        self.overlay = Some(self.look.tween(motion::IN));
        self.closing = None;
        cx.notify();
    }

    fn pin_digit(&mut self, digit: char, cx: &mut Context<Self>) {
        if self.closing.is_some() {
            return;
        }
        let Some(prompt) = self.pin_prompt.as_mut() else {
            return;
        };
        if prompt.entry.len() >= 4 {
            return;
        }
        prompt.entry.push(digit);
        prompt.error = None;
        if prompt.entry.len() == 4 {
            self.submit_pin(cx);
            return;
        }
        cx.notify();
    }

    fn pin_backspace(&mut self, cx: &mut Context<Self>) {
        if self.closing.is_some() {
            return;
        }
        if let Some(prompt) = self.pin_prompt.as_mut() {
            prompt.entry.pop();
            prompt.error = None;
            cx.notify();
        }
    }

    fn submit_pin(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.pin_prompt.clone() else {
            return;
        };
        let entry = prompt.entry.clone();
        match prompt.purpose {
            PinPurpose::UnlockHidden => {
                if self.settings.album_pin.as_deref() == Some(entry.as_str()) {
                    self.pin_prompt = None;
                    self.overlay = None;
                    self.closing = None;
                    self.show_hidden = true;
                    self.clear_selection();
                    self.refresh_visible();
                    self.flash("Hidden albums shown", cx);
                } else if let Some(prompt) = self.pin_prompt.as_mut() {
                    prompt.entry.clear();
                    prompt.error = Some("Wrong PIN. Try again.");
                }
            }
            PinPurpose::SetPin => {
                if let Some(prompt) = self.pin_prompt.as_mut() {
                    prompt.purpose = PinPurpose::ConfirmSetPin(entry);
                    prompt.entry.clear();
                    prompt.error = None;
                }
            }
            PinPurpose::ConfirmSetPin(first) => {
                if entry == first {
                    self.settings.album_pin = Some(first);
                    self.settings.save();
                    self.pin_prompt = None;
                    self.overlay = None;
                    self.closing = None;
                    self.flash("Album PIN set", cx);
                } else if let Some(prompt) = self.pin_prompt.as_mut() {
                    prompt.purpose = PinPurpose::SetPin;
                    prompt.entry.clear();
                    prompt.error = Some("PINs didn't match. Try again.");
                }
            }
            PinPurpose::RemovePin => {
                if self.settings.album_pin.as_deref() == Some(entry.as_str()) {
                    self.settings.album_pin = None;
                    self.settings.save();
                    self.pin_prompt = None;
                    self.overlay = None;
                    self.closing = None;
                    self.flash("Album PIN removed", cx);
                } else if let Some(prompt) = self.pin_prompt.as_mut() {
                    prompt.entry.clear();
                    prompt.error = Some("Wrong PIN. Try again.");
                }
            }
            PinPurpose::ChangeCurrent => {
                if self.settings.album_pin.as_deref() == Some(entry.as_str()) {
                    if let Some(prompt) = self.pin_prompt.as_mut() {
                        prompt.purpose = PinPurpose::ChangeNew;
                        prompt.entry.clear();
                        prompt.error = None;
                    }
                } else if let Some(prompt) = self.pin_prompt.as_mut() {
                    prompt.entry.clear();
                    prompt.error = Some("Wrong PIN. Try again.");
                }
            }
            PinPurpose::ChangeNew => {
                if let Some(prompt) = self.pin_prompt.as_mut() {
                    prompt.purpose = PinPurpose::ChangeConfirm(entry);
                    prompt.entry.clear();
                    prompt.error = None;
                }
            }
            PinPurpose::ChangeConfirm(first) => {
                if entry == first {
                    self.settings.album_pin = Some(first);
                    self.settings.save();
                    self.pin_prompt = None;
                    self.overlay = None;
                    self.closing = None;
                    self.flash("Album PIN changed", cx);
                } else if let Some(prompt) = self.pin_prompt.as_mut() {
                    prompt.purpose = PinPurpose::ChangeNew;
                    prompt.entry.clear();
                    prompt.error = Some("PINs didn't match. Try again.");
                }
            }
        }
        cx.notify();
    }

    fn open_move_sheet(&mut self, cx: &mut Context<Self>) {
        if self.selection.is_empty() || self.sheet_open() {
            return;
        }
        self.info = None;
        self.confirm_trash = false;
        self.confirm_empty_trash = false;
        self.confirm_purge = false;
        self.confirm_delete_albums = false;
        self.move_open = true;
        self.overlay = Some(self.look.tween(motion::IN));
        self.closing = None;
        cx.notify();
    }

    fn move_selected_to(&mut self, album: String, cx: &mut Context<Self>) {
        let selected = self.selected_photos();
        if selected.is_empty() {
            return;
        }
        self.dismiss_sheet();
        let destination = photos::album_dir(&self.pictures, &album);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { photos::move_to_album(&selected, &destination) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(moved) if moved > 0 => {
                        this.clear_selection();
                        this.press = None;
                        this.suppressed = None;
                        this.scan(cx);
                        this.flash(
                            format!(
                                "Moved {moved} photo{} to {album}",
                                if moved == 1 { "" } else { "s" }
                            ),
                            cx,
                        );
                    }
                    Ok(_) => {
                        this.flash(format!("Those photos are already in {album}"), cx);
                    }
                    Err(error) => {
                        this.flash(format!("Couldn't move: {error}"), cx);
                        this.scan(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn empty_trash(&mut self, cx: &mut Context<Self>) {
        if self.trash_photos.is_empty() {
            return;
        }
        if self.sheet_open() && self.closing.is_none() {
            self.closing = Some(self.look.tween(motion::OUT));
            self.overlay = None;
        }
        let ids: Vec<String> = self.trash_photos.iter().map(Photo::id).collect();
        let count = ids.len();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async { trash::empty() }).await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.clear_selection();
                        this.trash_photos.clear();
                        for id in &ids {
                            this.thumbs.remove(id);
                            this.pending.remove(id);
                        }
                        this.press = None;
                        this.suppressed = None;
                        this.refresh_visible();
                        this.flash(
                            format!(
                                "Emptied Trash ({count} photo{})",
                                if count == 1 { "" } else { "s" }
                            ),
                            cx,
                        );
                    }
                    Err(error) => {
                        this.flash(format!("Couldn't empty Trash: {error}"), cx);
                        this.scan_trash(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn flash(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        self.notice = Some((text.clone(), Instant::now()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            this.update(cx, |this, cx| {
                if this
                    .notice
                    .as_ref()
                    .is_some_and(|(shown, _)| shown == &text)
                {
                    this.notice = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn trash_selected(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected_photos();
        if selected.is_empty() {
            return;
        }
        if self.sheet_open() && self.closing.is_none() {
            self.closing = Some(self.look.tween(motion::OUT));
            self.overlay = None;
        }
        let ids: HashSet<String> = selected.iter().map(Photo::id).collect();
        let paths: Vec<PathBuf> = selected.iter().map(|photo| photo.path.clone()).collect();
        let count = ids.len();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { trash::trash(&paths) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.clear_selection();
                        this.press = None;
                        this.suppressed = None;
                        this.photos.retain(|photo| !ids.contains(&photo.id()));
                        for id in &ids {
                            this.thumbs.remove(id);
                            this.pending.remove(id);
                        }
                        this.albums = photos::albums_for(&this.photos);
                        if let Some(album) = &this.album
                            && !this.albums.iter().any(|candidate| &candidate.name == album)
                        {
                            this.album = None;
                        }
                        this.refresh_visible();
                        this.scan_trash(cx);
                        this.flash(
                            format!(
                                "Moved {count} photo{} to Trash",
                                if count == 1 { "" } else { "s" }
                            ),
                            cx,
                        );
                    }
                    Err(error) => {
                        this.flash(format!("Couldn't trash: {error}"), cx);
                        this.scan(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Makes a tile's thumbnail if it is missing, once, in the background.
    fn ensure_thumb(&mut self, photo: &Photo, cx: &mut Context<Self>) {
        let id = photo.id();
        if self.thumbs.contains_key(&id) || self.pending.contains(&id) {
            return;
        }
        let Some(path) = photos::thumb_path(photo) else {
            return;
        };
        if path.is_file() {
            self.thumbs.insert(id, path);
            return;
        }
        self.pending.insert(id.clone());
        let photo = photo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { photos::generate_thumb(&photo) })
                .await;
            this.update(cx, |this, cx| {
                this.pending.remove(&id);
                if let Ok(path) = result {
                    this.thumbs.insert(id, path);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    // ----------------------------------------------------------- viewer

    fn viewer_appear(&self, now: Instant) -> f32 {
        if let Some(closing) = self.viewer_close {
            1.0 - ease_in(closing.progress(now))
        } else {
            self.viewer_open
                .map_or(1.0, |tween| ease_out_cubic(tween.progress(now)))
        }
    }

    fn open_viewer(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(photo) = self.photo_at(index) else {
            return;
        };
        let source = self.cell_bounds.borrow().get(&photo.id()).copied();
        self.viewer = Some(Viewer::new(&self.look, index, source));
        self.viewer_open = Some(self.look.tween(motion::IN));
        self.viewer_close = None;
        self.info = None;
        self.confirm_trash = false;
        self.confirm_empty_trash = false;
        self.confirm_purge = false;
        self.confirm_delete_albums = false;
        self.move_open = false;
        self.options_open = false;
        self.pin_prompt = None;
        self.overlay = None;
        self.closing = None;
        self.press = None;
        self.suppressed = None;
        cx.notify();
    }

    fn close_viewer(&mut self, cx: &mut Context<Self>) {
        if self.viewer.is_none() || self.viewer_close.is_some() {
            return;
        }
        self.viewer_close = Some(self.look.tween(motion::OUT));
        self.viewer_open = None;
        self.info = None;
        cx.notify();
    }

    /// Opens the system app chooser so the user can pick an external editor
    /// for this picture.
    fn edit_external(&mut self, photo: Photo, cx: &mut Context<Self>) {
        let path = photo.path;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { portal::open_in_editor(&path).await })
                .await;
            if let Err(error) = result {
                this.update(cx, |this, cx| {
                    this.flash(format!("Couldn't edit: {error}"), cx)
                })
                .ok();
            }
        })
        .detach();
    }

    /// Moves one photo over: -1 previous, 1 next, on the same slide a swipe
    /// makes.
    fn step(&mut self, delta: i32, cx: &mut Context<Self>) {
        let width = self.viewport.0.max(1.0);
        let count = self.visible.len();
        let Some(viewer) = self.viewer.as_mut() else {
            return;
        };
        let allowed = if delta < 0 {
            viewer.index > 0
        } else {
            viewer.index + 1 < count
        };
        if !allowed || viewer.fling.is_some() {
            return;
        }
        let dir = if delta < 0 { 1 } else { -1 };
        viewer.fling = Some(Fling {
            from: 0.0,
            to: dir as f32 * width,
            tween: self.look.tween(200),
            dir,
        });
        cx.notify();
    }

    fn toggle_zoom(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if let Some(viewer) = self.viewer.as_mut() {
            let target = if viewer.zoom.target() > 1.05 {
                1.0
            } else {
                ZOOM
            };
            viewer.zoom.set_target(target, now);
            if target <= 1.05 {
                viewer.pan = (0.0, 0.0);
            }
        }
        cx.notify();
    }

    fn viewer_pinch(&mut self, delta: f32, cx: &mut Context<Self>) {
        if self.sheet_open() {
            return;
        }
        let now = Instant::now();
        if let Some(viewer) = self.viewer.as_mut() {
            let target = (viewer.zoom.target() * (1.0 + delta)).clamp(1.0, ZOOM_MAX);
            viewer.zoom.set_target(target, now);
            if target <= 1.001 {
                viewer.pan = (0.0, 0.0);
            }
        }
        cx.notify();
    }

    fn viewer_tap(&mut self, event: &ClickEvent, cx: &mut Context<Self>) {
        let now = Instant::now();
        if event.click_count() >= 2 {
            // The first tap of the double tap toggled the chrome; put it
            // back the way it was before zooming.
            if let Some(viewer) = self.viewer.as_mut()
                && let Some((at, before)) = viewer.tap.take()
                && now.duration_since(at) < Duration::from_millis(900)
                && viewer.controls != before
            {
                viewer.controls = before;
                let target = if before { 1.0 } else { 0.0 };
                viewer.controls_fade.set_target(target, now);
            }
            self.toggle_zoom(cx);
            return;
        }
        if let Some(viewer) = self.viewer.as_mut() {
            let before = viewer.controls;
            viewer.controls = !before;
            viewer.tap = Some((now, before));
            let target = if viewer.controls { 1.0 } else { 0.0 };
            viewer.controls_fade.set_target(target, now);
            cx.notify();
        }
    }

    /// Claims a touch on the photo, not on the chrome over it.
    fn viewer_touch_start(&mut self, event: &TouchDragEvent) -> bool {
        let now = Instant::now();
        if self.sheet_open() || self.viewer_appear(now) < 0.9 {
            return false;
        }
        let y = f32::from(event.start_position.y);
        let chrome = self
            .viewer
            .as_ref()
            .is_some_and(|viewer| viewer.controls && viewer.controls_fade.value() > 0.4);
        if chrome {
            let top = self.status_top + INSET + GROUP_HEIGHT + 6.0;
            let bottom = self.viewport.1 - (GESTURE_INSET + INSET + GROUP_HEIGHT + 6.0);
            if y < top || y > bottom {
                return false;
            }
        }
        let Some(viewer) = self.viewer.as_mut() else {
            return false;
        };
        viewer.fling = None;
        viewer.drag = Some(Drag {
            start: (f32::from(event.start_position.x), y),
            pan: viewer.pan,
        });
        true
    }

    fn viewer_touch_move(&mut self, event: &TouchDragEvent, cx: &mut Context<Self>) {
        let now = Instant::now();
        let width = self.viewport.0.max(1.0);
        let Some(viewer) = self.viewer.as_mut() else {
            return;
        };
        let Some(drag) = viewer.drag else {
            return;
        };
        match event.phase {
            TouchPhase::Moved => {
                let dx = f32::from(event.position.x) - drag.start.0;
                let dy = f32::from(event.position.y) - drag.start.1;
                if viewer.zoom.value() > 1.02 {
                    viewer.pan = (drag.pan.0 + dx, drag.pan.1 + dy);
                } else {
                    viewer.slide.jump(dx);
                }
                cx.notify();
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                viewer.drag = None;
                let dx = f32::from(event.position.x) - drag.start.0;
                if viewer.zoom.value() > 1.02 {
                    // The pan stays; the next frame clamps it.
                } else if event.phase == TouchPhase::Ended && dx.abs() > width * SWIPE {
                    let dir = if dx > 0.0 { 1 } else { -1 };
                    let count = self.visible.len();
                    let allowed = if dir > 0 {
                        viewer.index > 0
                    } else {
                        viewer.index + 1 < count
                    };
                    if allowed {
                        viewer.fling = Some(Fling {
                            from: dx,
                            to: dir as f32 * width,
                            tween: self.look.tween(200),
                            dir,
                        });
                    } else {
                        viewer.slide.set_target(0.0, now);
                    }
                } else {
                    viewer.slide.set_target(0.0, now);
                }
                cx.notify();
            }
            _ => {}
        }
    }

    fn open_info(&mut self, photo: Photo, cx: &mut Context<Self>) {
        let dimensions = photos::dimensions(&photo.path);
        self.info = Some(Info { photo, dimensions });
        self.confirm_trash = false;
        self.confirm_empty_trash = false;
        self.confirm_purge = false;
        self.confirm_delete_albums = false;
        self.move_open = false;
        self.options_open = false;
        self.pin_prompt = None;
        self.overlay = Some(self.look.tween(motion::IN));
        self.closing = None;
        cx.notify();
    }

    fn sheet_open(&self) -> bool {
        self.info.is_some()
            || self.confirm_trash
            || self.confirm_empty_trash
            || self.confirm_purge
            || self.confirm_delete_albums
            || self.move_open
            || self.options_open
            || self.pin_prompt.is_some()
    }

    fn appear(&self, now: Instant) -> f32 {
        if let Some(closing) = self.closing {
            1.0 - closing.progress(now)
        } else {
            self.overlay.map_or(1.0, |tween| tween.progress(now))
        }
    }

    fn close_sheet(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.sheet_open() || self.closing.is_some() {
            return;
        }
        self.closing = Some(self.look.tween(motion::OUT));
        self.overlay = None;
        cx.notify();
    }

    fn back(&mut self, _: &Back, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet_open() {
            self.close_sheet(window, cx);
        } else if self.viewer.is_some() {
            self.close_viewer(cx);
        } else if self.selection_mode() {
            self.clear_selection();
            self.press = None;
            self.suppressed = None;
            cx.notify();
        } else if self.viewing_trash || (self.album.is_some() && !self.showing_albums) {
            self.show_albums(cx);
        } else {
            window.remove_window();
        }
    }

    /// Moves every animation on to `now` and settles the ones that finished.
    fn advance(&mut self, now: Instant) {
        self.page_spring.advance(now);
        if self.closing.is_some_and(|tween| !tween.running(now)) {
            self.closing = None;
            self.overlay = None;
            self.info = None;
            self.confirm_trash = false;
            self.confirm_empty_trash = false;
            self.confirm_purge = false;
            self.confirm_delete_albums = false;
            self.move_open = false;
            self.options_open = false;
            self.pin_prompt = None;
        }
        if self.overlay.is_some_and(|tween| !tween.running(now)) {
            self.overlay = None;
        }
        if self.viewer_close.is_some_and(|tween| !tween.running(now)) {
            self.viewer_close = None;
            self.viewer_open = None;
            self.viewer = None;
            self.info = None;
            self.refresh_visible();
        }
        if self.viewer_open.is_some_and(|tween| !tween.running(now)) {
            self.viewer_open = None;
        }

        let count = self.visible.len();
        let (width, height) = self.viewport;
        let Some(viewer) = self.viewer.as_mut() else {
            return;
        };
        viewer.controls_fade.advance(now);
        viewer.zoom.advance(now);
        let zoom = viewer.zoom.value().max(1.0);
        let max_x = width * (zoom - 1.0) / 2.0;
        let max_y = height * (zoom - 1.0) / 2.0;
        viewer.pan.0 = viewer.pan.0.clamp(-max_x, max_x);
        viewer.pan.1 = viewer.pan.1.clamp(-max_y, max_y);

        if let Some(fling) = viewer.fling {
            let progress = ease_out_cubic(fling.tween.progress(now));
            viewer.slide.jump(lerp(fling.from, fling.to, progress));
            if !fling.tween.running(now) {
                let next = if fling.dir > 0 {
                    viewer.index.checked_sub(1)
                } else if viewer.index + 1 < count {
                    Some(viewer.index + 1)
                } else {
                    None
                };
                if let Some(next) = next {
                    viewer.index = next;
                }
                viewer.slide.jump(0.0);
                viewer.zoom.jump(1.0);
                viewer.pan = (0.0, 0.0);
                viewer.fling = None;
            }
        } else {
            viewer.slide.advance(now);
        }
    }

    fn animating(&self, now: Instant) -> bool {
        !self.page_spring.at_rest()
            || !self.select_spring.at_rest()
            || self.press.is_some()
            || self.overlay.is_some_and(|tween| tween.running(now))
            || self.closing.is_some_and(|tween| tween.running(now))
            || self.viewer_open.is_some_and(|tween| tween.running(now))
            || self.viewer_close.is_some_and(|tween| tween.running(now))
            || self.viewer.as_ref().is_some_and(|viewer| {
                !viewer.slide.at_rest()
                    || !viewer.zoom.at_rest()
                    || !viewer.controls_fade.at_rest()
                    || viewer.fling.is_some()
            })
    }

    // -------------------------------------------------------------- ui

    fn glyph(&self, glyph: Glyph, size: Pixels, color: Hsla) -> AnyElement {
        match glyph {
            Glyph::App(glyph) => icons::icon(glyph, size, color).into_any_element(),
            Glyph::Builtin(glyph) => icon(glyph, size, color).into_any_element(),
        }
    }

    fn icon_button(
        &self,
        id: impl Into<ElementId>,
        glyph: Glyph,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .size(px(40.))
            .flex_none()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(control_fill(&self.look))
            .on_click(cx.listener(move |this, _, window, cx| {
                on(this, window, cx);
                cx.notify();
            }))
            .child(self.glyph(glyph, px(20.), self.ink()))
    }

    fn icon_button_toggled(
        &self,
        id: impl Into<ElementId>,
        glyph: Glyph,
        active: bool,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .size(px(40.))
            .flex_none()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(active, |button| button.bg(self.accent()))
            .when(!active, |button| button.bg(control_fill(&self.look)))
            .on_click(cx.listener(move |this, _, _, cx| {
                on(this, cx);
                cx.notify();
            }))
            .child(self.glyph(
                glyph,
                px(20.),
                if active {
                    solid(self.look.on_accent)
                } else {
                    self.ink()
                },
            ))
    }

    fn pill(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        primary: bool,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let (fill, ink) = if primary {
            (self.accent(), solid(self.look.on_accent))
        } else {
            (control_fill(&self.look), self.ink())
        };
        let label = label.into();
        div()
            .id(id)
            .h(px(40.))
            .flex_none()
            .px(px(14.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(fill)
            .text_color(ink)
            .text_size(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                on(this, window, cx);
                cx.notify();
            }))
            .child(say(label))
    }

    fn trash_pill(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        enabled: bool,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let label = label.into();
        let ink = solid(0xFFFFFF);
        let mut button = div()
            .id(id)
            .h(px(40.))
            .flex_none()
            .px(px(14.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .bg(solid(DESTRUCTIVE))
            .text_color(ink)
            .text_size(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .child(icon(Icon::Delete, px(17.), ink))
            .child(say(label));
        if enabled {
            button = button
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    on(this, cx);
                    cx.notify();
                }));
        } else {
            button = button.opacity(0.4);
        }
        button
    }

    fn chip_button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        selected: bool,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let label = label.into();
        chip(&self.look)
            .id(id)
            .h(px(CHIP_ROW))
            .px(px(13.))
            .justify_center()
            .text_size(px(13.))
            .cursor_pointer()
            .when(selected, |chip| {
                chip.bg(self.accent())
                    .border_color(self.accent())
                    .text_color(solid(self.look.on_accent))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                on(this, cx);
                cx.notify();
            }))
            .child(say(label))
    }

    fn top_bar(&self, cx: &mut Context<Self>) -> Div {
        let selecting = self.selection_mode();
        let title: SharedString = if selecting {
            if self.showing_albums {
                "Select albums".into()
            } else if self.viewing_trash {
                "Select in Trash".into()
            } else {
                "Select photos".into()
            }
        } else if self.viewing_trash {
            "Trash".into()
        } else if self.showing_albums {
            "Albums".into()
        } else if self.favorites_only && self.album.is_none() {
            "Favorites".into()
        } else if let Some(album) = &self.album {
            album.clone().into()
        } else {
            "Gallery".into()
        };
        let subtitle: SharedString = if let Some((notice, _)) = &self.notice {
            notice.clone()
        } else if selecting {
            if self.showing_albums {
                let count = self.album_selection.len();
                if count == 0 {
                    "Tap albums to choose".into()
                } else {
                    format!(
                        "{count} album{} selected",
                        if count == 1 { "" } else { "s" }
                    )
                    .into()
                }
            } else {
                let count = self.selection.len();
                if count == 0 {
                    "Tap photos to choose".into()
                } else {
                    format!("{count} selected").into()
                }
            }
        } else if self.loading && !self.viewing_trash {
            "Reading Pictures…".into()
        } else if let Some(error) = &self.error {
            error.clone().into()
        } else if self.showing_albums {
            let albums = self
                .visible
                .iter()
                .filter(|&&index| index < self.albums.len())
                .count();
            format!("{} album{}", albums, if albums == 1 { "" } else { "s" }).into()
        } else if self.viewing_trash {
            if self.visible.is_empty() {
                "No recently deleted photos".into()
            } else {
                format!(
                    "{} recently deleted photo{}",
                    self.visible.len(),
                    if self.visible.len() == 1 { "" } else { "s" }
                )
                .into()
            }
        } else {
            format!(
                "{} photo{}",
                self.visible.len(),
                if self.visible.len() == 1 { "" } else { "s" }
            )
            .into()
        };
        let title_color = self.ink();
        let subtitle_color = if self.notice.is_some()
            || (selecting && !self.selection.is_empty())
            || (selecting && !self.album_selection.is_empty())
        {
            self.accent()
        } else if !selecting && self.error.is_some() {
            self.error_color()
        } else {
            self.secondary()
        };
        let mut bar = glass_group(&self.look)
            .absolute()
            .top(px(self.status_top + INSET))
            .left(px(INSET))
            .right(px(INSET))
            .h(px(GROUP_HEIGHT))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(self.icon_button(
                "gallery-back",
                Glyph::Builtin(Icon::Back),
                cx,
                |this, window, cx| this.back(&Back, window, cx),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(title_color)
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(subtitle_color)
                            .truncate()
                            .child(subtitle),
                    ),
            );
        if selecting {
            bar = bar.child(self.icon_button(
                "gallery-clear-selection",
                Glyph::Builtin(Icon::Close),
                cx,
                |this, _, cx| {
                    this.clear_selection();
                    this.press = None;
                    this.suppressed = None;
                    cx.notify();
                },
            ));
        } else {
            bar = bar
                .child(self.icon_button_toggled(
                    "gallery-favorites",
                    Glyph::Builtin(Icon::Heart),
                    self.favorites_only,
                    cx,
                    |this, cx| this.toggle_favorites(cx),
                ))
                .child(self.icon_button(
                    "gallery-options",
                    Glyph::Builtin(Icon::More),
                    cx,
                    |this, _, cx| this.open_options(cx),
                ));
        }
        bar
    }

    fn chips(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut row = div()
            .id("album-chips")
            .absolute()
            .top(px(self.triple()))
            .left_0()
            .right_0()
            .h(px(CHIP_ROW))
            .px(px(CONTENT_EDGE))
            .flex()
            .items_center()
            .gap(px(6.))
            .overflow_x_scroll()
            .overflow_y_hidden()
            .track_scroll(&self.chips_scroll);
        if self.showing_albums && !self.viewing_trash {
            return row;
        }
        row = row.child(self.chip_button(
            "chip-all",
            "All",
            !self.showing_albums
                && !self.viewing_trash
                && self.album.is_none()
                && !self.favorites_only,
            cx,
            |this, cx| this.select_album(None, false, cx),
        ));
        row = row.child(self.chip_button(
            "chip-favorites",
            "Favorites",
            !self.showing_albums
                && !self.viewing_trash
                && self.favorites_only
                && self.album.is_none(),
            cx,
            |this, cx| this.select_album(None, true, cx),
        ));
        let albums: Vec<(String, usize)> = self
            .albums
            .iter()
            .map(|album| (album.name.clone(), album.count))
            .collect();
        for (name, count) in albums {
            let selected = !self.showing_albums
                && !self.viewing_trash
                && self.album.as_deref() == Some(name.as_str())
                && !self.favorites_only;
            let chosen = name.clone();
            row = row.child(self.chip_button(
                format!("chip:{name}"),
                format!("{name}  {count}"),
                selected,
                cx,
                move |this, cx| this.select_album(Some(chosen.clone()), false, cx),
            ));
        }
        let trash_label = if self.trash_photos.is_empty() {
            "Trash".to_owned()
        } else {
            format!("Trash  {}", self.trash_photos.len())
        };
        row = row.child(self.chip_button(
            "chip-trash",
            trash_label,
            self.viewing_trash,
            cx,
            |this, cx| this.select_trash(cx),
        ));
        row
    }

    fn content(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let enter = self.page_spring.value().clamp(0.0, 1.0);
        let select = self.select_spring.value().clamp(0.0, 1.0);
        let chip_space = if self.showing_albums || self.album.is_some() {
            0.0
        } else {
            CHIP_ROW + ISLAND_GAP
        };
        let top = self.triple() + chip_space;
        let pending = 1.0 - enter;
        let dx = self.nav_dir * 26.0 * pending;
        let dy = 10.0 * pending;
        let mut area = div()
            .absolute()
            .left(px(dx))
            .right(px(-dx))
            .top(px(top + dy))
            .bottom(px(GESTURE_INSET
                + INSET
                + select * (SELECT_BAR + ISLAND_GAP)))
            .opacity(0.2 + 0.8 * enter);
        self.cell_bounds.borrow_mut().clear();
        if self.viewing_trash {
            let can_empty = !self.trash_photos.is_empty();
            area = area.flex().flex_col().child(
                div()
                    .flex_none()
                    .px(px(CONTENT_EDGE))
                    .pb(px(ISLAND_GAP))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .text_color(self.secondary())
                            .child("Recently deleted photos"),
                    )
                    .child(self.trash_pill(
                        "empty-trash",
                        "Empty Trash",
                        can_empty,
                        cx,
                        |this, cx| this.ask_empty_trash(cx),
                    )),
            );
        }
        let list = island_list(
            &self.list,
            &self.look,
            0.0,
            ISLAND_GAP,
            cx,
            |this: &mut Self, row, _window, cx| {
                if this.visible.is_empty() {
                    return Item::apart(this.empty_state(cx));
                }
                if this.showing_albums {
                    Item::apart(this.album_grid_row(row, cx))
                } else {
                    Item::apart(this.grid_row(row, cx))
                }
            },
        );
        if self.viewing_trash {
            let view = cx.entity();
            area.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(list)
                    .child(self.press_layer(view)),
            )
            .into_any_element()
        } else {
            let view = cx.entity();
            area.child(list)
                .child(self.press_layer(view))
                .into_any_element()
        }
    }

    fn album_grid_row(&mut self, row: usize, cx: &mut Context<Self>) -> Div {
        let columns = self.album_columns();
        let start = row * columns;
        if start >= self.visible.len() {
            return div();
        }
        let end = (start + columns).min(self.visible.len());
        let cells: Vec<AnyElement> = (start..end)
            .map(|index| self.album_tile(index, cx).into_any_element())
            .collect();
        grid_row(columns, TILE_GAP, cells)
    }

    fn album_tile(&mut self, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        if self.visible.get(index) == Some(&self.albums.len()) {
            return self.trash_album_tile(cx);
        }
        let Some(album) = self.visible.get(index).and_then(|&ix| self.albums.get(ix)) else {
            return div().id(("album-empty", index));
        };
        let name = album.name.clone();
        let count = album.count;
        let hidden = self.settings.hidden_albums.contains(&name);
        let cover = self
            .photos
            .iter()
            .find(|photo| photo.album == name)
            .cloned();
        let mut thumb = None;
        if let Some(photo) = &cover {
            self.ensure_thumb(photo, cx);
            let id = photo.id();
            thumb = self.thumbs.get(&id).cloned();
        }
        let fill = control_fill(&self.look);
        let secondary = self.secondary();
        let radius = px(TILE_RADIUS);
        let chosen = name.clone();
        let cover_view = if let Some(path) = thumb {
            img(path)
                .object_fit(ObjectFit::Cover)
                .size_full()
                .into_any_element()
        } else {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::Photos, px(28.), secondary))
                .into_any_element()
        };
        let label = if hidden {
            format!(
                "Hidden · {count} photo{}",
                if count == 1 { "" } else { "s" }
            )
        } else {
            format!("{count} photo{}", if count == 1 { "" } else { "s" })
        };
        let selecting = self.selection_mode();
        let selected = self.album_selection.contains(&name);
        let select_scale = self.select_spring.value().clamp(0.0, 1.2);
        let bounds_map = self.cell_bounds.clone();
        let key = name.clone();
        self.album_card(
            name,
            label,
            cover_view,
            fill,
            secondary,
            radius,
            selected,
            selecting,
            select_scale,
        )
        .child(
            canvas(
                move |bounds, _, _| {
                    bounds_map.borrow_mut().insert(key.clone(), bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.tap_album(&chosen, cx);
        }))
    }

    fn grid_row(&mut self, row: usize, cx: &mut Context<Self>) -> Div {
        let columns = self.columns();
        let start = row * columns;
        if start >= self.visible.len() {
            return div();
        }
        let end = (start + columns).min(self.visible.len());
        let cells: Vec<AnyElement> = (start..end)
            .map(|index| self.tile(index, cx).into_any_element())
            .collect();
        grid_row(columns, TILE_GAP, cells)
    }

    fn trash_album_tile(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let count = self.trash_photos.len();
        let fill = control_fill(&self.look);
        let secondary = self.secondary();
        let radius = px(TILE_RADIUS);
        let cover = self.trash_photos.first().cloned();
        let mut thumb = None;
        if let Some(photo) = &cover {
            self.ensure_thumb(photo, cx);
            let id = photo.id();
            thumb = self.thumbs.get(&id).cloned();
        }
        let cover_view = if let Some(path) = thumb {
            let mut muted = div().size_full().relative();
            muted = muted
                .child(img(path).object_fit(ObjectFit::Cover).size_full())
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(denial_look_gpui::color(0x000000, 0.35)),
                );
            muted.into_any_element()
        } else {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(denial_look_gpui::color(DESTRUCTIVE, 0.2))
                .child(icon(Icon::Delete, px(32.), solid(DESTRUCTIVE)))
                .into_any_element()
        };
        let label = if count == 0 {
            "Empty".to_owned()
        } else if count == 1 {
            "1 photo".to_owned()
        } else {
            format!("{count} photos")
        };
        let mut card = self.album_card(
            "Trash".to_owned(),
            label,
            cover_view,
            fill,
            secondary,
            radius,
            false,
            false,
            0.0,
        );
        card = card.on_click(cx.listener(|this, _, _, cx| {
            if this.selection_mode() {
                return;
            }
            this.select_trash(cx);
        }));
        card
    }

    #[allow(clippy::too_many_arguments)]
    fn album_card(
        &self,
        name: String,
        label: impl Into<SharedString>,
        cover: AnyElement,
        fill: Hsla,
        secondary: Hsla,
        radius: Pixels,
        selected: bool,
        selecting: bool,
        select_scale: f32,
    ) -> Stateful<Div> {
        let label = label.into();
        let accent = self.accent();
        let on_accent = solid(self.look.on_accent);
        let mut card = div()
            .id(format!("album:{name}"))
            .relative()
            .w_full()
            .rounded(radius)
            .overflow_hidden()
            .bg(fill)
            .cursor_pointer()
            .active(|card| card.opacity(0.8))
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .w_full()
                    .aspect_ratio(1.0)
                    .overflow_hidden()
                    .child(cover),
            )
            .child(
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(say(name)),
                    )
                    .child(div().text_size(px(11.)).text_color(secondary).child(label)),
            );
        if selected {
            card = card.child(
                div()
                    .absolute()
                    .top(px(1.5))
                    .left(px(1.5))
                    .right(px(1.5))
                    .bottom(px(1.5))
                    .rounded(px(TILE_RADIUS - 1.5))
                    .border(px(2.5))
                    .border_color(accent)
                    .bg(denial_look_gpui::color(self.look.accent, 0.14)),
            );
        }
        if selecting {
            let scale = motion::APPEAR_FROM + (1.0 - motion::APPEAR_FROM) * select_scale;
            let mut badge = div()
                .absolute()
                .top(px(6.))
                .right(px(6.))
                .size(px(24.0 * scale))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center();
            if selected {
                badge = badge
                    .bg(accent)
                    .child(icon(Icon::Read, px(14.0 * scale), on_accent));
            } else {
                badge = badge
                    .bg(denial_look_gpui::color(0x000000, 0.32))
                    .border(px(1.5))
                    .border_color(denial_look_gpui::color(0xFFFFFF, 0.85));
            }
            card = card.child(badge);
        }
        card
    }

    fn tile(&mut self, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(photo) = self.photo_at(index).cloned() else {
            return div().id(("tile-empty", index));
        };
        let id = photo.id();
        self.ensure_thumb(&photo, cx);
        let thumb = self.thumbs.get(&id).cloned();
        let favorite = self.settings.favorites.contains(&id);
        let selecting = self.selection_mode();
        let selected = self.selection.contains(&id);
        let select_scale = self.select_spring.value().clamp(0.0, 1.2);
        let progress = self.press_progress(&id);
        let bounds_map = self.cell_bounds.clone();
        let key = id.clone();
        let tap_id = id.clone();
        let fill = control_fill(&self.look);
        let secondary = self.secondary();
        let accent = self.accent();
        let on_accent = solid(self.look.on_accent);
        let heart = solid(0xFFFFFF);
        let radius = px(TILE_RADIUS);

        let mut cell = div()
            .id(format!("tile:{id}"))
            .relative()
            .w_full()
            .aspect_ratio(1.0)
            .rounded(radius)
            .overflow_hidden()
            .bg(fill)
            .cursor_pointer()
            .active(|cell| cell.opacity(0.8));
        match thumb {
            Some(path) => {
                cell = cell.child(img(path).object_fit(ObjectFit::Cover).size_full());
            }
            None => {
                cell = cell.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(Icon::Photos, px(28.), secondary)),
                );
            }
        }
        cell = cell.child(
            canvas(
                move |bounds, _, _| {
                    bounds_map.borrow_mut().insert(key.clone(), bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );
        if progress > 0.0 {
            cell = cell.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(denial_look_gpui::color(self.look.accent, 0.28 * progress)),
            );
        }
        if selected {
            cell = cell.child(
                div()
                    .absolute()
                    .top(px(1.5))
                    .left(px(1.5))
                    .right(px(1.5))
                    .bottom(px(1.5))
                    .rounded(px(TILE_RADIUS - 1.5))
                    .border(px(2.5))
                    .border_color(accent)
                    .bg(denial_look_gpui::color(self.look.accent, 0.14)),
            );
        }
        if selecting {
            let scale = motion::APPEAR_FROM + (1.0 - motion::APPEAR_FROM) * select_scale;
            let mut badge = div()
                .absolute()
                .top(px(6.))
                .right(px(6.))
                .size(px(24.0 * scale))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center();
            if selected {
                badge = badge
                    .bg(accent)
                    .child(icon(Icon::Read, px(14.0 * scale), on_accent));
            } else {
                badge = badge
                    .bg(denial_look_gpui::color(0x000000, 0.32))
                    .border(px(1.5))
                    .border_color(denial_look_gpui::color(0xFFFFFF, 0.85));
            }
            cell = cell.child(badge);
        }
        if favorite {
            cell = cell.child(
                div()
                    .absolute()
                    .left(px(6.))
                    .bottom(px(6.))
                    .size(px(22.))
                    .rounded_full()
                    .bg(denial_look_gpui::color(0x000000, 0.45))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icons::icon(AppIcon::HeartFilled, px(12.), heart)),
            );
        }
        cell.on_click(cx.listener(move |this, _, _, cx| this.tap_photo(&tap_id, index, cx)))
    }

    fn empty_state(&self, cx: &mut Context<Self>) -> Div {
        let (glyph, title, detail, action) = if self.loading {
            (Icon::Photos, "Loading photos…", "Reading Pictures", None)
        } else if let Some(error) = &self.error {
            (
                Icon::Alert,
                "Can't read Pictures",
                error.as_str(),
                Some("Retry"),
            )
        } else if self.viewing_trash {
            (
                Icon::Delete,
                "Trash is empty",
                "Photos you delete will show up here.",
                None,
            )
        } else if self.showing_albums {
            (
                Icon::Photos,
                "No albums yet",
                "Folders with photos in your Pictures folder show up here.",
                Some("Refresh"),
            )
        } else if self.favorites_only {
            (
                Icon::Heart,
                "No favorites yet",
                "Tap the heart on a photo to keep it here.",
                None,
            )
        } else if self.album.is_some() {
            (
                Icon::Photos,
                "Nothing in this album",
                "Try another album, or All.",
                None,
            )
        } else {
            (
                Icon::Photos,
                "No photos yet",
                "Pictures in your Pictures folder show up here.",
                Some("Refresh"),
            )
        };
        div()
            .py(px(36.))
            .px(px(20.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(icon(glyph, px(32.), self.secondary()))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(say(title)),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(self.secondary())
                    .text_center()
                    .child(detail.to_owned()),
            )
            .when_some(action, |card, action| {
                card.child(self.pill("empty-action", action, true, cx, |this, _, cx| {
                    this.scan(cx)
                }))
            })
    }

    // ----------------------------------------------------------- layers

    fn modal(
        &self,
        dim: f32,
        body: impl IntoElement,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let appear = self.appear(Instant::now());
        let layer = modal_layer(dim * appear)
            .id(format!("{id}-layer"))
            .flex()
            .flex_col()
            .justify_end()
            .on_click(cx.listener(|this, _, window, cx| this.close_sheet(window, cx)));
        div().id(id).absolute().inset_0().child(
            layer.child(
                div()
                    .relative()
                    .top(px(motion::BOTTOM_TRAVEL * (1.0 - appear)))
                    .opacity(appear)
                    .child(body),
            ),
        )
    }

    fn sheet_body(&self) -> Stateful<Div> {
        modal_sheet(&self.look)
            .id("sheet-body")
            .max_h(px(760.))
            .px(px(INSET))
            .pt(px(18.))
            .pb(px(GESTURE_INSET + INSET))
            .on_click(|_, _, cx| cx.stop_propagation())
    }

    fn sheet_header(&self, title: impl Into<SharedString>, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .flex_1()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(say(title)),
            )
            .child(self.icon_button(
                "sheet-close",
                Glyph::Builtin(Icon::Close),
                cx,
                |this, window, cx| this.close_sheet(window, cx),
            ))
    }

    fn info_row(&self, label: &'static str, value: impl Into<SharedString>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(self.secondary())
                    .child(say(label)),
            )
            .child(div().text_size(px(15.)).child(value.into()))
    }

    fn info_sheet(&self, info: &Info, cx: &mut Context<Self>) -> AnyElement {
        let photo = &info.photo;
        let favorite = self.settings.favorites.contains(&photo.id());
        let dimensions = info
            .dimensions
            .map(|(width, height)| format!("{width} × {height}"))
            .unwrap_or_else(|| "Unknown".to_owned());
        let modified = photo
            .modified
            .map(format_time)
            .unwrap_or_else(|| "Unknown".to_owned());
        let for_toggle = photo.clone();
        let path = photo.path.display().to_string();
        self.sheet_body()
            .flex()
            .flex_col()
            .gap(px(ISLAND_GAP))
            .child(self.sheet_header("Info", cx))
            .child(
                island(&self.look)
                    .p(px(PAD))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(self.info_row("Name", photo.name.clone()))
                    .child(
                        div()
                            .flex()
                            .gap(px(24.))
                            .child(self.info_row("Size", format_size(photo.size)))
                            .child(self.info_row("Dimensions", dimensions)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(24.))
                            .child(self.info_row("Album", photo.album.clone()))
                            .child(self.info_row("Modified", modified)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(self.secondary())
                                    .child(say("Location")),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(self.secondary())
                                    .line_clamp(3)
                                    .child(path),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(self.pill(
                        "info-favorite",
                        if favorite {
                            "Remove favorite"
                        } else {
                            "Add to favorites"
                        },
                        !favorite,
                        cx,
                        move |this, _, cx| this.toggle_favorite(&for_toggle, cx),
                    ))
                    .child(
                        self.pill("info-done", "Done", false, cx, |this, window, cx| {
                            this.close_sheet(window, cx)
                        }),
                    ),
            )
            .into_any_element()
    }

    fn trash_sheet(&self, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.selected_photos();
        let count = selected.len();
        let names: Vec<String> = selected
            .iter()
            .take(5)
            .map(|photo| photo.name.clone())
            .collect();
        let extra = count.saturating_sub(names.len());
        self.sheet_body()
            .flex()
            .flex_col()
            .gap(px(ISLAND_GAP))
            .child(self.sheet_header("Move to Trash?", cx))
            .child(
                island(&self.look)
                    .p(px(PAD))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().text_size(px(14.)).child(say(format!(
                        "{count} photo{}",
                        if count == 1 { "" } else { "s" }
                    ))))
                    .children(names.into_iter().map(|name| {
                        div()
                            .text_size(px(13.))
                            .text_color(self.secondary())
                            .truncate()
                            .child(name)
                    }))
                    .when(extra > 0, |card| {
                        card.child(
                            div()
                                .text_size(px(13.))
                                .text_color(self.secondary())
                                .child(format!("and {extra} more")),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(self.secondary())
                            .child(say("You can restore them from Gallery › Trash.")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        self.pill("trash-cancel", "Cancel", false, cx, |this, window, cx| {
                            this.close_sheet(window, cx)
                        }),
                    )
                    .child(
                        self.trash_pill("trash-confirm", "Trash", true, cx, |this, cx| {
                            this.trash_selected(cx)
                        }),
                    ),
            )
            .into_any_element()
    }

    fn empty_trash_sheet(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.trash_photos.len();
        self.sheet_body()
            .flex()
            .flex_col()
            .gap(px(ISLAND_GAP))
            .child(self.sheet_header("Empty Trash?", cx))
            .child(
                island(&self.look)
                    .p(px(PAD))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .child(say(format!(
                                "{count} photo{} in the Trash",
                                if count == 1 { "" } else { "s" }
                            ))),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(self.secondary())
                            .child(say(
                                "Everything in the Trash will be permanently deleted. This can't be undone.",
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        self.pill("empty-trash-cancel", "Cancel", false, cx, |this, window, cx| {
                            this.close_sheet(window, cx)
                        }),
                    )
                    .child(self.trash_pill(
                        "empty-trash-confirm",
                        "Empty Trash",
                        true,
                        cx,
                        |this, cx| this.empty_trash(cx),
                    )),
            )
            .into_any_element()
    }

    fn purge_sheet(&self, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.selected_photos();
        let count = selected.len();
        let names: Vec<String> = selected
            .iter()
            .take(5)
            .map(|photo| photo.name.clone())
            .collect();
        let extra = count.saturating_sub(names.len());
        self.sheet_body()
            .flex()
            .flex_col()
            .gap(px(ISLAND_GAP))
            .child(self.sheet_header("Delete permanently?", cx))
            .child(
                island(&self.look)
                    .p(px(PAD))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().text_size(px(14.)).child(say(format!(
                        "{count} photo{}",
                        if count == 1 { "" } else { "s" }
                    ))))
                    .children(names.into_iter().map(|name| {
                        div()
                            .text_size(px(13.))
                            .text_color(self.secondary())
                            .truncate()
                            .child(name)
                    }))
                    .when(extra > 0, |card| {
                        card.child(
                            div()
                                .text_size(px(13.))
                                .text_color(self.secondary())
                                .child(format!("and {extra} more")),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(self.secondary())
                            .child(say("This can't be undone.")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        self.pill("purge-cancel", "Cancel", false, cx, |this, window, cx| {
                            this.close_sheet(window, cx)
                        }),
                    )
                    .child(
                        self.trash_pill("purge-confirm", "Delete", true, cx, |this, cx| {
                            this.purge_selected(cx)
                        }),
                    ),
            )
            .into_any_element()
    }

    fn options_sheet(&self, cx: &mut Context<Self>) -> AnyElement {
        let hidden_count = self.settings.hidden_albums.len();
        let pin_set = self.settings.album_pin.is_some();
        let show_label = if self.show_hidden {
            "Hide hidden albums"
        } else {
            "Show hidden albums"
        };
        let hidden_detail = format!(
            "{hidden_count} hidden album{}. {}",
            if hidden_count == 1 { "" } else { "s" },
            if pin_set {
                "A PIN is set for showing them."
            } else {
                "No PIN is set."
            }
        );
        let edit_card = island(&self.look)
            .p(px(PAD))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(say("Default edit app")),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(self.secondary())
                    .child(say(
                        "Gallery remembers the editor you chose with Always. Reset it to see Open with again next time you tap Edit.",
                    )),
            )
            .child(self.pill(
                "options-reset-editor",
                "Reset default editor",
                false,
                cx,
                |this, _, cx| this.reset_default_editor(cx),
            ));
        let mut hidden_card = island(&self.look)
            .p(px(PAD))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(say("Hidden albums")),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(self.secondary())
                    .child(say(hidden_detail)),
            )
            .child(self.pill(
                "options-show-hidden",
                show_label,
                self.show_hidden,
                cx,
                |this, _, cx| this.toggle_show_hidden(cx),
            ));
        if pin_set {
            hidden_card = hidden_card.child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(self.pill(
                        "options-change-pin",
                        "Change PIN",
                        false,
                        cx,
                        |this, _, cx| this.open_pin(PinPurpose::ChangeCurrent, cx),
                    ))
                    .child(self.pill(
                        "options-remove-pin",
                        "Remove PIN",
                        false,
                        cx,
                        |this, _, cx| this.open_pin(PinPurpose::RemovePin, cx),
                    )),
            );
        } else {
            hidden_card = hidden_card.child(self.pill(
                "options-set-pin",
                "Set album PIN",
                false,
                cx,
                |this, _, cx| this.open_pin(PinPurpose::SetPin, cx),
            ));
        }
        self.sheet_body()
            .flex()
            .flex_col()
            .gap(px(ISLAND_GAP))
            .child(self.sheet_header("Options", cx))
            .child(edit_card)
            .child(hidden_card)
            .child(div().flex().justify_end().child(self.pill(
                "options-done",
                "Done",
                true,
                cx,
                |this, window, cx| this.close_sheet(window, cx),
            )))
            .into_any_element()
    }

    fn delete_albums_sheet(&self, cx: &mut Context<Self>) -> AnyElement {
        let albums = self.selected_albums();
        let album_count = albums.len();
        let photo_count = self
            .photos
            .iter()
            .filter(|photo| albums.iter().any(|name| name == &photo.album))
            .count();
        let names: Vec<String> = albums.iter().take(5).cloned().collect();
        let extra = album_count.saturating_sub(names.len());
        self.sheet_body()
            .flex()
            .flex_col()
            .gap(px(ISLAND_GAP))
            .child(self.sheet_header("Delete album contents?", cx))
            .child(
                island(&self.look)
                    .p(px(PAD))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().text_size(px(14.)).child(say(format!(
                        "{album_count} album{} · {photo_count} photo{}",
                        if album_count == 1 { "" } else { "s" },
                        if photo_count == 1 { "" } else { "s" }
                    ))))
                    .children(names.into_iter().map(|name| {
                        div()
                            .text_size(px(13.))
                            .text_color(self.secondary())
                            .truncate()
                            .child(name)
                    }))
                    .when(extra > 0, |card| {
                        card.child(
                            div()
                                .text_size(px(13.))
                                .text_color(self.secondary())
                                .child(format!("and {extra} more")),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(self.secondary())
                            .child(say(
                                "The folders stay in Pictures. Their photos move to Trash.",
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(self.pill(
                        "albums-delete-cancel",
                        "Cancel",
                        false,
                        cx,
                        |this, window, cx| this.close_sheet(window, cx),
                    ))
                    .child(self.trash_pill(
                        "albums-delete-confirm",
                        "Delete",
                        true,
                        cx,
                        |this, cx| this.delete_selected_albums(cx),
                    )),
            )
            .into_any_element()
    }

    fn move_sheet(&self, cx: &mut Context<Self>) -> AnyElement {
        let selected_count = self.selection.len();
        let current = if !self.showing_albums && !self.viewing_trash {
            self.album.clone()
        } else {
            None
        };
        let destinations: Vec<(String, usize)> = self
            .albums
            .iter()
            .filter(|album| self.show_hidden || !self.settings.hidden_albums.contains(&album.name))
            .filter(|album| current.as_deref() != Some(album.name.as_str()))
            .map(|album| (album.name.clone(), album.count))
            .collect();
        let title = format!(
            "Move {selected_count} photo{} to",
            if selected_count == 1 { "" } else { "s" }
        );
        let mut body = self
            .sheet_body()
            .flex()
            .flex_col()
            .gap(px(ISLAND_GAP))
            .child(self.sheet_header(title, cx));
        if destinations.is_empty() {
            body = body.child(island(&self.look).p(px(PAD)).child(say(
                "No other albums yet. Make another folder with photos in Pictures first.",
            )));
        } else {
            let mut rows = div()
                .id("move-albums")
                .flex()
                .flex_col()
                .gap(px(6.))
                .max_h(px(460.))
                .overflow_y_scroll();
            for (name, count) in destinations {
                let target = name.clone();
                let shown = name.clone();
                rows = rows.child(
                    div()
                        .id(format!("move-to:{name}"))
                        .w_full()
                        .h(px(50.))
                        .flex_none()
                        .px(px(14.))
                        .rounded(px(12.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .bg(control_fill(&self.look))
                        .cursor_pointer()
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .truncate()
                                .child(say(shown)),
                        )
                        .child(div().text_size(px(11.)).text_color(self.secondary()).child(
                            format!("{count} photo{}", if count == 1 { "" } else { "s" }),
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.move_selected_to(target.clone(), cx)
                        })),
                );
            }
            body = body.child(rows);
        }
        body.into_any_element()
    }

    fn pin_sheet(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(prompt) = self.pin_prompt.as_ref() else {
            return div().into_any_element();
        };
        let (title, detail) = match &prompt.purpose {
            PinPurpose::UnlockHidden => {
                ("Enter PIN", "Enter your album PIN to show hidden albums.")
            }
            PinPurpose::SetPin | PinPurpose::ChangeNew => (
                "Set album PIN",
                "Choose a 4-digit PIN for Show hidden albums.",
            ),
            PinPurpose::ConfirmSetPin(_) | PinPurpose::ChangeConfirm(_) => {
                ("Confirm PIN", "Enter the same 4-digit PIN again.")
            }
            PinPurpose::RemovePin => ("Remove album PIN", "Enter your current PIN to remove it."),
            PinPurpose::ChangeCurrent => ("Change album PIN", "Enter your current PIN first."),
        };
        let mut dots = div().flex().items_center().gap(px(12.));
        for ix in 0..4 {
            let dot = div().size(px(14.)).rounded_full();
            dots = dots.child(if ix < prompt.entry.len() {
                dot.bg(self.accent())
            } else {
                dot.bg(control_fill(&self.look))
            });
        }
        let mut card = island(&self.look)
            .p(px(PAD))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .child(dots);
        if let Some(error) = prompt.error {
            card = card.child(
                div()
                    .text_size(px(12.))
                    .text_color(self.error_color())
                    .child(say(error)),
            );
        } else {
            card = card.child(
                div()
                    .text_size(px(12.))
                    .text_color(self.secondary())
                    .text_center()
                    .child(say(detail)),
            );
        }
        let mut pad = div().flex().flex_col().items_center().gap(px(10.));
        for row in [["1", "2", "3"], ["4", "5", "6"], ["7", "8", "9"]] {
            let mut line = div().flex().justify_center().gap(px(18.));
            for label in row {
                let digit = label.chars().next().unwrap_or('0');
                line = line.child(
                    div()
                        .id(format!("pin-key-{label}"))
                        .size(px(62.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(control_fill(&self.look))
                        .cursor_pointer()
                        .text_size(px(22.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(say(label))
                        .on_click(cx.listener(move |this, _, _, cx| this.pin_digit(digit, cx))),
                );
            }
            pad = pad.child(line);
        }
        pad = pad.child(
            div()
                .flex()
                .justify_center()
                .gap(px(18.))
                .child(div().size(px(62.)))
                .child(
                    div()
                        .id("pin-key-0")
                        .size(px(62.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(control_fill(&self.look))
                        .cursor_pointer()
                        .text_size(px(22.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(say("0"))
                        .on_click(cx.listener(|this, _, _, cx| this.pin_digit('0', cx))),
                )
                .child(
                    div()
                        .id("pin-backspace")
                        .size(px(62.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(control_fill(&self.look))
                        .cursor_pointer()
                        .child(icon(Icon::Backspace, px(24.), self.ink()))
                        .on_click(cx.listener(|this, _, _, cx| this.pin_backspace(cx))),
                ),
        );
        self.sheet_body()
            .flex()
            .flex_col()
            .gap(px(ISLAND_GAP))
            .child(self.sheet_header(title, cx))
            .child(card)
            .child(pad)
            .into_any_element()
    }

    fn selection_bar(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let appear = self.select_spring.value().clamp(0.0, 1.0);
        if appear <= 0.005 {
            return None;
        }
        let rise = (1.0 - appear) * motion::BOTTOM_TRAVEL;
        if self.showing_albums {
            let count = self.album_selection.len();
            let visible_names = self.visible_album_names();
            let all = !visible_names.is_empty()
                && visible_names
                    .iter()
                    .all(|name| self.album_selection.contains(name));
            let label: SharedString = if count == 0 {
                "Tap albums to choose".into()
            } else {
                format!(
                    "{count} album{} selected",
                    if count == 1 { "" } else { "s" }
                )
                .into()
            };
            let hide_label = if self.album_selection_all_hidden() {
                "Unhide"
            } else {
                "Hide"
            };
            return Some(
                glass_group(&self.look)
                    .id("selection-bar")
                    .absolute()
                    .left(px(INSET))
                    .right(px(INSET))
                    .bottom(px(GESTURE_INSET + INSET - rise))
                    .h(px(SELECT_BAR))
                    .px(px(8.))
                    .opacity(appear)
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(self.pill(
                        "selection-all",
                        if all { "None" } else { "All" },
                        false,
                        cx,
                        move |this, _, cx| {
                            if all {
                                this.album_selection.clear();
                            } else {
                                for name in &visible_names {
                                    this.album_selection.insert(name.clone());
                                }
                            }
                            this.selecting = true;
                            cx.notify();
                        },
                    ))
                    .child(
                        div().flex_1().min_w_0().child(
                            div()
                                .text_size(px(13.))
                                .text_color(if count > 0 {
                                    self.accent()
                                } else {
                                    self.secondary()
                                })
                                .truncate()
                                .child(say(label)),
                        ),
                    )
                    .child(
                        self.pill("selection-hide", hide_label, false, cx, |this, _, cx| {
                            this.toggle_hidden_selected(cx)
                        }),
                    )
                    .child(self.trash_pill(
                        "selection-album-delete",
                        "Delete",
                        count > 0,
                        cx,
                        |this, cx| this.ask_delete_albums(cx),
                    ))
                    .child(
                        self.pill("selection-done", "Done", true, cx, |this, _, cx| {
                            this.clear_selection();
                            this.press = None;
                            this.suppressed = None;
                            cx.notify();
                        }),
                    ),
            );
        }
        let count = self.selection.len();
        let visible_ids: Vec<String> = self
            .visible
            .iter()
            .filter_map(|&ix| self.active_photos().get(ix).map(Photo::id))
            .collect();
        let all =
            !visible_ids.is_empty() && visible_ids.iter().all(|id| self.selection.contains(id));
        let label: SharedString = if count == 0 {
            "Tap photos to choose".into()
        } else {
            format!("{count} selected").into()
        };
        Some(
            glass_group(&self.look)
                .id("selection-bar")
                .absolute()
                .left(px(INSET))
                .right(px(INSET))
                .bottom(px(GESTURE_INSET + INSET - rise))
                .h(px(SELECT_BAR))
                .px(px(8.))
                .opacity(appear)
                .flex()
                .items_center()
                .gap(px(6.))
                .child(self.pill(
                    "selection-all",
                    if all { "None" } else { "All" },
                    false,
                    cx,
                    move |this, _, cx| {
                        if all {
                            this.selection.clear();
                        } else {
                            for id in &visible_ids {
                                this.selection.insert(id.clone());
                            }
                        }
                        this.selecting = true;
                        cx.notify();
                    },
                ))
                .child(
                    div().flex_1().min_w_0().child(
                        div()
                            .text_size(px(13.))
                            .text_color(if count > 0 {
                                self.accent()
                            } else {
                                self.secondary()
                            })
                            .truncate()
                            .child(say(label)),
                    ),
                )
                .when(self.viewing_trash, |bar| {
                    bar.child(
                        self.pill("selection-restore", "Restore", true, cx, |this, _, cx| {
                            this.restore_selected(cx)
                        }),
                    )
                    .child(self.trash_pill(
                        "selection-purge",
                        "Delete",
                        count > 0,
                        cx,
                        |this, cx| this.ask_purge(cx),
                    ))
                })
                .when(!self.viewing_trash, |bar| {
                    bar.child(
                        self.pill("selection-move", "Move", false, cx, |this, _, cx| {
                            this.open_move_sheet(cx)
                        }),
                    )
                    .child(self.trash_pill(
                        "selection-trash",
                        "Trash",
                        count > 0,
                        cx,
                        |this, cx| this.ask_trash(cx),
                    ))
                })
                .child(
                    self.pill("selection-done", "Done", true, cx, |this, _, cx| {
                        this.clear_selection();
                        this.press = None;
                        this.suppressed = None;
                        cx.notify();
                    }),
                ),
        )
    }

    fn sheet_layer(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if self.pin_prompt.is_some() {
            let body = self.pin_sheet(cx);
            return Some(self.modal(motion::DIM_ALPHA, body, "pin-sheet", cx));
        }
        if self.confirm_delete_albums {
            let body = self.delete_albums_sheet(cx);
            return Some(self.modal(motion::DIM_ALPHA, body, "albums-delete-sheet", cx));
        }
        if self.move_open {
            let body = self.move_sheet(cx);
            return Some(self.modal(motion::DIM_ALPHA, body, "move-sheet", cx));
        }
        if self.options_open {
            let body = self.options_sheet(cx);
            return Some(self.modal(motion::DIM_ALPHA, body, "options-sheet", cx));
        }
        if self.confirm_purge {
            let body = self.purge_sheet(cx);
            return Some(self.modal(motion::DIM_ALPHA, body, "purge-sheet", cx));
        }
        if self.confirm_empty_trash {
            let body = self.empty_trash_sheet(cx);
            return Some(self.modal(motion::DIM_ALPHA, body, "empty-trash-sheet", cx));
        }
        if self.confirm_trash {
            let body = self.trash_sheet(cx);
            return Some(self.modal(motion::DIM_ALPHA, body, "trash-sheet", cx));
        }
        let info = self.info.clone()?;
        let body = self.info_sheet(&info, cx);
        Some(self.modal(motion::DIM_ALPHA, body, "info-sheet", cx))
    }

    fn layer_image(&self, photo: &Photo, full: bool) -> AnyElement {
        let path = if full {
            photo.path.clone()
        } else {
            self.thumbs
                .get(&photo.id())
                .cloned()
                .unwrap_or_else(|| photo.path.clone())
        };
        let fill = control_fill(&self.look);
        let secondary = self.secondary();
        img(path)
            .object_fit(ObjectFit::Contain)
            .size_full()
            .with_loading(move || div().size_full().bg(fill).into_any_element())
            .with_fallback(move || {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(Icon::Photos, px(32.), secondary))
                    .into_any_element()
            })
            .into_any_element()
    }

    fn viewer_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let now = Instant::now();
        let appear = self.viewer_appear(now);
        let viewer = self.viewer.as_ref()?;
        let index = viewer.index;
        let source = viewer.source;
        let slide = viewer.slide.value();
        let zoom = viewer.zoom.value();
        let pan = viewer.pan;
        let controls = viewer.controls_fade.value();

        let count = self.visible.len();
        let photo = self.photo_at(index)?.clone();
        let previous = index
            .checked_sub(1)
            .and_then(|ix| self.photo_at(ix))
            .cloned();
        let next = (index + 1 < count)
            .then(|| self.photo_at(index + 1).cloned())
            .flatten();

        let viewport = window.viewport_size();
        let width = f32::from(viewport.width);
        let height = f32::from(viewport.height);
        let from = source.unwrap_or_else(|| Bounds {
            origin: point(px(width * 0.25), px(height * 0.3)),
            size: size(px(width * 0.5), px(height * 0.4)),
        });
        let left = lerp(f32::from(from.origin.x), 0.0, appear);
        let top = lerp(f32::from(from.origin.y), 0.0, appear);
        let frame_width = lerp(f32::from(from.size.width), width, appear);
        let frame_height = lerp(f32::from(from.size.height), height, appear);
        let radius = lerp(TILE_RADIUS, 0.0, appear);

        let z = zoom.max(1.0);
        let max_x = frame_width * (z - 1.0) / 2.0;
        let max_y = frame_height * (z - 1.0) / 2.0;
        let pan_x = pan.0.clamp(-max_x, max_x);
        let pan_y = pan.1.clamp(-max_y, max_y);
        let zoom_width = frame_width * z;
        let zoom_height = frame_height * z;
        let zoom_left = (frame_width - zoom_width) / 2.0 + pan_x;
        let zoom_top = (frame_height - zoom_height) / 2.0 + pan_y;

        let mut layers = div().absolute().inset_0();
        if let Some(previous) = &previous {
            layers = layers.child(
                div()
                    .absolute()
                    .left(px(slide - frame_width))
                    .top(px(0.))
                    .w(px(frame_width))
                    .h(px(frame_height))
                    .child(self.layer_image(previous, false)),
            );
        }
        layers = layers.child(
            div()
                .absolute()
                .left(px(slide))
                .top(px(0.))
                .w(px(frame_width))
                .h(px(frame_height))
                .child(
                    div()
                        .absolute()
                        .left(px(zoom_left))
                        .top(px(zoom_top))
                        .w(px(zoom_width))
                        .h(px(zoom_height))
                        .child(self.layer_image(&photo, true)),
                ),
        );
        if let Some(next) = &next {
            layers = layers.child(
                div()
                    .absolute()
                    .left(px(slide + frame_width))
                    .top(px(0.))
                    .w(px(frame_width))
                    .h(px(frame_height))
                    .child(self.layer_image(next, false)),
            );
        }

        let entity = cx.entity();
        let frame_entity = entity.clone();
        let frame = div()
            .id("viewer-frame")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(frame_width))
            .h(px(frame_height))
            .rounded(px(radius))
            .overflow_hidden()
            .child(layers)
            .on_click(move |event, _, cx| {
                frame_entity.update(cx, |this, cx| this.viewer_tap(event, cx));
            });

        let gesture = {
            let handle = entity.downgrade();
            canvas(
                |_, _, _| {},
                move |_bounds, _, window, _| {
                    let handle = handle.clone();
                    window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble {
                            return;
                        }
                        if event.phase == TouchPhase::Started {
                            let claimed = handle
                                .update(cx, |this, _| this.viewer_touch_start(event))
                                .unwrap_or(false);
                            if claimed {
                                window.prevent_default();
                            }
                        } else {
                            let _ = handle.update(cx, |this, cx| this.viewer_touch_move(event, cx));
                        }
                    });
                },
            )
            .absolute()
            .inset_0()
        };

        let backdrop = div()
            .absolute()
            .inset_0()
            .bg(denial_look_gpui::color(0x000000, 0.93 * appear));

        let mut layer = div()
            .id("viewer")
            .absolute()
            .inset_0()
            .occlude()
            .child(backdrop)
            .child(gesture)
            .child(frame);

        if controls > 0.001 {
            let chrome = appear * controls;
            layer = layer
                .child(self.viewer_top(&photo, index, count, chrome, cx))
                .child(self.viewer_bottom(&photo, index, count, chrome, cx));
        }

        let entity = cx.entity();
        Some(layer.on_pinch(move |event, _, cx| {
            let delta = event.delta;
            entity.update(cx, |this, cx| this.viewer_pinch(delta, cx));
        }))
    }

    fn viewer_top(
        &self,
        photo: &Photo,
        index: usize,
        count: usize,
        opacity: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let favorite = self.settings.favorites.contains(&photo.id());
        let for_toggle = photo.clone();
        glass_group(&self.look)
            .id("viewer-top")
            .absolute()
            .top(px(self.status_top + INSET))
            .left(px(INSET))
            .right(px(INSET))
            .h(px(GROUP_HEIGHT))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .opacity(opacity)
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(self.icon_button(
                "viewer-back",
                Glyph::Builtin(Icon::Back),
                cx,
                |this, _, cx| this.close_viewer(cx),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(photo.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(self.secondary())
                            .child(format!("{} of {}", index + 1, count)),
                    ),
            )
            .child(self.icon_button_toggled(
                "viewer-favorite",
                if favorite {
                    Glyph::App(AppIcon::HeartFilled)
                } else {
                    Glyph::Builtin(Icon::Heart)
                },
                favorite,
                cx,
                move |this, cx| this.toggle_favorite(&for_toggle, cx),
            ))
    }

    fn viewer_bottom(
        &self,
        photo: &Photo,
        index: usize,
        count: usize,
        opacity: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let for_info = photo.clone();
        let for_edit = photo.clone();
        glass_group(&self.look)
            .id("viewer-bottom")
            .absolute()
            .left(px(INSET))
            .right(px(INSET))
            .bottom(px(GESTURE_INSET + INSET))
            .h(px(GROUP_HEIGHT))
            .px(px(8.))
            .flex()
            .items_center()
            .justify_between()
            .opacity(opacity)
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(self.viewer_button(
                "viewer-previous",
                Glyph::App(AppIcon::ChevronLeft),
                index > 0,
                cx,
                |this, cx| this.step(-1, cx),
            ))
            .child(self.viewer_button(
                "viewer-edit",
                Glyph::App(AppIcon::Edit),
                true,
                cx,
                move |this, cx| this.edit_external(for_edit.clone(), cx),
            ))
            .child(self.viewer_button(
                "viewer-info",
                Glyph::Builtin(Icon::Info),
                true,
                cx,
                move |this, cx| this.open_info(for_info.clone(), cx),
            ))
            .child(self.viewer_button(
                "viewer-next",
                Glyph::Builtin(Icon::Chevron),
                index + 1 < count,
                cx,
                |this, cx| this.step(1, cx),
            ))
    }

    fn viewer_button(
        &self,
        id: impl Into<ElementId>,
        glyph: Glyph,
        enabled: bool,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .size(px(46.))
            .flex_none()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .bg(control_fill(&self.look))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        on(this, cx);
                        cx.notify();
                    }))
            })
            .child(self.glyph(
                glyph,
                px(20.),
                if enabled {
                    self.ink()
                } else {
                    self.secondary()
                },
            ))
    }
}

impl Render for GalleryApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        self.viewport = (f32::from(viewport.width), f32::from(viewport.height));
        let now = Instant::now();
        let shown = self.selection_mode();
        if shown != self.select_shown {
            self.select_shown = shown;
            self.select_spring
                .set_target(if shown { 1.0 } else { 0.0 }, now);
        }
        self.select_spring.advance(now);
        self.advance(now);
        denial_look_gpui::motion::drive(window, self.animating(now));

        let content = self.content(cx);
        let top = self.top_bar(cx);
        let chips = (!self.showing_albums && self.album.is_none()).then(|| self.chips(cx));
        let selection = self.selection_bar(cx);
        let viewer = self.viewer_layer(window, cx);
        let sheet = self.sheet_layer(cx);

        let mut root = div()
            .id("gallery-root")
            .size_full()
            .relative()
            .key_context("Gallery")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::back))
            .bg(backing(&self.look))
            .font(self.font.clone())
            .text_color(solid(self.look.palette.foreground))
            .child(content)
            .child(top);
        root = root.when_some(chips, |root, chips| root.child(chips));
        root = root.when_some(selection, |root, bar| root.child(bar));
        root = root.when_some(viewer, |root, viewer| root.child(viewer));
        root.when_some(sheet, |root, sheet| root.child(sheet))
    }
}

// ---------------------------------------------------------------- helpers

fn window_options(cx: &App, title: SharedString) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(540.), px(1100.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_background: WindowBackgroundAppearance::Transparent,
        titlebar: Some(TitlebarOptions {
            title: Some(title),
            ..Default::default()
        }),
        app_id: Some("io.github.coffeecode3d.Gallery".into()),
        ..Default::default()
    }
}

fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 10.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// A date from days since the epoch, in the proleptic Gregorian calendar.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        if month <= 2 { year + 1 } else { year },
        month as u32,
        day as u32,
    )
}

fn format_time(seconds: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|age| age.as_secs())
        .unwrap_or(seconds);
    let ago = now.saturating_sub(seconds);
    if ago < 60 {
        "just now".to_owned()
    } else if ago < 3600 {
        format!("{} min ago", ago / 60)
    } else if ago < 86_400 {
        format!("{} h ago", ago / 3600)
    } else if ago < 7 * 86_400 {
        format!("{} d ago", ago / 86_400)
    } else {
        let (year, month, day) = civil_from_days((seconds / 86_400) as i64);
        format!("{year}-{month:02}-{day:02}")
    }
}

fn main() {
    let mut initial: Option<String> = None;
    for arg in std::env::args().skip(1) {
        if arg.starts_with('-') {
            // Unknown flags are ignored so a launcher can pass desktop-entry
            // placeholders or debugging switches harmlessly.
        } else if initial.is_none() {
            initial = Some(arg);
        }
    }
    application()
        .with_assets(icons::Assets)
        .run(move |cx: &mut App| {
            denial_look_gpui::zoom_app(denial_look::Surface::Window);
            cx.bind_keys([
                KeyBinding::new("back", Back, None),
                KeyBinding::new("escape", Back, None),
            ]);
            denial_look_gpui::input::bind_keys(cx);
            cx.set_quit_mode(gpui::QuitMode::LastWindowClosed);

            let initial = initial.clone();
            let opened = cx.open_window(window_options(cx, "Gallery".into()), move |window, cx| {
                let initial = initial.clone();
                cx.new(move |cx| GalleryApp::new(window, cx, initial))
            });
            opened.detach();
            cx.activate(true);
        });
}
