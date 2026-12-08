//! Settings that can come from a `.env` file or the process environment. They exist to make
//! testing on a desktop quick; on Android there is no `.env`, so everything is entered in the app.
//!
//! ```text
//! TAPO_USERNAME=you@example.com
//! TAPO_PASSWORD=your-tp-link-password
//! LUMEN_BULBS=192.168.1.51|Ceiling 1|Living room,192.168.1.52||Bedroom,192.168.1.53
//! LUMEN_FAKE=1            # optional: pretend bulbs, no network needed
//! LUMEN_DATA_DIR=./data   # optional: where lumen keeps its files
//! ```

use std::env;

use crate::model::EnvBulb;
use crate::store::Credentials;

/// Parses `ip|name|room` entries separated by commas. Name and room are optional.
pub fn parse_env_bulbs(input: &str) -> Result<Vec<EnvBulb>, String> {
    let mut bulbs = Vec::new();
    for entry in input.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let mut parts = entry.split('|').map(str::trim);
        let ip_text = parts.next().unwrap_or("");
        let ip = ip_text
            .parse()
            .map_err(|_| format!("LUMEN_BULBS: {ip_text:?} is not a valid IP address"))?;
        let non_empty = |s: Option<&str>| s.filter(|s| !s.is_empty()).map(str::to_string);
        let name = non_empty(parts.next());
        let room = non_empty(parts.next());
        if parts.next().is_some() {
            return Err(format!("LUMEN_BULBS: too many '|' parts in {entry:?}"));
        }
        bulbs.push(EnvBulb { ip, name, room });
    }
    Ok(bulbs)
}

/// Bulbs listed in `LUMEN_BULBS`, or none when it is not set.
pub fn bulbs_from_env() -> Result<Vec<EnvBulb>, String> {
    match env::var("LUMEN_BULBS") {
        Ok(value) => parse_env_bulbs(&value),
        Err(_) => Ok(Vec::new()),
    }
}

pub fn credentials_from_env() -> Credentials {
    Credentials {
        username: env::var("TAPO_USERNAME").unwrap_or_default(),
        password: env::var("TAPO_PASSWORD").unwrap_or_default(),
    }
}

/// A 3x3 living room and a two bulb bedroom, so the whole app can be tried with `LUMEN_FAKE=1`
/// without owning any bulbs. The addresses are from the documentation range, so they never
/// reach a real device.
pub fn demo_bulbs() -> Vec<EnvBulb> {
    let mut text = String::new();
    for i in 1..=9 {
        text.push_str(&format!("192.0.2.{i}|Ceiling {i}|Living room,"));
    }
    text.push_str("192.0.2.20|Bedside left|Bedroom,192.0.2.21|Bedside right|Bedroom");
    parse_env_bulbs(&text).expect("demo bulbs are valid")
}

/// `LUMEN_FAKE=1` swaps the real bulbs for pretend ones.
pub fn use_fake_devices() -> bool {
    matches!(
        env::var("LUMEN_FAKE").as_deref(),
        Ok("1") | Ok("true") | Ok("yes") | Ok("on")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_forms() {
        let bulbs = parse_env_bulbs(
            "192.168.1.51|Ceiling 1|Living room, 192.168.1.52||Bedroom ,192.168.1.53",
        )
        .unwrap();
        assert_eq!(bulbs.len(), 3);
        assert_eq!(bulbs[0].name.as_deref(), Some("Ceiling 1"));
        assert_eq!(bulbs[0].room.as_deref(), Some("Living room"));
        assert_eq!(bulbs[1].name, None);
        assert_eq!(bulbs[1].room.as_deref(), Some("Bedroom"));
        assert_eq!(bulbs[2].name, None);
        assert_eq!(bulbs[2].room, None);
    }

    #[test]
    fn ignores_blank_entries_and_empty_input() {
        assert!(parse_env_bulbs("").unwrap().is_empty());
        assert_eq!(parse_env_bulbs(" , 10.0.0.1 ,, ").unwrap().len(), 1);
    }

    #[test]
    fn demo_bulbs_are_valid_and_in_two_rooms() {
        let bulbs = demo_bulbs();
        assert_eq!(bulbs.len(), 11);
        assert_eq!(
            bulbs
                .iter()
                .filter(|b| b.room.as_deref() == Some("Living room"))
                .count(),
            9
        );
    }

    #[test]
    fn reports_bad_entries() {
        assert!(parse_env_bulbs("nonsense|Lamp")
            .unwrap_err()
            .contains("nonsense"));
        assert!(parse_env_bulbs("10.0.0.1|a|b|c").is_err());
    }
}
