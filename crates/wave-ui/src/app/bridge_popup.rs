//! The popup that offers OpenRGB for devices Wave does not support itself.

use super::devices_page::text_button;
use super::*;

pub(super) enum BridgeStep {
    Offer,
    AlreadyOn,
    NeedsInstall,
    Installing,
    Failed(String),
}

/// Whether to offer the bridge unasked: once, when nothing was detected.
pub(super) fn should_offer(devices: &[DeviceInfo], bridge_on: bool, seen: bool) -> bool {
    !bridge_on && !seen && devices.iter().all(|d| d.key.starts_with("added:"))
}

impl WaveApp {
    pub(super) fn open_bridge_popup(&mut self, cx: &mut Context<Self>) {
        self.bridge_popup = Some(if self.state.openrgb {
            BridgeStep::AlreadyOn
        } else {
            BridgeStep::Offer
        });
        cx.notify();
    }

    fn close_bridge_popup(&mut self, cx: &mut Context<Self>) {
        self.bridge_popup = None;
        self.state.bridge_tip_seen = true;
        self.state.save();
        cx.notify();
    }

    /// Switches the bridge on, or asks to install OpenRGB first.
    fn use_openrgb(&mut self, cx: &mut Context<Self>) {
        let here = wave_io::openrgb::find_exe(self.state.openrgb_path.as_deref()).is_some()
            || wave_io::openrgb::discover(wave_io::openrgb::local()).is_ok();
        if here {
            self.bridge_on(cx);
        } else {
            self.bridge_popup = Some(BridgeStep::NeedsInstall);
            cx.notify();
        }
    }

    fn bridge_on(&mut self, cx: &mut Context<Self>) {
        self.close_bridge_popup(cx);
        self.page = NavPage::Devices;
        self.set_openrgb(true, cx);
    }

    fn install_openrgb(&mut self, cx: &mut Context<Self>) {
        self.bridge_popup = Some(BridgeStep::Installing);
        cx.notify();
        let install = cx
            .background_executor()
            .spawn(async { wave_io::openrgb::install() });
        cx.spawn(async move |this, cx| {
            let result = install.await;
            let _ = this.update(cx, |app, cx| match result {
                Ok(()) => app.bridge_on(cx),
                Err(e) => {
                    app.bridge_popup = Some(BridgeStep::Failed(e));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn bridge_popup_view(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let step = self.bridge_popup.as_ref()?;
        let (title, text) = match step {
            BridgeStep::Offer => (
                tr("Don't see all your devices?"),
                tr("Wave supports only a few devices by itself. For the rest it can use \
                 OpenRGB, a free open-source app, as a bridge.")
                    .to_string(),
            ),
            BridgeStep::AlreadyOn => (
                tr("Still missing a device?"),
                tr("OpenRGB is already on. Open OpenRGB itself: if the device is not there \
                 either, it is not supported yet. Some devices need it run as administrator.")
                    .to_string(),
            ),
            BridgeStep::NeedsInstall => (
                tr("OpenRGB is not installed"),
                tr("Wave can install it with winget, Windows' package manager. Windows may \
                 ask for permission. Installing accepts winget's source terms.")
                    .to_string(),
            ),
            BridgeStep::Installing => (
                tr("Installing OpenRGB…"),
                tr("This can take a minute. Answer Windows if it asks for permission.").to_string(),
            ),
            BridgeStep::Failed(why) => (
                tr("OpenRGB was not installed"),
                { let why = crate::i18n::diagnostic(why); localized_format!("{why}. You can get it from openrgb.org, then try again.", "{why}. openrgb.org에서 다운로드한 후 다시 시도하세요.") },
            ),
        };
        let close = |id: &str, label: &'static str, cx: &mut Context<Self>| {
            text_button(id.into())
                .child(label)
                .on_click(cx.listener(|this, _, _w, cx| this.close_bridge_popup(cx)))
        };
        let primary = |id: &str, label: &'static str| {
            text_button(id.into())
                .border_color(cyan())
                .text_color(cyan())
                .child(label)
        };
        let buttons = match step {
            BridgeStep::Offer => vec![
                primary("bridge-use", tr("Use OpenRGB"))
                    .on_click(cx.listener(|this, _, _w, cx| this.use_openrgb(cx))),
                close("bridge-later", tr("Not now"), cx),
            ],
            BridgeStep::NeedsInstall => vec![
                primary("bridge-install", tr("Install OpenRGB"))
                    .on_click(cx.listener(|this, _, _w, cx| this.install_openrgb(cx))),
                close("bridge-later", tr("Not now"), cx),
            ],
            BridgeStep::AlreadyOn => vec![close("bridge-later", tr("Close"), cx)],
            BridgeStep::Installing => Vec::new(),
            BridgeStep::Failed(_) => vec![
                primary("bridge-get", tr("Open openrgb.org"))
                    .on_click(|_, _, cx| cx.open_url("https://openrgb.org")),
                close("bridge-later", tr("Close"), cx),
            ],
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x000000a0))
                .child(
                    div()
                        .w(px(420.))
                        .p(px(20.))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(divider())
                        .bg(gpui::rgb(if is_light() { 0xf4f6f8 } else { 0x171a21 }))
                        .child(
                            div()
                                .text_size(ts(16.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(text_hi())
                                .child(title),
                        )
                        .child(div().text_size(ts(12.5)).text_color(text_lo()).child(text))
                        .child(div().flex().justify_end().gap(px(8.)).children(buttons)),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offered_once_when_nothing_is_detected() {
        assert!(should_offer(&[], false, false));
        assert!(!should_offer(&[], true, false));
        assert!(!should_offer(&[], false, true));
    }
}
