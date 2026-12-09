//! Plain data types and the rules for changing them. No UI, no I/O, no networking,
//! so everything here is unit tested.

use std::collections::BTreeMap;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::colour;

/// Room used when a bulb is added without one.
pub const UNASSIGNED: &str = "Unassigned";

pub const BRIGHTNESS_RANGE: (u8, u8) = (1, 100);
pub const KELVIN_RANGE: (u16, u16) = (2500, 6500);
pub const HUE_MAX: u16 = 360;
pub const SATURATION_RANGE: (u8, u8) = (1, 100);

/// Whether a bulb shows white light (colour temperature) or a colour (hue and saturation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    White,
    Colour,
}

/// Everything the control panel can set, and everything a scene stores.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub on: bool,
    pub brightness: u8,
    pub mode: Mode,
    pub kelvin: u16,
    pub hue: u16,
    pub saturation: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            on: true,
            brightness: 60,
            mode: Mode::White,
            kelvin: 2700,
            hue: 0,
            saturation: 100,
        }
    }
}

impl Settings {
    /// The same settings with every value forced into the range the bulb accepts.
    pub fn clamped(mut self) -> Self {
        self.brightness = self
            .brightness
            .clamp(BRIGHTNESS_RANGE.0, BRIGHTNESS_RANGE.1);
        self.kelvin = self.kelvin.clamp(KELVIN_RANGE.0, KELVIN_RANGE.1);
        self.hue = self.hue.min(HUE_MAX);
        self.saturation = self
            .saturation
            .clamp(SATURATION_RANGE.0, SATURATION_RANGE.1);
        self
    }

