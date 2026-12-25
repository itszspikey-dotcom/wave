//! Dual theme system for Wave RGB:
//! - Default: **Light Liquid Glass** (airy pearl frost, translucent milk-glass
//!   panels, crisp specular hairlines, refined sapphire/iris/jade/rose accents).
//! - Alternate: **Dark Graphite** (Argus-inspired warm-neutral charcoal).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use gpui::prelude::*;
use gpui::{
    canvas, div, point, px, rgb, rgba, AnyElement, Background, Bounds, FontWeight, PathBuilder,
    Pixels, Rgba, SharedString,
};
use wave_core::{PlacementShape, Rgb};

use crate::look;

static LIGHT_MODE: AtomicBool = AtomicBool::new(false);
static CHRISTMAS: AtomicBool = AtomicBool::new(false);

#[inline]
pub fn is_christmas() -> bool {
    CHRISTMAS.load(Ordering::Relaxed)
}

#[inline]
pub fn set_christmas(on: bool) {
    CHRISTMAS.store(on, Ordering::Relaxed);
}

#[inline]
pub fn is_light() -> bool {
    LIGHT_MODE.load(Ordering::Relaxed)
}

#[inline]
pub fn set_light(light: bool) {
    LIGHT_MODE.store(light, Ordering::Relaxed);
}

// ---------------------------------------------------------------------------
// Surfaces
// ---------------------------------------------------------------------------

/// A text size, scaled the way RustyFiles' setting asks.
pub fn ts(size: f32) -> Pixels {
    px(size * look::text_scale())
}

/// The top bar, page list and status bar.
pub fn chrome_bg() -> Rgba {
    side_bg()
}
/// Surfaces at the edges that hold text: solid enough that the wallpaper
/// behind a see-through window does not compete with it.
pub fn side_bg() -> Rgba {
    // The sidebar colour lies over the window colour.
    if let (Some(side), Some(window)) = (look::colour("sidebar"), look::colour("window")) {
        return window.blend(side);
    }
    if is_christmas() {
        // Frosted glass.
        if is_light() {
            rgba(0xE4F4FFB0)
        } else {
            rgba(0x16344E8C)
        }
    } else if is_light() {
        rgba(0xF8FAFFB8)
    } else {
        rgba(0x0A0B0E99)
    }
}
pub fn canvas_bg() -> Rgba {
    if let Some(c) = look::colour("content") {
        return c;
    }
    if is_christmas() {
        // A thin wash of ice.
        if is_light() {
            rgba(0xD6EEFF44)
        } else {
            rgba(0x5FAEE81F)
        }
    } else if is_light() {
        rgba(0xF8FAFF33)
    } else {
        rgba(0x0C0D103D)
    }
}
pub fn panel_bg() -> Rgba {
    if let Some(c) = look::colour("card") {
        return c;
    }
    if is_christmas() {
        rgba(if is_light() { 0xFFFFFF80 } else { 0xCDEBFF14 })
    } else if is_light() {
        rgba(0xFFFFFF66)
    } else {
        rgba(0xFFFFFF0A)
    }
}
/// Laid under the whole window. `see_through` of 100 leaves it clear.
pub fn backing(see_through: u8) -> Rgba {
    if let Some(window) = look::colour("window") {
        // A solid window has nothing behind it to show.
        let solid = look::get(|l| Some(l.material == "solid")).unwrap_or(false);
        return if solid { Rgba { a: 1.0, ..window } } else { window };
    }
    let mut colour = if is_christmas() {
        rgb(if is_light() { 0xE6F4FF } else { 0x0C1826 })
    } else if is_light() {
        rgb(0xEEF2F8)
    } else {
        rgb(0x101115)
    };
    colour.a = 1.0 - f32::from(see_through.min(100)) / 100.0;
    colour
}

