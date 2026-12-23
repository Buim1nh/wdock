//! What the island announces, and which status change is worth announcing.

use crate::services::privacy::Sensors;
use crate::services::{NetState, SystemStatus};

const GLYPH_HEADPHONES: &str = "\u{E7F6}";
const GLYPH_MIC: &str = "\u{E720}";
const GLYPH_CAMERA: &str = "\u{E722}";

/// A short announcement.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Notice {
    pub(super) glyph: &'static str,
    pub(super) text: String,
    /// Level shown as a bar, 0.0 ..= 1.0.
    pub(super) level: Option<f32>,
    pub(super) visual: NoticeVisual,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum NoticeVisual {
    Standard,
    Power(crate::services::Battery),
    Network { connected: bool, detail: String },
}

pub(super) const BATTERY_LOW: u8 = 20;

/// The most relevant change from `prev` to `next`, if any is worth announcing.
pub(super) fn notice_for(prev: &SystemStatus, next: &SystemStatus) -> Option<Notice> {
    use crate::ui::glyphs;
    if prev.audio_device != next.audio_device {
        return Some(Notice { glyph: GLYPH_HEADPHONES, text: "Audio output changed".into(), level: None, visual: NoticeVisual::Standard });
    }
    if let (Some(a), Some(b)) = (prev.brightness, next.brightness)
        && a != b
    {
        return Some(Notice { glyph: glyphs::BRIGHTNESS, text: format!("Brightness {b}%"), level: Some(f32::from(b) / 100.0), visual: NoticeVisual::Standard });
    }
    if let (Some(a), Some(b)) = (prev.battery, next.battery) {
        if a.plugged != b.plugged {
            let text = if b.plugged { format!("Charging {}%", b.percent) } else { format!("On battery {}%", b.percent) };
            return Some(Notice { glyph: glyphs::CHARGING, text, level: Some(f32::from(b.percent) / 100.0), visual: NoticeVisual::Power(b) });
        }
        if !b.plugged && a.percent > BATTERY_LOW && b.percent <= BATTERY_LOW {
            return Some(Notice {
                glyph: glyphs::CHARGING,
                text: format!("Battery low {}%", b.percent),
                level: Some(f32::from(b.percent) / 100.0),
                visual: NoticeVisual::Power(b),
            });
        }
        if b.plugged && a.percent < 100 && b.percent == 100 {
            return Some(Notice { glyph: glyphs::CHARGING, text: "Battery full".into(), level: Some(1.0), visual: NoticeVisual::Power(b) });
        }
    }
    if network_kind(&prev.network) != network_kind(&next.network) {
        let (glyph, text, connected, detail) = match &next.network {
            NetState::Wifi { ssid, .. } => (glyphs::WIFI, format!("Wi-Fi {ssid}"), true, ssid.clone()),
            NetState::Wired => (glyphs::ETHERNET, "Ethernet connected".to_owned(), true, "Ethernet".to_owned()),
            NetState::Offline => (glyphs::WIFI, "Offline".to_owned(), false, "No connection".to_owned()),
        };
        return Some(Notice { glyph, text, level: None, visual: NoticeVisual::Network { connected, detail } });
    }
    None
}

/// Announces a sensor that just came into use.
pub(super) fn privacy_notice(prev: Sensors, next: Sensors) -> Option<Notice> {
    match (next.mic && !prev.mic, next.camera && !prev.camera) {
        (_, true) => Some(Notice { glyph: GLYPH_CAMERA, text: "Camera in use".into(), level: None, visual: NoticeVisual::Standard }),
        (true, false) => Some(Notice { glyph: GLYPH_MIC, text: "Microphone in use".into(), level: None, visual: NoticeVisual::Standard }),
        _ => None,
    }
}

