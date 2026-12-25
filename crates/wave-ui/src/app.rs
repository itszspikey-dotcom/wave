//! Wave RGB desktop UI — inspired by Argus (GPUI):
//! flat graphite charcoal, hairline dividers, dense full-bleed tables,
//! docked inspector, and real GPU-painted vector line/area charts.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    canvas, div, point, px, rgb, rgba, size, AnyElement, Background, Bounds, Context, CursorStyle,
    FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PathBuilder, Pixels, SharedString, Window, WindowBackgroundAppearance,
    WindowBounds, WindowControlArea, WindowHandle, WindowKind, WindowOptions,
    PathPromptOptions,
};
use wave_core::{
    ComponentPlacement, LayoutConfig, LayoutPresetStore, PlacementShape, Rgb, CANVAS_H, CANVAS_W,
};

use crate::hyperglass::HyperGlassHandle;
use crate::look;
use crate::runtime::{
    ChannelItem, Command, Lit, DeviceInfo, Event, NativeKind, RunningInfo, Runtime, Stats,
    PREVIEW_GRID_H, PREVIEW_GRID_W,
};
use crate::autostart::{is_autostart_enabled, set_autostart};
use crate::previews::{snapshot, tick_since, Previews, Strip, FRAME_STEP};
use crate::state::{AppState, SavedEffect, MODELS};
use crate::usage;
mod studio_page;
use wave_core::arrange::{arrange, guess_zones, items, place, Drag, Item, ItemKind};
use wave_core::{ChannelDescriptor, DeviceDescriptor};
use crate::theme::{
    backing,
    amber, amber_fill, area_chart, border_strong, box_fill, box_hdr, canvas_bg, canvas_empty_bg,
    canvas_veil, chrome_bg, coral, coral_hover, cta_text, cyan, cyan_fill, cyan_hover, divider,
    divider_subtle, dot, glass_backdrop, grid_major, grid_minor, icon_chip, icon_grid, icon_layout,
    icon_pulse, icon_settings, inline_tag, input_bg, is_light, keycap, lavender, lavender_fill,
    accent, accent_wash, set_christmas, snowfall, follow_accent, glow_ribbon, led_ribbon, panel_bg, row_active, row_hover, row_selected, sage, search_icon, side_bg,
    set_light, text_dim, text_hi, text_lo, text_mid, to_gpui_rgb, wave_mark,
};
use crate::tray::{self, Tray, TrayCmd, TrayMenu};
use crate::tray_panel::{panel_height, PanelState, TrayPanel, PANEL_W, REOPEN_GUARD};

const HISTORY_LEN: usize = 60;
pub(crate) const FPS_OPTIONS: &[u32] = &[30, 60, 120];

pub(crate) const SOLID_SWATCHES: &[(&str, Rgb)] = &[
    ("White", Rgb::new(236, 236, 241)),
    ("Coral", Rgb::new(222, 94, 67)),
    ("Amber", Rgb::new(216, 162, 82)),
    ("Sage", Rgb::new(75, 185, 132)),
    ("Cyan", Rgb::new(78, 194, 212)),
    ("Blue", Rgb::new(76, 130, 230)),
    ("Indigo", Rgb::new(141, 150, 232)),
    ("Violet", Rgb::new(168, 118, 224)),
    ("Rose", Rgb::new(222, 108, 152)),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum NavPage {
    Effects,
    Studio,
    Layout,
    Performance,
    Devices,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DragMode {
    Move,
    Resize,
}

#[derive(Clone)]
struct DragState {
    channel_key: String,
    comp_id: String,
    mode: DragMode,
    start_mouse_x: f32,
    start_mouse_y: f32,
    orig_x: f32,
    orig_y: f32,
    orig_w: f32,
    orig_h: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Favorites,
    Native,
}

impl Filter {
    fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Favorites => "Favorites",
            Filter::Native => "Native",
        }
    }
}

/// Progress through Guided setup.
#[derive(Clone, Copy)]
enum Pointer {
    Down,
    Move,
    Up,
}

/// Copies the chosen photo into Wave's folder. The name changes every time so a
/// cached picture is never shown in its place.
fn copy_photo(source: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let ext = source
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .filter(|e| matches!(e.as_str(), "jpg" | "jpeg" | "png"))
        .ok_or("use a JPG or PNG picture")?;
    let folder = std::env::var_os("LOCALAPPDATA")
        .map(|d| std::path::PathBuf::from(d).join("WaveOpen"))
        .ok_or("LOCALAPPDATA is not set")?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let copy = folder.join(format!("case-photo-{stamp}.{ext}"));
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    std::fs::copy(source, &copy).map_err(|e| e.to_string())?;
    Ok(copy)
}

struct Guide {
    items: Vec<Item>,
    /// One answer per item asked so far; `None` was skipped.
    drags: Vec<Option<Drag>>,
    /// The drag in progress, in canvas units.
    drag: Option<Drag>,
}

#[derive(Clone)]
enum EffectRow {
    Native {
        key: &'static str,
        kind: NativeKind,
        title: &'static str,
        description: &'static str,
    },
    Studio {
        key: String,
        name: String,
    },
}

impl EffectRow {
    fn key(&self) -> &str {
        match self {
            EffectRow::Native { key, .. } => key,
            EffectRow::Studio { key, .. } => key,
        }
    }

    fn title(&self) -> &str {
        match self {
            EffectRow::Native { title, .. } => title,
            EffectRow::Studio { name, .. } => name,
        }
    }

    fn publisher(&self) -> &str {
        match self {
            EffectRow::Native { .. } => "Wave",
            EffectRow::Studio { .. } => "You",
        }
    }

    fn description(&self) -> &str {
        match self {
            EffectRow::Native { description, .. } => description,
            EffectRow::Studio { .. } => "Made in Studio",
        }
    }

    fn origin_label(&self) -> &'static str {
        match self {
            EffectRow::Native { .. } => "Native",
            EffectRow::Studio { .. } => "Studio",
        }
    }
}

#[derive(Clone)]
enum ActiveCommand {
    Studio(wave_native::studio::SharedEffect, String),
    Native(NativeKind, Option<Rgb>),
}

/// A field of an added device that is being typed into.
struct Typing {
    port: String,
    id: String,
    /// The name; otherwise the LED count.
    name: bool,
    text: String,
    /// Nothing typed yet: the first character replaces the text.
    fresh: bool,
}

pub struct WaveApp {
    runtime: Runtime,
    page: NavPage,
    filter: Filter,
    perf_target: usize, // 0 = Engine, 1.. = devices[i - 1]
    query: String,
    selected_key: Option<String>,
    show_inspector: bool,
    root_focus: FocusHandle,
    search_focus: FocusHandle,
    running: Option<RunningInfo>,
    active_cmd: Option<ActiveCommand>,
    pending: Option<String>,
    fps_cap: u32,
    stats: Stats,
    fps_hist: VecDeque<f32>,
    sample_hist: VecDeque<f32>,
    preview: Vec<Rgb>,
    preview_leds: Vec<Rgb>,
    preview_grid: Vec<Rgb>,
    devices: Vec<DeviceInfo>,
    layout_store: LayoutPresetStore,
    layout_cfg: LayoutConfig,
    layout_channels: Vec<ChannelItem>,
    picker_channel: Option<(String, String, usize)>,
    picker_query: String,
    picker_focus: FocusHandle,
    type_focus: FocusHandle,
    /// The name or LED count being typed on the Devices page.
    typing: Option<Typing>,
    selected_comp: Option<(String, String)>,
    layout_dirty: bool,
    guide: Option<Guide>,
    /// Where the see-through slider was painted, and whether it is being dragged.
    see_through_bar: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    see_through_drag: bool,
    studio: studio_page::StudioState,
    /// Space available to the layout canvas, measured while drawing.
    canvas_area: Rc<Cell<Bounds<Pixels>>>,
    drag_state: Option<DragState>,
    canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
    state: AppState,
    hyperglass: HyperGlassHandle,
    tray: Option<Tray>,
    last_menu: TrayMenu,
    /// Last effect that was running, kept after Stop so the tray can resume it.
    last_played: Option<SavedEffect>,
    /// The tray flyout while it is open.
    panel: Option<WindowHandle<TrayPanel>>,
    panel_closed_at: Option<Instant>,
    previews: Previews,
    /// The effect row under the mouse, and since when.
    hover: Option<(String, Instant)>,
    hover_task: Option<gpui::Task<()>>,
    /// Keeps the snow moving while the Christmas theme is on.
    snow_task: Option<gpui::Task<()>>,
    snow_since: Instant,
    /// When to take the running effect's preview snapshot.
    snapshot_at: Option<Instant>,
    /// When the highlight colour last moved.
    accent_at: Instant,
    autostart: bool,
    conflicts: Vec<String>,
    paused: bool,
    usage: usage::Usage,
    cpu_hist: VecDeque<f32>,
    memory_hist: VecDeque<f32>,
    usage_task: Option<gpui::Task<()>>,
    error: Option<String>,
    active_swatch: Option<&'static str>,
    _poll_task: Option<gpui::Task<()>>,
}

impl WaveApp {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let state = AppState::load();
        wave_io::manager::set_low_cpu(state.low_cpu);
        let disabled = state.disabled_devices.iter().cloned().collect();
        let opted_in = state.enabled_devices.iter().cloned().collect();
        let (runtime, events) = Runtime::spawn(disabled, opted_in, state.added_descriptors());
        look::reload();
        set_light(look::get(|l| Some(l.is_light())).unwrap_or(state.light_theme));
        set_christmas(state.christmas && look::get(|_| Some(())).is_none());
        let initial_fps = state.fps_cap;
        let initial_inspector = state.show_inspector;
        let initial_gamma = state.gamma_correction;
        let should_resume = state.auto_resume;
        let resume_effect = state.last_effect.clone();
        let autostart = is_autostart_enabled();
        let hyperglass = HyperGlassHandle::spawn(
            look::get(|l| Some(l.material == "glass")).unwrap_or(state.hyperglass),
            is_light(),
        );
        Self::watch_look(cx);
        let (tray, tray_rx) = match Tray::spawn() {
            Some((tray, rx)) => (Some(tray), rx),
            None => (None, std::sync::mpsc::channel::<TrayCmd>().1),
        };
        let root_focus = cx.focus_handle();
        let search_focus = cx.focus_handle();
        let picker_focus = cx.focus_handle();
        let type_focus = cx.focus_handle();

        let poll_events = events;
        let poll = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            let mut batch = Vec::new();
            while let Ok(ev) = poll_events.try_recv() {
                batch.push(ev);
            }
            let mut tray_cmds = Vec::new();
            while let Ok(cmd) = tray_rx.try_recv() {
                tray_cmds.push(cmd);
            }
            if batch.is_empty() && tray_cmds.is_empty() {
                continue;
            }
            let alive = this.update(cx, |app, cx| {
                let mut changed = app.apply_events(batch);
                changed |= app.handle_tray(tray_cmds, cx);
                if !tray::main_window_visible() {
                    app.cancel_guide();
                }
                app.sync_tray();
                // Hidden to the tray: state stays current but nothing is redrawn.
                if changed && (tray::main_window_visible() || app.panel.is_some()) {
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        });

        let mut this = Self {
            runtime,
            page: NavPage::Effects,
            filter: Filter::All,
            perf_target: 0,
            query: String::new(),
            selected_key: Some("native:plasma".to_string()),
            show_inspector: initial_inspector,
            root_focus,
            search_focus,
            running: None,
            active_cmd: None,
            pending: None,
            fps_cap: initial_fps,
            stats: Stats::default(),
            fps_hist: VecDeque::with_capacity(HISTORY_LEN),
            sample_hist: VecDeque::with_capacity(HISTORY_LEN),
            preview: Vec::new(),
            preview_leds: Vec::new(),
            preview_grid: Vec::new(),
            devices: Vec::new(),
            layout_store: LayoutPresetStore::default(),
            layout_cfg: LayoutConfig::default(),
            layout_channels: Vec::new(),
            picker_channel: None,
            picker_query: String::new(),
            picker_focus,
            type_focus,
            typing: None,
            selected_comp: None,
            layout_dirty: false,
            guide: None,
            see_through_bar: Default::default(),
            see_through_drag: false,
            studio: studio_page::StudioState::load(match &resume_effect {
                Some(SavedEffect::Studio { name }) => Some(name),
                _ => None,
            }),
            canvas_area: Rc::new(Cell::new(Bounds::default())),
            drag_state: None,
            canvas_bounds: Rc::new(Cell::new(Bounds::default())),
            state,
            hyperglass,
            tray,
            last_menu: TrayMenu::default(),
            last_played: resume_effect.clone(),
            panel: None,
            panel_closed_at: None,
            previews: Previews::load(Self::native_rows().iter().filter_map(|row| match row {
                // These two depend on the screen or on a picked colour.
                EffectRow::Native { key, kind, .. }
                    if !matches!(kind, NativeKind::Solid | NativeKind::Ambience) =>
                {
                    Some((*key, *kind))
                }
                _ => None,
            })),
            snapshot_at: None,
            accent_at: Instant::now(),
            hover: None,
            hover_task: None,
            snow_task: None,
            snow_since: Instant::now(),
            autostart,
            conflicts: Vec::new(),
            paused: false,
            usage: Default::default(),
            cpu_hist: VecDeque::with_capacity(HISTORY_LEN),
            memory_hist: VecDeque::with_capacity(HISTORY_LEN),
            usage_task: None,
            error: None,
            active_swatch: None,
            _poll_task: Some(poll),
        };

        for effect in this.studio.saved.clone() {
            let key = Self::studio_key(&effect.name);
            let shared = std::sync::Arc::new(std::sync::Mutex::new(effect));
            this.previews
                .generate(&key, Box::new(wave_native::studio::Studio(shared)));
        }


        if initial_gamma {
            this.runtime.send(Command::SetGamma(true));
        }

        if should_resume {
            if let Some(saved) = resume_effect {
                this.start_saved(saved, cx);
            }
        }
        this
    }

    fn tray_menu(&self) -> TrayMenu {
        TrayMenu {
            running: self.panel_running(),
        }
    }

    fn panel_running(&self) -> Option<String> {
        self.running
            .as_ref()
            .map(|r| r.title.clone())
            .or_else(|| self.pending.clone())
    }

    fn resume_title(&self) -> Option<String> {
        match &self.last_played {
            Some(SavedEffect::Native { key, .. }) => {
                native_kind_for_key(key).map(|k| k.title().to_string())
            }
            Some(SavedEffect::Studio { name }) => self.studio_effect(name).map(|e| e.name),
            None => None,
        }
    }

    /// Favorites that still exist in the catalog, as `(key, title)`.
    fn favorite_entries(&self) -> Vec<(String, String)> {
        self.state
            .favorites
            .iter()
            .filter_map(|key| match key.strip_prefix("native:") {
                None if key.starts_with("studio:") => self
                    .studio_effect(&key["studio:".len()..])
                    .map(|e| (key.clone(), e.name)),
                Some(native) => {
                    native_kind_for_key(native).map(|k| (key.clone(), k.title().to_string()))
                }
                None => None,
            })
            .collect()
    }

    /// The preview strip for a built-in effect, at animation frame `tick`.
    pub(crate) fn native_preview(&self, kind: NativeKind, tick: usize) -> Option<Strip> {
        let rows = Self::native_rows();
        let row = rows
            .iter()
            .find(|r| matches!(r, EffectRow::Native { kind: k, .. } if *k == kind))?;
        self.previews.get(row.key(), tick).copied()
    }

    pub(crate) fn is_playing(&self) -> bool {
        self.running.is_some()
    }

    pub(crate) fn panel_state(&self) -> PanelState {
        PanelState {
            running: self.panel_running(),
            resume: self.resume_title(),
            favorites: self.favorite_entries(),
            fps: self.fps_cap,
            swatch: self.active_swatch,
        }
    }

    pub(crate) fn forget_panel(&mut self) {
        self.panel = None;
        self.panel_closed_at = Some(Instant::now());
    }

    fn sync_tray(&mut self) {
        let menu = self.tray_menu();
        if menu != self.last_menu {
            if let Some(tray) = &self.tray {
                tray.set_menu(menu.clone());
            }
            self.last_menu = menu;
        }
    }

    fn handle_tray(&mut self, cmds: Vec<TrayCmd>, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        for cmd in cmds {
            match cmd {
                TrayCmd::Open => {
                    self.open_main(cx);
                    changed = true;
                }
                TrayCmd::Panel => self.toggle_panel(cx),
            }
        }
        changed
    }

    pub(crate) fn open_main(&mut self, cx: &mut Context<Self>) {
        self.close_panel(cx);
        tray::show_main_window();
        self.hyperglass.shown();
        cx.activate(true);
        cx.notify();
    }