/// Opaque surface for the tray flyout when glass is off.
pub fn popup_bg() -> Rgba {
    if let Some(c) = look::colour("card") {
        return c;
    }
    if is_light() {
        rgb(0xF3F5FA)
    } else {
        rgb(0x17191F)
    }
}
/// Translucent tint for the tray flyout; the glass behind it shows through.
pub fn popup_glass() -> Rgba {
    if let Some(c) = look::colour("window") {
        return c;
    }
    if is_light() {
        rgba(0xF6F8FDB8)
    } else {
        rgba(0x14161DB0)
    }
}
pub fn input_bg() -> Rgba {
    if is_light() {
        rgba(0xFFFFFF85)
    } else {
        rgba(0x00000038)
    }
}
pub fn row_hover() -> Rgba {
    if let Some(c) = look::colour("hover") {
        return c;
    }
    if is_light() {
        rgba(0xFFFFFF78)
    } else {
        rgba(0xFFFFFF0F)
    }
}
pub fn row_selected() -> Rgba {
    if let Some(c) = look::colour("selection") {
        return c;
    }
    if is_light() {
        rgba(0xFFFFFFA8)
    } else {
        rgba(0xFFFFFF16)
    }
}
/// The running effect's colour as `0x01RRGGBB`, or 0 for none.
static ACCENT: AtomicU32 = AtomicU32::new(0);

/// The colour that stands out most in `strip`: the commonest hue among the
/// vivid cells, or their grey if nothing has a hue. `None` if all is dark.
fn main_colour(strip: &[Rgb]) -> Option<[u8; 3]> {
    let mut bins = [[0u32; 4]; 12];
    let mut grey = [0u32; 4];
    for c in strip {
        let [r, g, b] = [c.r, c.g, c.b].map(i32::from);
        let max = r.max(g).max(b);
        let spread = max - r.min(g).min(b);
        if max < 16 {
            continue;
        }
        let (bin, weight) = if spread * 4 < max {
            (&mut grey, max as u32)
        } else {
            let sixth = if max == r {
                ((g - b) * 2 / spread).rem_euclid(12)
            } else if max == g {
                (b - r) * 2 / spread + 4
            } else {
                (r - g) * 2 / spread + 8
            };
            (&mut bins[sixth.rem_euclid(12) as usize], spread as u32)
        };
        for (sum, v) in bin.iter_mut().zip([r, g, b]) {
            *sum += v as u32 * weight;
        }
        bin[3] += weight;
    }
    let best = bins.into_iter().max_by_key(|b| b[3]).filter(|b| b[3] > 0);
    let [r, g, b, n] = best.unwrap_or(grey);
    (n > 0).then(|| [r, g, b].map(|v| (v / n) as u8))
}

/// Scales a colour so it can be seen against the theme.
fn readable(colour: [u8; 3], light: bool) -> [u8; 3] {
    let max = u32::from(colour.into_iter().max().unwrap_or(0).max(1));
    let want = if light { 150 } else { 215 };
    colour.map(|v| (u32::from(v) * want / max).min(255) as u8)
}

/// Moves the accent part of the way to what the effect shows now. `None`
/// returns it to the normal one.
pub fn follow_accent(strip: Option<&[Rgb]>) {
    let Some(strip) = strip else {
        ACCENT.store(0, Ordering::Relaxed);
        return;
    };
    // A dark moment keeps the last colour.
    let Some(next) = main_colour(strip) else {
        return;
    };
    let old = ACCENT.load(Ordering::Relaxed);
    let mixed = if old == 0 {
        next
    } else {
        let [_, r, g, b] = old.to_be_bytes();
        [0, 1, 2].map(|i| ((u16::from([r, g, b][i]) + u16::from(next[i])) / 2) as u8)
    };
    let [r, g, b] = mixed;
    ACCENT.store(u32::from_be_bytes([1, r, g, b]), Ordering::Relaxed);
}

/// Highlight colour for whatever marks the running effect.
pub fn accent() -> Rgba {
    if let Some(c) = look::colour("accent") {
        return c;
    }
    match ACCENT.load(Ordering::Relaxed) {
        0 => cyan(),
        packed => {
            let [_, r, g, b] = packed.to_be_bytes();
            let [r, g, b] = readable([r, g, b], is_light());
            rgb(u32::from_be_bytes([0, r, g, b]))
        }
    }
}

