//! The seam between the app and the bulbs. The app only knows about these two traits, so the
//! real Tapo backend can be swapped for a fake one (tests, demo mode) or for a hand written
//! protocol client later without touching anything else.

use std::net::IpAddr;

use async_trait::async_trait;

use crate::model::{Mode, Settings};
use crate::store::Credentials;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Power(bool),
    Brightness(u8),
    White(u16),
    Colour {
        hue: u16,
        saturation: u8,
    },
    /// Set everything at once. Used when applying a scene.
    Apply(Settings),
    /// Change nothing, just read the bulb's current state.
    Refresh,
}

impl Command {
    /// What this command does to a bulb's settings. Mirrors the real bulbs: setting brightness,
    /// a white temperature or a colour also turns the light on.
    pub fn apply_to(&self, settings: &mut Settings) {
        match *self {
            Command::Power(on) => settings.on = on,
            Command::Brightness(b) => {
                settings.on = true;
                settings.brightness = b;
            }
            Command::White(kelvin) => {
                settings.on = true;
                settings.mode = Mode::White;
                settings.kelvin = kelvin;
            }
            Command::Colour { hue, saturation } => {
                settings.on = true;
                settings.mode = Mode::Colour;
                settings.hue = hue;
                settings.saturation = saturation;
            }
            Command::Apply(new) => {
                if new.on {
                    *settings = new;
                } else {
                    // Turning off leaves the bulb's brightness and colour as they were.
                    settings.on = false;
                }
            }
            Command::Refresh => {}
        }
        *settings = settings.clamped();
    }
}

/// One connected bulb.
#[async_trait]
pub trait Device: Send {
    /// Carry out the command, then report the bulb's state as it is afterwards.
    async fn execute(&mut self, command: Command) -> Result<Settings, String>;
}

/// Knows how to open a connection to a bulb.
#[async_trait]
pub trait Connector: Send + Sync {
    async fn connect(
        &self,
        ip: IpAddr,
        credentials: &Credentials,
    ) -> Result<Box<dyn Device>, String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setters_turn_the_bulb_on() {
        let mut s = Settings {
            on: false,
            ..Settings::default()
        };
        Command::Brightness(30).apply_to(&mut s);
        assert!(s.on && s.brightness == 30);

        let mut s = Settings {
            on: false,
            ..Settings::default()
        };
        Command::Colour {
            hue: 200,
            saturation: 80,
        }
        .apply_to(&mut s);
        assert!(s.on && s.mode == Mode::Colour && s.hue == 200 && s.saturation == 80);

        let mut s = Settings {
            on: false,
            mode: Mode::Colour,
            ..Settings::default()
        };
        Command::White(4000).apply_to(&mut s);
        assert!(s.on && s.mode == Mode::White && s.kelvin == 4000);
    }

    #[test]
    fn power_off_keeps_everything_else() {
        let mut s = Settings {
            brightness: 42,
            ..Settings::default()
        };
        Command::Power(false).apply_to(&mut s);
        assert!(!s.on && s.brightness == 42);
    }

    #[test]
    fn applying_an_off_scene_only_switches_off() {
        let mut s = Settings {
            brightness: 42,
            kelvin: 3000,
            ..Settings::default()
        };
        Command::Apply(Settings {
            on: false,
            brightness: 90,
            ..Settings::default()
        })
        .apply_to(&mut s);
        assert!(!s.on && s.brightness == 42 && s.kelvin == 3000);
    }

    #[test]
    fn values_are_clamped() {
        let mut s = Settings::default();
        Command::White(9000).apply_to(&mut s);
        assert_eq!(s.kelvin, 6500);
        Command::Brightness(0).apply_to(&mut s);
        assert_eq!(s.brightness, 1);
    }
}
