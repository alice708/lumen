//! End to end: the real screens and the real app logic, with fake bulbs and no display.
//! Each test presses buttons by invoking the screens' callbacks, exactly as a tap would.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use slint::Model;

use lumen::app::{self, Backend, MainWindow, Screen, Setup};
use lumen::controller::Event;
use lumen::device::Command;
use lumen::fake_device::FakeConnector;
use lumen::model::{EnvBulb, Mode, Settings};
use lumen::store::{Credentials, Store};

use slint::ComponentHandle;

struct Harness {
    ui: MainWindow,
    fake: FakeConnector,
    store_dir: std::path::PathBuf,
    // The runtime must stay alive for the workers.
    _rt: tokio::runtime::Runtime,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store_dir);
    }
}

fn ip(last: u8) -> IpAddr {
    format!("192.0.2.{last}").parse().unwrap()
}

fn env_bulb(last: u8, name: &str, room: &str) -> EnvBulb {
    EnvBulb {
        ip: ip(last),
        name: Some(name.into()),
        room: Some(room.into()),
    }
}

fn harness(name: &str, env_bulbs: Vec<EnvBulb>) -> Harness {
    i_slint_backend_testing::init_no_event_loop();
    let store_dir = std::env::temp_dir().join(format!("lumen-flow-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&store_dir);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let fake = FakeConnector::new();
    let ui = app::start(Setup {
        handle: rt.handle().clone(),
        connector: Arc::new(fake.clone()),
        store: Store::new(&store_dir),
        env_credentials: None,
        env_bulbs,
        needs_account: false,
    })
    .unwrap();
    Harness {
        ui,
        fake,
        store_dir,
        _rt: rt,
    }
}

/// Waits (without an event loop) for a condition on the bulbs' side.
fn wait_for(what: &str, mut cond: impl FnMut() -> bool) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        if cond() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for: {what}");
}

/// What a bulb ends up with after a scene look is applied over the "scrambled" state used in the
/// scene test: an "on" look replaces everything, an "off" look only switches it off.
fn restored(look: Settings) -> Settings {
    let scrambled = Settings {
        brightness: 99,
        kelvin: 6000,
        ..Settings::default()
    };
    if look.on {
        look
    } else {
        Settings {
            on: false,
            ..scrambled
        }
    }
}

fn living_room() -> Vec<EnvBulb> {
    vec![
        env_bulb(1, "Left", "Living room"),
        env_bulb(2, "Middle", "Living room"),
        env_bulb(3, "Right", "Living room"),
        env_bulb(9, "Bedside", "Bedroom"),
    ]
}

#[test]
fn home_lists_each_room_and_opens_it() {
    let h = harness("home", living_room());
    let b = h.ui.global::<Backend>();

    let rooms: Vec<_> = b.get_rooms().iter().collect();
    let names: Vec<_> = rooms
        .iter()
        .map(|r| (r.name.to_string(), r.bulb_count))
        .collect();
    assert_eq!(
        names,
        vec![("Bedroom".to_string(), 1), ("Living room".to_string(), 3)]
    );

    b.invoke_open_room("Living room".into());
    assert_eq!(b.get_screen(), Screen::Room);
    assert_eq!(b.get_current_room(), "Living room");
    assert_eq!(b.get_room_bulbs().row_count(), 3);
    // Everything starts selected.
    assert_eq!(b.get_selected_count(), 3);
    assert!(b.get_room_bulbs().iter().all(|bulb| bulb.selected));

    b.invoke_go_back();
    assert_eq!(b.get_screen(), Screen::Home);
}

#[test]
fn controls_reach_only_the_selected_bulbs() {
    let h = harness("controls", living_room());
    let b = h.ui.global::<Backend>();
    b.invoke_open_room("Living room".into());

    // Tapping one bulb while all are selected narrows the selection to it.
    let middle = b.get_room_bulbs().row_data(1).unwrap();
    b.invoke_bulb_tapped(middle.id);
    assert_eq!(b.get_selected_count(), 1);

    b.invoke_brightness_committed(35);
    wait_for("the middle bulb to be set", || {
        h.fake.state(ip(2)).map(|s| s.brightness) == Some(35)
    });
    assert_eq!(h.fake.log(), vec![(ip(2), Command::Brightness(35))]);
    assert_eq!(
        h.fake.state(ip(1)).map(|s| s.brightness),
        Some(Settings::default().brightness)
    );

    // Select the first as well, then turn both off.
    let left = b.get_room_bulbs().row_data(0).unwrap();
    b.invoke_bulb_tapped(left.id);
    assert_eq!(b.get_selected_count(), 2);
    b.invoke_power_set(false);
    wait_for("both bulbs to turn off", || {
        h.fake.state(ip(1)).map(|s| s.on) == Some(false)
            && h.fake.state(ip(2)).map(|s| s.on) == Some(false)
    });
    assert_eq!(h.fake.state(ip(3)).map(|s| s.on), Some(true));
}

#[test]
fn white_and_colour_modes() {
    let h = harness("modes", living_room());
    let b = h.ui.global::<Backend>();
    b.invoke_open_room("Living room".into());

    b.set_hue(210.0);
    b.set_saturation(80.0);
    b.invoke_mode_set(true);
    wait_for("colour mode", || {
        h.fake.state(ip(1)).map(|s| (s.mode, s.hue, s.saturation)) == Some((Mode::Colour, 210, 80))
    });
    assert!(b.get_colour_mode());

    b.set_kelvin(4000.0);
    b.invoke_mode_set(false);
    wait_for("white mode", || {
        h.fake.state(ip(1)).map(|s| (s.mode, s.kelvin)) == Some((Mode::White, 4000))
    });
    assert!(!b.get_colour_mode());
}

#[test]
fn scenes_save_apply_rename_delete() {
    let h = harness("scenes", living_room());
    let b = h.ui.global::<Backend>();
    b.invoke_open_room("Living room".into());

    // Three bulbs, three different looks. Bulb states reach the app as events; with no event
    // loop here, deliver them directly, and mirror them on the fake bulbs.
    let ids: Vec<u32> = b.get_room_bulbs().iter().map(|r| r.id as u32).collect();
    let red = Settings {
        mode: Mode::Colour,
        hue: 0,
        saturation: 100,
        brightness: 80,
        ..Settings::default()
    };
    let dim_warm = Settings {
        brightness: 15,
        kelvin: 2700,
        ..Settings::default()
    };
    let off = Settings {
        on: false,
        ..Settings::default()
    };
    let looks = [red, dim_warm, off];
    for (n, look) in looks.iter().enumerate() {
        h.fake.set_state(ip(n as u8 + 1), *look);
        app::deliver(Event::State {
            id: ids[n],
            settings: *look,
        });
    }

    b.invoke_scene_save_requested();
    assert!(b.get_prompt_visible());
    b.set_prompt_visible(false);
    b.invoke_prompt_accepted("Movie night".into());

    let scenes: Vec<_> = b.get_scenes().iter().collect();
    assert_eq!(scenes.len(), 1);
    assert_eq!(scenes[0].name, "Movie night");

    // The scene is for this room only.
    b.invoke_go_back();
    b.invoke_open_room("Bedroom".into());
    assert_eq!(b.get_scenes().row_count(), 0);
    b.invoke_go_back();
    b.invoke_open_room("Living room".into());

    // Change every bulb to something else.
    let scrambled = Settings {
        brightness: 99,
        kelvin: 6000,
        ..Settings::default()
    };
    for n in 0..3 {
        h.fake.set_state(ip(n as u8 + 1), scrambled);
    }

    // Narrow the selection to one bulb: the scene still goes to the whole room, and each bulb
    // gets its own saved values back, not one shared look.
    let first = b.get_room_bulbs().row_data(0).unwrap();
    b.invoke_bulb_tapped(first.id);
    b.invoke_scene_apply(scenes[0].id);
    wait_for("each bulb to get its own saved values back", || {
        (0..3)
            .all(|n| h.fake.state(ip(n as u8 + 1)).map(|s| s.clamped()) == Some(restored(looks[n])))
    });
    // The bedroom bulb is in another room, so the scene never reached it.
    assert_eq!(
        h.fake.state(ip(9)).map(|s| s.brightness),
        Some(Settings::default().brightness)
    );
    assert!(h.fake.log().iter().all(|(addr, _)| *addr != ip(9)));

    // Rename
    b.invoke_scene_rename_requested(scenes[0].id);
    assert!(b.get_prompt_visible());
    b.set_prompt_visible(false);
    b.invoke_prompt_accepted("Film".into());
    assert_eq!(b.get_scenes().row_data(0).unwrap().name, "Film");

    // Delete
    b.invoke_scene_delete_requested(scenes[0].id);
    assert!(b.get_confirm_visible());
    b.set_confirm_visible(false);
    b.invoke_confirm_accepted();
    assert_eq!(b.get_scenes().row_count(), 0);
}

#[test]
fn layout_moves_are_remembered_between_launches() {
    let h = harness("layout", living_room());
    let b = h.ui.global::<Backend>();
    b.invoke_open_room("Living room".into());

    let id = b.get_room_bulbs().row_data(0).unwrap().id;
    b.set_editing_layout(true);
    b.invoke_bulb_moved(id, 0.9, 0.8);
    b.invoke_layout_committed();
    let moved = b.get_room_bulbs().row_data(0).unwrap();
    assert_eq!((moved.x, moved.y), (0.9, 0.8));

    // A second app on the same storage sees the new position.
    let store = Store::new(&h.store_dir);
    let (data, warning) = store.load_data();
    assert!(warning.is_none());
    let saved = data.bulbs.iter().find(|bulb| bulb.id as i32 == id).unwrap();
    assert_eq!((saved.x, saved.y), (0.9, 0.8));
}

#[test]
fn bulb_list_add_edit_delete() {
    let h = harness("bulbs", Vec::new());
    let b = h.ui.global::<Backend>();
    assert_eq!(b.get_rooms().row_count(), 0);

    b.invoke_open_bulbs();
    assert_eq!(b.get_screen(), Screen::Bulbs);

    // Bad address: the form stays open and explains.
    b.invoke_add_bulb_requested();
    assert_eq!(b.get_screen(), Screen::BulbForm);
    assert!(b.get_form_is_new());
    b.set_form_ip("not an address".into());
    b.invoke_bulb_form_submitted();
    assert_eq!(b.get_screen(), Screen::BulbForm);
    assert!(!b.get_form_error().is_empty());

    // Good address, no name, no room.
    b.set_form_ip("192.0.2.50".into());
    b.invoke_bulb_form_submitted();
    assert_eq!(b.get_screen(), Screen::Bulbs);
    let rows: Vec<_> = b.get_bulbs().iter().collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "192.0.2.50");
    assert_eq!(rows[0].room, "Unassigned");
    wait_for("the new bulb to be contacted", || {
        h.fake.state(ip(50)).is_some()
    });

    // Edit: name and room change, the address is fixed.
    b.invoke_edit_bulb_requested(rows[0].id);
    assert!(!b.get_form_is_new());
    assert_eq!(b.get_form_ip(), "192.0.2.50");
    b.set_form_name("Desk".into());
    b.set_form_room("Office".into());
    b.invoke_bulb_form_submitted();
    let row = b.get_bulbs().row_data(0).unwrap();
    assert_eq!((row.name.as_str(), row.room.as_str()), ("Desk", "Office"));

    // Duplicate address is refused.
    b.invoke_add_bulb_requested();
    b.set_form_ip("192.0.2.50".into());
    b.invoke_bulb_form_submitted();
    assert!(b.get_form_error().contains("already exists"));
    b.invoke_go_back();

    // Delete asks first.
    b.invoke_delete_bulb_requested(row.id);
    assert!(b.get_confirm_visible());
    b.set_confirm_visible(false);
    b.invoke_confirm_accepted();
    assert_eq!(b.get_bulbs().row_count(), 0);
    b.invoke_go_back();
    assert_eq!(b.get_rooms().row_count(), 0);
}

