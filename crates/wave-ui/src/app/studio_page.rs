//! The Studio page: build an effect from layers and watch it on the PC.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use wave_native::studio::{Shape, hsv_to_rgb, looks, rgb_to_hsv, Direction, Look, Layer, LayerKind, SharedEffect, StudioEffect};

use super::*;
use crate::previews::FRAME_STEP;
use crate::ai::{self, Provider};
use crate::studio_store;

const PALETTE: [[u8; 3]; 12] = [
    [255, 255, 255],
    [255, 0, 0],
    [255, 120, 0],
    [255, 210, 0],
    [0, 255, 0],
    [0, 255, 160],
    [0, 200, 255],
    [0, 40, 200],
    [130, 0, 255],
    [200, 0, 255],
    [255, 0, 130],
    [0, 0, 0],
];

pub(crate) struct StudioState {
    /// The effect being edited, also held by the thread that draws it.
    draft: SharedEffect,
    selected: usize,
    /// Name the draft has on disk, if it has been saved.
    saved_as: Option<String>,
    dirty: bool,
    renaming: bool,
    confirm_delete: bool,
    pub(super) saved: Vec<StudioEffect>,
    /// The ready-made looks are on screen.
    choosing: bool,
    /// Redraws the moving previews while they are on screen.
    animation: Option<gpui::Task<()>>,
    since: Instant,
    /// Where each slider was last painted.
    sliders: [Rc<Cell<Bounds<Pixels>>>; 11],
    /// The picker's position for each of the two colours. Kept because black
    /// and white do not remember which hue they came from.
    picked: [[f32; 3]; 2],
    /// The slider being dragged: 0 speed, 1 size, 2-4 colour, 5-7 second colour.
    dragging: Option<usize>,
    /// The "describe your effect" box.
    wish: String,
    typing_wish: bool,
    provider: Provider,
    thinking: bool,
    ai_message: Option<String>,
    /// Where the user wants to go while there are unsaved changes.
    asking: Option<(StudioEffect, bool)>,
}

impl StudioState {
    /// `last` is the effect that was playing, which is the one to open.
    pub(super) fn load(last: Option<&str>) -> Self {
        let saved = studio_store::list();
        let first = saved
            .iter()
            .find(|e| Some(e.name.as_str()) == last)
            .or_else(|| saved.first())
            .cloned();
        let saved_as = first.as_ref().map(|e| e.name.clone());
        let choosing = first.is_none();
        let draft = first.unwrap_or_else(|| new_effect(&saved));
        Self {
            draft: Arc::new(Mutex::new(draft)),
            selected: 0,
            saved_as,
            dirty: false,
            renaming: false,
            confirm_delete: false,
            saved,
            choosing,
            animation: None,
            since: Instant::now(),
            sliders: Default::default(),
            picked: [[0.0, 1.0, 1.0]; 2],
            dragging: None,
            wish: String::new(),
            typing_wish: false,
            provider: Provider::Claude,
            thinking: false,
            ai_message: None,
            asking: None,
        }
    }

    fn effect(&self) -> StudioEffect {
        self.draft.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

fn new_effect(saved: &[StudioEffect]) -> StudioEffect {
    let name = (1..)
        .map(|n| localized_format!("My effect {n}", "내 효과 {n}"))
        .find(|name| !saved.iter().any(|e| studio_store::same_file(&e.name, name)))
        .unwrap_or_default();
    StudioEffect {
        name,
        layers: vec![Layer::new(LayerKind::Solid), Layer::new(LayerKind::Wave)],
        clock: 0.0,
    }
}

/// Longest description that can be sent to an AI.
const WISH_LIMIT: usize = 1000;

pub(super) fn button(id: impl Into<SharedString>, label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .h(px(26.))
        .px(px(8.))
        .rounded(px(4.))
        .bg(input_bg())
        .border_1()
        .border_color(divider())
        .flex()
        .items_center()
        .justify_center()
        .cursor(CursorStyle::PointingHand)
        .hover(|s| s.bg(row_hover()))
        .text_size(ts(12.5))
        .text_color(text_hi())
        .child(label.into())
}

/// The effect painted as a `cols × rows` grid.
fn effect_canvas(effect: StudioEffect, time: f32, cols: u16, rows: u16) -> gpui::Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window, _| {
            let w = f32::from(bounds.size.width) / f32::from(cols);
            let h = f32::from(bounds.size.height) / f32::from(rows);
            for row in 0..rows {
                for col in 0..cols {
                    let at = wave_core::SamplePoint {
                        x: col * CANVAS_W / cols,
                        y: row * CANVAS_H / rows,
                    };
                    let cell = Bounds {
                        origin: point(
                            bounds.origin.x + px(f32::from(col) * w),
                            bounds.origin.y + px(f32::from(row) * h),
                        ),
                        // A hair over, so no seams show between cells.
                        size: gpui::size(px(w + 0.5), px(h + 0.5)),
                    };
                    window.paint_quad(gpui::fill(cell, to_gpui_rgb(effect.colour_at(time, at))));
                }
            }
        },
    )
}

pub(super) fn heading(label: &'static str) -> gpui::Div {
    div()
        .mt(px(8.))
        .text_size(ts(11.5))
        .text_color(text_dim())
        .child(label)
}

impl WaveApp {
    pub(crate) fn studio_key(name: &str) -> String {
        format!("studio:{name}")
    }