    /// Starts or stops playback from the tray: stops if something runs, otherwise resumes the last effect.
    pub(crate) fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() || self.pending.is_some() {
            self.stop(cx);
        } else if let Some(saved) = self.last_played.clone() {
            self.start_saved(saved, cx);
        }
    }

    pub(crate) fn start_favorite(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(name) = key.strip_prefix("studio:") {
            self.start_studio_saved(name, cx);
            return;
        }
        match key.strip_prefix("native:") {
            Some(native) => {
                if let Some(kind) = native_kind_for_key(native) {
                    self.start_native(kind, None, None, cx);
                }
            }
            None => {}
        }
    }

    fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        if self.panel.is_some() {
            self.close_panel(cx);
        } else if !self
            .panel_closed_at
            .is_some_and(|t| t.elapsed() < REOPEN_GUARD)
        {
            self.open_panel(cx);
        }
    }

    fn open_panel(&mut self, cx: &mut Context<Self>) {
        // The monitor whose tray was clicked, else the main one.
        let clicked = tray::cursor_monitor()
            .and_then(|id| cx.displays().into_iter().find(|d| u64::from(d.id()) == id));
        let Some(display) = clicked.or_else(|| cx.primary_display()) else {
            return;
        };
        let work = display.visible_bounds();
        let height = panel_height(self.favorite_entries().len());
        let origin = point(
            work.right() - px(PANEL_W + 8.),
            work.bottom() - px(height + 8.),
        );
        let bounds = Bounds::new(origin, size(px(PANEL_W), px(height)));
        let app = cx.entity();
        let glass = self.state.hyperglass;
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                display_id: Some(display.id()),
                titlebar: None,
                kind: WindowKind::PopUp,
                focus: true,
                is_movable: false,
                window_background: if glass {
                    WindowBackgroundAppearance::Transparent
                } else {
                    WindowBackgroundAppearance::Opaque
                },
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| TrayPanel::new(app, glass, window, cx)),
        );
        cx.spawn(async move |this, cx| match opening.await {
            Ok(handle) => {
                let _ = this.update(cx, |app, cx| {
                    app.panel = Some(handle);
                    cx.activate(true);
                });
            }
            Err(err) => eprintln!("[tray] could not open panel: {err:#}"),
        })
        .detach();
    }

    fn close_panel(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.panel.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        self.panel_closed_at = Some(Instant::now());
    }

    fn start_saved(&mut self, saved: SavedEffect, cx: &mut Context<Self>) {
        match saved {
            SavedEffect::Native { key, color } => {
                if let Some(kind) = native_kind_for_key(&key) {
                    self.start_native(kind, SavedEffect::color_rgb(color), None, cx);
                }
            }
            SavedEffect::Studio { name } => self.start_studio_saved(&name, cx),
        }
    }

    fn apply_events(&mut self, events: Vec<Event>) -> bool {
        let mut changed = false;
        for ev in events {
            match ev {
                Event::Devices(list) => {
                    self.devices = list;
                    changed = true;
                }
                Event::LayoutLoaded { store, channels } => {
                    self.layout_cfg = store.active_config();
                    self.layout_store = store;
                    self.layout_channels = channels;
                    if self.selected_comp.is_none() {
                        self.selected_comp = self.first_comp();
                    }
                    self.layout_dirty = false;
                    self.guide = None;
                    changed = true;
                }
                Event::Running(info) => {
                    self.running = info;
                    // Give an effect a few seconds to get going.
                    self.snapshot_at = self
                        .running
                        .as_ref()
                        .filter(|r| !r.key.starts_with("native:") && !r.key.starts_with("studio:"))
                        .map(|_| Instant::now() + Duration::from_secs(3));
                    self.pending = None;
                    if self.running.is_none() {
                        self.active_cmd = None;
                        self.active_swatch = None;
                        self.stats = Stats {
                            leds: self.total_leds(),
                            ..Default::default()
                        };
                        self.fps_hist.clear();
                        self.sample_hist.clear();
                    }
                    changed = true;
                }
                Event::Stats(s) => {
                    self.stats = s.clone();
                    if self.running.is_some() {
                        push_bounded(&mut self.fps_hist, s.fps, HISTORY_LEN);
                        push_bounded(&mut self.sample_hist, s.sample_ms, HISTORY_LEN);
                    }
                    changed = true;
                }
                Event::Preview(frame) => {
                    if let Some(pf) = frame {
                        self.preview = pf.strip;
                        self.preview_leds = pf.leds;
                        self.preview_grid = pf.grid;
                        if self.accent_at.elapsed() >= Duration::from_millis(500) {
                            self.accent_at = Instant::now();
                            follow_accent(Some(&self.preview));
                        }
                        if self.snapshot_at.is_some_and(|at| Instant::now() >= at) {
                            if let (Some(run), Some(strip)) =
                                (&self.running, snapshot(&self.preview_grid, PREVIEW_GRID_W))
                            {
                                if self.previews.record(&run.key, strip) {
                                    self.snapshot_at = None;
                                }
                            }
                        }
                    } else {
                        self.preview.clear();
                        self.preview_leds.clear();
                        self.preview_grid.clear();
                        follow_accent(None);
                    }
                    changed = true;
                }
                Event::Paused(on) => {
                    self.paused = on;
                    changed = true;
                }
                Event::Conflicts(list) => {
                    self.conflicts = list;
                    changed = true;
                }
                Event::PortsResized(channels) => {
                    for d in &mut self.devices {
                        let leds: usize = channels
                            .iter()
                            .filter(|c| c.device_key == d.key)
                            .map(|c| c.leds)
                            .sum();
                        if leds > 0 {
                            d.leds = leds;
                        }
                    }
                    self.layout_channels = channels;
                    changed = true;
                }
                Event::Adopted(keys) => {
                    self.state.added.retain(|d| !keys.contains(&d.key()));
                    self.state.save();
                    changed = true;
                }
                Event::Error(e) => {
                    self.error = Some(e);
                    self.pending = None;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Animation frame for a row: 0 (the still strip) unless hovered.
    fn hover_tick(&self, key: &str) -> usize {
        match &self.hover {
            Some((k, since)) if k == key => {
                tick_since(*since)
            }
            _ => 0,
        }
    }

    /// Redraws on a timer only while the mouse rests on a row with a preview.
    fn set_hover(&mut self, key: &str, over: bool, cx: &mut Context<Self>) {
        if !over {
            // The next row may already have reported in; leave that one alone.
            if self.hover.as_ref().is_some_and(|(k, _)| k == key) {
                self.hover = None;
                self.hover_task = None;
                cx.notify();
            }
            return;
        }
        if self.previews.get(key, 0).is_none() {
            return;
        }
        self.hover = Some((key.to_string(), Instant::now()));
        self.hover_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(FRAME_STEP).await;
            let watching = this.update(cx, |app, cx| {
                // Leaving the page or hiding the window sends no "left" event.
                let shown = app.page == NavPage::Effects && tray::main_window_visible();
                if shown {
                    // A running effect already redraws at this rate.
                    if app.running.is_none() {
                        cx.notify();
                    }
                } else {
                    app.hover = None;
                }
                shown
            });
            if !matches!(watching, Ok(true)) {
                break;
            }
        }));
    }

    /// Samples once a second for as long as the Performance page is on screen.
    fn watch_usage(&mut self, cx: &mut Context<Self>) {
        if self.page != NavPage::Performance || self.usage_task.is_some() {
            return;
        }
        self.usage = Default::default();
        self.cpu_hist.clear();
        self.memory_hist.clear();
        let mut sampler = usage::Sampler::new();
        self.usage_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let watching = this.update(cx, |app, cx| {
                if app.page != NavPage::Performance || !tray::main_window_visible() {
                    app.usage_task = None;
                    return false;
                }
                app.usage = sampler.sample();
                push_bounded(&mut app.cpu_hist, app.usage.cpu_percent, HISTORY_LEN);
                push_bounded(&mut app.memory_hist, app.usage.memory_mb, HISTORY_LEN);
                cx.notify();
                true
            });
            if !matches!(watching, Ok(true)) {
                break;
            }
        }));
    }

    /// Takes over RustyFiles' look again whenever it changes.
    fn watch_look(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_secs(2))
                .await;
            let alive = this.update(cx, |app, cx| {
                if look::reload() {
                    let light = look::get(|l| Some(l.is_light())).unwrap_or(false);
                    let glass = look::get(|l| Some(l.material == "glass")).unwrap_or(false);
                    set_light(light);
                    set_christmas(false);
                    app.hyperglass.set_light(light);
                    app.hyperglass.set_enabled(glass);
                    app.hyperglass.refresh();
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        })
        .detach();
    }

    /// Redraws for the snow, only while it can be seen.
    fn animate_snow(&mut self, cx: &mut Context<Self>) {
        if !self.state.christmas || self.snow_task.is_some() {
            return;
        }
        self.snow_task = Some(cx.spawn(async move |this, cx| loop {
            let slow = this
                .update(cx, |app, _| app.state.low_cpu)
                .unwrap_or_default();
            cx.background_executor()
                .timer(Duration::from_millis(if slow { 200 } else { 66 }))
                .await;
            let going = this.update(cx, |app, cx| {
                if !app.state.christmas {
                    app.snow_task = None;
                    return false;
                }
                if tray::main_window_visible() {
                    cx.notify();
                }
                true
            });
            if !matches!(going, Ok(true)) {
                break;
            }
        }));
    }

    fn total_leds(&self) -> usize {
        if self.stats.leds > 0 {
            self.stats.leds
        } else {
            self.devices.iter().map(|d| d.leds).sum()
        }
    }

    fn native_rows() -> [EffectRow; 13] {
        [
            EffectRow::Native {
                key: "native:solid",
                kind: NativeKind::Solid,
                title: "Solid Color",
                description: "Uniform fill across all channels",
            },
            EffectRow::Native {
                key: "native:flow",
                kind: NativeKind::Flow,
                title: "Flow",
                description: "Continuous hue wave (native Rust)",
            },
            EffectRow::Native {
                key: "native:plasma",
                kind: NativeKind::Plasma,
                title: "Plasma",
                description: "Four-wave interference (native Rust)",
            },
            EffectRow::Native {
                key: "native:rainbow",
                kind: NativeKind::Rainbow,
                title: "Rainbow",
                description: "Diagonal spectrum sweep (native Rust)",
            },
            EffectRow::Native {
                key: "native:fire",
                kind: NativeKind::Fire,
                title: "Fire",
                description: "Procedural flickering flame (native Rust)",
            },
            EffectRow::Native {
                key: "native:breathing",
                kind: NativeKind::Breathing,
                title: "Breathing",
                description: "Smooth hue-shifting pulse (native Rust)",
            },
            EffectRow::Native {
                key: "native:cyberwave",
                kind: NativeKind::Cyberwave,
                title: "Cyberwave",
                description: "Magenta/cyan synthwave scan (native Rust)",
            },
            EffectRow::Native {
                key: "native:starlight",
                kind: NativeKind::Starlight,
                title: "Starlight",
                description: "Twinkling stars on deep blue (native Rust)",
            },
            EffectRow::Native {
                key: "native:aurora",
                kind: NativeKind::Aurora,
                title: "Aurora",
                description: "Layered northern-lights curtains (native Rust)",
            },
            EffectRow::Native {
                key: "native:meteor",
                kind: NativeKind::Meteor,
                title: "Meteor",
                description: "Decaying glowing comet trail (native Rust)",
            },
            EffectRow::Native {
                key: "native:scanner",
                kind: NativeKind::Scanner,
                title: "Scanner",
                description: "Ping-pong bar with soft falloff (native Rust)",
            },
            EffectRow::Native {
                key: "native:gradient",
                kind: NativeKind::Gradient,
                title: "Gradient",
                description: "Rotating cyan/violet/rose gradient (native Rust)",
            },
            EffectRow::Native {
                key: "native:ambience",
                kind: NativeKind::Ambience,
                title: "Screen Ambience",
                description: "Live 30 Hz monitor sync (28×20 bilinear, EMA)",
            },
        ]
    }

    fn filtered_rows(&self) -> Vec<EffectRow> {
        let q = self.query.trim().to_ascii_lowercase();
        let matches = |title: &str, publisher: &str, key: &str| {
            q.is_empty()
                || title.to_ascii_lowercase().contains(&q)
                || publisher.to_ascii_lowercase().contains(&q)
                || key.to_ascii_lowercase().contains(&q)
        };

        let mut rows = Vec::new();
        if matches!(
            self.filter,
            Filter::All | Filter::Native | Filter::Favorites
        ) {
            for r in Self::native_rows() {
                if self.filter == Filter::Favorites && !self.state.is_favorite(r.key()) {
                    continue;
                }
                if matches(r.title(), r.publisher(), r.key()) {
                    rows.push(r);
                }
            }
        }
        if matches!(
            self.filter,
            Filter::All | Filter::Native | Filter::Favorites
        ) {
            for effect in &self.studio.saved {
                let key = Self::studio_key(&effect.name);
                if self.filter == Filter::Favorites && !self.state.is_favorite(&key) {
                    continue;
                }
                if matches(&effect.name, "You", &key) {
                    let name = effect.name.clone();
                    rows.push(EffectRow::Studio { key, name });
                }
            }
        }
        rows
    }

    fn run_row(&mut self, row: &EffectRow, cx: &mut Context<Self>) {
        self.selected_key = Some(row.key().to_string());
        match row {
            EffectRow::Native { kind, .. } => self.start_native(*kind, None, None, cx),
            EffectRow::Studio { name, .. } => self.start_studio_saved(name, cx),
        }
    }



    fn handle_picker_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &e.keystroke;
        if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform {
            return;
        }
        match ks.key.as_str() {
            "escape" => {
                self.picker_channel = None;
                self.picker_query.clear();
                cx.notify();
                cx.stop_propagation();
            }
            "backspace" => {
                if self.picker_query.pop().is_some() {
                    cx.notify();
                    cx.stop_propagation();
                }
            }
            "space" => {
                self.picker_query.push(' ');
                cx.notify();
                cx.stop_propagation();
            }
            _ => {
                if let Some(ch) = ks.key_char.as_deref() {
                    if ch.chars().count() == 1 && !ch.chars().next().unwrap().is_control() {
                        self.picker_query.push_str(ch);
                        cx.notify();
                        cx.stop_propagation();
                    }
                }
            }
        }
    }


    pub(crate) fn start_native(
        &mut self,
        kind: NativeKind,
        color: Option<Rgb>,
        swatch_name: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        self.error = None;
        self.active_swatch = swatch_name;
        self.pending = Some(kind.title().to_string());
        self.active_cmd = Some(ActiveCommand::Native(kind, color));
        self.fps_hist.clear();
        self.sample_hist.clear();
        self.state.last_effect = Some(SavedEffect::Native {
            key: kind.key().to_string(),
            color: color.map(|c| c.to_array()),
        });
        self.state.save();
        self.runtime.send(Command::RunNative {
            kind,
            color,
            fps: self.fps_cap,
        });
        cx.notify();
    }

    pub(crate) fn set_fps_cap(&mut self, fps: u32, cx: &mut Context<Self>) {
        if self.fps_cap == fps {
            return;
        }
        self.fps_cap = fps;
        self.state.fps_cap = fps;
        self.state.save();
        if let Some(cmd) = self.active_cmd.clone() {
            match cmd {
                ActiveCommand::Native(kind, color) => {
                    self.start_native(kind, color, self.active_swatch, cx);
                }
                ActiveCommand::Studio(effect, name) => {
                    self.run_studio(effect, name, cx);
                }
            }
        } else {
            cx.notify();
        }
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.pending = None;
        self.active_cmd = None;
        self.active_swatch = None;
        self.preview.clear();
        self.preview_leds.clear();
        self.preview_grid.clear();
        if let Some(played) = self.state.last_effect.take() {
            self.last_played = Some(played);
        }
        self.state.save();
        self.runtime.send(Command::Stop);
        cx.notify();
    }

    fn first_comp(&self) -> Option<(String, String)> {
        for ch in &self.layout_channels {
            if let Some(first) = self
                .layout_cfg
                .components
                .get(&ch.config_key)
                .and_then(|v| v.first())
            {
                return Some((ch.config_key.clone(), first.id.clone()));
            }
        }
        None
    }

    fn selected_comp_mut(&mut self) -> Option<&mut ComponentPlacement> {
        let (ck, cid) = self.selected_comp.as_ref()?;
        self.layout_cfg
            .components
            .get_mut(ck)?
            .iter_mut()
            .find(|c| c.id == *cid)
    }

    fn save_active_preset(&mut self, cx: &mut Context<Self>) {
        let active = self.layout_store.active.clone();
        self.layout_store
            .presets
            .insert(active, self.layout_cfg.clone());
        self.layout_dirty = false;
        self.runtime
            .send(Command::UpdateLayoutStore(self.layout_store.clone()));
        cx.notify();
    }

    /// The connected devices, rebuilt from the channel list.
    fn descriptors(&self) -> Vec<DeviceDescriptor> {
        let mut out: Vec<DeviceDescriptor> = Vec::new();
        for c in &self.layout_channels {
            if out.last().is_none_or(|d| d.key != c.device_key) {
                out.push(DeviceDescriptor {
                    key: c.device_key.clone(),
                    name: c.device_name.clone(),
                    kind: c.device_kind.clone(),
                    channels: Vec::new(),
                });
            }
            if let Some(device) = out.last_mut() {
                device.channels.push(ChannelDescriptor {
                    name: c.channel_name.clone(),
                    leds: c.leds,
                    max_leds: 0,
                });
            }
        }
        out
    }

    /// Saves an arranged layout as a new preset and switches to it, leaving the
    /// existing ones as they were.
    fn save_arranged(&mut self, base: &str, config: LayoutConfig, cx: &mut Context<Self>) {
        if self.layout_dirty {
            self.save_active_preset(cx);
        }
        let mut name = base.to_string();
        let mut n = 2;
        while self.layout_store.presets.contains_key(&name) {
            name = format!("{base} {n}");
            n += 1;
        }
        self.layout_store.presets.insert(name.clone(), config);
        self.switch_preset(name, cx);
    }

    fn auto_arrange(&mut self, cx: &mut Context<Self>) {
        let devices = self.descriptors();
        let zones = guess_zones(&items(&self.layout_cfg, &devices));
        let config = arrange(&self.layout_cfg, &devices, &zones);
        self.save_arranged("Auto", config, cx);
    }

    /// Lights the item being asked about.
    fn light_guide_item(&self) {
        let Some(guide) = &self.guide else {
            return;
        };
        let Some(item) = guide.items.get(guide.drags.len()) else {
            return;
        };
        // Which end comes first only matters for something drawn as a line.
        let green = match item.kind {
            ItemKind::Ring => 0,
            _ if item.slots.len() < 2 => 0,
            ItemKind::Gpu => 1,
            _ => (item.slots.len() / 4).max(1),
        };
        self.runtime.send(Command::Highlight(Some(Lit {
            leds: item.slots.clone(),
            green,
        })));
    }

    fn start_guide(&mut self, cx: &mut Context<Self>) {
        let items = items(&self.layout_cfg, &self.descriptors());
        if !items.is_empty() {
            self.guide = Some(Guide {
                items,
                drags: Vec::new(),
                drag: None,
            });
            self.light_guide_item();
            cx.notify();
        }
    }

    /// Records where the lit item was drawn (or a skip) and lights the next.
    fn answer_guide(&mut self, drag: Option<Drag>, cx: &mut Context<Self>) {
        let Some(guide) = self.guide.as_mut() else {
            return;
        };
        guide.drags.push(drag);
        guide.drag = None;
        cx.notify();
        if guide.drags.len() < guide.items.len() {
            self.light_guide_item();
            return;
        }
        let drags = std::mem::take(&mut guide.drags);
        self.cancel_guide();
        let config = place(&self.layout_cfg, &self.descriptors(), &drags);
        self.save_arranged("Guided", config, cx);
    }

    fn guide_back(&mut self, cx: &mut Context<Self>) {
        if let Some(guide) = self.guide.as_mut() {
            guide.drags.pop();
            self.light_guide_item();
            cx.notify();
        }
    }

    /// Starts, updates or finishes the drag that places the lit item.
    fn guide_pointer(&mut self, at: (f32, f32), phase: Pointer, cx: &mut Context<Self>) {
        let Some(guide) = self.guide.as_mut() else {
            return;
        };
        match phase {
            Pointer::Down => guide.drag = Some((at, at)),
            Pointer::Move => match guide.drag.as_mut() {
                Some(drag) => drag.1 = at,
                None => return,
            },
            Pointer::Up => {
                let Some((from, _)) = guide.drag.take() else {
                    return;
                };
                // A plain click is not a drag.
                if (at.0 - from.0).hypot(at.1 - from.1) >= 5.0 {
                    self.answer_guide(Some((from, at)), cx);
                    return;
                }
            }
        }
        cx.notify();
    }

    fn choose_photo(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                match paths.first().map(|p| copy_photo(p)) {
                    Some(Ok(copy)) => app.set_photo(Some(copy)),
                    Some(Err(e)) => app.error = Some(format!("photo: {e}")),
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_photo(&mut self, photo: Option<std::path::PathBuf>) {
        if let Some(old) = std::mem::replace(&mut self.state.case_photo, photo) {
            // Only ever Wave's own copy, never the user's original.
            let _ = std::fs::remove_file(old);
        }
        self.state.save();
    }

    fn cancel_guide(&mut self) {
        if self.guide.take().is_some() {
            self.runtime.send(Command::Highlight(None));
        }
    }

    /// Bottom of the layout sidebar: arranging and saving, or the guide.
    fn layout_actions(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        fn button(id: &'static str, label: &'static str) -> gpui::Stateful<gpui::Div> {
            div()
                .id(id)
                .flex_1()
                .h(px(28.))
                .rounded(px(4.))
                .bg(input_bg())
                .border_1()
                .border_color(divider())
                .flex()
                .items_center()
                .justify_center()
                .cursor(CursorStyle::PointingHand)
                .hover(|s| s.bg(row_hover()))
                .text_size(px(12.5))
                .text_color(text_hi())
                .child(label)
        }
        let panel = div()
            .p(px(10.))
            .border_t_1()
            .border_color(divider())
            .flex()
            .flex_col()
            .gap(px(6.));

        if let Some(guide) = &self.guide {
            let at = guide.drags.len();
            let Some(item) = guide.items.get(at) else {
                return panel;
            };
            let progress = format!("Lit now ({} of {})", at + 1, guide.items.len());
            let how = if item.kind == ItemKind::Ring {
                "On the canvas, drag from its centre out to its edge."
            } else if item.slots.len() < 2 {
                "On the canvas, drag across where it is."
            } else {
                "On the canvas, drag from the green end to the other end."
            };
            return panel
                .child(div().text_size(px(11.5)).text_color(text_lo()).child(progress))
                .child(div().text_size(px(12.)).text_color(text_hi()).child(item.name.clone()))
                .child(div().text_size(px(11.5)).text_color(text_mid()).child(how))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(4.))
                        .mt(px(4.))
                        .child(button("gz-back", "Back").on_click(cx.listener(
                            |this, _: &gpui::ClickEvent, _w, cx| this.guide_back(cx),
                        )))
                        .child(button("gz-skip", "Skip").on_click(cx.listener(
                            |this, _: &gpui::ClickEvent, _w, cx| this.answer_guide(None, cx),
                        )))
                        .child(button("gz-cancel", "Cancel").on_click(cx.listener(
                            |this, _: &gpui::ClickEvent, _w, cx| {
                                this.cancel_guide();
                                cx.notify();
                            },
                        ))),
                );
        }

        panel
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(4.))
                    .child(button("layout-auto", "Auto arrange").on_click(cx.listener(
                        |this, _: &gpui::ClickEvent, _w, cx| this.auto_arrange(cx),
                    )))
                    .child(button("layout-guide", "Guided setup").on_click(cx.listener(
                        |this, _: &gpui::ClickEvent, _w, cx| this.start_guide(cx),
                    ))),
            )
            .child({
                let has_photo = self.state.case_photo.is_some();
                div()
                    .flex()
                    .flex_row()
                    .gap(px(4.))
                    .child(
                        button(
                            "layout-photo",
                            if has_photo { "Change photo" } else { "Add PC photo" },
                        )
                        .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                            this.choose_photo(cx)
                        })),
                    )
                    .when(has_photo, |row| {
                        row.child(button("layout-photo-off", "Remove photo").on_click(
                            cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                                this.set_photo(None);
                                cx.notify();
                            }),
                        ))
                    })
            })
            .child(
                div()
                    .id("layout-save-btn")
                    .w_full()
                    .h(px(30.))
                    .rounded(px(4.))
                    .bg(cyan())
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.bg(cyan_hover()))
                    .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                        this.save_active_preset(cx);
                    }))
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(cta_text())
                    .child(if self.layout_dirty {
                        "Save & apply"
                    } else {
                        "Saved"
                    }),
            )
    }

    fn switch_preset(&mut self, name: String, cx: &mut Context<Self>) {
        self.cancel_guide();
        if let Some(cfg) = self.layout_store.presets.get(&name).cloned() {
            self.layout_store.active = name;
            self.layout_cfg = cfg;
            self.selected_comp = self.first_comp();
            self.layout_dirty = false;
            self.runtime
                .send(Command::UpdateLayoutStore(self.layout_store.clone()));
            cx.notify();
        }
    }

    fn handle_global_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.studio_key_down(e, cx) {
            cx.stop_propagation();
            return;
        }
        let ks = &e.keystroke;
        if (ks.modifiers.control
            && (ks.key.eq_ignore_ascii_case("f") || ks.key.eq_ignore_ascii_case("k")))
            || (!ks.modifiers.control
                && !ks.modifiers.alt
                && ks.key == "/"
                && !self.search_focus.is_focused(window))
        {
            self.page = NavPage::Effects;
            window.focus(&self.search_focus, cx);
            cx.notify();
            cx.stop_propagation();
            return;
        }

        if ks.key == "escape" && !self.query.is_empty() {
            self.query.clear();
            cx.notify();
            cx.stop_propagation();
            return;
        }

        if self.page == NavPage::Effects && !ks.modifiers.control && !ks.modifiers.alt {
            match ks.key.as_str() {
                "down" => {
                    let rows = self.filtered_rows();
                    if !rows.is_empty() {
                        let next = match self
                            .selected_key
                            .as_deref()
                            .and_then(|k| rows.iter().position(|r| r.key() == k))
                        {
                            Some(i) => (i + 1).min(rows.len() - 1),
                            None => 0,
                        };
                        self.selected_key = Some(rows[next].key().to_string());
                        cx.notify();
                        cx.stop_propagation();
                    }
                }
                "up" => {
                    let rows = self.filtered_rows();
                    if !rows.is_empty() {
                        let prev = match self
                            .selected_key
                            .as_deref()
                            .and_then(|k| rows.iter().position(|r| r.key() == k))
                        {
                            Some(i) => i.saturating_sub(1),
                            None => 0,
                        };
                        self.selected_key = Some(rows[prev].key().to_string());
                        cx.notify();
                        cx.stop_propagation();
                    }
                }
                "enter" => {
                    if let Some(key) = self.selected_key.clone() {
                        if let Some(row) = self.filtered_rows().into_iter().find(|r| r.key() == key)
                        {
                            self.run_row(&row, cx);
                            cx.stop_propagation();
                        }
                    }
                }
                _ => {}
            }
        } else if self.page == NavPage::Layout && !ks.modifiers.control && !ks.modifiers.alt {
            let step = if ks.modifiers.shift { 8.0 } else { 1.0 };
            let (dx, dy) = match ks.key.as_str() {
                "left" => (-step, 0.0),
                "right" => (step, 0.0),
                "up" => (0.0, -step),
                "down" => (0.0, step),
                _ => return,
            };
            if let Some(c) = self.selected_comp_mut() {
                c.x += dx;
                c.y += dy;
                c.clamp_to_canvas();
                self.layout_dirty = true;
                cx.notify();
                cx.stop_propagation();
            }
        }
    }

    fn handle_search_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &e.keystroke;
        if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform {
            return;
        }
        match ks.key.as_str() {
            "up" | "down" | "enter" => {
                self.handle_global_key(e, window, cx);
            }
            "backspace" => {
                if self.query.pop().is_some() {
                    cx.notify();
                    cx.stop_propagation();
                }
            }
            "escape" => {
                if !self.query.is_empty() {
                    self.query.clear();
                    cx.notify();
                    cx.stop_propagation();
                }
            }
            "space" => {
                self.query.push(' ');
                cx.notify();
                cx.stop_propagation();
            }
            _ => {
                if let Some(ch) = ks.key_char.as_deref() {
                    if ch.chars().count() == 1 && !ch.chars().next().unwrap().is_control() {
                        self.query.push_str(ch);
                        self.page = NavPage::Effects;
                        cx.notify();
                        cx.stop_propagation();
                    }
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Shell: Ultra-slim Argus title bar with centered search
    // -----------------------------------------------------------------------

    fn titlebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let focused = self.search_focus.is_focused(window);
        let is_live = self.running.is_some();

        let search_bar = div()
            .id("title-search")
            .track_focus(&self.search_focus)
            .w(px(340.))
            .h(px(24.))
            .px(px(8.))
            .rounded(px(4.))
            .bg(input_bg())
            .border_1()
            .border_color(if focused { border_strong() } else { divider() })
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.))
            .cursor(CursorStyle::IBeam)
            .on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                window.focus(&this.search_focus, cx);
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                this.handle_search_key(e, window, cx);
            }))
            .child(search_icon(if focused { text_mid() } else { text_dim() }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(12.5))
                    .text_color(if self.query.is_empty() {
                        text_dim()
                    } else {
                        text_hi()
                    })
                    .truncate()
                    .child(if self.query.is_empty() {
                        SharedString::from("Search effects, publisher or ID")
                    } else {
                        SharedString::from(format!("{}|", self.query))
                    }),
            )
            .when(!self.query.is_empty(), |el| {
                el.child(
                    div()
                        .id("title-search-clear")
                        .text_size(px(12.))
                        .text_color(text_lo())
                        .cursor(CursorStyle::PointingHand)
                        .hover(|s| s.text_color(text_hi()))
                        .on_click(cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
                            this.query.clear();
                            cx.notify();
                        }))
                        .child("×"),
                )
            })
            .when(self.query.is_empty(), |el| el.child(keycap("Ctrl+F")));

        div()
            .h(px(36.))
            .flex_none()
            .w_full()
            .bg(chrome_bg())
            .border_b_1()
            .border_color(divider())
            .flex()
            .flex_row()
            .items_center()
            .pl(px(12.))
            .child(
                div()
                    .w(px(156.))
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .window_control_area(WindowControlArea::Drag)
                    .child(wave_mark(is_live))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_hi())
                            .child("Wave"),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .window_control_area(WindowControlArea::Drag)
                    .child(search_bar),
            )
            .child(
                div()
                    .w(px(192.))
                    .flex_none()
                    .h_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .child(
                        div()
                            .id("title-theme-toggle")
                            .mr(px(8.))
                            .px(px(8.))
                            .h(px(22.))
                            .rounded(px(11.))
                            .bg(input_bg())
                            .border_1()
                            .border_color(divider())
                            .flex()
                            .items_center()
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(row_hover()))
                            .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                                look::override_by_user();
                                let next = !is_light();
                                set_light(next);
                                this.hyperglass.set_light(next);
                                this.state.light_theme = next;
                                this.state.save();
                                cx.notify();
                            }))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_mid())
                            .child(if is_light() { "Glass" } else { "Dark" }),
                    )
                    .child(
                        div()
                            .id("win-min")
                            .w(px(44.))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .window_control_area(WindowControlArea::Min)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(row_hover()))
                            .child(div().w(px(10.)).h(px(1.)).bg(text_mid())),
                    )
                    .child(
                        div()
                            .id("win-max")
                            .w(px(44.))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .window_control_area(WindowControlArea::Max)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(row_hover()))
                            .child(
                                div()
                                    .w(px(8.5))
                                    .h(px(8.5))
                                    .border_1()
                                    .border_color(text_mid()),
                            ),
                    )
                    .child(
                        div()
                            .id("win-close")
                            .w(px(44.))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .window_control_area(WindowControlArea::Close)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(rgb(0xC42B1C)))
                            .on_click(cx.listener(|_this, _: &gpui::ClickEvent, window, _cx| {
                                if tray::available() {
                                    tray::hide_main_window();
                                } else {
                                    window.remove_window();
                                }
                            }))
                            .child(div().text_size(px(13.)).text_color(text_mid()).child("×")),
                    ),
            )
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Shell: Ultra-slim Left Navigation Rail
    // -----------------------------------------------------------------------

    fn left_rail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let nav_row = |page: NavPage,
                       id: &'static str,
                       label: &'static str,
                       icon: AnyElement,
                       cx: &mut Context<Self>|
         -> AnyElement {
            let active = self.page == page;
            div()
                .id(id)
                .relative()
                .w_full()
                .h(px(30.))
                .px(px(10.))
                .rounded(px(4.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(9.))
                .cursor(CursorStyle::PointingHand)
                .bg(if active {
                    row_selected()
                } else {
                    rgba(0x00000000)
                })
                .hover(move |s| {
                    if active {
                        s.bg(row_selected())
                    } else {
                        s.bg(row_hover())
                    }
                })
                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _window, cx| {
                    this.page = page;
                    cx.notify();
                }))
                .when(active, |el| {
                    el.child(
                        div()
                            .absolute()
                            .left(px(0.))
                            .top(px(6.))
                            .bottom(px(6.))
                            .w(px(2.))
                            .bg(accent()),
                    )
                })
                .child(icon)
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(if active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if active { text_hi() } else { text_mid() })
                        .child(label),
                )
                .into_any_element()
        };

        let i_fx = nav_row(
            NavPage::Effects,
            "nav-effects",
            "Effects",
            icon_grid(if self.page == NavPage::Effects {
                text_hi()
            } else {
                text_lo()
            }),
            cx,
        );
        let i_studio = nav_row(
            NavPage::Studio,
            "nav-studio",
            "Studio",
            icon_pulse(if self.page == NavPage::Studio {
                text_hi()
            } else {
                text_lo()
            }),
            cx,
        );
        let i_layout = nav_row(
            NavPage::Layout,
            "nav-layout",
            "Layout",
            icon_layout(if self.page == NavPage::Layout {
                text_hi()
            } else {
                text_lo()
            }),
            cx,
        );
        let i_perf = nav_row(
            NavPage::Performance,
            "nav-perf",
            "Performance",
            icon_pulse(if self.page == NavPage::Performance {
                text_hi()
            } else {
                text_lo()
            }),
            cx,
        );
        let i_dev = nav_row(
            NavPage::Devices,
            "nav-devices",
            "Devices",
            icon_chip(if self.page == NavPage::Devices {
                text_hi()
            } else {
                text_lo()
            }),
            cx,
        );
        let i_settings = nav_row(
            NavPage::Settings,
            "nav-settings",
            "Settings",
            icon_settings(if self.page == NavPage::Settings {
                text_hi()
            } else {
                text_lo()
            }),
            cx,
        );

        let mut swatches = Vec::new();
        for &(name, color) in SOLID_SWATCHES {
            let selected = self.active_swatch == Some(name);
            swatches.push(
                div()
                    .id(SharedString::from(format!("sw-{name}")))
                    .w(px(43.))
                    .h(px(18.))
                    .rounded(px(3.))
                    .bg(to_gpui_rgb(color))
                    .border_1()
                    .border_color(if selected {
                        text_hi()
                    } else {
                        rgba(0x00000044)
                    })
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.border_color(rgba(0xFFFFFF99)))
                    .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _window, cx| {
                        this.start_native(NativeKind::Solid, Some(color), Some(name), cx);
                    }))
                    .into_any_element(),
            );
        }

        let mut fps_btns = Vec::new();
        for &fps in FPS_OPTIONS {
            let active = self.fps_cap == fps;
            fps_btns.push(
                div()
                    .id(SharedString::from(format!("cap-{fps}")))
                    .flex_1()
                    .h(px(22.))
                    .rounded(px(3.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(CursorStyle::PointingHand)
                    .bg(if active {
                        row_selected()
                    } else {
                        rgba(0x00000000)
                    })
                    .text_size(px(12.))
                    .text_color(if active { text_hi() } else { text_lo() })
                    .hover(move |s| {
                        if active {
                            s.bg(row_selected())
                        } else {
                            s.bg(row_hover())
                        }
                    })
                    .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _window, cx| {
                        this.set_fps_cap(fps, cx);
                    }))
                    .child(format!("{fps}"))
                    .into_any_element(),
            );
        }

        div()
            .w(px(168.))
            .flex_none()
            .h_full()
            .bg(chrome_bg())
            .border_r_1()
            .border_color(divider())
            .flex()
            .flex_col()
            .px(px(8.))
            .py(px(10.))
            .gap(px(2.))
            .child(i_fx)
            .child(i_studio)
            .child(i_layout)
            .child(i_perf)
            .child(i_dev)
            .child(div().flex_1())
            .child(div().w_full().h(px(1.)).bg(divider_subtle()).mb(px(10.)))
            .child(
                div()
                    .px(px(6.))
                    .mb(px(6.))
                    .text_size(px(11.5))
                    .text_color(text_lo())
                    .child("Quick solid"),
            )
            .child(
                div()
                    .px(px(6.))
                    .mb(px(12.))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(swatches),
            )
            .child(
                div()
                    .px(px(6.))
                    .mb(px(4.))
                    .flex()
                    .flex_row()
                    .justify_between()
                    .text_size(px(11.5))
                    .text_color(text_lo())
                    .child("Frame cap")
                    .child(div().text_color(text_dim()).child("Hz")),
            )
            .child(
                div()
                    .mx(px(6.))
                    .p(px(2.))
                    .rounded(px(4.))
                    .bg(input_bg())
                    .border_1()
                    .border_color(divider_subtle())
                    .flex()
                    .flex_row()
                    .gap(px(2.))
                    .children(fps_btns),
            )
            .child(div().w_full().h(px(1.)).bg(divider_subtle()).my(px(8.)))
            .child(i_settings)
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // View 1: Effects (Argus Processes layout)
    // -----------------------------------------------------------------------

    fn effects_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.filtered_rows();
        let active_key = self.running.as_ref().map(|r| r.key.clone());

        // Filter underline tabs
        let mut filter_tabs = Vec::new();
        for f in [
            Filter::All,
            Filter::Favorites,
            Filter::Native,
        ] {
            let active = self.filter == f;
            filter_tabs.push(
                div()
                    .id(SharedString::from(format!("ft-{}", f.label())))
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(4.))
                    .cursor(CursorStyle::PointingHand)
                    .bg(if active {
                        row_selected()
                    } else {
                        rgba(0x00000000)
                    })
                    .hover(move |s| {
                        if active {
                            s.bg(row_selected())
                        } else {
                            s.bg(row_hover())
                        }
                    })
                    .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _window, cx| {
                        this.filter = f;
                        cx.notify();
                    }))
                    .text_size(px(12.5))
                    .text_color(if active { text_hi() } else { text_lo() })
                    .child(f.label())
                    .into_any_element(),
            );
        }

        let fps_vals: Vec<f32> = self.fps_hist.iter().copied().collect();
        let sample_vals: Vec<f32> = self.sample_hist.iter().copied().collect();

        // What is playing, and the colours the LEDs are showing right now.
        let is_live = self.running.is_some();
        let title = if let Some(r) = &self.running {
            r.title.clone()
        } else if let Some(p) = &self.pending {
            format!("Starting {p}...")
        } else {
            "Nothing playing".to_string()
        };
        let now_playing = div()
            .flex_none()
            .w_full()
            .h(px(96.))
            .bg(panel_bg())
            .border_t_1()
            .border_b_1()
            .border_color(divider())
            .px(px(14.))
            .py(px(6.))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(dot(if is_live { accent() } else { text_dim() }))
                            .child(
                                div()
                                    .text_size(px(18.))
                                    .text_color(text_hi())
                                    .child(title),
                            ),
                    )
                    .child(div().text_size(px(11.5)).text_color(text_lo()).child(format!(
                        "{} devices · {} LEDs",
                        self.devices.len(),
                        self.total_leds()
                    ))),
            )
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .child(glow_ribbon(self.preview.clone(), is_live)),
            );

        // Selected row for inspector
        let selected_row = self
            .selected_key
            .as_deref()
            .and_then(|k| rows.iter().find(|r| r.key() == k))
            .or_else(|| {
                active_key
                    .as_deref()
                    .and_then(|k| rows.iter().find(|r| r.key() == k))
            })
            .or_else(|| rows.first())
            .cloned();

        // Dense full-bleed rows (28px, Argus density!)
        let mut table_rows = Vec::new();
        for row in &rows {
            let key = row.key().to_string();
            let is_running = active_key.as_deref() == Some(row.key());
            let is_selected = self.selected_key.as_deref() == Some(row.key());
            let click_row = row.clone();
            let dbl_row = row.clone();

            table_rows.push(
                div()
                    .id(SharedString::from(format!("fx-{key}")))
                    .relative()
                    .w_full()
                    .h(px(28.))
                    .px(px(14.))
                    .border_b_1()
                    .border_color(divider_subtle())
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.))
                    .bg(if is_running {
                        accent_wash(0.14)
                    } else if is_selected {
                        row_selected()
                    } else {
                        rgba(0x00000000)
                    })
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| {
                        if is_running {
                            s.bg(accent_wash(0.2))
                        } else if is_selected {
                            s.bg(row_selected())
                        } else {
                            s.bg(row_hover())
                        }
                    })
                    .on_click(cx.listener(move |this, e: &gpui::ClickEvent, _window, cx| {
                        this.selected_key = Some(click_row.key().to_string());
                        if e.click_count() >= 2 {
                            this.run_row(&dbl_row, cx);
                        } else {
                            cx.notify();
                        }
                    }))
                    .when(is_running, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left(px(0.))
                                .top(px(0.))
                                .bottom(px(0.))
                                .w(px(2.))
                                .bg(accent()),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .max_w(px(NAME_W))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(dot(if is_running {
                                accent()
                            } else if row.origin_label() == "Native" {
                                lavender()
                            } else {
                                text_dim()
                            }))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(if is_running {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if is_running || is_selected {
                                        text_hi()
                                    } else {
                                        text_mid()
                                    })
                                    .truncate()
                                    .child(row.title().to_string()),
                            )
                            .when(row.origin_label() == "Native", |el| {
                                el.child(inline_tag("Native", lavender()))
                            })
                            .when(is_running, |el| el.child(inline_tag("Running", accent()))),
                    )
                    .child(preview_strip(
                        self.previews.get(row.key(), self.hover_tick(row.key())),
                    ))
                    .on_hover({
                        let key = key.clone();
                        cx.listener(move |this, over: &bool, _window, cx| {
                            this.set_hover(&key, *over, cx);
                        })
                    })
                    .child(div().flex_1())
                    .child(
                        div()
                            .w(px(82.))
                            .flex_none()
                            .text_size(px(12.5))
                            .text_color(text_lo())
                            .child(row.origin_label()),
                    )
                    .child(
                        div()
                            .w(px(136.))
                            .flex_none()
                            .text_size(px(12.5))
                            .text_color(text_lo())
                            .truncate()
                            .child(row.publisher().to_string()),
                    )
                    .into_any_element(),
            );
        }

        if table_rows.is_empty() {
            table_rows.push(
                div()
                    .w_full()
                    .py(px(48.))
                    .flex()
                    .justify_center()
                    .text_size(px(12.))
                    .text_color(text_lo())
                    .child("No matching effects")
                    .into_any_element(),
            );
        }

        let table = div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .bg(canvas_bg())
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(28.))
                    .flex_none()
                    .px(px(14.))
                    .border_b_1()
                    .border_color(divider())
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .max_w(px(NAME_W))
                            .text_size(px(12.))
                            .text_color(text_lo())
                            .child(format!("{} effects", rows.len())),
                    )
                    .child(
                        div()
                            .w(px(PREVIEW_W))
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(text_lo())
                            .child("Preview"),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .w(px(82.))
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(text_lo())
                            .child("Source"),
                    )
                    .child(
                        div()
                            .w(px(136.))
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(text_lo())
                            .child("Publisher"),
                    )
            )
            .child(
                div()
                    .id("fx-table-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(table_rows),
            );

        let inspector = if self.show_inspector {
            Some(self.inspector_pane(selected_row, fps_vals, sample_vals, cx))
        } else {
            None
        };

        div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .bg(canvas_bg())
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(44.))
                    .flex_none()
                    .px(px(14.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_hi())
                            .child("Effects"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.))
                            .children(filter_tabs)
                            .child(div().w(px(1.)).h(px(16.)).bg(divider()).mx(px(4.)))
                            .child(
                                div()
                                    .id("toggle-inspector")
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded(px(4.))
                                    .cursor(CursorStyle::PointingHand)
                                    .bg(if self.show_inspector {
                                        row_selected()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .hover(|s| s.bg(row_hover()))
                                    .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                                        this.show_inspector = !this.show_inspector;
                                        cx.notify();
                                    }))
                                    .text_size(px(12.5))
                                    .text_color(if self.show_inspector {
                                        text_hi()
                                    } else {
                                        text_lo()
                                    })
                                    .child("Inspector"),
                            ),
                    ),
            )
            .child(now_playing)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .flex()
                    .flex_row()
                    .child(table)
                    .children(inspector),
            )
            .into_any_element()
    }

    fn inspector_pane(
        &mut self,
        selected: Option<EffectRow>,
        fps_vals: Vec<f32>,
        sample_vals: Vec<f32>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(row) = selected else {
            return div()
                .w(px(284.))
                .flex_none()
                .h_full()
                .bg(side_bg())
                .border_l_1()
                .border_color(divider())
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .text_color(text_lo())
                .child("Select an effect")
                .into_any_element();
        };

        let is_running = self.running.as_ref().map(|r| r.key.as_str()) == Some(row.key());
        let max_sample = sample_vals.iter().copied().fold(2.0f32, f32::max);
        let run_row = row.clone();

        let kv = |k: &'static str, v: String| -> AnyElement {
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .py(px(2.5))
                .gap(px(10.))
                .child(div().text_size(px(12.5)).text_color(text_lo()).child(k))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(text_hi())
                        .truncate()
                        .child(v),
                )
                .into_any_element()
        };

        div()
            .w(px(284.))
            .flex_none()
            .h_full()
            .bg(side_bg())
            .border_l_1()
            .border_color(divider())
            .flex()
            .flex_col()
            .p(px(14.))
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(text_hi())
                                    .truncate()
                                    .child(row.title().to_string()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(text_lo())
                                    .truncate()
                                    .child(format!("{} · {}", row.origin_label(), row.publisher())),
                            ),
                    )
                    .child(
                        div()
                            .id("fav-toggle-btn")
                            .px(px(5.))
                            .text_size(px(13.))
                            .text_color(if self.state.is_favorite(row.key()) {
                                amber()
                            } else {
                                text_dim()
                            })
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.text_color(amber()))
                            .on_click({
                                let fav_key = row.key().to_string();
                                cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                                    this.state.toggle_favorite(&fav_key);
                                    cx.notify();
                                })
                            })
                            .child(if self.state.is_favorite(row.key()) {
                                "★"
                            } else {
                                "☆"
                            }),
                    )
                    .child(
                        div()
                            .id("close-inspector")
                            .px(px(4.))
                            .text_size(px(13.))
                            .text_color(text_lo())
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.text_color(text_hi()))
                            .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                                this.show_inspector = false;
                                cx.notify();
                            }))
                            .child("×"),
                    ),
            )
            // Side-by-side mini live charts (signature Argus inspector block!)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .h(px(66.))
                            .bg(canvas_bg())
                            .border_1()
                            .border_color(divider())
                            .p(px(7.))
                            .flex()
                            .flex_col()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(text_lo())
                                    .child("Frame rate"),
                            )
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::LIGHT)
                                    .text_color(text_hi())
                                    .child(if self.running.is_some() && self.stats.fps > 0.0 {
                                        format!("{:.0} fps", self.stats.fps)
                                    } else {
                                        "—".to_string()
                                    }),
                            )
                            .child(div().w_full().h(px(18.)).child(area_chart(
                                fps_vals,
                                (self.fps_cap as f32).max(60.0),
                                cyan(),
                                cyan_fill(),
                                false,
                            ))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(66.))
                            .bg(canvas_bg())
                            .border_1()
                            .border_color(divider())
                            .p(px(7.))
                            .flex()
                            .flex_col()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(text_lo())
                                    .child("Effect time"),
                            )
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::LIGHT)
                                    .text_color(text_hi())
                                    .child(
                                        if self.running.is_some() && self.stats.sample_ms > 0.0 {
                                            format!("{:.2} ms", self.stats.sample_ms)
                                        } else {
                                            "—".to_string()
                                        },
                                    ),
                            )
                            .child(div().w_full().h(px(18.)).child(area_chart(
                                sample_vals,
                                max_sample,
                                lavender(),
                                lavender_fill(),
                                false,
                            ))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .mb(px(4.))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_mid())
                            .child("Details"),
                    )
                    .child(kv("Source", row.origin_label().to_string()))
                    .child(kv("Publisher", row.publisher().to_string()))
                    .child(kv("ID", row.key().to_string()))
                    .child(kv(
                        "Status",
                        if is_running { "Running" } else { "Ready" }.to_string(),
                    ))
                    .child(kv("Target FPS", format!("{} Hz", self.fps_cap)))
                    .child(kv("LED slots", format!("{}", self.total_leds())))
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_mid())
                            .child("Description"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(16.))
                            .text_color(text_lo())
                            .child(row.description().to_string()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_mid())
                            .child("Buffer preview"),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(22.))
                            .border_1()
                            .border_color(divider())
                            .child(led_ribbon(self.preview.clone(), self.running.is_some())),
                    ),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("inspector-cta")
                    .w_full()
                    .h(px(30.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(CursorStyle::PointingHand)
                    .bg(if is_running { coral() } else { cyan() })
                    .hover(move |s| {
                        if is_running {
                            s.bg(coral_hover())
                        } else {
                            s.bg(cyan_hover())
                        }
                    })
                    .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                        if is_running {
                            this.stop(cx);
                        } else {
                            this.run_row(&run_row, cx);
                        }
                    }))
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(cta_text())
                    .child(if is_running {
                        "Stop effect"
                    } else {
                        "Run effect"
                    }),
            )
            .into_any_element()
    }


    fn layout_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let channels = self.layout_channels.clone();
        let selected = self.selected_comp.clone();
        // During the guide, show only what has been placed so far.
        let cfg_snap = match &self.guide {
            Some(guide) => place(&self.layout_cfg, &self.descriptors(), &guide.drags),
            None => self.layout_cfg.clone(),
        };
        let shown: Option<Vec<usize>> = self.guide.as_ref().map(|guide| {
            guide
                .items
                .iter()
                .zip(&guide.drags)
                .filter(|(_, d)| d.is_some())
                .flat_map(|(item, _)| item.slots.iter().copied())
                .collect()
        });
        let rubber = self.guide.as_ref().and_then(|g| {
            let ring = g.items.get(g.drags.len())?.kind == ItemKind::Ring;
            g.drag.map(|d| (d, ring))
        });
        let photo = self.state.case_photo.clone().filter(|p| p.is_file());
        let has_photo = photo.is_some();
        let bounds_cell = self.canvas_bounds.clone();
        let grid_snap = self.preview_grid.clone();
        let led_snap = self.preview_leds.clone();
        let is_live = self.running.is_some();

        let to_canvas = |mx: f32, my: f32, b: Bounds<Pixels>| -> Option<(f32, f32)> {
            let x0: f32 = b.origin.x.into();
            let y0: f32 = b.origin.y.into();
            let w: f32 = b.size.width.into();
            let h: f32 = b.size.height.into();
            if w <= 1.0 || h <= 1.0 {
                return None;
            }
            Some((
                (mx - x0) / w * CANVAS_W as f32,
                (my - y0) / h * CANVAS_H as f32,
            ))
        };

        // Snapshot of every component box + its global LED slice start for drawing.
        let mut draw_boxes: Vec<(String, ComponentPlacement, usize, usize, bool)> = Vec::new();
        for ch in &channels {
            let mut offset = ch.slot_start;
            let ch_end = ch.slot_start + ch.leds;
            if let Some(comps) = cfg_snap.components.get(&ch.config_key) {
                for comp in comps {
                    let take = comp.leds.max(1).min(ch_end.saturating_sub(offset));
                    let is_sel = selected
                        .as_ref()
                        .map(|(ck, cid)| ck == &ch.config_key && cid == &comp.id)
                        .unwrap_or(false);
                    if shown.as_ref().is_none_or(|s| s.contains(&offset)) {
                        draw_boxes.push((
                            ch.config_key.clone(),
                            comp.clone(),
                            offset,
                            take,
                            is_sel,
                        ));
                    }
                    offset += take;
                    if offset >= ch_end {
                        break;
                    }
                }
            }
        }
        // Sort so selected box paints last (on top).
        draw_boxes.sort_by_key(|b| b.4);
        let draw_boxes_paint = draw_boxes.clone();
        let label_boxes = draw_boxes.clone();

        // GPU-painted 2D color grid + coordinate grid + component boxes + live LED dots.
        let canvas_layer = canvas(
            |_bounds, _window, _cx| (),
            move |bounds: Bounds<Pixels>, _state, window, _cx| {
                bounds_cell.set(bounds);
                let x0: f32 = bounds.origin.x.into();
                let y0: f32 = bounds.origin.y.into();
                let bw: f32 = bounds.size.width.into();
                let bh: f32 = bounds.size.height.into();
                if bw <= 2.0 || bh <= 2.0 {
                    return;
                }

                // 1) Background. A photo shows through from underneath instead.
                if has_photo {
                } else if is_live && grid_snap.len() == PREVIEW_GRID_W * PREVIEW_GRID_H {
                    let cw = bw / PREVIEW_GRID_W as f32;
                    let ch_h = bh / PREVIEW_GRID_H as f32;
                    for gy in 0..PREVIEW_GRID_H {
                        for gx in 0..PREVIEW_GRID_W {
                            let c = grid_snap[gy * PREVIEW_GRID_W + gx];
                            let cell = Bounds {
                                origin: point(px(x0 + gx as f32 * cw), px(y0 + gy as f32 * ch_h)),
                                size: gpui::size(px(cw + 0.6), px(ch_h + 0.6)),
                            };
                            window.paint_quad(gpui::fill(cell, to_gpui_rgb(c)));
                        }
                    }
                } else {
                    window.paint_quad(gpui::fill(bounds, canvas_empty_bg()));
                }

                // 2) Subtle veil so boxes stay crisp over bright effects
                if !has_photo {
                    window.paint_quad(gpui::fill(bounds, canvas_veil()));
                    // Twice while running, so the LEDs stand out.
                    if is_live {
                        window.paint_quad(gpui::fill(bounds, canvas_veil()));
                    }
                }

                // 3) Coordinate gridlines (20px minor, 80/50px major)
                let sx = bw / CANVAS_W as f32;
                let sy = bh / CANVAS_H as f32;
                let grid_step = if has_photo { usize::MAX } else { 20 };
                for gx in (0..=CANVAS_W).step_by(grid_step).skip(has_photo as usize) {
                    let px_x = x0 + gx as f32 * sx;
                    let mut p = PathBuilder::stroke(px(1.0));
                    p.move_to(point(px(px_x), px(y0)));
                    p.line_to(point(px(px_x), px(y0 + bh)));
                    if let Ok(path) = p.build() {
                        let col = if gx % 80 == 0 {
                            grid_major()
                        } else {
                            grid_minor()
                        };
                        window.paint_path(path, Background::from(col));
                    }
                }
                for gy in (0..=CANVAS_H).step_by(grid_step).skip(has_photo as usize) {
                    let px_y = y0 + gy as f32 * sy;
                    let mut p = PathBuilder::stroke(px(1.0));
                    p.move_to(point(px(x0), px(px_y)));
                    p.line_to(point(px(x0 + bw), px(px_y)));
                    if let Ok(path) = p.build() {
                        let col = if gy % 50 == 0 {
                            grid_major()
                        } else {
                            grid_minor()
                        };
                        window.paint_path(path, Background::from(col));
                    }
                }

                // 4) Component boxes + header strips + live LED sample points + resize handle
                for (_ck, comp, slot_start, take, is_sel) in &draw_boxes_paint {
                    let (vx, vy, vw, vh) = comp.visible_box();
                    let bx0 = x0 + vx * sx;
                    let by0 = y0 + vy * sy;
                    let rect_w = (vw * sx).max(16.0);
                    let rect_h = (vh * sy).max(14.0);
                    let rect = Bounds {
                        origin: point(px(bx0), px(by0)),
                        size: gpui::size(px(rect_w), px(rect_h)),
                    };

                    // Box fill + border
                    if !has_photo {
                        window.paint_quad(gpui::fill(rect, box_fill(*is_sel)));
                    }

                    // Top header bar 
                    let hdr_h = (15.0f32).min(rect_h * 0.45);
                    let hdr = Bounds {
                        origin: point(px(bx0), px(by0)),
                        size: gpui::size(px(rect_w), px(hdr_h)),
                    };
                    if !has_photo {
                        window.paint_quad(gpui::fill(hdr, box_hdr(*is_sel)));
                    }

                    let stroke_col = if *is_sel { amber() } else { rgba(0x8E96E8AA) };
                    let mut border_p = PathBuilder::stroke(px(if *is_sel { 1.6 } else { 1.0 }));
                    border_p.move_to(point(px(bx0), px(by0)));
                    border_p.line_to(point(px(bx0 + rect_w), px(by0)));
                    border_p.line_to(point(px(bx0 + rect_w), px(by0 + rect_h)));
                    border_p.line_to(point(px(bx0), px(by0 + rect_h)));
                    border_p.close();
                    if let Ok(path) = border_p.build() {
                        window.paint_path(path, Background::from(stroke_col));
                    }

                    // Individual LED sample dots (live colors when running!)
                    let pts = comp.sample_points(*take);
                    let dot_sz = if *is_sel { 7.0 } else { 5.5 };
                    let step = if pts.len() > 64 { 2 } else { 1 };
                    for (i, pt) in pts.iter().enumerate().step_by(step) {
                        let c = if is_live {
                            led_snap
                                .get(slot_start + i)
                                .copied()
                                .unwrap_or(Rgb::new(142, 150, 232))
                        } else if *is_sel {
                            Rgb::new(78, 194, 212)
                        } else {
                            Rgb::new(150, 156, 178)
                        };
                        let mut round = |size: f32, alpha: f32| {
                            let area = Bounds {
                                origin: point(
                                    px(x0 + pt.x as f32 * sx - size * 0.5),
                                    px(y0 + pt.y as f32 * sy - size * 0.5),
                                ),
                                size: gpui::size(px(size), px(size)),
                            };
                            let mut colour = gpui::Rgba::from(to_gpui_rgb(c));
                            colour.a = alpha;
                            window.paint_quad(
                                gpui::fill(area, colour).corner_radii(px(size * 0.5)),
                            );
                        };
                        if is_live && c.r.max(c.g).max(c.b) > 24 {
                            round(dot_sz * 3.2, 0.10);
                            round(dot_sz * 1.9, 0.22);
                        }
                        round(dot_sz, 1.0);
                    }

                    // Bottom-right corner resize handle on selected box
                    if *is_sel {
                        let hs = 8.0f32;
                        let handle = Bounds {
                            origin: point(px(bx0 + rect_w - hs), px(by0 + rect_h - hs)),
                            size: gpui::size(px(hs), px(hs)),
                        };
                        window.paint_quad(gpui::fill(handle, amber()));
                    }
                }

                // 5) The drag that is placing an item in Guided setup.
                if let Some(((from, to), ring)) = rubber {
                    let at = |p: (f32, f32)| point(px(x0 + p.0 * sx), px(y0 + p.1 * sy));
                    let mut line = PathBuilder::stroke(px(2.0));
                    if ring {
                        let r = (to.0 - from.0).hypot(to.1 - from.1);
                        for i in 0..=48 {
                            let a = i as f32 / 48.0 * std::f32::consts::TAU;
                            let p = at((from.0 + r * a.cos(), from.1 + r * a.sin()));
                            if i == 0 {
                                line.move_to(p);
                            } else {
                                line.line_to(p);
                            }
                        }
                    } else {
                        line.move_to(at(from));
                        line.line_to(at(to));
                    }
                    if let Ok(path) = line.build() {
                        window.paint_path(path, Background::from(amber()));
                    }
                }
            },
        )
        .size_full();

        // Crisp native text labels layered over each component header bar.
        let mut label_els = Vec::new();
        for (_ck, comp, _start, _take, is_sel) in &label_boxes {
            // Over a photo, only the selected item is named.
            if has_photo && !*is_sel {
                continue;
            }
            let b = self.canvas_bounds.get();
            let bw: f32 = b.size.width.into();
            let bh: f32 = b.size.height.into();
            if bw > 20.0 && bh > 20.0 {
                let sx = bw / CANVAS_W as f32;
                let sy = bh / CANVAS_H as f32;
                let (vx, vy, vw, _) = comp.visible_box();
                let lx = vx * sx + 4.0;
                let ly = vy * sy + 1.0;
                let lw = (vw * sx - 8.0).max(20.0);
                label_els.push(
                    div()
                        .absolute()
                        .left(px(lx))
                        .top(px(ly))
                        .w(px(lw))
                        .text_size(px(11.))
                        .font_weight(if *is_sel {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if *is_sel {
                            if is_light() {
                                rgb(0xFFFFFF)
                            } else {
                                text_hi()
                            }
                        } else {
                            text_mid()
                        })
                        .truncate()
                        .child(comp.name.clone())
                        .into_any_element(),
                );
            }
        }

        let canvas_interactive = div()
            .id("signal-layout-canvas")
            .relative()
            .w_full()
            .h_full()
            .border_1()
            .border_color(divider())
            .cursor(CursorStyle::PointingHand)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                    let b = this.canvas_bounds.get();
                    let Some((mx, my)) = to_canvas(e.position.x.into(), e.position.y.into(), b)
                    else {
                        return;
                    };
                    if this.guide.is_some() {
                        this.guide_pointer((mx, my), Pointer::Down, cx);
                        return;
                    }
                    // Hit-test topmost (selected first, then reverse order)
                    let mut hit: Option<(String, ComponentPlacement, DragMode)> = None;
                    for ch in this.layout_channels.iter().rev() {
                        if let Some(comps) = this.layout_cfg.components.get(&ch.config_key) {
                            for comp in comps.iter().rev() {
                                let (vx, vy, vw, vh) = comp.visible_box();
                                let in_resize = mx >= vx + vw - 8.0
                                    && mx <= vx + vw + 4.0
                                    && my >= vy + vh - 8.0
                                    && my <= vy + vh + 4.0;
                                let in_box = mx >= vx - 2.0
                                    && mx <= vx + vw + 2.0
                                    && my >= vy - 2.0
                                    && my <= vy + vh + 2.0;
                                if in_resize {
                                    hit = Some((
                                        ch.config_key.clone(),
                                        comp.clone(),
                                        DragMode::Resize,
                                    ));
                                    break;
                                } else if in_box {
                                    hit =
                                        Some((ch.config_key.clone(), comp.clone(), DragMode::Move));
                                    break;
                                }
                            }
                        }
                        if hit.is_some() {
                            break;
                        }
                    }
                    if let Some((ck, comp, mode)) = hit {
                        this.selected_comp = Some((ck.clone(), comp.id.clone()));
                        this.drag_state = Some(DragState {
                            channel_key: ck,
                            comp_id: comp.id,
                            mode,
                            start_mouse_x: mx,
                            start_mouse_y: my,
                            orig_x: comp.x,
                            orig_y: comp.y,
                            orig_w: comp.w,
                            orig_h: comp.h,
                        });
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _w, cx| {
                if let Some(guide) = this.guide.as_mut() {
                    // Released outside the canvas: forget the half-made drag.
                    if !e.dragging() {
                        if guide.drag.take().is_some() {
                            cx.notify();
                        }
                        return;
                    }
                    let b = this.canvas_bounds.get();
                    if let Some(at) = to_canvas(e.position.x.into(), e.position.y.into(), b) {
                        let inside = (
                            at.0.clamp(0.0, CANVAS_W as f32),
                            at.1.clamp(0.0, CANVAS_H as f32),
                        );
                        this.guide_pointer(inside, Pointer::Move, cx);
                    }
                    return;
                }
                let Some(drag) = this.drag_state.clone() else {
                    return;
                };
                if !e.dragging() {
                    this.drag_state = None;
                    return;
                }
                let b = this.canvas_bounds.get();
                let Some((mx, my)) = to_canvas(e.position.x.into(), e.position.y.into(), b) else {
                    return;
                };
                let dx = mx - drag.start_mouse_x;
                let dy = my - drag.start_mouse_y;
                if let Some(comps) = this.layout_cfg.components.get_mut(&drag.channel_key) {
                    if let Some(comp) = comps.iter_mut().find(|c| c.id == drag.comp_id) {
                        match drag.mode {
                            DragMode::Move => {
                                let snap = this.state.snap_grid as f32;
                                let mut nx = drag.orig_x + dx;
                                let mut ny = drag.orig_y + dy;
                                if snap > 0.0 {
                                    nx = (nx / snap).round() * snap;
                                    ny = (ny / snap).round() * snap;
                                } else {
                                    nx = nx.round();
                                    ny = ny.round();
                                }
                                comp.x = nx;
                                comp.y = ny;
                            }
                            DragMode::Resize => {
                                comp.w = (drag.orig_w + dx).round();
                                comp.h = (drag.orig_h + dy).round();
                            }
                        }
                        comp.clamp_to_canvas();
                        this.layout_dirty = true;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseUpEvent, _w, cx| {
                    let b = this.canvas_bounds.get();
                    if let Some(at) = to_canvas(e.position.x.into(), e.position.y.into(), b) {
                        this.guide_pointer(at, Pointer::Up, cx);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _e: &MouseUpEvent, _w, _cx| {
                    this.drag_state = None;
                }),
            )
            .when_some(photo, |el, photo| {
                el.child(
                    gpui::img(photo)
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .object_fit(gpui::ObjectFit::Contain),
                )
            })
            .child(canvas_layer)
            .children(label_els);

        // --- Bottom properties bar -------------------------
        let sel_comp = self.selected_comp.as_ref().and_then(|(ck, cid)| {
            self.layout_cfg
                .components
                .get(ck)
                .and_then(|v| v.iter().find(|c| &c.id == cid))
                .cloned()
        });

        let prop_stepper = |id_pfx: &'static str,
                            label: &'static str,
                            value: String,
                            enabled: bool,
                            field: u8,
                            step: f32,
                            cx: &mut Context<Self>|
         -> AnyElement {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.))
                .child(div().text_size(px(12.)).text_color(text_lo()).child(label))
                .child(
                    div()
                        .h(px(24.))
                        .bg(input_bg())
                        .border_1()
                        .border_color(divider())
                        .rounded(px(3.))
                        .flex()
                        .flex_row()
                        .items_center()
                        .child(
                            div()
                                .id(SharedString::from(format!("pd-{id_pfx}")))
                                .w(px(20.))
                                .h_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor(CursorStyle::PointingHand)
                                .hover(|s| s.bg(row_hover()))
                                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                                    if field == 6 {
                                        this.layout_cfg.brightness =
                                            this.layout_cfg.brightness.saturating_sub(5);
                                        this.layout_dirty = true;
                                        cx.notify();
                                        return;
                                    }
                                    if let Some(c) = this.selected_comp_mut() {
                                        match field {
                                            0 => c.x -= step,
                                            1 => c.y -= step,
                                            2 => c.w -= step,
                                            3 => c.h -= step,
                                            4 => c.rotation -= step,
                                            5 => c.brightness = c.brightness.saturating_sub(5),
                                            7 => c.leds = c.leds.saturating_sub(1).max(1),
                                            _ => {}
                                        }
                                        c.clamp_to_canvas();
                                        this.layout_dirty = true;
                                        cx.notify();
                                    }
                                }))
                                .text_size(px(12.5))
                                .text_color(text_lo())
                                .child("−"),
                        )
                        .child(
                            div()
                                .w(px(34.))
                                .flex()
                                .justify_center()
                                .text_size(px(12.))
                                .text_color(if enabled { text_hi() } else { text_dim() })
                                .child(value),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("pi-{id_pfx}")))
                                .w(px(20.))
                                .h_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor(CursorStyle::PointingHand)
                                .hover(|s| s.bg(row_hover()))
                                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                                    if field == 6 {
                                        this.layout_cfg.brightness =
                                            (this.layout_cfg.brightness + 5).min(100);
                                        this.layout_dirty = true;
                                        cx.notify();
                                        return;
                                    }
                                    if let Some(c) = this.selected_comp_mut() {
                                        match field {
                                            0 => c.x += step,
                                            1 => c.y += step,
                                            2 => c.w += step,
                                            3 => c.h += step,
                                            4 => c.rotation += step,
                                            5 => c.brightness = (c.brightness + 5).min(100),
                                            7 => c.leds = (c.leds + 1).min(256),
                                            _ => {}
                                        }
                                        c.clamp_to_canvas();
                                        this.layout_dirty = true;
                                        cx.notify();
                                    }
                                }))
                                .text_size(px(12.5))
                                .text_color(text_lo())
                                .child("+"),
                        ),
                )
                .into_any_element()
        };

        let quick_btn = |id: &'static str,
                         label: &'static str,
                         active: bool,
                         action: u8,
                         cx: &mut Context<Self>|
         -> AnyElement {
            div()
                .id(id)
                .px(px(8.))
                .h(px(22.))
                .rounded(px(3.))
                .bg(if active { row_active() } else { input_bg() })
                .border_1()
                .border_color(if active { cyan() } else { divider() })
                .flex()
                .items_center()
                .justify_center()
                .cursor(CursorStyle::PointingHand)
                .hover(|s| s.bg(row_hover()))
                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                    if let Some(c) = this.selected_comp_mut() {
                        match action {
                            0 => c.flip_x = !c.flip_x,
                            1 => c.flip_y = !c.flip_y,
                            2 => c.rotation = (c.rotation + 90.0).rem_euclid(360.0),
                            3 => c.reverse = !c.reverse,
                            4 => {
                                c.shape = match c.shape {
                                    PlacementShape::Line => PlacementShape::Ring,
                                    PlacementShape::Ring => PlacementShape::Grid,
                                    PlacementShape::Grid => PlacementShape::Line,
                                }
                            }
                            _ => {}
                        }
                        this.layout_dirty = true;
                        cx.notify();
                    }
                }))
                .text_size(px(11.5))
                .text_color(if active { text_hi() } else { text_mid() })
                .child(label)
                .into_any_element()
        };

        let has_sel = sel_comp.is_some();
        let px_v = prop_stepper(
            "x",
            "X",
            sel_comp
                .as_ref()
                .map(|c| format!("{:.0}", c.x))
                .unwrap_or_else(|| "—".into()),
            has_sel,
            0,
            4.0,
            cx,
        );
        let py_v = prop_stepper(
            "y",
            "Y",
            sel_comp
                .as_ref()
                .map(|c| format!("{:.0}", c.y))
                .unwrap_or_else(|| "—".into()),
            has_sel,
            1,
            4.0,
            cx,
        );
        let pw_v = prop_stepper(
            "w",
            "W",
            sel_comp
                .as_ref()
                .map(|c| format!("{:.0}", c.w))
                .unwrap_or_else(|| "—".into()),
            has_sel,
            2,
            6.0,
            cx,
        );
        let ph_v = prop_stepper(
            "h",
            "H",
            sel_comp
                .as_ref()
                .map(|c| format!("{:.0}", c.h))
                .unwrap_or_else(|| "—".into()),
            has_sel,
            3,
            6.0,
            cx,
        );
        let pr_v = prop_stepper(
            "rot",
            "Rot",
            sel_comp
                .as_ref()
                .map(|c| format!("{:.0}°", c.rotation))
                .unwrap_or_else(|| "—".into()),
            has_sel,
            4,
            15.0,
            cx,
        );
        let pb_v = prop_stepper(
            "dbri",
            "Bri",
            sel_comp
                .as_ref()
                .map(|c| format!("{}%", c.brightness))
                .unwrap_or_else(|| "—".into()),
            has_sel,
            5,
            5.0,
            cx,
        );
        let leds_v = prop_stepper(
            "leds",
            "LEDs",
            sel_comp
                .as_ref()
                .map(|c| format!("{}", c.leds))
                .unwrap_or_else(|| "—".into()),
            has_sel,
            7,
            1.0,
            cx,
        );
        let gl_bri = prop_stepper(
            "lbri",
            "Layout Bri",
            format!("{}%", self.layout_cfg.brightness),
            true,
            6,
            5.0,
            cx,
        );

        let btn_fh = quick_btn(
            "q-fh",
            "Flip H",
            sel_comp.as_ref().map(|c| c.flip_x).unwrap_or(false),
            0,
            cx,
        );
        let btn_fv = quick_btn(
            "q-fv",
            "Flip V",
            sel_comp.as_ref().map(|c| c.flip_y).unwrap_or(false),
            1,
            cx,
        );
        let btn_r90 = quick_btn("q-r90", "Rot 90°", false, 2, cx);
        let btn_rev = quick_btn(
            "q-rev",
            "Reverse",
            sel_comp.as_ref().map(|c| c.reverse).unwrap_or(false),
            3,
            cx,
        );
        let btn_shp = quick_btn(
            "q-shp",
            sel_comp
                .as_ref()
                .map(|c| c.shape.label())
                .unwrap_or("Shape"),
            false,
            4,
            cx,
        );

        let btn_center = div()
            .id("q-center")
            .px(px(8.))
            .h(px(22.))
            .rounded(px(3.))
            .bg(input_bg())
            .border_1()
            .border_color(divider())
            .flex()
            .items_center()
            .justify_center()
            .cursor(CursorStyle::PointingHand)
            .hover(|s| s.bg(row_hover()))
            .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                if let Some(c) = this.selected_comp_mut() {
                    c.x = ((CANVAS_W as f32 - c.w) * 0.5).round();
                    c.y = ((CANVAS_H as f32 - c.h) * 0.5).round();
                    c.clamp_to_canvas();
                    this.layout_dirty = true;
                    cx.notify();
                }
            }))
            .text_size(px(11.5))
            .text_color(text_mid())
            .child("Center");

        let btn_dup = div()
            .id("q-dup")
            .px(px(8.))
            .h(px(22.))
            .rounded(px(3.))
            .bg(input_bg())
            .border_1()
            .border_color(divider())
            .flex()
            .items_center()
            .justify_center()
            .cursor(CursorStyle::PointingHand)
            .hover(|s| s.bg(row_hover()))
            .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                let Some((ck, cid)) = this.selected_comp.clone() else {
                    return;
                };
                if let Some(list) = this.layout_cfg.components.get_mut(&ck) {
                    if let Some(src) = list.iter().find(|c| c.id == cid).cloned() {
                        let mut clone = src;
                        clone.id = format!("dup-{}-{}", list.len() + 1, clone.leds);
                        clone.x += 12.0;
                        clone.y += 10.0;
                        clone.clamp_to_canvas();
                        let new_id = clone.id.clone();
                        list.push(clone);
                        this.selected_comp = Some((ck, new_id));
                        this.layout_dirty = true;
                        cx.notify();
                    }
                }
            }))
            .text_size(px(11.5))
            .text_color(text_mid())
            .child("Duplicate");

        let bottom_bar = div()
            .flex_none()
            .w_full()
            .bg(panel_bg())
            .border_t_1()
            .border_color(divider())
            .px(px(14.))
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if has_sel { text_hi() } else { text_lo() })
                                    .child(
                                        sel_comp
                                            .as_ref()
                                            .map(|c| c.name.clone())
                                            .unwrap_or_else(|| "No Component Selected".into()),
                                    ),
                            )
                            .when_some(sel_comp.as_ref(), |el, c| {
                                el.child(inline_tag(format!("{} LEDs", c.leds), text_mid()))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.))
                            .child(btn_shp)
                            .child(btn_fh)
                            .child(btn_fv)
                            .child(btn_r90)
                            .child(btn_rev)
                            .child(btn_center)
                            .child(btn_dup),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(12.))
                    .child(px_v)
                    .child(py_v)
                    .child(pw_v)
                    .child(ph_v)
                    .child(pr_v)
                    .child(pb_v)
                    .child(leds_v)
                    .child(div().flex_1())
                    .child(gl_bri),
            );

        // --- Right sidebar: Presets + Device / Channel Component Tree ------
        let preset_names: Vec<String> = self.layout_store.presets.keys().cloned().collect();
        let mut preset_pills = Vec::new();
        for name in &preset_names {
            let active = self.layout_store.active == *name;
            let n_click = name.clone();
            preset_pills.push(
                div()
                    .id(SharedString::from(format!("preset-{name}")))
                    .px(px(8.))
                    .h(px(22.))
                    .rounded(px(3.))
                    .bg(if active { row_active() } else { input_bg() })
                    .border_1()
                    .border_color(if active { cyan() } else { divider() })
                    .flex()
                    .items_center()
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.bg(row_hover()))
                    .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                        this.switch_preset(n_click.clone(), cx);
                    }))
                    .text_size(px(11.5))
                    .text_color(if active { text_hi() } else { text_lo() })
                    .child(name.clone())
                    .into_any_element(),
            );
        }

        let mut tree_rows = Vec::new();
        let mut last_dev = String::new();
        for ch in &channels {
            if ch.device_name != last_dev {
                last_dev = ch.device_name.clone();
                tree_rows.push(
                    div()
                        .w_full()
                        .px(px(10.))
                        .pt(px(9.))
                        .pb(px(4.))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(text_hi())
                        .child(ch.device_name.clone())
                        .into_any_element(),
                );
            }
            let ck_add = ch.config_key.clone();
            let ch_leds = ch.leds;
            let ch_name = ch.channel_name.clone();
            tree_rows.push(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(3.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(
                                if self
                                    .layout_cfg
                                    .components
                                    .get(&ch.config_key)
                                    .map(|v| v.iter().map(|c| c.leds).sum::<usize>())
                                    .unwrap_or(0)
                                    > ch.leds
                                {
                                    amber()
                                } else {
                                    text_lo()
                                },
                            )
                            .child(format!(
                                "{} · {}/{} LEDs",
                                ch.channel_name,
                                self.layout_cfg
                                    .components
                                    .get(&ch.config_key)
                                    .map(|v| v.iter().map(|c| c.leds).sum::<usize>())
                                    .unwrap_or(0),
                                ch.leds
                            )),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("add-c-{ck_add}")))
                            .px(px(5.))
                            .rounded(px(3.))
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(row_hover()).text_color(text_hi()))
                            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                                this.picker_channel =
                                    Some((ck_add.clone(), ch_name.clone(), ch_leds));
                                this.picker_query.clear();
                                window.focus(&this.picker_focus, cx);
                                cx.notify();
                            }))
                            .text_size(px(12.))
                            .text_color(text_lo())
                            .child("+ Add"),
                    )
                    .into_any_element(),
            );

            if let Some(comps) = self.layout_cfg.components.get(&ch.config_key) {
                let can_remove = comps.len() > 1;
                for comp in comps {
                    let ck = ch.config_key.clone();
                    let cid = comp.id.clone();
                    let cid_rm = comp.id.clone();
                    let ck_rm = ch.config_key.clone();
                    let is_sel = selected
                        .as_ref()
                        .map(|(sck, scid)| sck == &ck && scid == &cid)
                        .unwrap_or(false);
                    tree_rows.push(
                        div()
                            .id(SharedString::from(format!("comp-{ck}-{cid}")))
                            .relative()
                            .mx(px(8.))
                            .mb(px(3.))
                            .px(px(9.))
                            .py(px(6.))
                            .rounded(px(4.))
                            .bg(if is_sel { row_selected() } else { canvas_bg() })
                            .border_1()
                            .border_color(if is_sel { amber() } else { divider() })
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| {
                                if is_sel {
                                    s.bg(row_selected())
                                } else {
                                    s.bg(row_hover())
                                }
                            })
                            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                                this.selected_comp = Some((ck.clone(), cid.clone()));
                                cx.notify();
                            }))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(if is_sel { text_hi() } else { text_mid() })
                                            .truncate()
                                            .child(comp.name.clone()),
                                    )
                                    .child(div().text_size(px(11.)).text_color(text_lo()).child(
                                        format!(
                                            "{} LEDs · {}",
                                            comp.leds,
                                            if comp.coords.is_empty() {
                                                comp.shape.label()
                                            } else {
                                                "Mapped"
                                            }
                                        ),
                                    )),
                            )
                            .when(can_remove, |el| {
                                el.child(
                                    div()
                                        .id(SharedString::from(format!("rm-{ck_rm}-{cid_rm}")))
                                        .px(px(4.))
                                        .text_size(px(12.5))
                                        .text_color(text_dim())
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(|s| s.text_color(coral()))
                                        .on_click(cx.listener(
                                            move |this, _: &gpui::ClickEvent, _w, cx| {
                                                if let Some(list) =
                                                    this.layout_cfg.components.get_mut(&ck_rm)
                                                {
                                                    list.retain(|c| c.id != cid_rm);
                                                    this.selected_comp = this.first_comp();
                                                    this.layout_dirty = true;
                                                    cx.notify();
                                                }
                                            },
                                        ))
                                        .child("×"),
                                )
                            })
                            .into_any_element(),
                    );
                }
            }
        }

        let right_sidebar = if let Some((ck_pick, ch_pick_name, ch_pick_leds)) =
            self.picker_channel.clone()
        {
            let pf = self.picker_focus.clone();
            let spec_rows: Vec<AnyElement> = Vec::new();


            let ck_custom = ck_pick.clone();
            div()
                .w(px(286.))
                .flex_none()
                .h_full()
                .bg(side_bg())
                .border_l_1()
                .border_color(divider())
                .flex()
                .flex_col()
                .child(
                    div()
                        .p(px(10.))
                        .border_b_1()
                        .border_color(divider())
                        .flex()
                        .flex_col()
                        .gap(px(7.))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(text_hi())
                                        .child(format!("Add to {ch_pick_name}")),
                                )
                                .child(
                                    div()
                                        .id("picker-close")
                                        .px(px(5.))
                                        .text_size(px(12.))
                                        .text_color(text_lo())
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(|s| s.text_color(text_hi()))
                                        .on_click(cx.listener(
                                            |this, _: &gpui::ClickEvent, _w, cx| {
                                                this.picker_channel = None;
                                                this.picker_query.clear();
                                                cx.notify();
                                            },
                                        ))
                                        .child("×"),
                                ),
                        )
                        .child(
                            div()
                                .id("picker-search")
                                .track_focus(&pf)
                                .h(px(26.))
                                .px(px(8.))
                                .rounded(px(4.))
                                .bg(input_bg())
                                .border_1()
                                .border_color(cyan())
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.))
                                .cursor(CursorStyle::IBeam)
                                .on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                                    window.focus(&this.picker_focus, cx);
                                    cx.notify();
                                }))
                                .on_key_down(cx.listener(|this, e: &KeyDownEvent, _w, cx| {
                                    this.handle_picker_key(e, cx);
                                }))
                                .child(search_icon(text_lo()))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .text_size(px(12.))
                                        .text_color(if self.picker_query.is_empty() {
                                            text_dim()
                                        } else {
                                            text_hi()
                                        })
                                        .truncate()
                                        .child(if self.picker_query.is_empty() {
                                            SharedString::from("Search fans, strips, brands...")
                                        } else {
                                            SharedString::from(format!("{}|", self.picker_query))
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .id("picker-custom-strip")
                                .h(px(24.))
                                .rounded(px(4.))
                                .bg(input_bg())
                                .border_1()
                                .border_color(divider())
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor(CursorStyle::PointingHand)
                                .hover(|s| s.bg(row_hover()))
                                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                                    let list = this
                                        .layout_cfg
                                        .components
                                        .entry(ck_custom.clone())
                                        .or_default();
                                    if wave_core::layout::is_placeholder(list) {
                                        list.clear();
                                    }
                                    let new_idx = list.len() + 1;
                                    let used: usize = list.iter().map(|c| c.leds).sum();
                                    let rem = ch_pick_leds.saturating_sub(used).max(12);
                                    let new_id = format!("strip-{new_idx}");
                                    list.push(ComponentPlacement {
                                        id: new_id.clone(),
                                        name: format!("Custom Strip {new_idx}"),
                                        leds: rem,
                                        x: 24.0 + (new_idx as f32 * 8.0) % 120.0,
                                        y: 24.0 + (new_idx as f32 * 10.0) % 100.0,
                                        w: 80.0,
                                        h: 18.0,
                                        rotation: 0.0,
                                        shape: PlacementShape::Line,
                                        reverse: false,
                                        flip_x: false,
                                        flip_y: false,
                                        brightness: 100,
                                        coords: Vec::new(),
                                    });
                                    this.selected_comp = Some((ck_custom.clone(), new_id));
                                    this.picker_channel = None;
                                    this.picker_query.clear();
                                    this.layout_dirty = true;
                                    cx.notify();
                                }))
                                .text_size(px(11.5))
                                .text_color(text_mid())
                                .child("+ Custom strip"),
                        ),
                )
                .child(
                    div()
                        .id("picker-spec-scroll")
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .children(spec_rows),
                )
        } else {
            div()
                .w(px(286.))
                .flex_none()
                .h_full()
                .bg(side_bg())
                .border_l_1()
                .border_color(divider())
                .flex()
                .flex_col()
                .child(
                    div()
                        .p(px(10.))
                        .border_b_1()
                        .border_color(divider())
                        .flex()
                        .flex_col()
                        .gap(px(7.))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(text_hi())
                                        .child("Layouts"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .id("preset-new")
                                                .px(px(6.))
                                                .h(px(20.))
                                                .rounded(px(3.))
                                                .bg(input_bg())
                                                .border_1()
                                                .border_color(divider())
                                                .flex()
                                                .items_center()
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(|s| s.bg(row_hover()))
                                                .on_click(cx.listener(
                                                    |this, _: &gpui::ClickEvent, _w, cx| {
                                                        let n = this.layout_store.presets.len() + 1;
                                                        let name = format!("Preset {n}");
                                                        this.layout_store.presets.insert(
                                                            name.clone(),
                                                            this.layout_cfg.clone(),
                                                        );
                                                        this.layout_store.active = name;
                                                        this.layout_dirty = false;
                                                        this.runtime.send(
                                                            Command::UpdateLayoutStore(
                                                                this.layout_store.clone(),
                                                            ),
                                                        );
                                                        cx.notify();
                                                    },
                                                ))
                                                .text_size(px(11.))
                                                .text_color(text_mid())
                                                .child("+ New"),
                                        )
                                        .when(self.layout_store.presets.len() > 1, |el| {
                                            el.child(
                                                div()
                                                    .id("preset-del")
                                                    .px(px(6.))
                                                    .h(px(20.))
                                                    .rounded(px(3.))
                                                    .bg(input_bg())
                                                    .border_1()
                                                    .border_color(divider())
                                                    .flex()
                                                    .items_center()
                                                    .cursor(CursorStyle::PointingHand)
                                                    .hover(|s| s.bg(row_hover()))
                                                    .on_click(cx.listener(
                                                        |this, _: &gpui::ClickEvent, _w, cx| {
                                                            let cur =
                                                                this.layout_store.active.clone();
                                                            this.layout_store.presets.remove(&cur);
                                                            if let Some(first) = this
                                                                .layout_store
                                                                .presets
                                                                .keys()
                                                                .next()
                                                                .cloned()
                                                            {
                                                                this.layout_store.active = first;
                                                                this.layout_cfg = this
                                                                    .layout_store
                                                                    .active_config();
                                                                this.selected_comp =
                                                                    this.first_comp();
                                                                this.runtime.send(
                                                                    Command::UpdateLayoutStore(
                                                                        this.layout_store.clone(),
                                                                    ),
                                                                );
                                                            }
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .text_size(px(11.))
                                                    .text_color(coral())
                                                    .child("Del"),
                                            )
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(4.))
                                .children(preset_pills),
                        ),
                )
                .child(
                    div()
                        .id("layout-tree-scroll")
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .pb(px(10.))
                        .children(tree_rows),
                )
                .child(self.layout_actions(cx))
        };

        div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .bg(canvas_bg())
            .flex()
            .flex_row()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(40.))
                            .flex_none()
                            .px(px(14.))
                            .border_b_1()
                            .border_color(divider())
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(px(16.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(text_hi())
                                            .child("Layout"),
                                    )
                                    .when(self.layout_dirty, |el| {
                                        el.child(inline_tag("Unsaved", amber()))
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(text_lo())
                                    .child(if is_live {
                                        "Live preview · drag · arrows nudge"
                                    } else {
                                        "Run an effect for live preview · drag · arrows nudge"
                                    })
                            )
                            .child(
                                div()
                                    .id("layout-snap-btn")
                                    .ml(px(8.))
                                    .px(px(7.))
                                    .h(px(22.))
                                    .rounded(px(3.))
                                    .bg(input_bg())
                                    .border_1()
                                    .border_color(if self.state.snap_grid > 0 {
                                        cyan()
                                    } else {
                                        divider()
                                    })
                                    .flex()
                                    .items_center()
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(row_hover()))
                                    .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                                        this.state.snap_grid = match this.state.snap_grid {
                                            0 => 5,
                                            5 => 10,
                                            10 => 20,
                                            _ => 0,
                                        };
                                        this.state.save();
                                        cx.notify();
                                    }))
                                    .text_size(px(11.5))
                                    .text_color(if self.state.snap_grid > 0 {
                                        cyan()
                                    } else {
                                        text_lo()
                                    })
                                    .child(if self.state.snap_grid == 0 {
                                        "Snap: Off".to_string()
                                    } else {
                                        format!("Snap: {}px", self.state.snap_grid)
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.))
                            .w_full()
                            .p(px(12.))
                            .child({
                                let area = self.canvas_area.clone();
                                let seen = self.canvas_area.get().size;
                                let (aw, ah): (f32, f32) = (seen.width.into(), seen.height.into());
                                let width = aw.min(ah * CANVAS_W as f32 / CANVAS_H as f32);
                                div()
                                    .size_full()
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        canvas(
                                            move |bounds, _w, _cx| area.set(bounds),
                                            |_, _, _, _| (),
                                        )
                                        .absolute()
                                        .size_full(),
                                    )
                                    .child(if has_photo && width > 50.0 {
                                        div()
                                            .w(px(width))
                                            .h(px(width * CANVAS_H as f32 / CANVAS_W as f32))
                                            .child(canvas_interactive)
                                    } else {
                                        div().size_full().child(canvas_interactive)
                                    })
                            }),
                    )
                    .child(bottom_bar),
            )
            .child(right_sidebar)
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // View 2: Performance (Argus Screenshot 2 master-detail!)
    // -----------------------------------------------------------------------

    fn performance_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let fps_vals: Vec<f32> = self.fps_hist.iter().copied().collect();
        let sample_vals: Vec<f32> = self.sample_hist.iter().copied().collect();
        let max_sample = sample_vals.iter().copied().fold(2.0f32, f32::max);
        let is_live = self.running.is_some();
        let cpu_vals: Vec<f32> = self.cpu_hist.iter().copied().collect();
        let memory_vals: Vec<f32> = self.memory_hist.iter().copied().collect();
        // Round scales, so a flat line does not fill the whole box.
        let cpu_max = (cpu_vals.iter().copied().fold(0.0f32, f32::max) / 5.0).ceil() * 5.0;
        let cpu_max = cpu_max.max(5.0);
        let memory_max = (memory_vals.iter().copied().fold(0.0f32, f32::max) / 200.0).ceil() * 200.0;
        let memory_max = memory_max.max(200.0);
        let measured = !cpu_vals.is_empty();
        let cpu_title = if measured {
            format!("Wave CPU · {:.1}%", self.usage.cpu_percent)
        } else {
            "Wave CPU · measuring…".to_string()
        };
        let memory_title = if measured {
            format!(
                "Wave memory · {:.0} MB (effect browser {:.0} MB)",
                self.usage.memory_mb, self.usage.browser_mb
            )
        } else {
            "Wave memory · measuring…".to_string()
        };

        // Left thumbnail selector list (matching Argus Performance sidebar)
        let mut thumbs = Vec::new();
        let engine_sel = self.perf_target == 0;
        thumbs.push(
            div()
                .id("perf-thumb-0")
                .w_full()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(4.))
                .bg(if engine_sel {
                    row_selected()
                } else {
                    rgba(0x00000000)
                })
                .cursor(CursorStyle::PointingHand)
                .hover(move |s| {
                    if engine_sel {
                        s.bg(row_selected())
                    } else {
                        s.bg(row_hover())
                    }
                })
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                    this.perf_target = 0;
                    cx.notify();
                }))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(text_hi())
                                .child("Engine"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(text_lo())
                                .truncate()
                                .child(if is_live {
                                    format!(
                                        "{:.0} fps · {:.2} ms",
                                        self.stats.fps, self.stats.sample_ms
                                    )
                                } else {
                                    "Idle".to_string()
                                }),
                        ),
                )
                .child(
                    div()
                        .w(px(52.))
                        .h(px(28.))
                        .bg(input_bg())
                        .border_1()
                        .border_color(divider())
                        .child(area_chart(
                            fps_vals.clone(),
                            (self.fps_cap as f32).max(60.0),
                            cyan(),
                            cyan_fill(),
                            false,
                        )),
                )
                .into_any_element(),
        );

        for (i, d) in self.devices.iter().enumerate() {
            let idx = i + 1;
            let sel = self.perf_target == idx;
            let col = match i % 3 {
                0 => lavender(),
                1 => sage(),
                _ => amber(),
            };
            let fill = match i % 3 {
                0 => lavender_fill(),
                1 => rgba(0x4BB98426),
                _ => amber_fill(),
            };
            thumbs.push(
                div()
                    .id(SharedString::from(format!("perf-thumb-{idx}")))
                    .w_full()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(4.))
                    .bg(if sel {
                        row_selected()
                    } else {
                        rgba(0x00000000)
                    })
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| {
                        if sel {
                            s.bg(row_selected())
                        } else {
                            s.bg(row_hover())
                        }
                    })
                    .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                        this.perf_target = idx;
                        cx.notify();
                    }))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(if sel { text_hi() } else { text_mid() })
                                    .truncate()
                                    .child(d.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(text_lo())
                                    .truncate()
                                    .child(format!("{} LEDs", d.leds)),
                            ),
                    )
                    .child(
                        div()
                            .w(px(52.))
                            .h(px(28.))
                            .bg(input_bg())
                            .border_1()
                            .border_color(divider())
                            .child(area_chart(
                                if is_live { fps_vals.clone() } else { vec![] },
                                (self.fps_cap as f32).max(60.0),
                                col,
                                fill,
                                false,
                            )),
                    )
                    .into_any_element(),
            );
        }

        let (header_title, header_sub) = if self.perf_target == 0 {
            (
                "Engine".to_string(),
                format!(
                    "{} devices · {} LED slots",
                    self.devices.len(),
                    self.total_leds()
                ),
            )
        } else if let Some(d) = self.devices.get(self.perf_target - 1) {
            (d.name.clone(), d.source.clone())
        } else {
            ("Engine".to_string(), String::new())
        };

        let kv_row = |k: &'static str, v: String| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .py(px(2.5))
                .child(
                    div()
                        .w(px(150.))
                        .text_size(px(12.5))
                        .text_color(text_lo())
                        .child(k),
                )
                .child(div().text_size(px(12.5)).text_color(text_hi()).child(v))
                .into_any_element()
        };

        div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .bg(canvas_bg())
            .flex()
            .flex_row()
            .child(
                div()
                    .w(px(210.))
                    .flex_none()
                    .h_full()
                    .bg(canvas_bg())
                    .border_r_1()
                    .border_color(divider())
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(4.))
                            .text_size(px(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_hi())
                            .child("Performance"),
                    )
                    .children(thumbs),
            )
            .child(
                div()
                    .id("perf-main-scroll")
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .overflow_y_scroll()
                    .p(px(18.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .text_size(px(20.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(text_hi())
                                            .child(header_title),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(text_lo())
                                    .child(header_sub),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .bg(panel_bg())
                            .border_t_1()
                            .border_b_1()
                            .border_color(divider())
                            .px(px(14.))
                            .py(px(12.))
                            .flex()
                            .flex_row()
                            .gap(px(14.))
                            .child(self.big_chart_box(
                                cpu_title,
                                format!("{cpu_max:.0}%"),
                                area_chart(cpu_vals, cpu_max, cyan(), cyan_fill(), true),
                            ))
                            .child(self.big_chart_box(
                                memory_title,
                                format!("{memory_max:.0} MB"),
                                area_chart(
                                    memory_vals,
                                    memory_max,
                                    lavender(),
                                    lavender_fill(),
                                    true,
                                ),
                            )),
                    )
                    // Flat section 1: Details
                    .child(
                        div()
                            .w_full()
                            .bg(panel_bg())
                            .border_t_1()
                            .border_b_1()
                            .border_color(divider())
                            .px(px(14.))
                            .py(px(10.))
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .mb(px(2.))
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(text_mid())
                                    .child("Runtime details"),
                            )
                            .child(kv_row(
                                "Active effect",
                                self.running
                                    .as_ref()
                                    .map(|r| r.title.clone())
                                    .unwrap_or_else(|| "None".to_string()),
                            ))
                            .child(kv_row("Target frame cap", format!("{} Hz", self.fps_cap)))
                            .child(kv_row("Layout canvas", "320 × 200 px".to_string()))
                            .child(kv_row("Total LED slots", format!("{}", self.total_leds()))),
                    )
                    // Flat section 2: Large gridded real vector charts!
                    .child(
                        div()
                            .w_full()
                            .bg(panel_bg())
                            .border_t_1()
                            .border_b_1()
                            .border_color(divider())
                            .px(px(14.))
                            .py(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(text_mid())
                                            .child("Frame pacing & latency charts"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(text_lo())
                                            .child("Last 60 samples"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(px(14.))
                                    .child(self.big_chart_box(
                                        "Frame rate",
                                        format!("{} fps", self.fps_cap),
                                        area_chart(
                                            fps_vals,
                                            (self.fps_cap as f32).max(60.0),
                                            cyan(),
                                            cyan_fill(),
                                            true,
                                        ),
                                    ))
                                    .child(self.big_chart_box(
                                        "Effect render + sample",
                                        format!("{:.1} ms", max_sample),
                                        area_chart(
                                            sample_vals,
                                            max_sample,
                                            lavender(),
                                            lavender_fill(),
                                            true,
                                        ),
                                    )),
                            ),
                    )
                    // Flat section 3: IPC decode + Output ribbon
                    .child(
                        div()
                            .w_full()
                            .bg(panel_bg())
                            .border_t_1()
                            .border_b_1()
                            .border_color(divider())
                            .px(px(14.))
                            .py(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(text_mid())
                                    .child("Buffer output"),
                            )
                            .child(
                                div()
                                    .mt(px(4.))
                                    .w_full()
                                    .h(px(28.))
                                    .border_1()
                                    .border_color(divider())
                                    .child(led_ribbon(self.preview.clone(), is_live)),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn big_chart_box(
        &self,
        title: impl Into<SharedString>,
        max_label: String,
        chart: AnyElement,
    ) -> AnyElement {
        div()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .text_size(px(11.5))
                    .text_color(text_lo())
                    .child(title.into())
                    .child(max_label),
            )
            .child(
                div()
                    .w_full()
                    .h(px(132.))
                    .bg(input_bg())
                    .border_1()
                    .border_color(divider())
                    .child(chart),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .text_size(px(11.))
                    .text_color(text_dim())
                    .child("60 samples")
                    .child("0"),
            )
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // View 3: Devices (flat full-bleed table with heatbars)
    // -----------------------------------------------------------------------

    /// The colours one device is being sent, thinned to what a small bar can
    /// show.
    fn device_colours(&self, key: &str) -> Vec<Rgb> {
        let mine: Vec<Rgb> = self
            .layout_channels
            .iter()
            .filter(|c| c.device_key == key)
            .filter_map(|c| self.preview_leds.get(c.slot_start..c.slot_start + c.leds))
            .flatten()
            .copied()
            .collect();
        let step = mine.len().div_ceil(24).max(1);
        mine.into_iter().step_by(step).collect()
    }

    /// Applies a change to a port's devices to every preset: what is plugged in
    /// does not depend on the preset.
    fn change_ports(&mut self, cx: &mut Context<Self>, change: impl Fn(&mut LayoutConfig)) {
        change(&mut self.layout_cfg);
        for preset in self.layout_store.presets.values_mut() {
            change(preset);
        }
        self.save_active_preset(cx);
    }

    /// Starts typing into an added device's name or LED count.
    fn start_typing(
        &mut self,
        port: String,
        id: String,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.typing = Some(Typing {
            port,
            id,
            name: name.is_some(),
            text: name.unwrap_or_default(),
            fresh: true,
        });
        window.focus(&self.type_focus, cx);
        cx.notify();
    }

    /// A key pressed while typing. What is typed takes effect at once.
    fn typing_key(&mut self, e: &KeyDownEvent, max: usize, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &e.keystroke;
        let Some(typing) = self.typing.as_mut() else {
            return;
        };
        if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform {
            return;
        }
        cx.stop_propagation();
        match ks.key.as_str() {
            "enter" | "escape" | "tab" => {
                self.typing = None;
                window.focus(&self.root_focus, cx);
                cx.notify();
                return;
            }
            "backspace" => {
                typing.text.pop();
                typing.fresh = false;
            }
            key => {
                let typed = if key == "space" {
                    Some(" ")
                } else {
                    ks.key_char.as_deref()
                };
                let Some(ch) = typed.and_then(|t| {
                    let mut chars = t.chars();
                    chars.next().filter(|_| chars.next().is_none())
                }) else {
                    return;
                };
                let fits = if typing.name {
                    !ch.is_control() && (typing.fresh || typing.text.chars().count() < 40)
                } else {
                    ch.is_ascii_digit() && (typing.fresh || typing.text.len() < 4)
                };
                if !fits {
                    return;
                }
                if typing.fresh {
                    typing.text.clear();
                    typing.fresh = false;
                }
                typing.text.push(ch);
            }
        }
        let (port, id, name) = (typing.port.clone(), typing.id.clone(), typing.name);
        let text = typing.text.clone();
        if name {
            self.change_ports(cx, |cfg| cfg.rename_port_device(&port, &id, &text));
        } else {
            let current = self
                .layout_cfg
                .port_devices(&port)
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.leds);
            let typed = text.parse::<usize>().ok().filter(|&n| n > 0);
            if let (Some(typed), Some(current)) = (typed, current) {
                let change = typed as isize - current as isize;
                self.change_ports(cx, |cfg| cfg.resize_port_device(&port, &id, change, max));
            }
        }
        cx.notify();
    }

    /// A value on the Devices page that turns into a text field when clicked.
    /// `name` is set for a name, which starts out as it is.
    #[allow(clippy::too_many_arguments)]
    fn typed_chip(
        &self,
        port: &str,
        id: &str,
        name: Option<&str>,
        shown: String,
        max: usize,
        typing: bool,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let is_name = name.is_some();
        let now = self
            .typing
            .as_ref()
            .filter(|t| typing && t.port == port && t.id == id && t.name == is_name);
        let label = match now {
            Some(t) if is_name => format!("{}|", t.text),
            Some(t) if !t.text.is_empty() => format!("{}| LEDs", t.text),
            _ => shown,
        };
        let kind = if is_name { "name" } else { "count" };
        let (port, id, name) = (port.to_string(), id.to_string(), name.map(String::from));
        port_chip(format!("{kind}-{port}-{id}"))
            .max_w_full()
            .child(div().truncate().child(label))
            .when(now.is_some(), |chip| {
                chip.border_1()
                    .border_color(cyan())
                    .track_focus(&self.type_focus)
                    .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                        this.typing_key(e, max, window, cx)
                    }))
            })
            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                this.start_typing(port.clone(), id.clone(), name.clone(), window, cx)
            }))
    }

    /// Saves the added controllers, drops the layout entries of channels that
    /// are gone and restarts the devices.
    fn save_added(&mut self, gone: Option<String>, cx: &mut Context<Self>) {
        if let Some(prefix) = gone {
            self.change_ports(cx, |cfg| {
                cfg.components.retain(|key, _| !key.starts_with(&prefix))
            });
        }
        self.state.save();
        self.runtime
            .send(Command::SetAdded(self.state.added_descriptors()));
        cx.notify();
    }

    /// Under an added controller: buttons for its channels and to remove it.
    fn added_row(&self, device: &str, cx: &Context<Self>) -> Option<AnyElement> {
        let added = self.state.added.iter().find(|d| d.key() == device)?;
        let (id, count, max) = (added.id, added.channels, added.max_channels());
        let button = |name: &'static str, label: &'static str| {
            port_chip(format!("{name}-{id}")).child(label)
        };
        Some(
            div()
                .w_full()
                .pl(px(34.))
                .py(px(6.))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .w(px(150.))
                        .text_size(px(12.))
                        .text_color(text_lo())
                        .child(format!("{count} of {max} channels")),
                )
                .when(count < max, |row| {
                    row.child(button("add-channel", "+ Add channel").on_click(cx.listener(
                        move |this, _: &gpui::ClickEvent, _w, cx| {
                            if let Some(d) = this.state.added.iter_mut().find(|d| d.id == id) {
                                d.channels += 1;
                            }
                            this.save_added(None, cx);
                        },
                    )))
                })
                .when(count > 0, |row| {
                    row.child(
                        button("drop-channel", "Remove last channel").on_click(cx.listener(
                            move |this, _: &gpui::ClickEvent, _w, cx| {
                                if let Some(d) = this.state.added.iter_mut().find(|d| d.id == id) {
                                    d.channels = d.channels.saturating_sub(1);
                                }
                                let gone = format!("added:{id}:Channel {count}");
                                this.save_added(Some(gone), cx);
                            },
                        )),
                    )
                })
                .child(button("drop-device", "Remove device").on_click(cx.listener(
                    move |this, _: &gpui::ClickEvent, _w, cx| {
                        this.state.added.retain(|d| d.id != id);
                        this.save_added(Some(format!("added:{id}:")), cx);
                    },
                )))
                .into_any_element(),
        )
    }

    /// Under a device: each of its ports, what is on it and buttons to add more.
    fn port_rows(
        &self,
        device: &str,
        can_flash: bool,
        typing: bool,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        const KINDS: [(&str, usize, PlacementShape); 4] = [
            ("Fan", 16, PlacementShape::Ring),
            ("Custom strip", 30, PlacementShape::Line),
            ("Ring", 12, PlacementShape::Ring),
            ("Matrix", 64, PlacementShape::Grid),
        ];
        const STEPS: [(&str, isize); 4] = [("-10", -10), ("-1", -1), ("+1", 1), ("+10", 10)];
        let chip = port_chip;
        self.layout_channels
            .iter()
            .filter(|c| c.device_key == device)
            .enumerate()
            .filter(|(_, c)| c.max_leds > 0)
            .map(|(channel, port)| {
                let key = port.config_key.clone();
                let max = port.max_leds;
                let added = self.layout_cfg.port_devices(&key);
                let used: usize = added.iter().map(|c| c.leds).sum();
                let devices: Vec<AnyElement> = added
                    .iter()
                    .map(|c| {
                        let steps = STEPS.iter().map(|&(label, step)| {
                            let (key, id) = (key.clone(), c.id.clone());
                            chip(format!("step-{key}-{id}-{label}"))
                                .child(label)
                                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                                    this.change_ports(cx, |cfg| {
                                        cfg.resize_port_device(&key, &id, step, max)
                                    });
                                }))
                        });
                        let (key, id) = (key.clone(), c.id.clone());
                        let count = self.typed_chip(
                            &key,
                            &id,
                            None,
                            format!("{} LEDs", c.leds),
                            max,
                            typing,
                            cx,
                        );
                        let name = self.typed_chip(
                            &key,
                            &id,
                            Some(&c.name),
                            c.name.clone(),
                            max,
                            typing,
                            cx,
                        );
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(div().w(px(140.)).flex().text_color(text_hi()).child(name))
                            .child(div().w(px(76.)).flex().child(count))
                            .children(steps)
                            .child(
                                chip(format!("remove-{key}-{id}"))
                                    .child("Remove")
                                    .on_click(cx.listener(
                                        move |this, _: &gpui::ClickEvent, _w, cx| {
                                            this.change_ports(cx, |cfg| {
                                                cfg.remove_port_device(&key, &id)
                                            });
                                        },
                                    )),
                            )
                            .into_any_element()
                    })
                    .collect();
                let adds = KINDS
                    .iter()
                    .filter(|_| used < max)
                    .map(|&(kind, leds, shape)| {
                        let key = key.clone();
                        let leds = leds.min(max - used);
                        chip(format!("add-{key}-{kind}"))
                            .child(format!("+ {kind}"))
                            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                                this.change_ports(cx, |cfg| {
                                    cfg.add_port_device(&key, kind, leds, shape)
                                });
                            }))
                    });
                div()
                    .w_full()
                    .pl(px(34.))
                    .pr(px(14.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(divider_subtle())
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .w(px(150.))
                                    .text_size(px(12.))
                                    .text_color(text_lo())
                                    .truncate()
                                    .child(port.channel_name.clone()),
                            )
                            .when(can_flash, |row| {
                                let device = port.device_key.clone();
                                row.child(chip(format!("flash-{key}")).child("Flash").on_click(
                                    cx.listener(move |this, _: &gpui::ClickEvent, _w, _cx| {
                                        this.runtime.send(Command::FlashChannel {
                                            key: device.clone(),
                                            channel,
                                        });
                                    }),
                                ))
                            })
                            .children(adds),
                    )
                    .children(devices)
                    .into_any_element()
            })
            .collect()
    }

    fn devices_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let typing = self.type_focus.is_focused(window);
        let rows: Vec<AnyElement> = self
            .devices
            .iter()
            .enumerate()
            .map(|(index, d)| {
                let manual = d.key.starts_with("added:");
                let off = self.state.is_off(&d.key);
                let failed = d.failed.is_some();
                let ports = self.port_rows(&d.key, !failed && !off && !manual, typing, cx);
                let key = d.key.clone();
                let flash_key = d.key.clone();
                let name = match &d.failed {
                    Some(why) => format!("{} — {why}", d.name),
                    None => d.name.clone(),
                };
                let kind_label = match d.kind.as_str() {
                    "lightingcontroller" => "Controller",
                    "ram" => "Memory",
                    "gpu" => "GPU",
                    "motherboard" => "Motherboard",
                    other => other,
                };
                let row = div()
                    .w_full()
                    .h(px(34.))
                    .px(px(14.))
                    .border_b_1()
                    .border_color(divider_subtle())
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(14.))
                    .hover(|s| s.bg(row_hover()))
                    .child(dot(if failed {
                        coral()
                    } else if off {
                        text_dim()
                    } else {
                        sage()
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(text_hi())
                            .truncate()
                            .child(name),
                    )
                    .child(
                        div()
                            .w(px(180.))
                            .flex_none()
                            .text_size(px(12.5))
                            .text_color(text_lo())
                            .truncate()
                            .child(d.source.clone()),
                    )
                    .child(
                        div()
                            .w(px(90.))
                            .flex_none()
                            .child(inline_tag(kind_label, text_mid())),
                    )
                    .child(
                        div()
                            .w(px(140.))
                            .flex_none()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(div().w(px(96.)).h(px(10.)).child(led_ribbon(
                                self.device_colours(&d.key),
                                !off && !failed && self.running.is_some(),
                            )))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(text_hi())
                                    .child(format!("{}", d.leds)),
                            ),
                    )
                    .child(
                        div()
                            .w(px(74.))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .text_size(px(12.5))
                            .text_color(if self.running.is_some() {
                                cyan()
                            } else {
                                text_dim()
                            })
                            .child(
                                self.stats
                                    .device_stats
                                    .iter()
                                    .find(|(k, _)| k == &d.key)
                                    .filter(|_| self.running.is_some())
                                    .map(|(_, t)| format!("{:.1} Hz", t.hz))
                                    .unwrap_or_else(|| "—".to_string()),
                            ),
                    )
                    .child(
                        div()
                            .w(px(74.))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .text_size(px(12.5))
                            .text_color(if self.running.is_some() {
                                text_hi()
                            } else {
                                text_dim()
                            })
                            .child(
                                self.stats
                                    .device_stats
                                    .iter()
                                    .find(|(k, _)| k == &d.key)
                                    .filter(|_| self.running.is_some())
                                    .map(|(_, t)| format!("{:.2} ms", t.write_ms))
                                    .unwrap_or_else(|| "—".to_string()),
                            ),
                    )
                    .child(
                        div()
                            .w(px(64.))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .text_size(px(12.5))
                            .text_color(
                                if off {
                                    text_dim()
                                } else if failed
                                    || self
                                    .stats
                                    .device_stats
                                    .iter()
                                    .find(|(k, _)| k == &d.key)
                                    .map(|(_, t)| t.errors)
                                    .unwrap_or(0)
                                        > 0
                                {
                                    coral()
                                } else {
                                    sage()
                                },
                            )
                            .child({
                                let errs = self
                                    .stats
                                    .device_stats
                                    .iter()
                                    .find(|(k, _)| k == &d.key)
                                    .map(|(_, t)| t.errors)
                                    .unwrap_or(0);
                                if failed {
                                    "Failed".to_string()
                                } else if d.key.starts_with("added:") {
                                    "No driver".to_string()
                                } else if off {
                                    "Off".to_string()
                                } else if errs > 0 {
                                    format!("Err ({errs})")
                                } else {
                                    "Online".to_string()
                                }
                            }),
                    )
                    .child(
                        device_button(("flash", index), "Flash", !failed && !off && !manual).on_click(
                            cx.listener(move |this, _: &gpui::ClickEvent, _w, _cx| {
                                this.runtime.send(Command::FlashDevice(flash_key.clone()));
                            }),
                        ),
                    )
                    .child(
                        device_button(("power", index), if off { "Off" } else { "On" }, !failed && !manual)
                            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                                if failed || manual {
                                    return;
                                }
                                let on = this.state.is_off(&key);
                                this.state.set_on(&key, on);
                                this.state.save();
                                this.runtime.send(Command::SetDeviceEnabled {
                                    key: key.clone(),
                                    on,
                                });
                                cx.notify();
                            })),
                    );
                div()
                    .w_full()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .child(row)
                    .children(self.added_row(&d.key, cx))
                    .children(ports)
                    .into_any_element()
            })
            .collect();

        div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .bg(canvas_bg())
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(44.))
                    .flex_none()
                    .px(px(14.))
                    .border_b_1()
                    .border_color(divider())
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_hi())
                            .child("Devices"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(12.))
                            .child(div().text_size(px(12.5)).text_color(text_lo()).child(format!(
                                "{} connected · {} LEDs",
                                self.devices.iter().filter(|d| d.failed.is_none()).count(),
                                self.total_leds()
                            )))
                            .children(MODELS.iter().filter(|&&(model, _)| {
                                // A detected one needs no adding by hand.
                                model != "Nollie 8"
                                    || !self.devices.iter().any(|d| d.key.starts_with("nollie:"))
                            }).map(|&(model, _)| {
                                port_chip(format!("add-device-{model}"))
                                    .child(format!("+ {model}"))
                                    .on_click(cx.listener(
                                        move |this, _: &gpui::ClickEvent, _w, cx| {
                                            this.state.add_device(model);
                                            this.save_added(None, cx);
                                        },
                                    ))
                            }))
                            .child(device_button(("rescan-devices", 0), "Rescan", true).on_click(
                                cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                                    this.error = None;
                                    this.runtime.send(Command::Rescan);
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(
                div()
                    .h(px(28.))
                    .flex_none()
                    .px(px(14.))
                    .border_b_1()
                    .border_color(divider())
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(14.))
                    .text_size(px(12.))
                    .text_color(text_lo())
                    .child(div().w(px(5.5)))
                    .child(div().flex_1().child("Device"))
                    .child(div().w(px(180.)).child("Transport"))
                    .child(div().w(px(90.)).child("Type"))
                    .child(div().w(px(110.)).child("LEDs"))
                    .child(div().w(px(74.)).flex().justify_end().child("Rate"))
                    .child(div().w(px(74.)).flex().justify_end().child("Write"))
                    .child(div().w(px(64.)).flex().justify_end().child("State"))
                    .child(div().w(px(52.)))
                    .child(div().w(px(52.))),
            )
            .child(
                div()
                    .id("devices-list-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .child(
                div()
                    .flex_none()
                    .p(px(14.))
                    .bg(panel_bg())
                    .border_t_1()
                    .border_color(divider())
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(text_lo())
                            .child("Hardware output buffer"),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(24.))
                            .border_1()
                            .border_color(divider())
                            .child(led_ribbon(self.preview.clone(), self.running.is_some())),
                    ),
            )
            .into_any_element()
    }

    fn drag_see_through(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let bar = self.see_through_bar.get();
        let width = f32::from(bar.size.width);
        if width > 0.0 {
            let part = ((f32::from(x) - f32::from(bar.origin.x)) / width).clamp(0.0, 1.0);
            self.state.see_through = (part * 100.0).round() as u8;
            cx.notify();
        }
    }

    fn see_through_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let area = self.see_through_bar.clone();
        let value = self.state.see_through;
        div()
            .w_full()
            .py(px(10.))
            .border_b_1()
            .border_color(divider_subtle())
            .flex()
            .flex_row()
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_hi())
                            .child("See-through window"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(text_lo())
                            .child("Left is solid and easiest to read; right shows your desktop"),
                    ),
            )
            .child(
                div()
                    .id("set-see-through")
                    .relative()
                    .w(px(180.))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .cursor(CursorStyle::PointingHand)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                            this.see_through_drag = true;
                            this.drag_see_through(e.position.x, cx);
                        }),
                    )
                    .child(
                        gpui::canvas(move |bounds, _, _| area.set(bounds), |_, _, _, _| ())
                            .absolute()
                            .size_full(),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(8.))
                            .rounded(px(4.))
                            .bg(input_bg())
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(f32::from(value) / 100.))
                                    .rounded(px(4.))
                                    .bg(cyan()),
                            ),
                    ),
            )
            .child(
                div()
                    .w(px(40.))
                    .text_size(px(12.))
                    .text_color(text_mid())
                    .child(format!("{value}%")),
            )
            .into_any_element()
    }

    fn settings_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let toggle_row = |id: &'static str,
                          title: &'static str,
                          desc: &'static str,
                          on: bool,
                          action: u8,
                          cx: &mut Context<Self>|
         -> AnyElement {
            div()
                .w_full()
                .py(px(10.))
                .border_b_1()
                .border_color(divider_subtle())
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(16.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(text_hi())
                                .child(title),
                        )
                        .child(div().text_size(px(12.)).text_color(text_lo()).child(desc)),
                )
                .child(
                    div()
                        .id(id)
                        .px(px(12.))
                        .h(px(26.))
                        .rounded(px(4.))
                        .bg(if on { row_active() } else { input_bg() })
                        .border_1()
                        .border_color(if on { cyan() } else { divider() })
                        .flex()
                        .items_center()
                        .cursor(CursorStyle::PointingHand)
                        .hover(|s| s.bg(row_hover()))
                        .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                            match action {
                                0 => {
                                    let next = !this.autostart;
                                    match set_autostart(next) {
                                        Ok(()) => this.autostart = next,
                                        Err(e) => this.error = Some(format!("autostart: {e}")),
                                    }
                                }
                                1 => {
                                    this.state.auto_resume = !this.state.auto_resume;
                                    this.state.save();
                                }
                                2 => {
                                    this.state.gamma_correction = !this.state.gamma_correction;
                                    this.state.save();
                                    this.runtime
                                        .send(Command::SetGamma(this.state.gamma_correction));
                                }
                                3 => {
                                    look::override_by_user();
                                    let next = !is_light();
                                    set_light(next);
                                    this.hyperglass.set_light(next);
                                    this.state.light_theme = next;
                                    this.state.save();
                                }
                                6 => {
                                    look::override_by_user();
                                    this.state.christmas = !this.state.christmas;
                                    set_christmas(this.state.christmas);
                                    this.state.save();
                                }
                                5 => {
                                    this.state.low_cpu = !this.state.low_cpu;
                                    wave_io::manager::set_low_cpu(this.state.low_cpu);
                                    this.state.save();
                                }
                                4 => {
                                    let next = !this.state.hyperglass;
                                    this.state.hyperglass = next;
                                    this.hyperglass.set_enabled(next);
                                    this.state.save();
                                }
                                _ => {}
                            }
                            cx.notify();
                        }))
                        .text_size(px(12.))
                        .text_color(if on { cyan() } else { text_lo() })
                        .child(if on { "On" } else { "Off" }),
                )
                .into_any_element()
        };

        let glass_status = self.hyperglass.status_text();
        let row_glass = div()
            .w_full()
            .py(px(10.))
            .border_b_1()
            .border_color(divider_subtle())
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_hi())
                            .child("HyperGlass (rf-glass)"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(text_lo())
                            .child(glass_status),
                    ),
            )
            .child(
                div()
                    .id("set-hyperglass")
                    .px(px(12.))
                    .h(px(26.))
                    .rounded(px(4.))
                    .bg(if self.state.hyperglass {
                        row_active()
                    } else {
                        input_bg()
                    })
                    .border_1()
                    .border_color(if self.state.hyperglass {
                        cyan()
                    } else {
                        divider()
                    })
                    .flex()
                    .items_center()
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.bg(row_hover()))
                    .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                        let next = !this.state.hyperglass;
                        this.state.hyperglass = next;
                        this.hyperglass.set_enabled(next);
                        this.state.save();
                        cx.notify();
                    }))
                    .text_size(px(12.))
                    .text_color(if self.state.hyperglass {
                        cyan()
                    } else {
                        text_lo()
                    })
                    .child(if self.state.hyperglass { "On" } else { "Off" }),
            )
            .into_any_element();
        let row_theme = toggle_row(
            "set-theme-light",
            "Light Liquid Glass theme",
            "Airy frosted light palette (switch off for Dark Graphite)",
            is_light(),
            3,
            cx,
        );
        let row_auto = toggle_row(
            "set-autostart",
            "Start with Windows",
            "Start hidden at sign-in with administrator rights (scheduled task)",
            self.autostart,
            0,
            cx,
        );
        let row_resume = toggle_row(
            "set-resume",
            "Auto-resume last effect",
            "Automatically restart your last running effect when Wave opens",
            self.state.auto_resume,
            1,
            cx,
        );
        let row_gamma = toggle_row(
            "set-gamma",
            "Gamma 2.2 correction",
            "Perceptual lookup-table correction for richer WS2812 colors (zero float overhead)",
            self.state.gamma_correction,
            2,
            cx,
        );
        let row_low_cpu = toggle_row(
            "set-low-cpu",
            "Low CPU mode",
            "Updates RAM and graphics card lighting half as often; fast effects look less smooth",
            self.state.low_cpu,
            5,
            cx,
        );

        let row_christmas = toggle_row(
            "set-christmas",
            "Christmas theme",
            "Frosty ice blue, fairy lights and falling snow; uses a little more CPU while Wave is open",
            self.state.christmas,
            6,
            cx,
        );

        let conflicts_txt = if self.conflicts.is_empty() {
            "No conflicting RGB apps detected".to_string()
        } else {
            format!("Detected: {}", self.conflicts.join(", "))
        };

        div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .bg(canvas_bg())
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(44.))
                    .flex_none()
                    .px(px(14.))
                    .border_b_1()
                    .border_color(divider())
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_hi())
                            .child("Settings"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(text_lo())
                            .child("Wave RGB v0.1.0"),
                    ),
            )
            .child(
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .p(px(18.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .w_full()
                            .bg(panel_bg())
                            .border_t_1()
                            .border_b_1()
                            .border_color(divider())
                            .px(px(16.))
                            .py(px(8.))
                            .flex()
                            .flex_col()
                            .child(row_glass)
                            .child(row_theme)
                            .child(row_christmas)
                            .child(self.see_through_row(cx))
                            .child(row_auto)
                            .child(row_resume)
                            .child(row_gamma)
                            .child(row_low_cpu),
                    )
                    .child(
                        div()
                            .w_full()
                            .bg(panel_bg())
                            .border_t_1()
                            .border_b_1()
                            .border_color(divider())
                            .px(px(16.))
                            .py(px(12.))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(text_hi())
                                            .child("Hardware conflict scan"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(if self.conflicts.is_empty() {
                                                sage()
                                            } else {
                                                amber()
                                            })
                                            .child(conflicts_txt),
                                    ),
                            )
                            .child(
                                div()
                                    .id("rescan-conflicts")
                                    .px(px(10.))
                                    .h(px(26.))
                                    .rounded(px(4.))
                                    .bg(input_bg())
                                    .border_1()
                                    .border_color(divider())
                                    .flex()
                                    .items_center()
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(row_hover()))
                                    .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                                        this.runtime.send(Command::ScanConflicts);
                                        cx.notify();
                                    }))
                                    .text_size(px(12.))
                                    .text_color(text_mid())
                                    .child("Rescan"),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .bg(panel_bg())
                            .border_t_1()
                            .border_b_1()
                            .border_color(divider())
                            .px(px(16.))
                            .py(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(text_hi())
                                    .child("Library & storage"),
                            )
                            .child(div().text_size(px(12.)).text_color(text_lo()).child(
                                "Config path: %LOCALAPPDATA%\\WaveOpen\\state.json & layouts.json",
                            )),
                    ),
            )
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Shell: Ultra-slim Argus bottom status bar
    // -----------------------------------------------------------------------

    fn status_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let left = if self.paused {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .child(dot(amber()))
                .child(
                    div()
                        .text_color(amber())
                        .child("Paused while another RGB app is open"),
                )
                .into_any_element()
        } else if let Some(err) = self.error.clone() {
            div()
                .id("dismiss-err")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .cursor(CursorStyle::PointingHand)
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                    this.error = None;
                    cx.notify();
                }))
                .child(dot(coral()))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(coral())
                        .truncate()
                        .child(format!("{err} (click to dismiss)")),
                )
                .into_any_element()
        } else if !self.conflicts.is_empty() {
            let names = self.conflicts.join(", ");
            div()
                .id("dismiss-conflict")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .cursor(CursorStyle::PointingHand)
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                    this.conflicts.clear();
                    cx.notify();
                }))
                .child(dot(amber()))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(amber())
                        .truncate()
                        .child(format!(
                            "Conflict: {names} running — quit it to avoid HID/SMBus clashes (click to dismiss)"
                        )),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.))
                .text_size(px(11.5))
                .text_color(text_lo())
                .child("v0.1.0")
                .child(format!("{} devices", self.devices.len()))
                .child(format!("{} LEDs", self.total_leds()))
                .child(format!("{} effects", Self::native_rows().len() + self.studio.saved.len()))
                .into_any_element()
        };

        div()
            .h(px(24.))
            .flex_none()
            .w_full()
            .px(px(12.))
            .bg(chrome_bg())
            .border_t_1()
            .border_color(divider())
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(left)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(11.5))
                    .text_color(text_lo())
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.))
                            .child(dot(if self.running.is_some() {
                                accent()
                            } else {
                                text_dim()
                            }))
                            .child(if self.running.is_some() {
                                format!("Running · {} Hz", self.fps_cap)
                            } else {
                                "Idle".to_string()
                            }),
                    ),
            )
            .into_any_element()
    }
}

