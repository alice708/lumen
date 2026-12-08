//! Lumen: control Tapo smart bulbs from Android (and desktop), written in Rust with Slint.

use std::sync::Arc;

use slint::ComponentHandle;
use std::time::Duration;

pub mod app;
pub mod colour;
pub mod controller;
pub mod device;
pub mod env;
pub mod fake_device;
pub mod model;
pub mod selection;
pub mod store;
pub mod tapo_device;

use crate::device::Connector;
use crate::fake_device::FakeConnector;
use crate::store::Store;
use crate::tapo_device::TapoConnector;

/// Builds the app and runs it until the window is closed.
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let fake = env::use_fake_devices();
    if fake && std::env::var_os("LUMEN_DATA_DIR").is_none() {
        // Pretend bulbs get their own folder, so they never mix with real saved data.
        store::set_data_dir(store::data_dir().join("demo"));
    }
    let store = Store::new(store::data_dir());

    let mut env_bulbs = env::bulbs_from_env()?;
    if fake && env_bulbs.is_empty() && store.load_data().0.bulbs.is_empty() {
        env_bulbs = env::demo_bulbs();
    }
    let env_credentials = Some(env::credentials_from_env()).filter(|c| !c.is_empty());

    let connector: Arc<dyn Connector> = if fake {
        Arc::new(FakeConnector::new().with_latency(Duration::from_millis(150)))
    } else {
        Arc::new(TapoConnector)
    };

    // The runtime must outlive the window: it runs the per-bulb workers.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let ui = app::start(app::Setup {
        handle: runtime.handle().clone(),
        connector,
        store,
        env_credentials,
        env_bulbs,
        needs_account: !fake,
    })?;
    ui.run()?;
    Ok(())
}

/// Entry point used by Android: the system loads this library and calls `android_main`.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(android_app: slint::android::AndroidApp) {
    if let Some(dir) = android_app.internal_data_path() {
        store::set_data_dir(dir);
    }
    slint::android::init(android_app).expect("could not start the Android backend");
    if let Err(e) = run() {
        eprintln!("lumen stopped: {e}");
    }
}
