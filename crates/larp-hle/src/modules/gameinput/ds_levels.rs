//! Independent DualSense levels as in PengVIn (pad_effects, haptics, and
//! RumbleStrength). Both Windows output routes read the same launch snapshot.
//! These are output trims, never input dead zones or changes to button state.
//! 100% preserves the existing SDL/HID calibration, including the USB gain.

use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Levels {
    trigger: u8,
    rumble: u8,
    light: u8,
    haptics: u8,
}

fn percent(raw: Option<&str>, max: u8) -> u8 {
    raw.and_then(|v| v.trim().parse::<u8>().ok())
        .filter(|&v| v <= max)
        .unwrap_or(100)
}

pub(super) fn get() -> Levels {
    static LEVELS: LazyLock<Levels> = LazyLock::new(|| {
        let read = |key: &str, max| percent(std::env::var(key).ok().as_deref(), max);
        Levels {
            trigger: read("ABSIDIAN_DS_TRIGGER_PERCENT", 100),
            rumble: read("ABSIDIAN_DS_RUMBLE_PERCENT", 100),
            light: read("ABSIDIAN_DS_LIGHT_PERCENT", 100),
            haptics: read("ABSIDIAN_DS_HAPTICS_PERCENT", 150),
        }
    });
    *LEVELS
}

impl Levels {
    /// Trim the final report, including synthetic gear shifts and collisions.
    /// Keep an explicit release (0x05) intact. A zero payload for a previously
    /// active effect is translated into a release by both report writers.
    pub(super) fn trigger(self, effect: [u8; 11]) -> [u8; 11] {
        match (self.trigger, effect[0]) {
            (100, _) | (_, 0x05) => effect,
            (0, _) => [0; 11],
            _ => {
                let fraction = f32::from(self.trigger) / 100.0;
                super::ps5_trigger::scale_effect(effect, fraction, 8, fraction)
            }
        }
    }

    pub(super) fn motors(self, (low, high): (u16, u16)) -> (u16, u16) {
        let trim = |v| ((u32::from(v) * u32::from(self.rumble) + 50) / 100) as u16;
        (trim(low), trim(high))
    }

    pub(super) fn light(self, color: Option<[u8; 3]>) -> Option<[u8; 3]> {
        // Explicit off must clear the pad's last colour, even before the
        // game has sent a light bar event.
        if self.light == 0 {
            return Some([0; 3]);
        }
        color.map(|rgb| rgb.map(|v| ((u16::from(v) * u16::from(self.light) + 50) / 100) as u8))
    }

    pub(super) fn usb_gain(self) -> f32 {
        f32::from(self.haptics) / 100.0
    }

    pub(super) fn usb_enabled(self) -> bool {
        self.haptics != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STOCK: Levels = Levels {
        trigger: 100,
        rumble: 100,
        light: 100,
        haptics: 100,
    };
    const WEAPON: [u8; 11] = [0x25, 0x44, 0, 7, 0, 0, 0, 0, 0, 0, 0];

    #[test]
    fn percentages_default_to_stock_on_invalid_launch_values() {
        for raw in [
            None,
            Some(""),
            Some("-1"),
            Some("nan"),
            Some("101"),
            Some("256"),
        ] {
            assert_eq!(percent(raw, 100), 100);
        }
        assert_eq!(percent(Some(" 0 "), 100), 0);
        assert_eq!(percent(Some("150"), 150), 150);
        assert_eq!(percent(Some("151"), 150), 100);
    }

    #[test]
    fn stock_preserves_output_and_independent_mutes_do_not_touch_other_channels() {
        assert_eq!(STOCK.trigger(WEAPON), WEAPON);
        assert_eq!(STOCK.light(None), None);
        assert_eq!(STOCK.light(Some([255, 35, 1])), Some([255, 35, 1]));
        assert_eq!(STOCK.motors((65535, 12345)), (65535, 12345));
        assert_eq!(STOCK.usb_gain(), 1.0);
        let no_pcm = Levels {
            haptics: 0,
            ..STOCK
        };
        assert!(!no_pcm.usb_enabled());
        assert_eq!(no_pcm.usb_gain(), 0.0);
        assert_eq!(no_pcm.motors((120, 27)), (120, 27));
        let silent = Levels {
            trigger: 0,
            rumble: 0,
            light: 0,
            haptics: 150,
        };
        assert_eq!(silent.trigger(WEAPON), [0; 11]);
        let release = [5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(silent.trigger(release), release);
        assert_eq!(silent.motors((65535, 12345)), (0, 0));
        assert_eq!(silent.light(None), Some([0; 3]));
        assert_eq!(silent.usb_gain(), 1.5);
    }

    #[test]
    fn half_strength_preserves_trigger_zones_frequency_and_channel_balance() {
        let half = Levels {
            trigger: 50,
            rumble: 50,
            light: 50,
            haptics: 50,
        };
        let weapon = half.trigger(WEAPON);
        assert_eq!(weapon[..3], WEAPON[..3]);
        assert_eq!(weapon[3], 3);
        for mode in [0x21, 0x26] {
            // Zone 0 is full, zone 9 is active at the minimum level.
            let effect = [mode, 1, 2, 7, 0, 0, 0, 0, 0, 75, 0];
            assert_eq!(half.trigger(effect), [mode, 1, 2, 3, 0, 0, 0, 0, 0, 75, 0]);
        }
        assert_eq!(half.motors((65535, 12000)), (32768, 6000));
        assert_eq!(half.light(Some([250, 48, 0])), Some([125, 24, 0]));
        assert_eq!(half.usb_gain(), 0.5);
    }

    #[test]
    fn native_usb_and_bluetooth_reports_preserve_layout_and_release_triggers() {
        use super::super::playstation::{
            Sony, Triggers, resolve_trigger_transition, rumble_report_with_lightbar,
        };
        let levels = Levels {
            trigger: 50,
            rumble: 50,
            light: 25,
            ..STOCK
        };
        let (low, high) = levels.motors((65535, 32768));
        let active = Triggers {
            left: levels.trigger(WEAPON),
            right: [0; 11],
        };
        let muted = Levels {
            trigger: 0,
            ..levels
        };
        let stopped = resolve_trigger_transition(
            active,
            Triggers {
                left: muted.trigger(WEAPON),
                right: [0; 11],
            },
        );
        for (bt, offset) in [(false, 1), (true, 3)] {
            let frame = rumble_report_with_lightbar(
                Sony::DualSense,
                bt,
                48,
                low,
                high,
                active,
                levels.light(Some([252, 48, 0])),
            );
            assert_eq!(frame.len(), if bt { 78 } else { 48 });
            let body = &frame[offset..];
            assert_eq!(body[2..4], [64, 128]);
            assert_eq!(body[21..25], [0x25, 0x44, 0, 3]);
            assert_eq!(body[44..47], [63, 12, 0]);
            let release = rumble_report_with_lightbar(Sony::DualSense, bt, 48, 0, 0, stopped, None);
            assert_eq!(release[offset + 21], 0x05);
        }
    }
}