/// [`accent`] as a row background.
pub fn accent_wash(alpha: f32) -> Rgba {
    Rgba {
        a: alpha,
        ..accent()
    }
}

#[cfg(test)]
mod accent_tests {
    use super::*;

    #[test]
    fn the_accent_is_the_commonest_vivid_hue() {
        let green = Rgb { r: 0, g: 40, b: 5 };
        let red = Rgb { r: 30, g: 0, b: 0 };
        let dark = Rgb { r: 3, g: 3, b: 3 };
        assert_eq!(
            main_colour(&[dark, green, green, red]),
            Some([0, 40, 5])
        );
        assert_eq!(main_colour(&[dark]), None);
        assert_eq!(readable([0, 40, 5], false)[1], 215);
    }
}

/// Fairy lights under the title bar and snow drifting down the window. Draws
/// only, so clicks pass straight through.
pub fn snowfall(time: f32) -> AnyElement {
    let light = is_light();
    canvas(
        |_bounds, _window, _cx| (),
        move |bounds: Bounds<Pixels>, _state, window, _cx| {
            let x0: f32 = bounds.origin.x.into();
            let y0: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w <= 2.0 || h <= 40.0 {
                return;
            }
            let mut round = |x: f32, y: f32, size: f32, rgba_value: u32| {
                let area = Bounds {
                    origin: point(px(x - size / 2.0), px(y - size / 2.0)),
                    size: gpui::size(px(size), px(size)),
                };
                window.paint_quad(
                    gpui::fill(area, rgba(rgba_value)).corner_radii(px(size / 2.0)),
                );
            };
            // The string of lights, each colour brightening in turn.
            const BULBS: [u32; 4] = [0xFF3B3B00, 0x35D05A00, 0xFFC53D00, 0x4EA8FF00];
            let step = 34.0;
            for i in 0..(w / step) as usize + 1 {
                let x = x0 + i as f32 * step + step / 2.0;
                let y = y0 + 36.0 + if i % 2 == 0 { 1.0 } else { 4.0 };
                let lit = (i + (time * 1.5) as usize) % 3 != 0;
                let colour = BULBS[i % BULBS.len()];
                if lit {
                    round(x, y, 13.0, colour | 0x30);
                }
                round(x, y, 5.0, colour | if lit { 0xF0 } else { 0x60 });
            }
            let flake = if light { 0x8FA8C800 } else { 0xFFFFFF00 };
            for i in 0..90u32 {
                // Fixed pseudo-random traits for this flake.
                let part = |salt: u32| {
                    let mut v = i.wrapping_mul(0x9E37_79B9) ^ salt.wrapping_mul(0x85EB_CA6B);
                    v = (v ^ (v >> 15)).wrapping_mul(0x2C1B_3C6D);
                    v = (v ^ (v >> 12)).wrapping_mul(0x297A_2D39);
                    v ^= v >> 15;
                    (v >> 16) as f32 / 65_535.0
                };
                let size = 1.5 + part(1) * 3.0;
                let fall = 14.0 + size * 9.0;
                let y = y0 + (part(2) * h + time * fall).rem_euclid(h);
                let sway = (time * (0.4 + part(3)) + part(4) * 6.3).sin() * 12.0;
                let x = x0 + part(5) * w + sway;
                round(x, y, size, flake | (0x50 + (size * 22.0) as u32));
            }
        },
    )
    .size_full()
    .into_any_element()
}

pub fn row_active() -> Rgba {
    if is_light() {
        rgba(0xBAE6FD8C)
    } else {
        rgba(0x4EC2D424)
    }
}

pub fn divider() -> Rgba {
    if let Some(c) = look::colour("divider") {
        return c;
    }
    if is_christmas() {
        rgba(if is_light() { 0x1673B830 } else { 0xBFE4FF30 })
    } else if is_light() {
        rgba(0x0F172A18)
    } else {
        rgba(0xFFFFFF18)
    }
}
pub fn divider_subtle() -> Rgba {
    if is_light() {
        rgba(0x0F172A0E)
    } else {
        rgba(0xFFFFFF0C)
    }
}
pub fn border_strong() -> Rgba {
    if let Some(c) = look::colour("border") {
        return c;
    }
    if is_light() {
        rgba(0x0F172A2B)
    } else {
        rgba(0xFFFFFF2E)
    }
}