    pub(super) fn studio_effect(&self, name: &str) -> Option<StudioEffect> {
        self.studio.saved.iter().find(|e| e.name == name).cloned()
    }

    /// Runs a saved effect from the Effects page, favorites or resume.
    pub(super) fn start_studio_saved(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.studio.saved_as.as_deref() == Some(name) {
            self.run_studio(self.studio.draft.clone(), name.to_string(), cx);
        } else if let Some(effect) = self.studio_effect(name) {
            self.run_studio(Arc::new(Mutex::new(effect)), name.to_string(), cx);
        }
    }

    pub(super) fn run_studio(&mut self, effect: SharedEffect, name: String, cx: &mut Context<Self>) {
        self.error = None;
        self.active_swatch = None;
        self.pending = Some(name.clone());
        self.active_cmd = Some(ActiveCommand::Studio(effect.clone(), name.clone()));
        self.fps_hist.clear();
        self.sample_hist.clear();
        // Only a saved effect can be resumed after a restart.
        if self.studio_effect(&name).is_some() {
            self.state.last_effect = Some(SavedEffect::Studio { name });
            self.state.save();
        }
        self.runtime.send(Command::RunStudio {
            effect,
            fps: self.fps_cap,
        });
        cx.notify();
    }

    /// Whether the lights are showing the draft right now.
    fn draft_is_live(&self) -> bool {
        matches!(&self.active_cmd, Some(ActiveCommand::Studio(e, _)) if Arc::ptr_eq(e, &self.studio.draft))
    }

    fn play_draft(&mut self, cx: &mut Context<Self>) {
        if !self.draft_is_live() {
            let name = self.studio.effect().name;
            self.run_studio(self.studio.draft.clone(), name, cx);
        }
    }

    /// Changes the draft; the lights follow at once.
    fn edit_draft(&mut self, change: impl FnOnce(&mut StudioEffect, &mut usize), cx: &mut Context<Self>) {
        {
            let mut effect = self.studio.draft.lock().unwrap_or_else(|e| e.into_inner());
            change(&mut effect, &mut self.studio.selected);
            self.studio.selected = self
                .studio
                .selected
                .min(effect.layers.len().saturating_sub(1));
        }
        self.studio.dirty = true;
        self.studio.confirm_delete = false;
        self.play_draft(cx);
        cx.notify();
    }

    fn edit_layer(&mut self, change: impl FnOnce(&mut Layer), cx: &mut Context<Self>) {
        self.edit_draft(
            |effect, selected| {
                if let Some(layer) = effect.layers.get_mut(*selected) {
                    change(layer);
                }
            },
            cx,
        );
    }

    fn save_draft(&mut self, cx: &mut Context<Self>) {
        let mut effect = self.studio.effect();
        effect.name = effect.name.trim().to_string();
        if effect.name.is_empty() {
            effect.name = new_effect(&self.studio.saved).name;
        }
        // Never write over a different effect of the same name.
        let mine = self.studio.saved_as.clone();
        let base = effect.name.clone();
        let mut n = 2;
        while self.studio.saved.iter().any(|e| {
            studio_store::same_file(&e.name, &effect.name) && mine.as_deref() != Some(&e.name)
        }) {
            effect.name = format!("{base} {n}");
            n += 1;
        }
        if let Err(e) = studio_store::save(&effect, mine.as_deref()) {
            self.error = Some(format!("studio: {e}"));
            cx.notify();
            return;
        }
        if let Some(old) = mine.filter(|old| *old != effect.name) {
            let (from, to) = (Self::studio_key(&old), Self::studio_key(&effect.name));
            if self.state.favorites.remove(&from) {
                self.state.favorites.insert(to);
            }
            self.state.save();
        }
        self.studio.draft.lock().unwrap_or_else(|e| e.into_inner()).name = effect.name.clone();
        self.studio.saved_as = Some(effect.name.clone());
        self.studio.dirty = false;
        self.studio.renaming = false;
        self.studio.saved = studio_store::list();
        self.previews.generate(
            &Self::studio_key(&effect.name),
            Box::new(wave_native::studio::Studio(Arc::new(Mutex::new(effect.clone())))),
        );
        if self.draft_is_live() {
            self.state.last_effect = Some(SavedEffect::Studio { name: effect.name });
            self.state.save();
        }
        cx.notify();
    }

    /// Starts a new effect from a ready-made look.
    fn pick_look(&mut self, look: Look, cx: &mut Context<Self>) {
        self.open_new(tr(look.name), look.layers, cx);
    }

    /// Opens an unsaved effect, numbering the name if it is taken.
    fn open_new(&mut self, base: &str, layers: Vec<Layer>, cx: &mut Context<Self>) {
        let taken = |name: &str| {
            self.studio
                .saved
                .iter()
                .any(|e| studio_store::same_file(&e.name, name))
        };
        let mut name = base.to_string();
        let mut n = 2;
        while taken(&name) {
            name = format!("{base} {n}");
            n += 1;
        }
        let effect = StudioEffect {
            name,
            layers,
            clock: 0.0,
        };
        self.open_draft(effect, false, cx);
    }

