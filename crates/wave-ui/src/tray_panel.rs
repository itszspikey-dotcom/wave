//! Flyout that opens from the tray icon: now playing, favorites, a scrollable
//! list of effect previews, quick solid colours and the frame cap. It is a small
//! popup window that only exists while open, so it adds nothing to idle cost.
//! With HyperGlass on it gets the same glass as the main window. It closes when
//! it loses focus or on Escape.

use crate::theme::ts;
use crate::i18n::tr;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    div, px, rgba, ClickEvent, Context, CursorStyle, Entity, FocusHandle, FontWeight, KeyDownEvent,
    Render, SharedString, Task, Window,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use wave_core::Rgb;

use crate::previews::{tick_since, FRAME_STEP};
use crate::app::{WaveApp, FPS_OPTIONS, SOLID_SWATCHES};
use crate::runtime::NativeKind;
use crate::tray;
use crate::theme::{
    border_strong, cyan, cyan_fill, is_light, popup_bg, popup_glass, row_active, row_hover,
    row_selected, text_dim, text_hi, text_lo, text_mid, to_gpui_rgb, wave_mark,
};

pub const PANEL_W: f32 = 260.;
const MAX_FAVORITES: usize = 6;
/// A tray click that closes the panel also deactivates it. Ignore a reopen that
/// lands right after, so one click closes the panel instead of flipping it back.
pub const REOPEN_GUARD: Duration = Duration::from_millis(400);

/// Effects shown in the previews list. Solid is in the swatches row, and Screen
/// Ambience needs live screen capture, so neither is listed.
const THEME_KINDS: &[NativeKind] = &[
    NativeKind::Flow,
    NativeKind::Plasma,
    NativeKind::Rainbow,
    NativeKind::Fire,
    NativeKind::Breathing,
    NativeKind::Cyberwave,
    NativeKind::Starlight,
    NativeKind::Aurora,
    NativeKind::Meteor,
    NativeKind::Scanner,
    NativeKind::Gradient,
];

/// Height of the scrolling previews list, about five rows.
const THEMES_H: f32 = 132.;

/// Height for `favorites` pinned entries (the list shows a hint when there are none).
pub fn panel_height(favorites: usize) -> f32 {
    let rows = favorites.clamp(1, MAX_FAVORITES) as f32;
    492. + (rows - 1.) * 30.
}

/// What the panel shows, copied out of the app on each render.
#[derive(Clone, Default)]
pub struct PanelState {
    pub running: Option<String>,
    pub running_label: Option<String>,
    pub resume: Option<String>,
    pub favorites: Vec<(String, String)>,
    pub fps: u32,
    pub swatch: Option<&'static str>,
}

/// The HWND of this popup, used to attach HyperGlass.
fn window_hwnd(window: &Window) -> Option<isize> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

pub struct TrayPanel {
    app: Entity<WaveApp>,
    focus: FocusHandle,
    glass: bool,
    hwnd: Option<isize>,
    /// The effect row under the mouse, and since when.
    hover: Option<(NativeKind, Instant)>,
    hover_task: Option<Task<()>>,
    _watch: Task<()>,
}