// ---------------------------------------------------------------------------
// Text hierarchy (high contrast on both frosted light & smoky dark)
// ---------------------------------------------------------------------------

pub fn text_hi() -> Rgba {
    if let Some(c) = look::colour("text") {
        return c;
    }
    if is_light() {
        rgb(0x090E1A)
    } else {
        rgb(0xF3F4F8)
    }
}
pub fn text_mid() -> Rgba {
    if let Some(c) = look::colour("text_secondary") {
        return c;
    }
    if is_light() {
        rgb(0x1E293B)
    } else {
        rgb(0xD6D9E4)
    }
}
pub fn text_lo() -> Rgba {
    if let Some(c) = look::colour("text_secondary") {
        return c;
    }
    if is_light() {
        rgb(0x3F4D63)
    } else {
        rgb(0xB0B5C6)
    }
}
pub fn text_dim() -> Rgba {
    if let Some(c) = look::colour("text_tertiary") {
        return c;
    }
    if is_light() {
        rgb(0x5A6880)
    } else {
        rgb(0x8E95A8)
    }
}

// ---------------------------------------------------------------------------
// Accents (tuned for razor contrast in both Light Glass & Dark Graphite)
// ---------------------------------------------------------------------------

pub fn cyan() -> Rgba {
    if let Some(c) = look::colour("accent") {
        return c;
    }
    if is_christmas() {
        // Ice blue.
        if is_light() {
            rgb(0x1673B8)
        } else {
            rgb(0x9FDCFF)
        }
    } else if is_light() {
        rgb(0x0284C7)
    } else {
        rgb(0x4EC2D4)
    }
}
pub fn cyan_hover() -> Rgba {
    if is_christmas() {
        if is_light() {
            rgb(0x105C96)
        } else {
            rgb(0xC4EAFF)
        }
    } else if is_light() {
        rgb(0x0369A1)
    } else {
        rgb(0x62CDDD)
    }
}
pub fn cyan_fill() -> Rgba {
    if is_christmas() {
        rgba(0x9FDCFF26)
    } else if is_light() {
        rgba(0x0284C722)
    } else {
        rgba(0x4EC2D426)
    }
}
pub fn cta_text() -> Rgba {
    if let Some(c) = look::colour("accent_text") {
        return c;
    }
    if is_light() {
        rgb(0xFFFFFF)
    } else {
        rgb(0x11181C)
    }
}
pub fn lavender() -> Rgba {
    if is_light() {
        rgb(0x6366F1)
    } else {
        rgb(0x8D96E8)
    }
}
pub fn lavender_fill() -> Rgba {
    if is_light() {
        rgba(0x6366F120)
    } else {
        rgba(0x8D96E826)
    }
}
pub fn amber() -> Rgba {
    if is_light() {
        rgb(0xD97706)
    } else {
        rgb(0xD8A252)
    }
}
pub fn amber_fill() -> Rgba {
    if is_light() {
        rgba(0xD9770620)
    } else {
        rgba(0xD8A25226)
    }
}
pub fn sage() -> Rgba {
    if is_light() {
        rgb(0x059669)
    } else {
        rgb(0x4BB984)
    }
}
pub fn coral() -> Rgba {
    if is_light() {
        rgb(0xE11D48)
    } else {
        rgb(0xDE5E43)
    }
}
pub fn coral_hover() -> Rgba {
    if is_light() {
        rgb(0xBE123C)
    } else {
        rgb(0xEA6B50)
    }
}