    fn make_from_wish(&mut self, cx: &mut Context<Self>) {
        let wish = self.studio.wish.trim().to_string();
        if wish.is_empty() || self.studio.thinking {
            return;
        }
        let provider = self.studio.provider;
        self.studio.thinking = true;
        self.studio.typing_wish = false;
        self.studio.ai_message = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { ai::design(provider, &wish) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |app, cx| {
                app.studio.thinking = false;
                match result {
                    Ok(effect) => app.open_new(&effect.name, effect.layers, cx),
                    Err(e) => app.studio.ai_message = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn paste_gemini_key(&mut self, cx: &mut Context<Self>) {
        let pasted = cx.read_from_clipboard().and_then(|item| item.text());
        self.studio.ai_message = Some(match pasted {
            Some(text) => match ai::save_gemini_key(&text) {
                Ok(()) => {
                    // Do not leave the key lying on the clipboard.
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
                    "Key saved on this PC, encrypted.".into()
                }
                Err(e) => e,
            },
            None => "Copy your key first, then click Paste key.".into(),
        });
        cx.notify();
    }

    /// Describe an effect and let an AI build it.
    fn studio_wish(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let typing = self.studio.typing_wish;
        let shown = if typing {
            format!("{}▏", self.studio.wish)
        } else if self.studio.wish.is_empty() {
            tr("Click and type, for example: slow purple waves with white sparks").into()
        } else {
            self.studio.wish.clone()
        };
        let provider = self.studio.provider;
        let mut who = div().flex().flex_row().items_center().gap(px(6.));
        for choice in [Provider::Claude, Provider::Gemini] {
            who = who.child(
                button(format!("st-ai-{}", choice.label()), choice.label())
                    .when(choice == provider, |d| {
                        d.bg(row_selected()).border_color(cyan())
                    })
                    .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                        this.studio.provider = choice;
                        this.studio.ai_message = None;
                        cx.notify();
                    })),
            );
        }
        if provider == Provider::Gemini {
            who = if ai::has_gemini_key() {
                who.child(button("st-key-drop", tr("Remove my key")).on_click(cx.listener(
                    |this, _: &gpui::ClickEvent, _w, cx| {
                        ai::remove_gemini_key();
                        this.studio.ai_message = Some("Key removed.".into());
                        cx.notify();
                    },
                )))
            } else {
                who.child(button("st-key-paste", tr("Paste key")).on_click(cx.listener(
                    |this, _: &gpui::ClickEvent, _w, cx| this.paste_gemini_key(cx),
                )))
            };
        }
        let note = match provider {
            Provider::Claude => tr("Uses the Claude Code on this PC and counts towards your plan's limits."),
            Provider::Gemini => tr("Needs a free key from aistudio.google.com: copy it, then Paste key."),
        };
        let make = if self.studio.thinking {
            tr("Thinking…")
        } else {
            tr("Make it")
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .max_w(px(700.))
            .child(
                div()
                    .text_size(ts(18.))
                    .text_color(text_hi())
                    .child(tr("Describe your effect")),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        // Not a button: the text has to wrap, and the box grow.
                        div()
                            .id("st-wish")
                            .flex_1()
                            .min_w(px(0.))
                            .min_h(px(30.))
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(4.))
                            .bg(input_bg())
                            .border_1()
                            .border_color(divider())
                            .cursor(CursorStyle::PointingHand)
                            .text_size(ts(12.5))
                            .text_color(text_hi())
                            .child(shown)
                            .when(typing, |d| d.border_color(cyan()))
                            .on_click(cx.listener(|this, _: &gpui::ClickEvent, w, cx| {
                                this.studio.typing_wish = true;
                                w.focus(&this.root_focus, cx);
                                cx.notify();
                            })),
                    )
                    .child(button("st-make", make).h(px(30.)).flex_none().on_click(cx.listener(
                        |this, _: &gpui::ClickEvent, _w, cx| this.make_from_wish(cx),
                    ))),
            )
            .child(who)
            .when(self.studio.wish.chars().count() >= WISH_LIMIT, |d| {
                d.child(
                    div()
                        .text_size(ts(12.))
                        .text_color(amber())
                        .child(localized_format!("That is the longest it can be: {WISH_LIMIT} characters.", "최대 {WISH_LIMIT}자까지 입력할 수 있습니다.")),
                )
            })
            .child(div().text_size(ts(12.)).text_color(text_lo()).child(note))
            .when_some(self.studio.ai_message.clone(), |d, message| {
                d.child(div().text_size(ts(12.)).text_color(amber()).child(crate::i18n::diagnostic(&message)))
            })
    }

