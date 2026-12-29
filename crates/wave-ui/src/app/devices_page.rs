//! The Devices page: a card for each controller, a panel in it for each channel
//! and a row in that for each fan, strip, ring or matrix.

use std::ops::Range;

use wave_io::drivers::Spot;

use gpui::AnimationExt as _;

use super::*;
use crate::theme::{chevron, icon_port, icon_shape, usage_bar};

/// What can be added to a channel, with the LED count each starts at.
const KINDS: [(&str, usize, PlacementShape); 4] = [
    ("Fan", 16, PlacementShape::Ring),
    ("Custom strip", 30, PlacementShape::Line),
    ("Ring", 12, PlacementShape::Ring),
    ("Matrix", 64, PlacementShape::Grid),
];

/// Widest the cards get, so a row's name and buttons stay near each other.
const CARDS_W: f32 = 1100.;

/// Height of a fan's or strip's row.
const ROW_H: f32 = 34.;

/// A fan or strip being dragged.
#[derive(Clone)]
struct DraggedDevice {
    /// Where the drag started.
    port: String,
    id: String,
    name: String,
    leds: usize,
    shape: PlacementShape,
    can_flash: bool,
    /// The width of its row, read off the screen once the drag is under way.
    width: std::rc::Rc<std::cell::Cell<f32>>,
}

/// The row as it looks while it is carried. GPUI keeps it where it was grabbed.
struct LiftedRow(DraggedDevice);

impl Render for LiftedRow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let d = &self.0;
        let step = |label: &'static str| div().w(px(30.)).flex().justify_center().child(label);
        let width = d.width.get();
        div()
            .w(px(if width > 0. { width } else { 520. }))
            .h(px(ROW_H))
            .rounded(px(6.))
            .bg(panel_bg())
            .border_1()
            .border_color(cyan())
            .shadow_lg()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(grip())
            .child(icon_shape(d.shape, cyan()))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .px(px(6.))
                    .truncate()
                    .text_size(ts(12.5))
                    .text_color(text_hi())
                    .child(d.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(24.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(divider())
                    .flex()
                    .items_center()
                    .text_size(ts(11.5))
                    .text_color(text_lo())
                    .child(step("-10"))
                    .child(step("-1"))
                    .child(
                        div()
                            .w(px(72.))
                            .flex()
                            .justify_center()
                            .text_color(text_hi())
                            .child(localized_format!("{} LEDs", "LED {}개", d.leds)),
                    )
                    .child(step("+1"))
                    .child(step("+10")),
            )
            .when(d.can_flash, |row| {
                row.child(flash_button("lifted-flash".to_string(), true))
            })
            .child(remove_button("lifted-remove".to_string()).child(tr("Remove")))
    }
}

/// The mark that shows a row can be dragged.
fn grip() -> gpui::Div {
    div()
        .flex_none()
        .pl(px(4.))
        .cursor(CursorStyle::OpenHand)
        .text_size(ts(13.))
        .text_color(text_dim())
        .child("\u{2630}")
}

/// A channel something can be plugged into, as the page shows it.
struct Port<'a> {
    item: &'a ChannelItem,
    /// Its place among all the channels of its controller.
    index: usize,
    devices: &'a [ComponentPlacement],
    used: usize,
}

impl WaveApp {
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