// Canvas-specific tokens
pub fn canvas_empty_bg() -> Rgba {
    if is_light() {
        rgb(0xEBF0F8)
    } else {
        rgb(0x141418)
    }
}
pub fn canvas_veil() -> Rgba {
    if is_light() {
        rgba(0xFFFFFF2E)
    } else {
        rgba(0x09090D52)
    }
}
pub fn grid_minor() -> Rgba {
    if is_light() {
        rgba(0x0F172A12)
    } else {
        rgba(0xFFFFFF0B)
    }
}
pub fn grid_major() -> Rgba {
    if is_light() {
        rgba(0x0F172A24)
    } else {
        rgba(0xFFFFFF18)
    }
}
pub fn box_fill(selected: bool) -> Rgba {
    if is_light() {
        if selected {
            rgba(0x0284C726)
        } else {
            rgba(0xFFFFFF6E)
        }
    } else if selected {
        rgba(0x4EC2D41C)
    } else {
        rgba(0x16182048)
    }
}
pub fn box_hdr(selected: bool) -> Rgba {
    if is_light() {
        if selected {
            rgba(0x0284C7CC)
        } else {
            rgba(0xFFFFFFCC)
        }
    } else if selected {
        rgba(0x28434DCC)
    } else {
        rgba(0x1E2028B8)
    }
}

/// Subtle transparent glass tint letting GPUI's `WindowBackgroundAppearance::Blurred`
/// show live blurred desktop/window content right through every surface.
pub fn glass_backdrop() -> AnyElement {
    div().into_any_element()
}

pub fn to_gpui_rgb(c: Rgb) -> Rgba {
    rgb(((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32)
}

// ---------------------------------------------------------------------------
// Crisp geometric icons
// ---------------------------------------------------------------------------

pub fn wave_mark(active: bool) -> AnyElement {
    let a = if active { cyan() } else { text_hi() };
    let b = if active { sage() } else { lavender() };
    div()
        .w(px(14.))
        .h(px(14.))
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(2.))
        .child(div().w(px(2.)).h(px(6.)).rounded_sm().bg(a))
        .child(div().w(px(2.)).h(px(12.)).rounded_sm().bg(b))
        .child(div().w(px(2.)).h(px(8.)).rounded_sm().bg(a))
        .into_any_element()
}

pub fn search_icon(color: Rgba) -> AnyElement {
    div()
        .relative()
        .w(px(13.))
        .h(px(13.))
        .flex_none()
        .child(
            div()
                .w(px(9.))
                .h(px(9.))
                .rounded_full()
                .border_1()
                .border_color(color),
        )
        .child(
            div()
                .absolute()
                .left(px(8.))
                .top(px(8.))
                .w(px(3.5))
                .h(px(1.5))
                .bg(color),
        )
        .into_any_element()
}

pub fn icon_grid(color: Rgba) -> AnyElement {
    let sq = || div().w(px(4.5)).h(px(4.5)).border_1().border_color(color);
    div()
        .w(px(13.))
        .h(px(13.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.))
        .child(div().flex().flex_row().gap(px(2.)).child(sq()).child(sq()))
        .child(div().flex().flex_row().gap(px(2.)).child(sq()).child(sq()))
        .into_any_element()
}

pub fn icon_pulse(color: Rgba) -> AnyElement {
    let pts = vec![0.35, 0.35, 0.78, 0.15, 0.92, 0.35, 0.35];
    div()
        .w(px(13.))
        .h(px(13.))
        .child(mini_stroke_line(pts, 1.0, color, 1.3))
        .into_any_element()
}

pub fn icon_chip(color: Rgba) -> AnyElement {
    div()
        .w(px(13.))
        .h(px(13.))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(9.))
                .h(px(9.))
                .border_1()
                .border_color(color)
                .flex()
                .items_center()
                .justify_center()
                .child(div().w(px(3.)).h(px(3.)).bg(color)),
        )
        .into_any_element()
}

pub fn icon_layout(color: Rgba) -> AnyElement {
    div()
        .w(px(13.))
        .h(px(13.))
        .border_1()
        .border_color(color)
        .p(px(1.5))
        .flex()
        .flex_col()
        .gap(px(1.5))
        .child(div().w_full().h(px(2.5)).bg(color))
        .child(
            div()
                .flex_1()
                .flex()
                .flex_row()
                .gap(px(1.5))
                .child(div().flex_1().h_full().border_1().border_color(color))
                .child(div().w(px(3.)).h_full().bg(color)),
        )
        .into_any_element()
}

