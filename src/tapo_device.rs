//! The real backend: talks to Tapo L530, L535 and L630 colour bulbs through the `tapo` crate.
//! This is the only file that knows the crate exists.

use std::net::IpAddr;
use std::time::Duration;

use async_trait::async_trait;
use tapo::{ApiClient, ColorLightHandler};

use crate::device::{Command, Connector, Device};
use crate::model::{Mode, Settings};
use crate::store::Credentials;

pub struct TapoConnector;

#[async_trait]
impl Connector for TapoConnector {
    async fn connect(
        &self,
        ip: IpAddr,
        credentials: &Credentials,
    ) -> Result<Box<dyn Device>, String> {
        if credentials.is_empty() {
            return Err("No Tapo account set. Add it under Bulbs > Tapo account".to_string());
        }
        let handler = ApiClient::new(
            credentials.username.trim().to_string(),
            credentials.password.clone(),
        )
        .with_timeout(Duration::from_secs(6))
        .l630(ip.to_string())
        .await
        .map_err(|e| e.to_string())?;
        Ok(Box::new(TapoDevice { handler }))
    }
}

struct TapoDevice {
    handler: ColorLightHandler,
}

#[async_trait]
impl Device for TapoDevice {
    async fn execute(&mut self, command: Command) -> Result<Settings, String> {
        let h = &self.handler;
        let done = match command {
            Command::Power(true) => h.on().await,
            Command::Power(false) => h.off().await,
            Command::Brightness(b) => h.set_brightness(b.clamp(1, 100)).await,
            Command::White(k) => h.set_color_temperature(k.clamp(2500, 6500)).await,
            Command::Colour { hue, saturation } => {
                h.set_hue_saturation(hue.min(360), saturation.clamp(1, 100))
                    .await
            }
            Command::Apply(settings) => apply(h, settings.clamped()).await,
            Command::Refresh => Ok(()),
        };
        done.map_err(|e| e.to_string())?;

        let info = h.get_device_info().await.map_err(|e| e.to_string())?;
        Ok(settings_from_parts(
            info.device_on,
            info.brightness,
            info.color_temp,
            info.hue,
            info.saturation,
        ))
    }
}

/// Sends a whole scene in one request.
async fn apply(h: &ColorLightHandler, s: Settings) -> Result<(), tapo::Error> {
    let params = h.set();
    let params = if !s.on {
        params.off()
    } else {
        let params = params.on().brightness(s.brightness);
        match s.mode {
            Mode::White => params.color_temperature(s.kelvin),
            Mode::Colour => params.hue_saturation(s.hue, s.saturation),
        }
    };
    params.send(h).await
}

/// Turns the numbers a bulb reports into `Settings`. In colour mode the bulb reports a colour
/// temperature of 0 together with a hue and saturation.
pub fn settings_from_parts(
    on: bool,
    brightness: u8,
    color_temp: u16,
    hue: Option<u16>,
    saturation: Option<u16>,
) -> Settings {
    let defaults = Settings::default();
    let colour_mode = color_temp == 0 && hue.is_some();
    Settings {
        on,
        brightness,
        mode: if colour_mode {
            Mode::Colour
        } else {
            Mode::White
        },
        kelvin: if color_temp > 0 {
            color_temp
        } else {
            defaults.kelvin
        },
        hue: hue.unwrap_or(defaults.hue),
        saturation: saturation
            .map(|s| s.min(255) as u8)
            .unwrap_or(defaults.saturation),
    }
    .clamped()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_mode_reading() {
        let s = settings_from_parts(true, 80, 3500, None, None);
        assert_eq!(
            (s.on, s.brightness, s.mode, s.kelvin),
            (true, 80, Mode::White, 3500)
        );
    }

    #[test]
    fn colour_mode_reading() {
        let s = settings_from_parts(true, 50, 0, Some(210), Some(75));
        assert_eq!((s.mode, s.hue, s.saturation), (Mode::Colour, 210, 75));
    }

    #[test]
    fn stale_hue_in_white_mode_is_ignored() {
        // Some bulbs keep reporting the last hue while showing white light.
        let s = settings_from_parts(true, 50, 4000, Some(120), Some(100));
        assert_eq!((s.mode, s.kelvin), (Mode::White, 4000));
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let s = settings_from_parts(false, 0, 9000, None, Some(1000));
        assert_eq!((s.brightness, s.kelvin, s.saturation), (1, 6500, 100));
    }

    #[tokio::test]
    async fn connecting_without_an_account_fails_without_touching_the_network() {
        let err = TapoConnector
            .connect("192.0.2.1".parse().unwrap(), &Credentials::default())
            .await
            .err()
            .unwrap();
        assert!(err.contains("Tapo account"));
    }
}