    /// A value that turns into a text field when clicked. `name` is set for a
    /// name, which starts out as it is.
    fn typed_field(
        &self,
        port: &Port,
        device: &ComponentPlacement,
        is_name: bool,
        typing: bool,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let max = port.item.max_leds;
        let (key, id) = (port.item.config_key.clone(), device.id.clone());
        let name = is_name.then(|| device.name.clone());
        let now = self
            .typing
            .as_ref()
            .filter(|t| typing && t.port == key && t.id == id && t.name == is_name);
        let label = match now {
            Some(t) if is_name => format!("{}|", t.text),
            Some(t) if !t.text.is_empty() => localized_format!("{}| LEDs", "LED {}|개", t.text),
            _ if is_name => device.name.clone(),
            _ => localized_format!("{} LEDs", "LED {}개", device.leds),
        };
        let kind = if is_name { "name" } else { "count" };
        div()
            .id(SharedString::from(format!("{kind}-{key}-{id}")))
            .h_full()
            .px(px(6.))
            .flex()
            .items_center()
            .text_color(text_hi())
            .cursor(CursorStyle::IBeam)
            .hover(|s| s.bg(row_hover()))
            .child(div().truncate().child(label))
            .when(now.is_some(), |field| {
                field
                    .bg(cyan_fill())
                    .track_focus(&self.type_focus)
                    .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                        this.typing_key(e, max, window, cx)
                    }))
            })
            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                this.start_typing(key.clone(), id.clone(), name.clone(), window, cx)
            }))
    }

    /// Saves the added controllers, drops what is kept about channels that are
    /// gone and restarts the devices.
    fn save_added(&mut self, gone: Option<String>, cx: &mut Context<Self>) {
        if let Some(prefix) = gone {
            self.change_ports(cx, |cfg| {
                cfg.components.retain(|key, _| !key.starts_with(&prefix))
            });
            self.state.collapsed.retain(|key| !key.starts_with(&prefix));
        }
        self.state.save();
        self.runtime
            .send(Command::SetAdded(self.state.added_descriptors()));
        cx.notify();
    }

    /// Folds or unfolds a controller or a channel.
    fn toggle_fold(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.state.collapsed.remove(key) {
            self.state.collapsed.insert(key.into());
        }
        self.state.save();
        cx.notify();
    }

    /// Where the dragged device is now.
    fn drag_source(&self, drag: &DraggedDevice) -> (String, String) {
        self.dragging
            .clone()
            .unwrap_or_else(|| (drag.port.clone(), drag.id.clone()))
    }

    /// Moves the dragged device into the place of `onto` on a port, or to its
    /// end, and notes which rows have to slide to their new places.
    fn move_dragged(
        &mut self,
        drag: &DraggedDevice,
        to: &str,
        onto: Option<&str>,
        max: usize,
        cx: &mut Context<Self>,
    ) {
        let (from, id) = self.drag_source(drag);
        let places = |cfg: &LayoutConfig| -> Vec<((String, String), usize)> {
            let mut ports = vec![from.as_str(), to];
            ports.dedup();
            ports
                .into_iter()
                .flat_map(|port| {
                    cfg.port_devices(port)
                        .iter()
                        .enumerate()
                        .map(move |(i, c)| ((port.to_string(), c.id.clone()), i))
                })
                .collect()
        };
        // Tried on a copy first: a full channel takes nothing.
        let mut trial = self.layout_cfg.clone();
        let Some(new_id) = trial.move_port_device(&from, &id, to, onto, max) else {
            return;
        };
        let before: std::collections::HashMap<_, _> = places(&self.layout_cfg).into_iter().collect();
        self.slides = places(&trial)
            .into_iter()
            .filter_map(|(row, now)| {
                let was = *before.get(&row)?;
                (was != now).then(|| (row, was as f32 - now as f32))
            })
            .collect();
        self.slide_round += 1;
        self.move_pending = true;
        self.dragging = Some((to.to_string(), new_id));
        self.change_ports(cx, |cfg| {
            cfg.move_port_device(&from, &id, to, onto, max);
        });
        cx.notify();
    }

    /// Makes a channel's header or empty tile take a dragged device at its end.
    fn drop_zone(
        &self,
        target: gpui::Stateful<gpui::Div>,
        port: &Port,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (key, max) = (port.item.config_key.clone(), port.item.max_leds);
        target
            .drag_over::<DraggedDevice>(|style, _, _, _| style.bg(cyan_fill()))
            .on_drop(cx.listener(move |this, drag: &DraggedDevice, _w, cx| {
                // Already there if it was carried over this channel's rows.
                if this.drag_source(drag).0 != key {
                    this.move_dragged(drag, &key, None, max, cx);
                }
            }))
    }

    /// Opens or closes the choice of what to add to a channel.
    fn toggle_adding(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.adding.as_deref() == Some(key) {
            self.adding = None;
        } else {
            self.adding = Some(key.into());
            if self.state.collapsed.remove(key) {
                self.state.save();
            }
        }
        cx.notify();
    }

    /// The channels of a device that something can be plugged into.
    fn ports(&self, device: &str) -> Vec<Port<'_>> {
        self.layout_channels
            .iter()
            .filter(|c| c.device_key == device)
            .enumerate()
            .filter(|(_, c)| c.max_leds > 0)
            .map(|(index, item)| {
                let devices = self.layout_cfg.port_devices(&item.config_key);
                Port {
                    item,
                    index,
                    devices,
                    used: devices.iter().map(|c| c.leds).sum(),
                }
            })
            .collect()
    }

    /// The colours these LEDs are being sent, thinned to what a small bar can
    /// show.
    fn sent_colours(&self, leds: Range<usize>) -> Vec<Rgb> {
        let mine = self.preview_leds.get(leds).unwrap_or(&[]);
        let step = mine.len().div_ceil(24).max(1);
        mine.iter().step_by(step).copied().collect()
    }

    fn flash_spot(&self, id: String, device: &str, spot: Spot, cx: &Context<Self>) -> AnyElement {
        let key = device.to_string();
        flash_button(id, true)
            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, _cx| {
                this.runtime.send(Command::FlashSpot {
                    key: key.clone(),
                    spot,
                });
            }))
            .into_any_element()
    }

    /// Opens the choice of what to add to a channel; closes it when it is open.
    fn add_button(&self, key: &str, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        let open = self.adding.as_deref() == Some(key);
        let id = format!("add-{key}");
        let key = key.to_string();
        quiet_button(id)
            .text_color(cyan())
            .child(if open { tr("Done") } else { tr("+ Add") })
            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                this.toggle_adding(&key, cx)
            }))
    }

    /// The things that can be added to a channel.
    fn add_panel(&self, port: &Port, can_flash: bool, cx: &Context<Self>) -> AnyElement {
        let room = port.item.max_leds.saturating_sub(port.used);
        let options = KINDS.iter().map(|&(kind, leds, shape)| {
            let key = port.item.config_key.clone();
            let leds = leds.min(room);
            div()
                .id(SharedString::from(format!("add-{key}-{kind}")))
                .flex_none()
                .h(px(40.))
                .px(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_color(divider())
                .bg(panel_bg())
                .flex()
                .items_center()
                .gap(px(9.))
                .cursor(CursorStyle::PointingHand)
                .hover(|s| s.bg(row_hover()).border_color(cyan()))
                .child(icon_shape(shape, cyan()))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(ts(12.))
                                .text_color(text_hi())
                                .child(tr(kind)),
                        )
                        .child(
                            div()
                                .text_size(ts(11.))
                                .text_color(text_dim())
                                .child(localized_format!("{leds} LEDs", "LED {leds}개")),
                        ),
                )
                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                    this.change_ports(cx, |cfg| cfg.add_port_device(&key, tr(kind), leds, shape));
                }))
        });
        let name = crate::i18n::channel_label(&port.item.channel_name);
        let (title, hint) = if room == 0 {
            (
                localized_format!("{name} is full", "{name}에 여유 공간이 없음"),
                tr("Lower an LED count or remove something to make room."),
            )
        } else if can_flash {
            (
                localized_format!("What is plugged into {name}?", "{name}에 무엇이 연결되어 있나요?"),
                tr("Add them in the order they are connected. Not sure? Press Flash and look. \
                 The LED count can be changed afterwards."),
            )
        } else {
            (
                localized_format!("What is plugged into {name}?", "{name}에 무엇이 연결되어 있나요?"),
                tr("Add them in the order they are connected. The LED count can be changed \
                 afterwards."),
            )
        };
        div()
            .w_full()
            .p(px(10.))
            .rounded(px(6.))
            .bg(cyan_fill())
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(ts(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_hi())
                            .child(title),
                    )
                    .child(div().text_size(ts(11.5)).text_color(text_lo()).child(hint)),
            )
            .when(room > 0, |panel| {
                panel.child(div().flex().flex_wrap().gap(px(8.)).children(options))
            })
            .into_any_element()
    }

    /// One fan, strip, ring or matrix.
    fn sub_device_row(
        &self,
        port: &Port,
        device: &ComponentPlacement,
        can_flash: bool,
        typing: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (key, id) = (&port.item.config_key, &device.id);
        let max = port.item.max_leds;
        let range = self.layout_cfg.port_device_range(key, id).unwrap_or(0..0);
        let step = |label: &'static str, change: isize| {
            let (key, id) = (key.clone(), id.clone());
            let stuck = if change > 0 { port.used >= max } else { device.leds <= 1 };
            div()
                .id(SharedString::from(format!("step-{key}-{id}-{label}")))
                .w(px(30.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(if stuck { text_dim() } else { text_lo() })
                .when(!stuck, |b| {
                    b.cursor(CursorStyle::PointingHand)
                        .hover(|s| s.bg(row_hover()).text_color(text_hi()))
                })
                .child(label)
                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                    this.change_ports(cx, |cfg| cfg.resize_port_device(&key, &id, change, max));
                }))
        };
        let count = self
            .typed_field(port, device, false, typing, cx)
            .w(px(72.))
            .justify_center()
            .border_l_1()
            .border_r_1()
            .border_color(divider());
        let stepper = div()
            .flex_none()
            .h(px(24.))
            .rounded(px(6.))
            .border_1()
            .border_color(divider())
            .overflow_hidden()
            .flex()
            .items_center()
            .text_size(ts(11.5))
            .child(step("-10", -10))
            .child(step("-1", -1))
            .child(count)
            .child(step("+1", 1))
            .child(step("+10", 10));
        let name = self
            .typed_field(port, device, true, typing, cx)
            .h(px(24.))
            .max_w_full()
            .rounded(px(6.));
        let slot = port.item.slot_start;
        let live = self.sent_colours(slot + range.start..slot + range.end);
        let (gone_key, gone_id) = (key.clone(), id.clone());
        let dragged = DraggedDevice {
            port: key.clone(),
            id: id.clone(),
            name: device.name.clone(),
            leds: device.leds,
            shape: device.shape,
            can_flash,
            width: Default::default(),
        };
        let carried = self
            .dragging
            .as_ref()
            .is_some_and(|(k, i)| k == key && i == id);
        let (over_key, over_id) = (key.clone(), id.clone());
        let row = div()
            .id(SharedString::from(format!("row-{key}-{id}")))
            .w_full()
            .h(px(ROW_H))
            .rounded(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            // Carried rows leave their gap behind.
            .when(carried, |row| row.opacity(0.))
            .on_drag(dragged, |drag, _, _, cx| cx.new(|_| LiftedRow(drag.clone())))
            .child(grip())
            .child(icon_shape(device.shape, text_lo()))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .text_size(ts(12.5))
                    .child(name),
            )
            .when(self.running.is_some() && !live.is_empty(), |row| {
                row.child(
                    div()
                        .w(px(72.))
                        .h(px(5.))
                        .flex_none()
                        .child(led_ribbon(live, true)),
                )
            })
            .child(stepper)
            .when(can_flash, |row| {
                row.child(self.flash_spot(
                    format!("flash-{key}-{id}"),
                    &port.item.device_key,
                    Spot::part(port.index, range),
                    cx,
                ))
            })
            .child(
                remove_button(format!("remove-{key}-{id}"))
                    .child(tr("Remove"))
                    .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                        this.change_ports(cx, |cfg| cfg.remove_port_device(&gone_key, &gone_id));
                    })),
            );
        // The gap a carried row leaves, and the slide of rows making room.
        let slot = div()
            .w_full()
            .relative()
            .rounded(px(6.))
            .when(carried, |slot| slot.bg(cyan_fill()))
            .child(row);
        let shown = match self.slides.get(&(key.clone(), id.clone())) {
            Some(&places) if !carried => slot
                .with_animation(
                    SharedString::from(format!("slide-{key}-{id}-{}", self.slide_round)),
                    gpui::Animation::new(std::time::Duration::from_millis(160))
                        .with_easing(gpui::ease_out_quint()),
                    move |slot, t| slot.top(px(places * ROW_H * (1. - t))),
                )
                .into_any_element(),
            _ => slot.into_any_element(),
        };
        // Where the pointer is gets judged by the row's resting place, which the
        // slide does not move; a row still sliding would otherwise swap back.
        div()
            .w_full()
            .on_drag_move(cx.listener(
                move |this, e: &gpui::DragMoveEvent<DraggedDevice>, _w, cx| {
                    let drag = e.drag(cx).clone();
                    drag.width.set(f32::from(e.bounds.size.width));
                    let here = (over_key.clone(), over_id.clone());
                    if this.dragging.is_none() {
                        this.dragging = Some((drag.port.clone(), drag.id.clone()));
                        cx.notify();
                    }
                    if !this.move_pending
                        && e.bounds.contains(&e.event.position)
                        && this.dragging.as_ref() != Some(&here)
                    {
                        this.move_dragged(&drag, &here.0, Some(&here.1), max, cx);
                    }
                },
            ))
            .child(shown)
            .into_any_element()
    }

    /// A channel with something on it.
    fn channel_panel(
        &self,
        port: &Port,
        can_flash: bool,
        typing: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let key = &port.item.config_key;
        let max = port.item.max_leds;
        let folded = self.state.collapsed.contains(key);
        let adding = !folded && self.adding.as_ref() == Some(key);
        let names: Vec<&str> = port.devices.iter().map(|c| c.name.as_str()).collect();
        let fold_key = key.clone();
        let head = div()
            .id(SharedString::from(format!("drop-{key}")))
            .w_full()
            .rounded(px(8.))
            .h(px(38.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .id(SharedString::from(format!("fold-{key}")))
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor(CursorStyle::PointingHand)
                    .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                        this.toggle_fold(&fold_key, cx)
                    }))
                    .child(chevron(!folded, text_dim()))
                    .child(icon_port(cyan()))
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(220.))
                            .truncate()
                            .text_size(ts(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_hi())
                            .child(crate::i18n::channel_label(&port.item.channel_name)),
                    )
                    .when(folded, |row| {
                        row.child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(ts(12.))
                                .text_color(text_dim())
                                .child(names.join(", ")),
                        )
                    }),
            )
            .child(usage_bar(port.used, max))
            .child(
                // One width, so the bars line up.
                div()
                    .w(px(96.))
                    .flex_none()
                    .text_size(ts(11.5))
                    .text_color(text_lo())
                    .child(localized_format!("{} of {max} LEDs", "LED {} / {max}개", port.used)),
            )
            .when(can_flash, |row| {
                row.child(self.flash_spot(
                    format!("flash-{key}"),
                    &port.item.device_key,
                    Spot::channel(port.index),
                    cx,
                ))
            })
            .child(self.add_button(key, cx));
        let head = self.drop_zone(head, port, cx);
        div()
            .w_full()
            .rounded(px(8.))
            .bg(input_bg())
            .border_1()
            .border_color(divider_subtle())
            .flex()
            .flex_col()
            .child(head)
            .when(!folded, |panel| {
                panel.child(
                    // The line ties the rows to their channel.
                    div()
                        .ml(px(14.))
                        .mr(px(8.))
                        .mb(px(8.))
                        .pl(px(16.))
                        .border_l_1()
                        .border_color(border_strong())
                        .flex()
                        .flex_col()
                        .children(
                            port.devices
                                .iter()
                                .map(|c| self.sub_device_row(port, c, can_flash, typing, cx)),
                        )
                        .when(adding, |rows| {
                            rows.child(
                                div().pt(px(4.)).child(self.add_panel(port, can_flash, cx)),
                            )
                        }),
                )
            })
            .into_any_element()
    }

    /// The channels with nothing on them, side by side to take little room.
    fn empty_channels(
        &self,
        ports: &[Port],
        can_flash: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if ports.is_empty() {
            return None;
        }
        let adding = |port: &&Port| self.adding.as_ref() == Some(&port.item.config_key);
        let tiles = ports.iter().map(|port| {
            let key = &port.item.config_key;
            let tile = div()
                .id(SharedString::from(format!("drop-{key}")))
                .flex_none()
                .h(px(34.))
                .pl(px(10.))
                .pr(px(4.))
                .rounded(px(8.))
                .border_1()
                .border_color(if adding(&port) { cyan() } else { divider() })
                .flex()
                .items_center()
                .gap(px(6.))
                .child(icon_port(text_dim()))
                .child(
                    div()
                        .max_w(px(160.))
                        .truncate()
                        .text_size(ts(12.))
                        .text_color(text_lo())
                        .child(crate::i18n::channel_label(&port.item.channel_name)),
                )
                .when(can_flash, |tile| {
                    tile.child(self.flash_spot(
                        format!("flash-{key}"),
                        &port.item.device_key,
                        Spot::channel(port.index),
                        cx,
                    ))
                })
                .child(self.add_button(key, cx));
            self.drop_zone(tile, port, cx)
        });
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(ts(11.5))
                        .text_color(text_dim())
                        .child(tr("Channels with nothing added yet")),
                )
                .child(div().flex().flex_wrap().gap(px(8.)).children(tiles))
                .children(
                    ports
                        .iter()
                        .find(adding)
                        .map(|port| self.add_panel(port, can_flash, cx)),
                )
                .into_any_element(),
        )
    }

    /// At the foot of a controller added by hand: its channels and removing it.
    fn added_footer(&self, device: &str, cx: &Context<Self>) -> Option<AnyElement> {
        let added = self.state.added.iter().find(|d| d.key() == device)?;
        let (id, count, max) = (added.id, added.channels, added.max_channels());
        let button = |name: &'static str, label: &'static str| {
            quiet_button(format!("{name}-{id}")).child(label)
        };
        Some(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .pr(px(6.))
                        .text_size(ts(12.))
                        .text_color(text_lo())
                        .child(localized_format!("{count} of {max} channels", "채널 {count} / {max}개")),
                )
                .when(count < max, |row| {
                    row.child(
                        button("add-channel", tr("+ Add channel"))
                            .text_color(cyan())
                            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                                if let Some(d) = this.state.added.iter_mut().find(|d| d.id == id) {
                                    d.channels += 1;
                                }
                                this.save_added(None, cx);
                            })),
                    )
                })
                .when(count > 0, |row| {
                    row.child(
                        button("drop-channel", tr("Remove last channel")).on_click(cx.listener(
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
                .child(div().flex_1())
                .child(
                    remove_button(format!("drop-device-{id}"))
                        .child(tr("Remove controller"))
                        .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                            this.state.added.retain(|d| d.id != id);
                            this.state.collapsed.remove(&format!("added:{id}"));
                            this.save_added(Some(format!("added:{id}:")), cx);
                        })),
                )
                .into_any_element(),
        )
    }

    fn controller_card(
        &self,
        index: usize,
        d: &DeviceInfo,
        typing: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let manual = d.key.starts_with("added:");
        let off = self.state.is_off(&d.key);
        let failed = d.failed.is_some();
        let can_flash = !failed && !off && !manual;
        let ports = self.ports(&d.key);
        let has_body = manual || !ports.is_empty();
        let folded = self.state.collapsed.contains(&d.key);
        let stats = self
            .stats
            .device_stats
            .iter()
            .find(|(k, _)| *k == d.key)
            .map(|(_, t)| t);
        let errors = stats.map_or(0, |t| t.errors);

        let (state, state_colour) = if failed {
            (tr("Failed").to_string(), coral())
        } else if manual {
            (tr("No driver").to_string(), text_dim())
        } else if off {
            (tr("Off").to_string(), text_dim())
        } else if errors > 0 {
            (localized_format!("Err ({errors})", "오류 ({errors})"), coral())
        } else {
            (tr("Online").to_string(), sage())
        };
        let kind = match d.kind.as_str() {
            "lightingcontroller" => tr("Controller"),
            "ram" => tr("Memory"),
            "gpu" => "GPU",
            "motherboard" => tr("Motherboard"),
            "cooler" => tr("Cooler"),
            "ledstrip" => tr("LED strip"),
            "keyboard" => tr("Keyboard"),
            "mouse" => tr("Mouse"),
            "other" => tr("Device"),
            other => other,
        };
        // An empty channel counts as one LED elsewhere; here only real ones do.
        let empty = ports.iter().filter(|p| p.devices.is_empty()).count();
        let mut facts = vec![kind.to_string()];
        if !off {
            if !ports.is_empty() {
                facts.push(localized_format!(
                    "{} of {} channels in use", "채널 {} / {}개 사용 중",
                    ports.len() - empty,
                    ports.len()
                ));
            }
            facts.push(match d.leds.saturating_sub(empty) {
                1 => tr("1 LED").to_string(),
                n => localized_format!("{n} LEDs", "LED {n}개"),
            });
        }
        facts.push(tr(&d.source).to_owned());
        if let Some(t) = stats.filter(|_| self.running.is_some()) {
            facts.push(format!("{:.1} Hz", t.hz));
            facts.push(format!("{:.2} ms", t.write_ms));
        }
        let slots = self
            .layout_channels
            .iter()
            .filter(|c| c.device_key == d.key)
            .fold(None, |all: Option<Range<usize>>, c| {
                let start = all.map_or(c.slot_start, |r| r.start);
                Some(start..c.slot_start + c.leds)
            });
        let live = self.sent_colours(slots.unwrap_or(0..0));

        let fold_key = d.key.clone();
        let title = div()
            .id(("controller", index))
            .flex_1()
            .min_w(px(0.))
            .flex()
            .items_center()
            .gap(px(10.))
            .when(has_body, |t| {
                t.cursor(CursorStyle::PointingHand).on_click(cx.listener(
                    move |this, _: &gpui::ClickEvent, _w, cx| this.toggle_fold(&fold_key, cx),
                ))
            })
            .child(
                div()
                    .w(px(12.))
                    .flex_none()
                    .when(has_body, |c| c.child(chevron(!folded, text_lo()))),
            )
            .child(
                div()
                    .size(px(34.))
                    .flex_none()
                    .rounded(px(8.))
                    .bg(if off { input_bg() } else { cyan_fill() })
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_chip(if off { text_dim() } else { cyan() })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(ts(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if off { text_lo() } else { text_hi() })
                                    .child(crate::i18n::controller_label(&d.name, manual)),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(ts(11.5))
                                    .text_color(state_colour)
                                    .child(dot(state_colour))
                                    .child(state),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(px(12.))
                            .text_size(ts(11.5))
                            .text_color(text_lo())
                            .children(facts.into_iter().map(|f| div().flex_none().child(f))),
                    )
                    .children(d.failed.clone().map(|why| {
                        div().text_size(ts(12.)).text_color(coral()).child(crate::i18n::diagnostic(&why))
                    })),
            );

        let (flash_key, power_key) = (d.key.clone(), d.key.clone());
        let head = div()
            .w_full()
            .px(px(12.))
            .py(px(10.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(title)
            .when(can_flash && self.running.is_some(), |head| {
                head.child(
                    div()
                        .w(px(84.))
                        .h(px(8.))
                        .flex_none()
                        .child(led_ribbon(live, true)),
                )
            })
            .when(!manual, |head| {
                head.child(
                    flash_button(format!("flash-device-{index}"), can_flash).on_click(cx.listener(
                        move |this, _: &gpui::ClickEvent, _w, _cx| {
                            if can_flash {
                                this.runtime.send(Command::FlashDevice(flash_key.clone()));
                            }
                        },
                    )),
                )
                .child(power_switch(index, !off, !failed).on_click(cx.listener(
                    move |this, _: &gpui::ClickEvent, _w, cx| {
                        if failed {
                            return;
                        }
                        let on = this.state.is_off(&power_key);
                        this.state.set_on(&power_key, on);
                        this.state.save();
                        this.runtime.send(Command::SetDeviceEnabled {
                            key: power_key.clone(),
                            on,
                        });
                        cx.notify();
                    },
                )))
            });

        let (empty, in_use): (Vec<Port>, Vec<Port>) =
            ports.into_iter().partition(|p| p.devices.is_empty());
        div()
            .w_full()
            .flex_none()
            .rounded(px(10.))
            .bg(panel_bg())
            .border_1()
            .border_color(divider())
            .flex()
            .flex_col()
            .child(head)
            .when(has_body && !folded, |card| {
                card.child(
                    div()
                        .w_full()
                        .p(px(12.))
                        .border_t_1()
                        .border_color(divider_subtle())
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .children(
                            in_use
                                .iter()
                                .map(|p| self.channel_panel(p, can_flash, typing, cx)),
                        )
                        .children(self.empty_channels(&empty, can_flash, cx))
                        .children(self.added_footer(&d.key, cx)),
                )
            })
            .into_any_element()
    }

    /// The controllers that can be added by hand.
    fn add_controller_panel(&self, cx: &Context<Self>) -> AnyElement {
        // A detected one needs no adding by hand.
        let detected = self.devices.iter().any(|d| d.key.starts_with("nollie:"));
        let models = MODELS
            .iter()
            .filter(|&&(model, _)| model != "Nollie 8" || !detected)
            .map(|&(model, _)| {
                text_button(format!("add-device-{model}"))
                    .child(format!("+ {}", tr(model)))
                    .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _w, cx| {
                        this.state.add_device(model);
                        this.adding_controller = false;
                        this.save_added(None, cx);
                    }))
            });
        div()
            .w_full()
            .flex_none()
            .p(px(12.))
            .rounded(px(10.))
            .bg(cyan_fill())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(260.))
                    .text_size(ts(12.))
                    .text_color(text_lo())
                    .child(
                        tr("Wave finds the controllers it can light by itself. One added here can be \
                         planned in Layout, but it does not light up yet."),
                    ),
            )
            .children(models)
            .into_any_element()
    }

    pub(super) fn devices_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let typing = self.type_focus.is_focused(window);
        self.move_pending = false;
        if !cx.has_active_drag() {
            self.dragging = None;
            self.slides.clear();
        }
        let cards: Vec<AnyElement> = self
            .devices
            .iter()
            .enumerate()
            .map(|(index, d)| self.controller_card(index, d, typing, cx))
            .collect();
        let connected = self.devices.iter().filter(|d| d.failed.is_none()).count();
        let none = cards.is_empty();

        div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .bg(canvas_bg())
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px(px(14.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(divider())
                    .flex()
                    .items_center()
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
                                    .flex()
                                    .items_baseline()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .text_size(ts(18.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(text_hi())
                                            .child(tr("Devices")),
                                    )
                                    .child(
                                        div()
                                            .text_size(ts(12.5))
                                            .text_color(text_lo())
                                            .child(localized_format!("{connected} connected", "{connected}개 연결됨")),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(ts(12.))
                                    .text_color(text_dim())
                                    .child(tr("Press Flash to make something blink and see which one it is.")),
                            )
                            .child(
                                div()
                                    .id("missing-device")
                                    .text_size(ts(12.))
                                    .text_color(cyan())
                                    .cursor(CursorStyle::PointingHand)
                                    .child(tr("Missing a device?"))
                                    .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                                        this.open_bridge_popup(cx)
                                    })),
                            ),
                    )
                    .child(
                        text_button("add-controller".into())
                            .child(if self.adding_controller {
                                tr("Cancel")
                            } else {
                                tr("+ Add controller")
                            })
                            .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                                this.adding_controller = !this.adding_controller;
                                cx.notify();
                            })),
                    )
                    .child(
                        text_button("rescan-devices".into())
                            .child(tr("Rescan"))
                            .on_click(cx.listener(|this, _: &gpui::ClickEvent, _w, cx| {
                                this.error = None;
                                this.runtime.send(Command::Rescan);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("devices-list-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .p(px(14.))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(CARDS_W))
                            .mx_auto()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .when(self.adding_controller, |list| {
                                list.child(self.add_controller_panel(cx))
                            })
                            .children(cards)
                            .when(none, |list| {
                                list.child(
                                    div()
                                        .py(px(40.))
                                        .flex()
                                        .justify_center()
                                        .text_size(ts(12.5))
                                        .text_color(text_lo())
                                        .child(
                                            tr("No lighting devices found. Connect one and press \
                                             Rescan."),
                                        ),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(14.))
                    .py(px(10.))
                    .bg(panel_bg())
                    .border_t_1()
                    .border_color(divider())
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_none()
                            .text_size(ts(12.))
                            .text_color(text_lo())
                            .child(tr("Hardware output")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(12.))
                            .child(led_ribbon(self.preview.clone(), self.running.is_some())),
                    ),
            )
            .into_any_element()
    }
}

/// The Flash button, the same at every level so it is easy to recognise.
fn flash_button(id: String, enabled: bool) -> gpui::Stateful<gpui::Div> {
    let button = if enabled {
        text_button(id)
    } else {
        outlined(plain_button(id)).text_color(text_dim())
    };
    button
        .px(px(9.))
        .h(px(24.))
        .text_size(ts(11.5))
        .child(tr("Flash"))
}

/// A button with an outline.
pub(super) fn text_button(id: String) -> gpui::Stateful<gpui::Div> {
    outlined(quiet_button(id))
}

fn outlined(button: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    button
        .px(px(11.))
        .h(px(28.))
        .border_1()
        .border_color(divider())
        .bg(input_bg())
        .text_size(ts(12.))
        .text_color(text_mid())
}

/// A button that is only its text until the mouse is over it.
fn quiet_button(id: String) -> gpui::Stateful<gpui::Div> {
    plain_button(id)
        .cursor(CursorStyle::PointingHand)
        .hover(|s| s.bg(row_hover()))
}

/// A quiet button that turns red under the mouse.
fn remove_button(id: String) -> gpui::Stateful<gpui::Div> {
    plain_button(id)
        .text_color(text_dim())
        .cursor(CursorStyle::PointingHand)
        .hover(|s| s.bg(row_hover()).text_color(coral()))
}

fn plain_button(id: String) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id))
        .flex_none()
        .px(px(8.))
        .h(px(24.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .text_size(ts(11.5))
        .text_color(text_lo())
}

fn power_switch(index: usize, on: bool, enabled: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(("power", index))
        .flex_none()
        .w(px(62.))
        .h(px(24.))
        .flex()
        .items_center()
        .justify_end()
        .gap(px(7.))
        .text_size(ts(11.5))
        .text_color(if on && enabled { text_mid() } else { text_dim() })
        .when(enabled, |s| s.cursor(CursorStyle::PointingHand))
        .child(if on { tr("On") } else { tr("Off") })
        .child(
            div()
                .w(px(32.))
                .h(px(18.))
                .p(px(2.))
                .rounded_full()
                .border_1()
                .border_color(if on && enabled { cyan() } else { border_strong() })
                .bg(if on && enabled { cyan() } else { input_bg() })
                .flex()
                .items_center()
                .when(on, |s| s.justify_end())
                .child(
                    div()
                        .size(px(12.))
                        .rounded_full()
                        .bg(if on && enabled { cta_text() } else { text_dim() }),
                ),
        )
}
