//! Saving bulbs, rooms and scenes to disk, and the Tapo account the app logs in with.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::model::Data;

const DATA_FILE: &str = "lumen.json";
const ACCOUNT_FILE: &str = "account.json";

static DATA_DIR_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

/// Used by the Android entry point, which gets the app's private folder from the system.
pub fn set_data_dir(path: PathBuf) {
    let _ = DATA_DIR_OVERRIDE.set(path);
}

/// Where lumen keeps its files: the Android app folder if set, else `LUMEN_DATA_DIR`,
/// else the platform's usual per-user data folder.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = DATA_DIR_OVERRIDE.get() {
        return dir.clone();
    }
    if let Ok(dir) = std::env::var("LUMEN_DATA_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    directories::ProjectDirs::from("dev", "lumen", "lumen")
        .map(|d| d.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("lumen-data"))
}

/// The TP-Link account the bulbs are logged in to.
///
/// Stored as plain text in the app's private folder. On Android that folder is only readable by
/// this app, but the Android Keystore would be the proper place for a password.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

impl Credentials {
    pub fn is_empty(&self) -> bool {
        self.username.trim().is_empty() || self.password.is_empty()
    }
}

// Not derived, so the password cannot end up in a log line.
impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("username", &self.username)
            .field("password", &"<hidden>")
            .finish()
    }
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// Loads the saved data. A missing file is normal (first run). A damaged file is moved
    /// aside as `lumen.json.damaged` and a warning is returned, so nothing is lost silently.
    pub fn load_data(&self) -> (Data, Option<String>) {
        let path = self.dir.join(DATA_FILE);
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (Data::default(), None),
            Err(e) => {
                return (
                    Data::default(),
                    Some(format!("Could not read saved data: {e}")),
                )
            }
        };
        match serde_json::from_str(&text) {
            Ok(data) => (data, None),
            Err(e) => {
                let backup = path.with_extension("json.damaged");
                let _ = fs::rename(&path, &backup);
                (
                    Data::default(),
                    Some(format!(
                        "Saved data was damaged ({e}); a copy was kept as {}",
                        backup.display()
                    )),
                )
            }
        }
    }

    pub fn save_data(&self, data: &Data) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(data).map_err(io::Error::other)?;
        write_atomic(&self.dir.join(DATA_FILE), &json, false)
    }

    pub fn load_credentials(&self) -> Credentials {
        fs::read_to_string(self.dir.join(ACCOUNT_FILE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save_credentials(&self, credentials: &Credentials) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(credentials).map_err(io::Error::other)?;
        write_atomic(&self.dir.join(ACCOUNT_FILE), &json, true)
    }
}

/// Writes to a temporary file and renames it, so a crash mid-write cannot leave half a file.
fn write_atomic(path: &Path, bytes: &[u8], private: bool) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = private;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Settings;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lumen-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn first_run_is_empty_without_warning() {
        let store = Store::new(temp_dir("first"));
        let (data, warning) = store.load_data();
        assert!(data.bulbs.is_empty() && warning.is_none());
        assert!(store.load_credentials().is_empty());
    }

    #[test]
    fn data_survives_a_save_and_load() {
        let dir = temp_dir("roundtrip");
        let store = Store::new(&dir);
        let mut data = Data::default();
        data.add_bulb("192.168.1.10", "Desk", "Office").unwrap();
        data.add_scene(
            "Office",
            "Movie",
            Settings::default(),
            std::collections::BTreeMap::from([(1, Settings::default())]),
        );
        store.save_data(&data).unwrap();

        let (loaded, warning) = Store::new(&dir).load_data();
        assert_eq!(loaded, data);
        assert!(warning.is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn damaged_file_is_kept_aside() {
        let dir = temp_dir("damaged");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(DATA_FILE), "{ not json").unwrap();
        let (data, warning) = Store::new(&dir).load_data();
        assert!(data.bulbs.is_empty());
        assert!(warning.unwrap().contains("damaged"));
        assert!(dir.join("lumen.json.damaged").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn credentials_round_trip_and_stay_out_of_debug_output() {
        let dir = temp_dir("creds");
        let store = Store::new(&dir);
        let creds = Credentials {
            username: "me@example.com".into(),
            password: "hunter2".into(),
        };
        store.save_credentials(&creds).unwrap();
        assert_eq!(store.load_credentials(), creds);
        assert!(!format!("{creds:?}").contains("hunter2"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.join(ACCOUNT_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = fs::remove_dir_all(dir);
    }
}