impl Render for WaveApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.animate_snow(cx);
        let titlebar = self.titlebar(window, cx);
        let rail = self.left_rail(cx);
        let body = match self.page {
            NavPage::Effects => self.effects_view(cx),
            NavPage::Studio => self.studio_view(cx),
            NavPage::Layout => self.layout_view(cx),
            NavPage::Performance => self.performance_view(cx),
            NavPage::Devices => self.devices_view(window, cx),
            NavPage::Settings => self.settings_view(cx),
        };
        let status = self.status_bar(cx);
        self.watch_usage(cx);
        if self.page != NavPage::Layout {
            self.cancel_guide();
        }

        div()
            .id("wave-root")
            .relative()
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _w, cx| {
                if !this.see_through_drag {
                    return;
                }
                if e.pressed_button == Some(MouseButton::Left) {
                    this.drag_see_through(e.position.x, cx);
                } else {
                    // Save once, when the drag is over.
                    this.see_through_drag = false;
                    this.state.save();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _w, _cx| {
                    if this.see_through_drag {
                        this.see_through_drag = false;
                        this.state.save();
                    }
                }),
            )
            .track_focus(&self.root_focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                this.handle_global_key(e, window, cx);
            }))
            .size_full()
            .bg(canvas_bg())
            .text_color(text_hi())
            .font_family(
                look::get(|l| (!l.font.is_empty()).then(|| l.font.clone().into()))
                    .unwrap_or_else(|| gpui::SharedString::from(".SystemUIFont")),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(backing(self.state.see_through)),
            )
            .when(is_light(), |el| {
                el.child(div().absolute().inset_0().child(glass_backdrop()))
            })
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(titlebar)
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.))
                            .w_full()
                            .flex()
                            .flex_row()
                            .child(rail)
                            .child(body),
                    )
                    .child(status),
            )
            .when(self.state.christmas, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .child(snowfall(self.snow_since.elapsed().as_secs_f32())),
                )
            })
    }
}