    /// Approximate colour of the light, for drawing the bulb button.
    pub fn display_rgb(&self) -> (u8, u8, u8) {
        match self.mode {
            Mode::White => colour::kelvin_to_rgb(self.kelvin),
            Mode::Colour => colour::hsv_to_rgb(self.hue, self.saturation),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bulb {
    pub id: u32,
    pub ip: IpAddr,
    /// Empty when the user did not give one.
    #[serde(default)]
    pub name: String,
    pub room: String,
    /// Position inside the room box, as a fraction (0 to 1) of the free space.
    pub x: f32,
    pub y: f32,
}

impl Bulb {
    pub fn display_name(&self) -> String {
        if self.name.is_empty() {
            self.ip.to_string()
        } else {
            self.name.clone()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub id: u32,
    pub room: String,
    pub name: String,
    /// A representative look (the first bulb's), used for the scene's colour dot. Scenes saved
    /// before per-bulb values existed have no `bulbs`, and apply this to every bulb in the room.
    pub settings: Settings,
    /// Each bulb's own settings at the moment the scene was saved, by bulb id.
    #[serde(default)]
    pub bulbs: BTreeMap<u32, Settings>,
}

impl Scene {
    /// What this scene sets on a bulb. `None` means the scene leaves that bulb alone, which is
    /// the case for a bulb that was added after the scene was saved.
    pub fn settings_for(&self, bulb_id: u32) -> Option<Settings> {
        if self.bulbs.is_empty() {
            Some(self.settings)
        } else {
            self.bulbs.get(&bulb_id).copied()
        }
    }
}

/// A bulb read from the `.env` file.
#[derive(Debug, Clone, PartialEq)]
pub struct EnvBulb {
    pub ip: IpAddr,
    pub name: Option<String>,
    pub room: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Data {
    #[serde(default)]
    next_id: u32,
    #[serde(default)]
    pub bulbs: Vec<Bulb>,
    #[serde(default)]
    pub scenes: Vec<Scene>,
}

/// Where a new bulb goes inside a room before the user has arranged anything:
/// a loose 3x3 grid, filled row by row.
pub fn default_position(slot: usize) -> (f32, f32) {
    let col = (slot % 3) as f32;
    let row = ((slot / 3) % 3) as f32;
    // Later layers are nudged so they do not sit exactly on top of earlier ones.
    let layer = (slot / 9) as f32 * 0.04;
    (
        (0.15 + 0.35 * col + layer).min(1.0),
        (0.15 + 0.35 * row + layer).min(1.0),
    )
}

impl Data {
    fn alloc_id(&mut self) -> u32 {
        let highest = self
            .bulbs
            .iter()
            .map(|b| b.id)
            .chain(self.scenes.iter().map(|s| s.id))
            .max()
            .unwrap_or(0);
        self.next_id = self.next_id.max(highest) + 1;
        self.next_id
    }

    // ----- rooms -----

    /// Room names in alphabetical order, each listed once (ignoring case).
    pub fn rooms(&self) -> Vec<String> {
        let mut rooms: Vec<String> = Vec::new();
        for bulb in &self.bulbs {
            if !rooms.iter().any(|r| r.eq_ignore_ascii_case(&bulb.room)) {
                rooms.push(bulb.room.clone());
            }
        }
        rooms.sort_by_key(|r| r.to_lowercase());
        rooms
    }

    /// Turns what the user typed into a room name, reusing the spelling of an existing room.
    pub fn canonical_room(&self, input: &str) -> String {
        let input = input.trim();
        if input.is_empty() {
            return UNASSIGNED.to_string();
        }
        self.bulbs
            .iter()
            .map(|b| &b.room)
            .find(|r| r.eq_ignore_ascii_case(input))
            .cloned()
            .unwrap_or_else(|| input.to_string())
    }

    pub fn bulbs_in_room(&self, room: &str) -> Vec<&Bulb> {
        self.bulbs.iter().filter(|b| b.room == room).collect()
    }

    // ----- bulbs -----

    pub fn bulb(&self, id: u32) -> Option<&Bulb> {
        self.bulbs.iter().find(|b| b.id == id)
    }

    pub fn add_bulb(&mut self, ip: &str, name: &str, room: &str) -> Result<u32, String> {
        let ip: IpAddr = ip
            .trim()
            .parse()
            .map_err(|_| "That is not a valid IP address (for example 192.168.1.50)".to_string())?;
        if self.bulbs.iter().any(|b| b.ip == ip) {
            return Err("A bulb with this IP address already exists".to_string());
        }
        let room = self.canonical_room(room);
        let (x, y) = default_position(self.bulbs_in_room(&room).len());
        let id = self.alloc_id();
        self.bulbs.push(Bulb {
            id,
            ip,
            name: name.trim().to_string(),
            room,
            x,
            y,
        });
        Ok(id)
    }

    /// Changes the name and room of a bulb. Moving to another room puts it in a fresh spot there.
    pub fn update_bulb(&mut self, id: u32, name: &str, room: &str) -> Result<(), String> {
        let room = self.canonical_room(room);
        let slot = self.bulbs_in_room(&room).len();
        let bulb = self
            .bulbs
            .iter_mut()
            .find(|b| b.id == id)
            .ok_or_else(|| "That bulb no longer exists".to_string())?;
        bulb.name = name.trim().to_string();
        if bulb.room != room {
            let (x, y) = default_position(slot);
            bulb.room = room;
            bulb.x = x;
            bulb.y = y;
        }
        Ok(())
    }

    pub fn delete_bulb(&mut self, id: u32) -> bool {
        let before = self.bulbs.len();
        self.bulbs.retain(|b| b.id != id);
        self.bulbs.len() != before
    }

    pub fn set_position(&mut self, id: u32, x: f32, y: f32) {
        if let Some(bulb) = self.bulbs.iter_mut().find(|b| b.id == id) {
            bulb.x = x.clamp(0.0, 1.0);
            bulb.y = y.clamp(0.0, 1.0);
        }
    }

    /// Adds bulbs from the `.env` file that are not known yet. Returns how many were added.
    pub fn merge_env_bulbs(&mut self, entries: &[EnvBulb]) -> usize {
        let mut added = 0;
        for entry in entries {
            if self.bulbs.iter().any(|b| b.ip == entry.ip) {
                continue;
            }
            let result = self.add_bulb(
                &entry.ip.to_string(),
                entry.name.as_deref().unwrap_or(""),
                entry.room.as_deref().unwrap_or(""),
            );
            if result.is_ok() {
                added += 1;
            }
        }
        added
    }

    // ----- scenes -----

    pub fn scenes_in_room(&self, room: &str) -> Vec<&Scene> {
        self.scenes.iter().filter(|s| s.room == room).collect()
    }

    pub fn scene(&self, id: u32) -> Option<&Scene> {
        self.scenes.iter().find(|s| s.id == id)
    }

    /// Saves a scene. `bulbs` holds each bulb's own settings; `settings` is the representative
    /// look, and is what gets applied to every bulb if `bulbs` is empty.
    pub fn add_scene(
        &mut self,
        room: &str,
        name: &str,
        settings: Settings,
        bulbs: BTreeMap<u32, Settings>,
    ) -> u32 {
        let name = name.trim();
        let name = if name.is_empty() {
            format!("Scene {}", self.scenes_in_room(room).len() + 1)
        } else {
            name.to_string()
        };
        let id = self.alloc_id();
        self.scenes.push(Scene {
            id,
            room: room.to_string(),
            name,
            settings: settings.clamped(),
            bulbs: bulbs.into_iter().map(|(id, s)| (id, s.clamped())).collect(),
        });
        id
    }

    pub fn rename_scene(&mut self, id: u32, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("A scene needs a name".to_string());
        }
        let scene = self
            .scenes
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| "That scene no longer exists".to_string())?;
        scene.name = name.to_string();
        Ok(())
    }

    pub fn delete_scene(&mut self, id: u32) -> bool {
        let before = self.scenes.len();
        self.scenes.retain(|s| s.id != id);
        self.scenes.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data_with_bulbs() -> Data {
        let mut d = Data::default();
        d.add_bulb("192.168.1.10", "Desk", "Office").unwrap();
        d.add_bulb("192.168.1.11", "", "Living room").unwrap();
        d.add_bulb("192.168.1.12", "Lamp", "living room").unwrap();
        d
    }

    #[test]
    fn rejects_bad_and_duplicate_ips() {
        let mut d = Data::default();
        assert!(d.add_bulb("not an ip", "", "").is_err());
        assert!(d.add_bulb("192.168.1.300", "", "").is_err());
        d.add_bulb(" 192.168.1.5 ", "", "").unwrap();
        assert!(d.add_bulb("192.168.1.5", "other", "Kitchen").is_err());
        assert_eq!(d.bulbs.len(), 1);
    }

    #[test]
    fn blank_room_becomes_unassigned() {
        let mut d = Data::default();
        let id = d.add_bulb("10.0.0.1", "", "   ").unwrap();
        assert_eq!(d.bulb(id).unwrap().room, UNASSIGNED);
    }

    #[test]
    fn room_names_match_ignoring_case() {
        let d = data_with_bulbs();
        // "living room" reuses the spelling of the first "Living room".
        assert_eq!(
            d.rooms(),
            vec!["Living room".to_string(), "Office".to_string()]
        );
        assert_eq!(d.bulbs_in_room("Living room").len(), 2);
    }

    #[test]
    fn display_name_falls_back_to_ip() {
        let d = data_with_bulbs();
        assert_eq!(d.bulbs[0].display_name(), "Desk");
        assert_eq!(d.bulbs[1].display_name(), "192.168.1.11");
    }

    #[test]
    fn new_bulbs_get_distinct_default_positions() {
        let d = data_with_bulbs();
        let living: Vec<_> = d.bulbs_in_room("Living room");
        assert_ne!((living[0].x, living[0].y), (living[1].x, living[1].y));
        let slots: Vec<_> = (0..9).map(default_position).collect();
        for (i, a) in slots.iter().enumerate() {
            for b in &slots[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn update_changes_name_and_moves_room() {
        let mut d = data_with_bulbs();
        let id = d.bulbs[0].id;
        d.set_position(id, 0.9, 0.9);
        d.update_bulb(id, "  Desk lamp ", "Office").unwrap();
        // Same room: position is kept.
        assert_eq!(d.bulb(id).unwrap().name, "Desk lamp");
        assert_eq!((d.bulb(id).unwrap().x, d.bulb(id).unwrap().y), (0.9, 0.9));
        d.update_bulb(id, "Desk lamp", "Bedroom").unwrap();
        assert_eq!(d.bulb(id).unwrap().room, "Bedroom");
        assert_ne!(d.bulb(id).unwrap().x, 0.9);
        assert!(d.update_bulb(999, "", "").is_err());
    }

    #[test]
    fn delete_and_ids_are_never_reused() {
        let mut d = data_with_bulbs();
        let last = d.bulbs.last().unwrap().id;
        assert!(d.delete_bulb(last));
        assert!(!d.delete_bulb(last));
        let new_id = d.add_bulb("192.168.1.99", "", "Hall").unwrap();
        assert!(new_id > last);
    }

    #[test]
    fn positions_are_clamped() {
        let mut d = data_with_bulbs();
        let id = d.bulbs[0].id;
        d.set_position(id, -3.0, 7.0);
        assert_eq!((d.bulb(id).unwrap().x, d.bulb(id).unwrap().y), (0.0, 1.0));
    }

    #[test]
    fn scenes_add_rename_delete() {
        let mut d = data_with_bulbs();
        let a = d.add_scene("Office", "  ", Settings::default(), BTreeMap::new());
        let b = d.add_scene(
            "Office",
            "Movie",
            Settings {
                brightness: 200,
                ..Settings::default()
            },
            BTreeMap::new(),
        );
        assert_eq!(d.scene(a).unwrap().name, "Scene 1");
        // Values are clamped to what a bulb accepts.
        assert_eq!(d.scene(b).unwrap().settings.brightness, 100);
        assert_eq!(d.scenes_in_room("Office").len(), 2);
        assert_eq!(d.scenes_in_room("Living room").len(), 0);

        d.rename_scene(b, "Film night").unwrap();
        assert_eq!(d.scene(b).unwrap().name, "Film night");
        assert!(d.rename_scene(b, "   ").is_err());
        assert!(d.rename_scene(12345, "x").is_err());

        assert!(d.delete_scene(a));
        assert!(!d.delete_scene(a));
        assert_eq!(d.scenes_in_room("Office").len(), 1);
    }

    #[test]
    fn scenes_keep_each_bulbs_own_settings() {
        let mut d = data_with_bulbs();
        let (a, b) = (d.bulbs[1].id, d.bulbs[2].id);
        let red = Settings {
            mode: Mode::Colour,
            hue: 0,
            ..Settings::default()
        };
        let dim_warm = Settings {
            brightness: 20,
            kelvin: 2700,
            ..Settings::default()
        };
        let off = Settings {
            on: false,
            ..Settings::default()
        };
        let bulbs = BTreeMap::from([(a, red), (b, dim_warm)]);
        let id = d.add_scene("Living room", "Evening", red, bulbs);
        let scene = d.scene(id).unwrap();
        assert_eq!(scene.settings_for(a), Some(red));
        assert_eq!(scene.settings_for(b), Some(dim_warm));
        // A bulb added after the scene was saved is left alone.
        assert_eq!(scene.settings_for(9999), None);

        // Off is remembered per bulb too.
        let id = d.add_scene(
            "Living room",
            "Half",
            off,
            BTreeMap::from([(a, off), (b, red)]),
        );
        assert_eq!(d.scene(id).unwrap().settings_for(a), Some(off));
        assert_eq!(d.scene(id).unwrap().settings_for(b), Some(red));
    }

    #[test]
    fn scenes_saved_before_per_bulb_values_still_load_and_apply_everywhere() {
        // The old file format had one `settings` and no `bulbs`.
        let old = r#"{"id":5,"room":"Office","name":"Old","settings":
            {"on":true,"brightness":40,"mode":"White","kelvin":3000,"hue":0,"saturation":100}}"#;
        let scene: Scene = serde_json::from_str(old).unwrap();
        assert!(scene.bulbs.is_empty());
        assert_eq!(scene.settings_for(1).map(|s| s.brightness), Some(40));
        assert_eq!(scene.settings_for(2).map(|s| s.brightness), Some(40));
    }

    #[test]
    fn env_merge_only_adds_unknown_ips() {
        let mut d = data_with_bulbs();
        let entries = vec![
            EnvBulb {
                ip: "192.168.1.10".parse().unwrap(),
                name: Some("Ignored".into()),
                room: None,
            },
            EnvBulb {
                ip: "192.168.1.50".parse().unwrap(),
                name: Some("New".into()),
                room: Some("Kitchen".into()),
            },
            EnvBulb {
                ip: "192.168.1.51".parse().unwrap(),
                name: None,
                room: None,
            },
        ];
        assert_eq!(d.merge_env_bulbs(&entries), 2);
        assert_eq!(d.merge_env_bulbs(&entries), 0);
        assert_eq!(d.bulbs[0].name, "Desk");
        assert!(d.rooms().contains(&"Kitchen".to_string()));
        assert!(d.rooms().contains(&UNASSIGNED.to_string()));
    }

    #[test]
    fn settings_clamp_and_colour() {
        let s = Settings {
            brightness: 0,
            kelvin: 100,
            hue: 999,
            saturation: 0,
            ..Settings::default()
        }
        .clamped();
        assert_eq!(
            (s.brightness, s.kelvin, s.hue, s.saturation),
            (1, 2500, 360, 1)
        );
        let red = Settings {
            mode: Mode::Colour,
            hue: 0,
            saturation: 100,
            ..Settings::default()
        };
        assert_eq!(red.display_rgb(), (255, 0, 0));
    }

    #[test]
    fn data_round_trips_through_json() {
        let mut d = data_with_bulbs();
        d.add_scene("Office", "Movie", Settings::default(), BTreeMap::new());
        let json = serde_json::to_string(&d).unwrap();
        let back: Data = serde_json::from_str(&json).unwrap();
        assert_eq!(d, back);
    }
}