#[test]
fn bulb_state_events_colour_the_buttons_and_failures_are_reported() {
    let h = harness("events", living_room());
    let b = h.ui.global::<Backend>();
    b.invoke_open_room("Living room".into());
    let ids: Vec<i32> = b.get_room_bulbs().iter().map(|x| x.id).collect();

    app::deliver(Event::State {
        id: ids[0] as u32,
        settings: Settings {
            mode: Mode::Colour,
            hue: 0,
            saturation: 100,
            ..Settings::default()
        },
    });
    app::deliver(Event::Failed {
        id: ids[1] as u32,
        message: "could not connect: timed out".into(),
    });

    let rows: Vec<_> = b.get_room_bulbs().iter().collect();
    assert!(rows[0].online && rows[0].on);
    assert_eq!(rows[0].tint, slint::Color::from_rgb_u8(255, 0, 0));
    assert!(!rows[1].online);
    assert!(b.get_status().contains("Middle") && b.get_status().contains("timed out"));
    // The first bulb's real state is shown in the panel.
    assert!(b.get_colour_mode());
}

#[test]
fn account_hint_shows_until_an_account_is_saved() {
    // Real bulbs need an account; the hint should show until one is saved.
    i_slint_backend_testing::init_no_event_loop();
    let dir = std::env::temp_dir().join(format!("lumen-flow-account-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let fake = FakeConnector::new();
    let ui = app::start(Setup {
        handle: rt.handle().clone(),
        connector: Arc::new(fake),
        store: Store::new(&dir),
        env_credentials: None,
        env_bulbs: vec![env_bulb(1, "Lamp", "Study")],
        needs_account: true,
    })
    .unwrap();
    let b = ui.global::<Backend>();
    assert!(b.get_status().contains("Tapo account"));

    b.invoke_open_bulbs();
    b.invoke_open_account();
    assert_eq!(b.get_screen(), Screen::Account);
    b.set_account_username("me@example.com".into());
    b.set_account_password("secret".into());
    b.invoke_account_submitted();
    assert_eq!(b.get_screen(), Screen::Bulbs);
    assert!(!b.get_status().contains("Tapo account"));
    assert_eq!(
        Store::new(&dir).load_credentials(),
        Credentials {
            username: "me@example.com".into(),
            password: "secret".into()
        }
    );
    let _ = std::fs::remove_dir_all(&dir);
}