pub fn icon_settings(color: Rgba) -> AnyElement {
    div()
        .w(px(13.))
        .h(px(13.))
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(3.5))
        .child(
            div()
                .w_full()
                .h(px(1.5))
                .bg(color)
                .flex()
                .items_center()
                .pl(px(2.))
                .child(div().w(px(3.5)).h(px(4.)).bg(color)),
        )
        .child(
            div()
                .w_full()
                .h(px(1.5))
                .bg(color)
                .flex()
                .items_center()
                .pl(px(7.))
                .child(div().w(px(3.5)).h(px(4.)).bg(color)),
        )
        .into_any_element()
}

/// Points down when what it belongs to is unfolded, and right when folded.
pub fn chevron(open: bool, color: Rgba) -> AnyElement {
    canvas(
        |_bounds, _window, _cx| (),
        move |bounds: Bounds<Pixels>, _state, window, _cx| {
            let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
            let points = if open {
                [at(2., 4.), at(6., 8.), at(10., 4.)]
            } else {
                [at(4., 2.), at(8., 6.), at(4., 10.)]
            };
            let mut line = PathBuilder::stroke(px(1.5));
            line.move_to(points[0]);
            line.line_to(points[1]);
            line.line_to(points[2]);
            if let Ok(path) = line.build() {
                window.paint_path(path, Background::from(color));
            }
        },
    )
    .size(px(12.))
    .flex_none()
    .into_any_element()
}

/// A connector with its pins, for a controller's channel.
pub fn icon_port(color: Rgba) -> AnyElement {
    let pin = || div().w(px(1.5)).h(px(4.)).bg(color);
    div()
        .w(px(15.))
        .h(px(11.))
        .flex_none()
        .rounded(px(2.5))
        .border_1()
        .border_color(color)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(2.))
        .child(pin())
        .child(pin())
        .child(pin())
        .into_any_element()
}

/// What a fan or ring, a strip or a matrix looks like.
pub fn icon_shape(shape: PlacementShape, color: Rgba) -> AnyElement {
    let led = || div().size(px(3.)).flex_none().rounded_full().bg(color);
    let icon = div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center();
    match shape {
        PlacementShape::Ring => icon
            .rounded_full()
            .border_1()
            .border_color(color)
            .child(div().size(px(5.)).rounded_full().bg(color)),
        PlacementShape::Line => icon.child(
            div()
                .w(px(16.))
                .h(px(7.))
                .rounded(px(2.))
                .border_1()
                .border_color(color)
                .flex()
                .items_center()
                .justify_center()
                .gap(px(1.5))
                .child(led())
                .child(led())
                .child(led()),
        ),
        PlacementShape::Grid => {
            let row = || div().flex().gap(px(2.)).children((0..3).map(|_| led()));
            icon.flex_col()
                .gap(px(2.))
                .children((0..3).map(|_| row()))
        }
    }
    .into_any_element()
}

/// How much of a channel is taken up.
pub fn usage_bar(used: usize, max: usize) -> AnyElement {
    let part = used as f32 / max.max(1) as f32;
    div()
        .w(px(64.))
        .h(px(4.))
        .flex_none()
        .rounded_full()
        .bg(divider())
        .child(
            div()
                .h_full()
                .w(gpui::relative(part.min(1.0)))
                .rounded_full()
                .bg(if used >= max { amber() } else { cyan() }),
        )
        .into_any_element()
}

pub fn dot(color: Rgba) -> AnyElement {
    div()
        .w(px(5.5))
        .h(px(5.5))
        .rounded_full()
        .flex_none()
        .bg(color)
        .into_any_element()
}

pub fn inline_tag(label: impl Into<SharedString>, fg: Rgba) -> AnyElement {
    let bg_col = if is_light() {
        rgb(0xE8EEF7)
    } else {
        rgb(0x2F2F37)
    };
    let bdr = if is_light() {
        rgb(0xCED8E8)
    } else {
        rgb(0x3B3B45)
    };
    div()
        .px(px(5.))
        .py(px(0.5))
        .rounded(px(4.))
        .bg(bg_col)
        .border_1()
        .border_color(bdr)
        .text_size(ts(11.))
        .text_color(fg)
        .child(label.into())
        .into_any_element()
}