    /// Keeps previews moving while nothing else is redrawing them.
    fn animate(&mut self, cx: &mut Context<Self>) {
        if self.studio.animation.is_some() {
            return;
        }
        self.studio.animation = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(FRAME_STEP).await;
            let going = this.update(cx, |app, cx| {
                let shown = (app.studio.choosing || !app.draft_is_live())
                    && app.page == NavPage::Studio
                    && tray::main_window_visible();
                if shown {
                    cx.notify();
                } else {
                    app.studio.animation = None;
                }
                shown
            });
            if !matches!(going, Ok(true)) {
                break;
            }
        }));
    }

    fn drag_slider(&mut self, which: usize, x: Pixels, cx: &mut Context<Self>) {
        let bounds = self.studio.sliders[which].get();
        let width = f32::from(bounds.size.width);
        if width <= 0.0 {
            return;
        }
        let part = ((f32::from(x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0);
        if (2..8).contains(&which) {
            let (second, axis) = ((which - 2) / 3, (which - 2) % 3);
            let Some(colour) = self.layer_colour(second) else {
                return;
            };
            let mut hsv = self.picker_position(second, colour);
            hsv[axis] = if axis == 0 { part * 359.0 } else { part };
            self.studio.picked[second] = hsv;
            let new = hsv_to_rgb(hsv);
            if new != colour {
                self.edit_layer(
                    |l| {
                        if second == 1 {
                            l.second = new;
                        } else {
                            l.colour = new;
                        }
                    },
                    cx,
                );
            } else {
                cx.notify();
            }
            return;
        }
        let value = (part * 100.0).round() as u8;
        let current = self
            .studio
            .effect()
            .layers
            .get(self.studio.selected)
            .map(|l| *Self::slider_value(&mut l.clone(), which));
        if current != Some(value) {
            self.edit_layer(
                |l| *Self::slider_value(l, which) = value,
                cx,
            );
        }
    }

    /// The setting a plain slider changes.
    fn slider_value(layer: &mut Layer, which: usize) -> &mut u8 {
        match which {
            0 => &mut layer.speed,
            1 => &mut layer.size,
            8 => &mut layer.amount,
            10 => &mut layer.blur,
            _ => &mut layer.randomness,
        }
    }

    fn layer_colour(&self, second: usize) -> Option<[u8; 3]> {
        self.studio
            .effect()
            .layers
            .get(self.studio.selected)
            .map(|l| if second == 1 { l.second } else { l.colour })
    }

    /// Where the picker's three sliders sit for `colour`.
    fn picker_position(&self, second: usize, colour: [u8; 3]) -> [f32; 3] {
        let kept = self.studio.picked[second];
        if hsv_to_rgb(kept) == colour {
            kept
        } else {
            rgb_to_hsv(colour)
        }
    }

    /// Any colour: which one, how strong, and how bright.
    fn picker(&mut self, second: usize, colour: [u8; 3], cx: &mut Context<Self>) -> impl IntoElement {
        let [hue, saturation, value] = self.picker_position(second, colour);
        let mut column = div().flex().flex_col().gap(px(2.));
        for (axis, label) in [tr("Colour"), tr("Strength (left is white)"), tr("Brightness")]
            .into_iter()
            .enumerate()
        {
            let at = [hue / 359.0, saturation, value][axis];
            let which = 2 + second * 3 + axis;
            let area = self.studio.sliders[which].clone();
            let bar = canvas(
                move |bounds, _, _| area.set(bounds),
                move |bounds: Bounds<Pixels>, _, window, _| {
                    const STEPS: u16 = 48;
                    let width = f32::from(bounds.size.width);
                    let step = width / f32::from(STEPS);
                    for i in 0..STEPS {
                        let t = (f32::from(i) + 0.5) / f32::from(STEPS);
                        let [r, g, b] = hsv_to_rgb(match axis {
                            0 => [t * 359.0, 1.0, 1.0],
                            1 => [hue, t, 1.0],
                            _ => [hue, saturation, t],
                        });
                        let cell = Bounds {
                            origin: point(
                                bounds.origin.x + px(f32::from(i) * step),
                                bounds.origin.y + px(4.),
                            ),
                            size: gpui::size(px(step + 0.5), bounds.size.height - px(8.)),
                        };
                        window.paint_quad(gpui::fill(cell, to_gpui_rgb(Rgb { r, g, b })));
                    }
                    // A white marker with a dark edge shows on any colour.
                    let x = bounds.origin.x + px((at * width).clamp(3., width - 3.) - 3.);
                    for (inset, shade) in [(0., 0x000000), (1.5, 0xffffff)] {
                        let marker = Bounds {
                            origin: point(x + px(inset), bounds.origin.y + px(inset)),
                            size: gpui::size(
                                px(6. - inset * 2.),
                                bounds.size.height - px(inset * 2.),
                            ),
                        };
                        window.paint_quad(gpui::fill(marker, rgb(shade)));
                    }
                },
            )
            .size_full();
            column = column
                .child(
                    div()
                        .text_size(ts(11.))
                        .text_color(text_lo())
                        .child(label),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("st-pick-{which}")))
                        .h(px(20.))
                        .w_full()
                        .cursor(CursorStyle::PointingHand)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                                this.studio.dragging = Some(which);
                                this.drag_slider(which, e.position.x, cx);
                            }),
                        )
                        .child(bar),
                );
        }
        column
    }

    /// The ready-made looks, each moving.
    fn studio_looks(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        self.animate(cx);
        let time = self.studio.since.elapsed().as_secs_f32();
        let mut cards = div().flex().flex_row().flex_wrap().gap(px(12.));
        for (i, look) in looks().into_iter().enumerate() {
            let effect = StudioEffect {
                name: String::new(),
                layers: look.layers,
                clock: 0.0,
            };
            let preview = effect_canvas(effect, time, 32, 10).w_full().h(px(100.));
            cards = cards.child(
                div()
                    .id(SharedString::from(format!("st-look-{i}")))
                    .w(px(220.))
                    .p(px(8.))
                    .rounded(px(6.))
                    .bg(input_bg())
                    .border_1()
                    .border_color(divider())
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.border_color(cyan()))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(preview)
                    .child(
                        div()
                            .text_size(ts(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_hi())
                            .child(tr(look.name)),
                    )
                    .child(
                        div()
                            .text_size(ts(12.))
                            .text_color(text_lo())
                            .child(tr(look.description)),
                    )
                    .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                        if let Some(look) = looks().into_iter().nth(i) {
                            this.pick_look(look, cx);
                        }
                    })),
            );
        }
        div()
            .id("st-looks")
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .overflow_y_scroll()
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(self.studio_wish(cx))
            .child(
                div()
                    .mt(px(10.))
                    .text_size(ts(18.))
                    .text_color(text_hi())
                    .child(tr("Or pick a look to start from")),
            )
            .child(
                div()
                    .text_size(ts(12.))
                    .text_color(text_mid())
                    .child(tr("It plays on your PC straight away. Then change anything you like.")),
            )
            .child(cards)
            .when(!self.studio.saved.is_empty(), |d| {
                d.child(div().flex().child(button("st-back", tr("Back")).on_click(cx.listener(
                    |this, _: &gpui::ClickEvent, _w, cx| {
                        this.studio.choosing = false;
                        cx.notify();
                    },
                ))))
            })
    }

    /// Switches the editor to another effect, asking first about unsaved work.
    fn open_draft(&mut self, effect: StudioEffect, saved: bool, cx: &mut Context<Self>) {
        if self.studio.dirty {
            self.studio.asking = Some((effect, saved));
            cx.notify();
            return;
        }
        let was_live = self.draft_is_live();
        self.studio.saved_as = saved.then(|| effect.name.clone());
        // The front-most part is the one people want to change first.
        self.studio.selected = effect.layers.len().saturating_sub(1);
        self.studio.draft = Arc::new(Mutex::new(effect));
        // Looking at a ready-made look and moving on saves nothing.
        self.studio.dirty = false;
        self.studio.renaming = false;
        self.studio.confirm_delete = false;
        self.studio.choosing = false;
        if was_live || !saved {
            self.play_draft(cx);
        }
        cx.notify();
    }

    fn delete_draft(&mut self, cx: &mut Context<Self>) {
        if !self.studio.confirm_delete {
            self.studio.confirm_delete = true;
            cx.notify();
            return;
        }
        if let Some(name) = self.studio.saved_as.take() {
            studio_store::delete(&name);
            let key = Self::studio_key(&name);
            self.state.favorites.retain(|k| *k != key);
            self.state.save();
        }
        self.studio.saved = studio_store::list();
        self.studio.dirty = false;
        let next = self.studio.saved.first().cloned();
        let saved = next.is_some();
        let effect = next.unwrap_or_else(|| new_effect(&self.studio.saved));
        if saved {
            self.open_draft(effect, saved, cx);
        } else {
            if self.draft_is_live() {
                self.stop(cx);
            }
            self.studio.draft = Arc::new(Mutex::new(effect));
            self.studio.selected = 0;
            self.studio.confirm_delete = false;
            self.studio.choosing = true;
            cx.notify();
        }
    }

    /// Typing into the description box. Returns whether the key was used.
    fn wish_key_down(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if !self.studio.typing_wish {
            return false;
        }
        let ks = &e.keystroke;
        if ks.modifiers.control && ks.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                let room = WISH_LIMIT.saturating_sub(self.studio.wish.chars().count());
                self.studio
                    .wish
                    .extend(text.chars().filter(|c| !c.is_control()).take(room));
            }
        } else if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform {
            return false;
        } else {
            match ks.key.as_str() {
                "enter" => self.make_from_wish(cx),
                "escape" => self.studio.typing_wish = false,
                "backspace" => {
                    self.studio.wish.pop();
                }
                key if self.studio.wish.chars().count() < WISH_LIMIT => {
                    if key == "space" {
                        self.studio.wish.push(' ');
                    } else if let Some(c) = ks
                        .key_char
                        .as_deref()
                        .filter(|c| !c.chars().any(char::is_control))
                    {
                        self.studio.wish.push_str(c);
                    }
                }
                _ => {}
            }
        }
        cx.notify();
        true
    }

    /// Typing into the name box. Returns whether the key was used.
    pub(super) fn studio_key_down(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.page == NavPage::Studio && self.studio.choosing {
            return self.wish_key_down(e, cx);
        }
        if self.page != NavPage::Studio || !self.studio.renaming {
            return false;
        }
        let ks = &e.keystroke;
        if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform {
            return false;
        }
        let typed = ks
            .key_char
            .clone()
            .filter(|c| c.chars().count() == 1 && !c.chars().any(char::is_control));
        match ks.key.as_str() {
            "enter" | "escape" => self.studio.renaming = false,
            key => {
                let mut effect = self.studio.draft.lock().unwrap_or_else(|e| e.into_inner());
                if key == "backspace" {
                    effect.name.pop();
                } else if effect.name.chars().count() < 40 {
                    if key == "space" {
                        effect.name.push(' ');
                    } else if let Some(c) = typed {
                        effect.name.push_str(&c);
                    }
                }
                self.studio.dirty = true;
            }
        }
        cx.notify();
        true
    }

    fn studio_ask(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.studio.effect().name;
        let leave = |this: &mut Self, keep: bool, cx: &mut Context<Self>| {
            if keep {
                this.save_draft(cx);
                // Saving failed: stay, so nothing is lost.
                if this.studio.dirty {
                    return;
                }
            }
            this.studio.dirty = false;
            if let Some((effect, saved)) = this.studio.asking.take() {
                this.open_draft(effect, saved, cx);
            }
        };
        div()
            .flex_1()
            .min_w(px(0.))
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .text_size(ts(18.))
                    .text_color(text_hi())
                    .child(localized_format!("Keep your changes to \"{name}\"?", "\"{name}\"의 변경 사항을 저장할까요?")),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .child(button("st-keep", tr("Save them")).on_click(cx.listener(
                        move |this, _: &gpui::ClickEvent, _w, cx| leave(this, true, cx),
                    )))
                    .child(button("st-drop", tr("Don't save")).on_click(cx.listener(
                        move |this, _: &gpui::ClickEvent, _w, cx| leave(this, false, cx),
                    )))
                    .child(button("st-stay", tr("Keep editing")).on_click(cx.listener(
                        |this, _: &gpui::ClickEvent, _w, cx| {
                            this.studio.asking = None;
                            this.studio.choosing = false;
                            cx.notify();
                        },
                    ))),
            )
    }

    pub(super) fn studio_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .bg(canvas_bg())
            .flex()
            .flex_col()
            .child(self.simple_view(cx))
            .into_any_element()
    }

    fn simple_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let effect = self.studio.effect();
        let selected = self.studio.selected;
        div()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .flex()
            .flex_row()
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _w, cx| {
                if e.pressed_button != Some(MouseButton::Left) {
                    this.studio.dragging = None;
                } else if let Some(which) = this.studio.dragging {
                    this.drag_slider(which, e.position.x, cx);
                }
            }))
            .child(self.studio_list(&effect, selected, cx))
            .map(|page| {
                if self.studio.asking.is_some() {
                    page.child(self.studio_ask(cx))
                } else if self.studio.choosing {
                    page.child(self.studio_looks(cx))
                } else {
                    page.child(self.studio_preview(&effect, cx)).child(
                        self.studio_settings(effect.layers.get(selected).cloned(), cx),
                    )
                }
            })
            .into_any_element()
    }

    /// Left column: saved effects and the draft's layers.
    fn studio_list(&mut self, effect: &StudioEffect, selected: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let mut mine = div().flex().flex_col().gap(px(2.));
        for (i, saved) in self.studio.saved.iter().enumerate() {
            let open = self.studio.saved_as.as_deref() == Some(saved.name.as_str());
            let target = saved.clone();
            mine = mine.child(
                button(format!("st-mine-{i}"), saved.name.clone())
                    .justify_start()
                    .when(open, |d| d.bg(row_selected()))
                    .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                        if this.studio.saved_as.as_deref() != Some(target.name.as_str()) {
                            this.open_draft(target.clone(), true, cx);
                        }
                    })),
            );
        }

        // Top layer first, as it covers the ones below.
        let mut layers = div().flex().flex_col().gap(px(2.));
        for (i, layer) in effect.layers.iter().enumerate().rev() {
            let [r, g, b] = layer.colour;
            let eye = if layer.visible { tr("Shown") } else { tr("Hidden") };
            let background =
                i == 0 && matches!(layer.kind, LayerKind::Solid | LayerKind::Gradient);
            let label = if background {
                tr("Background")
            } else {
                crate::i18n::layer_label(layer.kind.label())
            };
            layers = layers.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(4.))
                    .child(
                        button(format!("st-layer-{i}"), label)
                            .flex_1()
                            .justify_start()
                            .gap(px(8.))
                            .when(i == selected, |d| d.bg(row_selected()))
                            .child(div().w(px(10.)).h(px(10.)).rounded(px(2.)).bg(to_gpui_rgb(Rgb { r, g, b })))
                            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                                this.studio.selected = i;
                                cx.notify();
                            })),
                    )
                    .child(button(format!("st-eye-{i}"), eye).w(px(54.)).on_click(cx.listener(
                        move |this, _: &gpui::ClickEvent, _w, cx| {
                            this.edit_draft(
                                |e, _| {
                                    if let Some(l) = e.layers.get_mut(i) {
                                        l.visible = !l.visible;
                                    }
                                },
                                cx,
                            );
                        },
                    ))),
            );
        }

        let mut add = div().flex().flex_col().gap(px(4.));
        for kind in LayerKind::ALL {
            add = add.child(
                button(
                    format!("st-add-{}", kind.label()),
                    format!("+ {}", crate::i18n::layer_label(kind.label())),
                )
                .h_auto()
                .py(px(4.))
                .flex_col()
                .items_start()
                .child(
                    div()
                        .text_size(ts(11.))
                        .text_color(text_lo())
                        .child(tr(kind.description())),
                )
                .on_click(
                    cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                        if this.studio.choosing {
                            return;
                        }
                        this.edit_draft(
                            |e, selected| {
                                if e.layers.len() < 12 {
                                    e.layers.push(Layer::new(kind));
                                    *selected = e.layers.len() - 1;
                                }
                            },
                            cx,
                        );
                    }),
                ),
            );
        }

        div()
            .id("st-list")
            .w(px(230.))
            .flex_none()
            .h_full()
            .bg(crate::theme::side_bg())
            .overflow_y_scroll()
            .border_r_1()
            .border_color(divider())
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(heading(tr("MY EFFECTS")))
            .child(mine)
            .child(button("st-new", tr("+ New effect")).on_click(cx.listener(
                |this, _: &gpui::ClickEvent, _w, cx| {
                    this.studio.choosing = true;
                    cx.notify();
                },
            )))
            .when(!self.studio.choosing && self.studio.asking.is_none(), |d| {
                d.child(heading(tr("WHAT'S IN THIS EFFECT (TOP IS IN FRONT)")))
                    .child(layers)
                    .child(heading(tr("ADD SOMETHING")))
                    .child(add)
            })
    }

    /// Middle: the effect, moving.
    fn studio_preview(&mut self, effect: &StudioEffect, cx: &mut Context<Self>) -> impl IntoElement {
        let live = self.draft_is_live() && self.running.is_some();
        if !live {
            self.animate(cx);
        }
        let time = if live {
            effect.clock
        } else {
            self.studio.since.elapsed().as_secs_f32()
        };
        let renaming = self.studio.renaming;
        let name = if renaming {
            format!("{}▏", effect.name)
        } else {
            effect.name.clone()
        };

        let area = self.canvas_area.clone();
        let seen = self.canvas_area.get().size;
        let (aw, ah): (f32, f32) = (seen.width.into(), seen.height.into());
        let width = aw.min(ah * CANVAS_W as f32 / CANVAS_H as f32);
        let height = width * CANVAS_H as f32 / CANVAS_W as f32;
        let painted = effect_canvas(effect.clone(), time, 96, 60).size_full();
        let picture = div()
            .absolute()
            .left(px((aw - width) / 2.))
            .top(px((ah - height) / 2.))
            .w(px(width.max(0.)))
            .h(px(height.max(0.)))
            .bg(rgb(0x000000));

        let save = if self.studio.dirty || self.studio.saved_as.is_none() {
            tr("Save")
        } else {
            tr("Saved")
        };
        let delete = if self.studio.confirm_delete {
            tr("Click again to delete")
        } else {
            tr("Delete")
        };
        div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .flex()
            .flex_col()
            .p(px(12.))
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        button("st-name", name)
                            .flex_1()
                            .justify_start()
                            .when(renaming, |d| d.border_color(cyan()))
                            .on_click(cx.listener(|this, _: &gpui::ClickEvent, w, cx| {
                                this.studio.renaming = !this.studio.renaming;
                                w.focus(&this.root_focus, cx);
                                cx.notify();
                            })),
                    )
                    .child(button("st-play", if live { tr("On your PC") } else { tr("Show on my PC") }).on_click(
                        cx.listener(|this, _: &gpui::ClickEvent, _w, cx| this.play_draft(cx)),
                    ))
                    .child(button("st-save", save).on_click(cx.listener(
                        |this, _: &gpui::ClickEvent, _w, cx| this.save_draft(cx),
                    )))
                    .when(self.studio.saved_as.is_some(), |row| {
                        row.child(button("st-delete", delete).text_color(coral()).on_click(
                            cx.listener(|this, _: &gpui::ClickEvent, _w, cx| this.delete_draft(cx)),
                        ))
                    }),
            )
            .child(
                div().flex_1().min_h(px(0.)).w_full().child(
                    div()
                        .size_full()
                        .relative()
                        .overflow_hidden()
                        .child(
                            canvas(move |bounds, _, _| area.set(bounds), |_, _, _, _| ())
                                .absolute()
                                .size_full(),
                        )
                        .child(picture.child(painted)),
                ),
            )
            .child(div().text_size(ts(11.5)).text_color(text_lo()).child(
                tr("This is your effect spread across the whole PC. Click the name to rename it."),
            ))
    }

    /// A value from 0 to 100, set by clicking or dragging.
    fn slider(&mut self, which: usize, value: u8, cx: &mut Context<Self>) -> impl IntoElement {
        let area = self.studio.sliders[which].clone();
        div()
            .id(SharedString::from(format!("st-slider-{which}")))
            .relative()
            .h(px(20.))
            .w_full()
            .flex()
            .items_center()
            .cursor(CursorStyle::PointingHand)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                    this.studio.dragging = Some(which);
                    this.drag_slider(which, e.position.x, cx);
                }),
            )
            .child(
                canvas(move |bounds, _, _| area.set(bounds), |_, _, _, _| ())
                    .absolute()
                    .size_full(),
            )
            .child(
                div().w_full().h(px(8.)).rounded(px(4.)).bg(input_bg()).child(
                    div()
                        .h_full()
                        .w(gpui::relative(f32::from(value) / 100.))
                        .rounded(px(4.))
                        .bg(cyan()),
                ),
            )
    }

    /// Right column: settings of the selected layer.
    fn studio_settings(&mut self, layer: Option<Layer>, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = div()
            .id("st-settings")
            .w(px(230.))
            .flex_none()
            .h_full()
            .bg(crate::theme::side_bg())
            .overflow_y_scroll()
            .border_l_1()
            .border_color(divider())
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.));
        let Some(layer) = layer else {
            return panel.child(heading(tr("ADD SOMETHING TO BEGIN")));
        };

        let swatches = |second: bool, current: [u8; 3], cx: &mut Context<Self>| {
            let mut row = div().flex().flex_row().flex_wrap().gap(px(4.));
            for (i, colour) in PALETTE.into_iter().enumerate() {
                let [r, g, b] = colour;
                row = row.child(
                    div()
                        .id(SharedString::from(format!("st-colour-{second}-{i}")))
                        .w(px(30.))
                        .h(px(22.))
                        .rounded(px(3.))
                        .bg(to_gpui_rgb(Rgb { r, g, b }))
                        .border_2()
                        .border_color(if colour == current { text_hi() } else { divider() })
                        .cursor(CursorStyle::PointingHand)
                        .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                            this.edit_layer(
                                |l| {
                                    if second {
                                        l.second = colour;
                                    } else {
                                        l.colour = colour;
                                    }
                                },
                                cx,
                            );
                        })),
                );
            }
            row
        };

        let kind = layer.kind;
        let mut panel = panel
            .child(
                div()
                    .text_size(ts(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(text_hi())
                    .child(crate::i18n::layer_label(kind.label())),
            )
            .child(
                div()
                    .text_size(ts(12.))
                    .text_color(text_lo())
                    .child(tr(kind.description())),
            )
            .child(heading(tr("COLOUR")))
            .child(swatches(false, layer.colour, cx))
            .child(self.picker(0, layer.colour, cx));
        if kind.has_second_colour() {
            panel = panel
                .child(heading(tr("SECOND COLOUR")))
                .child(swatches(true, layer.second, cx))
                .child(self.picker(1, layer.second, cx));
        }
        if kind == LayerKind::Comet {
            let bounce = if layer.bounce {
                tr("Bounce at the edges: On")
            } else {
                tr("Bounce at the edges: Off")
            };
            let trail = if layer.own_trail {
                tr("Own trail colour: On")
            } else {
                tr("Own trail colour: Off")
            };
            panel = panel.child(button("st-trail", trail).on_click(cx.listener(
                |this, _: &gpui::ClickEvent, _w, cx| {
                    this.edit_layer(|l| l.own_trail = !l.own_trail, cx);
                },
            )));
            if layer.own_trail {
                panel = panel
                    .child(heading(tr("TRAIL COLOUR")))
                    .child(swatches(true, layer.second, cx))
                    .child(self.picker(1, layer.second, cx));
            }
            panel = panel
                .child(button("st-bounce", bounce).on_click(cx.listener(
                    |this, _: &gpui::ClickEvent, _w, cx| {
                        this.edit_layer(|l| l.bounce = !l.bounce, cx);
                    },
                )))
                .child(heading(tr("HOW SOFT IT IS")))
                .child(self.slider(10, layer.blur, cx));
        }
        if kind == LayerKind::Targets {
            let mut shapes = div().flex().flex_row().gap(px(4.));
            for (shape, label) in [(Shape::Dot, "Dots"), (Shape::Triangle, "Triangles")] {
                shapes = shapes.child(
                    button(format!("st-shape-{label}"), tr(label))
                        .flex_1()
                        .when(layer.shape == shape, |d| d.bg(row_selected()))
                        .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                            this.edit_layer(|l| l.shape = shape, cx);
                        })),
                );
            }
            let found = if layer.reveal {
                tr("Found by the radar: On")
            } else {
                tr("Found by the radar: Off")
            };
            let has_radar = self
                .studio
                .effect()
                .layers
                .iter()
                .any(|l| l.visible && l.kind == LayerKind::Radar);
            panel = panel
                .child(heading(tr("HOW MANY")))
                .child(self.slider(8, layer.amount, cx))
                .child(heading(tr("HOW RANDOM")))
                .child(self.slider(9, layer.randomness, cx))
                .child(heading(tr("SHAPE")))
                .child(shapes)
                .child(button("st-reveal", found).on_click(cx.listener(
                    |this, _: &gpui::ClickEvent, _w, cx| {
                        this.edit_layer(|l| l.reveal = !l.reveal, cx);
                    },
                )))
                .when(layer.reveal && !has_radar, |d| {
                    d.child(
                        div()
                            .text_size(ts(11.))
                            .text_color(amber())
                            .child(tr("Add a Radar for this to work.")),
                    )
                });
        }
        if kind.has_speed() {
            panel = panel
                .child(heading(if kind == LayerKind::Targets {
                    tr("HOW OFTEN NEW ONES APPEAR")
                } else {
                    tr("SPEED")
                }))
                .child(self.slider(0, layer.speed, cx));
        }
        if kind.has_size() {
            panel = panel
                .child(heading(tr(kind.size_label())))
                .child(self.slider(1, layer.size, cx));
        }
        if kind.has_direction() {
            let mut row = div().flex().flex_row().gap(px(4.));
            for (direction, label) in [
                (Direction::Left, "Left"),
                (Direction::Right, "Right"),
                (Direction::Up, "Up"),
                (Direction::Down, "Down"),
            ] {
                row = row.child(
                    button(format!("st-dir-{label}"), tr(label))
                        .flex_1()
                        .when(layer.direction == direction, |d| d.bg(row_selected()))
                        .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                            this.edit_layer(|l| l.direction = direction, cx);
                        })),
                );
            }
            panel = panel.child(heading(tr("DIRECTION"))).child(row);
        }

        let shift = |up: bool, label: &'static str, cx: &mut Context<Self>| {
            button(format!("st-{label}"), tr(label)).flex_1().on_click(cx.listener(
                move |this, _: &gpui::ClickEvent, _w, cx| {
                    this.edit_draft(
                        |e, selected| {
                            let other = if up {
                                *selected + 1
                            } else {
                                selected.wrapping_sub(1)
                            };
                            if other < e.layers.len() {
                                e.layers.swap(*selected, other);
                                *selected = other;
                            }
                        },
                        cx,
                    );
                },
            ))
        };
        panel
            .child(heading(tr("ORDER")))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(4.))
                    .child(shift(true, "Bring forward", cx))
                    .child(shift(false, "Send back", cx)),
            )
            .child(button("st-remove", tr("Remove this")).on_click(cx.listener(
                |this, _: &gpui::ClickEvent, _w, cx| {
                    this.edit_draft(
                        |e, selected| {
                            if *selected < e.layers.len() {
                                e.layers.remove(*selected);
                            }
                        },
                        cx,
                    );
                },
            )))
    }
}