/// Network identity without the signal strength, which changes constantly.
fn network_kind(state: &NetState) -> (u8, &str) {
    match state {
        NetState::Offline => (0, ""),
        NetState::Wired => (1, ""),
        NetState::Wifi { ssid, .. } => (2, ssid),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::island::layout::{WIDTH_DOT, dots_width};
    use crate::services::{Battery, Volume};

    fn status() -> SystemStatus {
        SystemStatus {
            volume: Some(Volume { level: 0.5, muted: false }),
            battery: Some(Battery { percent: 80, plugged: false, charging: false }),
            brightness: Some(50),
            ..Default::default()
        }
    }

    #[test]
    fn no_notice_without_a_change() {
        assert_eq!(notice_for(&status(), &status()), None);
    }

    #[test]
    fn volume_and_mute_do_not_show_notices() {
        let mut next = status();
        next.volume = Some(Volume { level: 0.62, muted: false });
        assert_eq!(notice_for(&status(), &next), None);
        next.volume = Some(Volume { level: 0.5, muted: true });
        assert_eq!(notice_for(&status(), &next), None);
        next.brightness = Some(60);
        assert_eq!(notice_for(&status(), &next).unwrap().text, "Brightness 60%");
    }

    #[test]
    fn device_change_wins_over_volume() {
        let mut next = status();
        next.audio_device = 1;
        next.volume = Some(Volume { level: 0.9, muted: false });
        assert_eq!(notice_for(&status(), &next).unwrap().text, "Audio output changed");
    }

    #[test]
    fn power_notices() {
        let mut next = status();
        next.battery = Some(Battery { percent: 80, plugged: true, charging: true });
        assert_eq!(notice_for(&status(), &next).unwrap().text, "Charging 80%");
        assert_eq!(notice_for(&status(), &next).unwrap().visual, NoticeVisual::Power(next.battery.unwrap()));
        assert_eq!(notice_for(&next, &status()).unwrap().visual, NoticeVisual::Power(status().battery.unwrap()));

        let mut prev = status();
        prev.battery = Some(Battery { percent: 21, plugged: false, charging: false });
        let mut low = status();
        low.battery = Some(Battery { percent: 20, plugged: false, charging: false });
        assert_eq!(notice_for(&prev, &low).unwrap().text, "Battery low 20%");
        // Draining further does not repeat it.
        let mut lower = status();
        lower.battery = Some(Battery { percent: 19, plugged: false, charging: false });
        assert_eq!(notice_for(&low, &lower), None);

        let mut almost = status();
        almost.battery = Some(Battery { percent: 99, plugged: true, charging: true });
        let mut full = status();
        full.battery = Some(Battery { percent: 100, plugged: true, charging: false });
        assert_eq!(notice_for(&almost, &full).unwrap().text, "Battery full");
        assert_eq!(notice_for(&full, &full), None);
    }

    #[test]
    fn network_notice_ignores_signal() {
        let wifi = |signal| SystemStatus { network: NetState::Wifi { ssid: "home".into(), signal }, ..Default::default() };
        assert_eq!(notice_for(&wifi(40), &wifi(90)), None);
        let other = SystemStatus { network: NetState::Wired, ..Default::default() };
        assert_eq!(notice_for(&wifi(40), &other).unwrap().text, "Ethernet connected");
        assert_eq!(notice_for(&other, &SystemStatus::default()).unwrap().text, "Offline");
        assert_eq!(notice_for(&other, &wifi(40)).unwrap().visual,
            NoticeVisual::Network { connected: true, detail: "home".into() });
        assert_eq!(notice_for(&other, &SystemStatus::default()).unwrap().visual,
            NoticeVisual::Network { connected: false, detail: "No connection".into() });
    }

    #[test]
    fn privacy_notice_only_on_new_use() {
        let off = Sensors::default();
        let mic = Sensors { mic: true, camera: false };
        let both = Sensors { mic: true, camera: true };
        assert_eq!(privacy_notice(off, mic).unwrap().text, "Microphone in use");
        assert_eq!(privacy_notice(mic, both).unwrap().text, "Camera in use");
        assert_eq!(privacy_notice(both, mic), None);
        assert_eq!(privacy_notice(mic, mic), None);
        assert_eq!(dots_width(both), 2.0 * WIDTH_DOT);
    }

    #[test]
    fn brightness_first_reading_is_silent() {
        let mut prev = status();
        prev.brightness = None;
        assert_eq!(notice_for(&prev, &status()), None);
        let mut next = status();
        next.brightness = Some(70);
        assert_eq!(notice_for(&status(), &next).unwrap().text, "Brightness 70%");
    }
}