pub fn keycap(label: impl Into<SharedString>) -> AnyElement {
    let bg_col = if is_light() {
        rgb(0xFFFFFF)
    } else {
        rgb(0x24242A)
    };
    let bdr = if is_light() {
        rgb(0xCBD5E1)
    } else {
        rgb(0x373742)
    };
    div()
        .px(px(4.5))
        .py(px(1.))
        .rounded(px(4.))
        .bg(bg_col)
        .border_1()
        .border_color(bdr)
        .text_size(ts(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(text_lo())
        .child(label.into())
        .into_any_element()
}

// ---------------------------------------------------------------------------
// GPU-painted vector charts
// ---------------------------------------------------------------------------

pub fn area_chart(
    values: Vec<f32>,
    max_val: f32,
    stroke: Rgba,
    fill: Rgba,
    show_grid: bool,
) -> AnyElement {
    let cap = max_val.max(0.001);
    let light = is_light();
    canvas(
        |_bounds, _window, _cx| (),
        move |bounds: Bounds<Pixels>, _state, window, _cx| {
            let x0: f32 = bounds.origin.x.into();
            let y0: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w <= 2.0 || h <= 2.0 {
                return;
            }

            if show_grid {
                let grid_col = if light {
                    rgba(0x0F172A12)
                } else {
                    rgba(0xFFFFFF0E)
                };
                for frac in [0.25f32, 0.5, 0.75] {
                    let gy = y0 + h * frac;
                    let mut gp = PathBuilder::stroke(px(1.0));
                    gp.move_to(point(px(x0), px(gy)));
                    gp.line_to(point(px(x0 + w), px(gy)));
                    if let Ok(path) = gp.build() {
                        window.paint_path(path, Background::from(grid_col));
                    }
                }
                for frac in [0.2f32, 0.4, 0.6, 0.8] {
                    let gx = x0 + w * frac;
                    let mut gp = PathBuilder::stroke(px(1.0));
                    gp.move_to(point(px(gx), px(y0)));
                    gp.line_to(point(px(gx), px(y0 + h)));
                    if let Ok(path) = gp.build() {
                        window.paint_path(path, Background::from(grid_col));
                    }
                }
            }

            let base_y = y0 + h - 1.0;
            if values.is_empty() {
                let flat_col = if light {
                    rgba(0x0F172A20)
                } else {
                    rgba(0xFFFFFF18)
                };
                let mut flat = PathBuilder::stroke(px(1.0));
                flat.move_to(point(px(x0), px(base_y)));
                flat.line_to(point(px(x0 + w), px(base_y)));
                if let Ok(path) = flat.build() {
                    window.paint_path(path, Background::from(flat_col));
                }
                return;
            }

            let samples: Vec<f32> = if values.len() == 1 {
                vec![values[0], values[0]]
            } else {
                values
            };
            let n = samples.len();
            let step = w / (n - 1) as f32;
            let top_pad = 2.0f32;
            let usable_h = (h - top_pad - 1.0).max(1.0);

            let pt = |i: usize, v: f32| {
                let norm = (v / cap).clamp(0.0, 1.0);
                point(px(x0 + i as f32 * step), px(base_y - norm * usable_h))
            };

            let mut area = PathBuilder::fill();
            area.move_to(point(px(x0), px(base_y)));
            for (i, &v) in samples.iter().enumerate() {
                area.line_to(pt(i, v));
            }
            area.line_to(point(px(x0 + w), px(base_y)));
            area.close();
            if let Ok(path) = area.build() {
                window.paint_path(path, Background::from(fill));
            }

            let mut line = PathBuilder::stroke(px(1.5));
            for (i, &v) in samples.iter().enumerate() {
                if i == 0 {
                    line.move_to(pt(i, v));
                } else {
                    line.line_to(pt(i, v));
                }
            }
            if let Ok(path) = line.build() {
                window.paint_path(path, Background::from(stroke));
            }
        },
    )
    .size_full()
    .into_any_element()
}

fn mini_stroke_line(values: Vec<f32>, max_val: f32, stroke: Rgba, width: f32) -> AnyElement {
    let cap = max_val.max(0.001);
    canvas(
        |_bounds, _window, _cx| (),
        move |bounds: Bounds<Pixels>, _state, window, _cx| {
            let x0: f32 = bounds.origin.x.into();
            let y0: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if values.len() < 2 || w <= 1.0 || h <= 1.0 {
                return;
            }
            let step = w / (values.len() - 1) as f32;
            let mut line = PathBuilder::stroke(px(width));
            for (i, &v) in values.iter().enumerate() {
                let norm = (v / cap).clamp(0.0, 1.0);
                let p = point(px(x0 + i as f32 * step), px(y0 + h - norm * h));
                if i == 0 {
                    line.move_to(p);
                } else {
                    line.line_to(p);
                }
            }
            if let Ok(path) = line.build() {
                window.paint_path(path, Background::from(stroke));
            }
        },
    )
    .size_full()
    .into_any_element()
}

/// The live LED colours as a soft band of light.
pub fn glow_ribbon(samples: Vec<Rgb>, active: bool) -> AnyElement {
    let light = is_light();
    canvas(
        |_bounds, _window, _cx| (),
        move |bounds: Bounds<Pixels>, _state, window, _cx| {
            let x0: f32 = bounds.origin.x.into();
            let y0: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w <= 2.0 || h <= 16.0 {
                return;
            }
            // The solid core, with fainter and taller layers around it.
            let core = 14.0;
            let middle = y0 + h / 2.0;
            let mut band = |x: f32, width: f32, height: f32, from: Rgb, to: Rgb, alpha: f32| {
                let paint = |c: Rgb| {
                    let mut colour = gpui::Rgba::from(to_gpui_rgb(c));
                    colour.a = alpha;
                    colour
                };
                let area = Bounds {
                    origin: point(px(x), px(middle - height / 2.0)),
                    size: gpui::size(px(width), px(height)),
                };
                let fill = gpui::linear_gradient(
                    90.,
                    gpui::linear_color_stop(paint(from), 0.),
                    gpui::linear_color_stop(paint(to), 1.),
                );
                window.paint_quad(gpui::fill(area, fill).corner_radii(px(2.)));
            };
            if !active || samples.is_empty() {
                let empty = if light {
                    Rgb { r: 0xE6, g: 0xEC, b: 0xF5 }
                } else {
                    Rgb { r: 0x22, g: 0x22, b: 0x28 }
                };
                band(x0, w, core, empty, empty, 1.0);
                return;
            }
            let step = w / samples.len() as f32;
            for (i, from) in samples.iter().enumerate() {
                let to = samples.get(i + 1).unwrap_or(from);
                let x = x0 + i as f32 * step;
                for (spread, alpha) in [(34.0, 0.07), (22.0, 0.10), (10.0, 0.18), (0.0, 1.0)] {
                    band(x, step, (core + spread).min(h), *from, *to, alpha);
                }
            }
        },
    )
    .size_full()
    .into_any_element()
}

pub fn led_ribbon(samples: Vec<Rgb>, active: bool) -> AnyElement {
    let light = is_light();
    canvas(
        |_bounds, _window, _cx| (),
        move |bounds: Bounds<Pixels>, _state, window, _cx| {
            let x0: f32 = bounds.origin.x.into();
            let y0: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w <= 2.0 || h <= 2.0 {
                return;
            }
            if !active || samples.is_empty() {
                let empty = if light { rgb(0xE6ECF5) } else { rgb(0x19191E) };
                window.paint_quad(gpui::fill(bounds, empty));
                return;
            }
            let n = samples.len();
            let seg_w = w / n as f32;
            for (i, c) in samples.iter().enumerate() {
                let bx = x0 + i as f32 * seg_w;
                let bw = (seg_w + 0.5).min(x0 + w - bx);
                let seg = Bounds {
                    origin: point(px(bx), px(y0)),
                    size: gpui::size(px(bw.max(1.0)), px(h)),
                };
                window.paint_quad(gpui::fill(seg, to_gpui_rgb(*c)));
            }
        },
    )
    .size_full()
    .into_any_element()
}