impl TrayPanel {
    pub fn new(
        app: Entity<WaveApp>,
        glass: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.observe(&app, |_, _, cx| cx.notify()).detach();

        let hwnd = window_hwnd(window);
        if let Some(h) = hwnd {
            tray::take_foreground(h);
        }
        if let Some(h) = hwnd.filter(|_| glass) {
            let options = rf_glass::GlassOptions {
                radius_px: Some(12.),
                cut_corners: true,
                ..rf_glass::GlassOptions::window(!is_light())
            };
            rf_glass::attach_with(h, options);
        }

        // Close once the panel has been in front and then is not. If it never
        // gets there (focus was refused), close after about 1.5 s anyway.
        let watch = cx.spawn_in(window, async move |this, cx| {
            let mut ticks = 0u32;
            let mut armed = false;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                ticks += 1;
                let keep = this.update_in(cx, |panel, window, cx| {
                    if hwnd.is_some_and(tray::is_foreground) {
                        armed = true;
                        true
                    } else if armed || ticks > 12 {
                        panel.dismiss(window, cx);
                        false
                    } else {
                        true
                    }
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        });
        Self {
            app,
            focus,
            glass,
            // Only kept to detach the glass again.
            hwnd: hwnd.filter(|_| glass),
            hover: None,
            hover_task: None,
            _watch: watch,
        }
    }

    /// Redraws on a timer only while the mouse rests on an effect row.
    fn set_hover(&mut self, kind: NativeKind, over: bool, cx: &mut Context<Self>) {
        if !over {
            // The next row may already have reported in; leave that one alone.
            if self.hover.is_some_and(|(k, _)| k == kind) {
                self.hover = None;
                self.hover_task = None;
                cx.notify();
            }
            return;
        }
        self.hover = Some((kind, Instant::now()));
        self.hover_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(FRAME_STEP).await;
            let alive = this.update(cx, |panel, cx| {
                // A running effect already redraws the panel at this rate.
                if !panel.app.read(cx).is_playing() {
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        }));
    }

    fn dismiss(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.app.update(cx, |app, _| app.forget_panel());
        window.remove_window();
    }
}

impl Drop for TrayPanel {
    fn drop(&mut self) {
        if let Some(h) = self.hwnd.take() {
            rf_glass::detach(h);
        }
    }
}

fn section(label: &'static str) -> impl IntoElement {
    div().text_size(ts(11.)).text_color(text_dim()).child(label)
}

impl Render for TrayPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.app.read(cx).panel_state();
        let running = s.running.is_some();

        let status = match &s.running_label {
            Some(name) => localized_format!("Playing · {name}", "실행 중 · {name}"),
            None => tr("Idle").to_string(),
        };
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(wave_mark(running))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Wave RGB"))
                    .child(div().text_size(ts(12.)).text_color(text_lo()).child(status)),
            );