/// Small button used on the Devices page, greyed out when it cannot act.
fn device_button(id: (&'static str, usize), label: &'static str, enabled: bool) -> gpui::Stateful<gpui::Div> {
    let button = div()
        .id(id)
        .w(px(52.))
        .h(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(divider())
        .bg(input_bg())
        .text_size(px(12.))
        .text_color(if enabled { text_mid() } else { text_dim() })
        .child(label);
    if enabled {
        button
            .cursor(CursorStyle::PointingHand)
            .hover(|s| s.bg(row_hover()))
    } else {
        button
    }
}

/// A small text button on the Devices page.
fn port_chip(id: String) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id))
        .flex_none()
        .px(px(7.))
        .h(px(20.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .border_1()
        .border_color(divider())
        .bg(input_bg())
        .text_size(px(11.5))
        .text_color(text_mid())
        .cursor(CursorStyle::PointingHand)
        .hover(|s| s.bg(row_hover()))
}

/// An effect's colours on its table row; blank until there is a snapshot.
const PREVIEW_W: f32 = 200.;
/// Widest the effect name column gets, so previews stay beside the names.
const NAME_W: f32 = 300.;

fn preview_strip(strip: Option<&Strip>) -> gpui::Div {
    let frame = div()
        .w(px(PREVIEW_W))
        .h(px(14.))
        .flex_none()
        .flex()
        .flex_row()
        .rounded(px(2.))
        .overflow_hidden()
        .bg(input_bg());
    let Some(strip) = strip else {
        // Effects fill their strip in the first time they are played.
        return div()
            .w(px(PREVIEW_W))
            .flex_none()
            .text_size(px(11.))
            .text_color(text_dim())
            .child("Not played yet");
    };
    frame.children(strip.iter().map(|&[r, g, b]| {
        let color = gpui::rgb(u32::from_be_bytes([0, r, g, b]));
        div().flex_1().h_full().bg(color)
    }))
}

fn push_bounded(buf: &mut VecDeque<f32>, val: f32, cap: usize) {
    if buf.len() >= cap {
        buf.pop_front();
    }
    buf.push_back(val);
}

fn native_kind_for_key(key: &str) -> Option<NativeKind> {
    match key {
        "solid" => Some(NativeKind::Solid),
        "flow" => Some(NativeKind::Flow),
        "plasma" => Some(NativeKind::Plasma),
        "rainbow" => Some(NativeKind::Rainbow),
        "fire" => Some(NativeKind::Fire),
        "breathing" => Some(NativeKind::Breathing),
        "cyberwave" => Some(NativeKind::Cyberwave),
        "starlight" => Some(NativeKind::Starlight),
        "aurora" => Some(NativeKind::Aurora),
        "meteor" => Some(NativeKind::Meteor),
        "scanner" => Some(NativeKind::Scanner),
        "gradient" => Some(NativeKind::Gradient),
        "ambience" => Some(NativeKind::Ambience),
        _ => None,
    }
}