        let now_name = s
            .running_label
            .clone()
            .or(s.resume.clone())
            .unwrap_or_else(|| tr("Nothing played yet").to_string());
        let can_toggle = running || s.resume.is_some();
        let action = div()
            .id("tp-toggle")
            .h(px(24.))
            .px(px(10.))
            .rounded(px(4.))
            .flex()
            .items_center()
            .text_size(ts(12.))
            .text_color(if can_toggle { cyan() } else { text_dim() })
            .bg(if can_toggle {
                cyan_fill()
            } else {
                rgba(0x00000000)
            })
            .when(can_toggle, |d| {
                d.cursor(CursorStyle::PointingHand)
                    .hover(|h| h.bg(row_active()))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.app.update(cx, |app, cx| app.toggle_playback(cx));
                    }))
            })
            .child(if running { tr("Stop") } else { tr("Resume") });
        let now = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .p(px(10.))
            .rounded(px(6.))
            .border_1()
            .border_color(border_strong())
            .bg(row_hover())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(ts(11.))
                            .text_color(text_dim())
                            .child(if running {
                                tr("NOW PLAYING")
                            } else {
                                tr("LAST EFFECT")
                            }),
                    )
                    .child(
                        div()
                            .text_color(text_mid())
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(SharedString::from(now_name)),
                    ),
            )
            .child(action);

        let mut favs = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(section(tr("FAVORITES")));
        if s.favorites.is_empty() {
            favs = favs.child(
                div()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .text_size(ts(12.))
                    .text_color(text_lo())
                    .child(tr("Star effects in Wave to pin them here.")),
            );
        }
        for (i, (key, title)) in s.favorites.iter().take(MAX_FAVORITES).enumerate() {
            let active = s.running.as_deref() == Some(title.as_str());
            let display_title = if key.starts_with("native:") {
                tr(title).to_owned()
            } else {
                title.clone()
            };
            let key = key.clone();
            favs = favs.child(
                div()
                    .id(SharedString::from(format!("tp-fav-{i}")))
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor(CursorStyle::PointingHand)
                    .bg(if active {
                        row_active()
                    } else {
                        rgba(0x00000000)
                    })
                    .hover(|h| h.bg(row_hover()))
                    .text_color(if active { text_hi() } else { text_mid() })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        let key = key.clone();
                        this.app.update(cx, |app, cx| app.start_favorite(&key, cx));
                    }))
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(display_title),
                    )
                    .when(active, |d| {
                        d.child(div().text_size(ts(11.)).text_color(cyan()).child("●"))
                    }),
            );
        }

        let mut themes = div()
            .id("tp-themes")
            .h(px(THEMES_H))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.));
        for (i, &kind) in THEME_KINDS.iter().enumerate() {
            let tick = match self.hover {
                Some((k, since)) if k == kind => tick_since(since),
                _ => 0,
            };
            let cells = self.app.read(cx).native_preview(kind, tick);
            let active = s.running.as_deref() == Some(kind.title());
            let mut strip = div()
                .flex()
                .w(px(120.))
                .h(px(14.))
                .rounded(px(3.))
                .overflow_hidden();
            for [r, g, b] in cells.into_iter().flatten() {
                let color = to_gpui_rgb(Rgb { r, g, b });
                strip = strip.child(div().flex_1().h_full().bg(color));
            }
            themes = themes.child(
                div()
                    .id(SharedString::from(format!("tp-theme-{i}")))
                    .h(px(26.))
                    .px(px(6.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor(CursorStyle::PointingHand)
                    .bg(if active {
                        row_active()
                    } else {
                        rgba(0x00000000)
                    })
                    .hover(|h| h.bg(row_hover()))
                    .text_color(if active { text_hi() } else { text_mid() })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.app
                            .update(cx, |app, cx| app.start_native(kind, None, None, cx));
                    }))
                    .on_hover(cx.listener(move |this, over: &bool, _window, cx| {
                        this.set_hover(kind, *over, cx);
                    }))
                    .child(tr(kind.title()))
                    .child(strip),
            );
        }
        let themes_block = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(section(tr("EFFECTS")))
            .child(themes);

        let mut swatch_row = div().flex().gap(px(3.));
        for &(name, color) in SOLID_SWATCHES {
            let selected = s.swatch == Some(name);
            swatch_row = swatch_row.child(
                div()
                    .id(SharedString::from(format!("tp-sw-{name}")))
                    .w(px(20.))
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
                    .hover(|h| h.border_color(rgba(0xFFFFFF99)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.app.update(cx, |app, cx| {
                            app.start_native(NativeKind::Solid, Some(color), Some(name), cx)
                        });
                    })),
            );
        }
        let swatches = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(section(tr("SOLID")))
            .child(swatch_row);

        let mut cap_row = div().flex().gap(px(4.));
        for &fps in FPS_OPTIONS {
            let active = s.fps == fps;
            cap_row = cap_row.child(
                div()
                    .id(SharedString::from(format!("tp-fps-{fps}")))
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
                    .text_size(ts(12.))
                    .text_color(if active { text_hi() } else { text_lo() })
                    .hover(|h| h.bg(row_hover()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.app.update(cx, |app, cx| app.set_fps_cap(fps, cx));
                    }))
                    .child(format!("{fps}")),
            );
        }
        let caps = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(section(tr("FRAME CAP")))
            .child(cap_row);

        let footer = div()
            .flex()
            .gap(px(6.))
            .pt(px(8.))
            .border_t_1()
            .border_color(border_strong())
            .child(
                div()
                    .id("tp-open")
                    .flex_1()
                    .h(px(26.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(CursorStyle::PointingHand)
                    .hover(|h| h.bg(row_hover()))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.dismiss(window, cx);
                        this.app.update(cx, |app, cx| app.open_main(cx));
                    }))
                    .child(tr("Open Wave")),
            )
            .child(
                div()
                    .id("tp-quit")
                    .flex_1()
                    .h(px(26.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(CursorStyle::PointingHand)
                    .text_color(text_mid())
                    .hover(|h| h.bg(row_hover()))
                    .on_click(cx.listener(|_this, _: &ClickEvent, _window, cx| {
                        cx.quit();
                    }))
                    .child(tr("Quit")),
            );

        let background = if self.glass {
            popup_glass()
        } else {
            popup_bg()
        };
        div()
            .id("tray-panel")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(12.))
            .bg(background)
            .border_1()
            .border_color(border_strong())
            .text_color(text_hi())
            .text_size(ts(12.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.dismiss(window, cx);
                }
            }))
            .child(header)
            .child(now)
            .child(favs)
            .child(themes_block)
            .child(swatches)
            .child(caps)
            .child(footer)
    }
}
