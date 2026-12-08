//! Draws every screen to a PNG-ready raw file, with no window system. Used to check layouts.
//!
//!   cargo run --example render -- OUT_DIR
//!
//! Writes `NAME.rgba` files (800x1600, 8 bit RGBA) that a script can turn into images.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, Model, PhysicalSize, PlatformError};

use lumen::app::{self, Backend, Setup};
use lumen::controller::Event;
use lumen::fake_device::FakeConnector;
use lumen::model::{Mode, Settings};
use lumen::store::Store;

const WIDTH: u32 = 800;
const HEIGHT: u32 = 1600;

struct Headless {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
}

fn main() {
    let out_dir = std::path::PathBuf::from(std::env::args().nth(1).expect("usage: render OUT_DIR"));
    std::fs::create_dir_all(&out_dir).unwrap();

    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless {
        window: window.clone(),
    }))
    .unwrap();
    window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    window.set_size(PhysicalSize::new(WIDTH, HEIGHT));

    let store_dir = std::env::temp_dir().join(format!("lumen-render-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&store_dir);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let ui = app::start(Setup {
        handle: rt.handle().clone(),
        connector: Arc::new(FakeConnector::new()),
        store: Store::new(&store_dir),
        env_credentials: None,
        env_bulbs: lumen::env::demo_bulbs(),
        needs_account: false,
    })
    .unwrap();
    ui.show().unwrap();

    let shot = |name: &str| {
        let drawn = Cell::new(false);
        // Render twice: the first pass settles layout, the second is the picture.
        for _ in 0..2 {
            slint::platform::update_timers_and_animations();
            window.request_redraw();
            let mut buffer = vec![PremultipliedRgbaColor::default(); (WIDTH * HEIGHT) as usize];
            window.draw_if_needed(|renderer| {
                renderer.render(&mut buffer, WIDTH as usize);
                drawn.set(true);
                let bytes: Vec<u8> = buffer
                    .iter()
                    .flat_map(|p| [p.red, p.green, p.blue, p.alpha])
                    .collect();
                std::fs::write(out_dir.join(format!("{name}.rgba")), bytes).unwrap();
            });
        }
        assert!(drawn.get(), "nothing was drawn for {name}");
        println!("drew {name}");
    };

    let b = ui.global::<Backend>();

    // Give the living room some variety: colours, white, off, and one unreachable bulb.
    b.invoke_open_room("Living room".into());
    let ids: Vec<u32> = b.get_room_bulbs().iter().map(|x| x.id as u32).collect();
    let looks = [
        Settings {
            mode: Mode::Colour,
            hue: 0,
            saturation: 100,
            ..Settings::default()
        },
        Settings {
            mode: Mode::Colour,
            hue: 120,
            saturation: 100,
            ..Settings::default()
        },
        Settings {
            mode: Mode::Colour,
            hue: 240,
            saturation: 100,
            ..Settings::default()
        },
        Settings {
            kelvin: 2700,
            ..Settings::default()
        },
        Settings {
            kelvin: 4500,
            ..Settings::default()
        },
        Settings {
            kelvin: 6500,
            ..Settings::default()
        },
        Settings {
            on: false,
            ..Settings::default()
        },
        Settings {
            mode: Mode::Colour,
            hue: 300,
            saturation: 60,
            ..Settings::default()
        },
    ];
    for (id, look) in ids.iter().zip(looks) {
        app::deliver(Event::State {
            id: *id,
            settings: look,
        });
    }
    app::deliver(Event::Failed {
        id: ids[8],
        message: "could not connect: timed out".into(),
    });
    b.invoke_go_back();
    // The Bedroom is all online and warm white.
    b.invoke_open_room("Bedroom".into());
    for r in b.get_room_bulbs().iter() {
        app::deliver(Event::State {
            id: r.id as u32,
            settings: Settings::default(),
        });
    }
    b.invoke_go_back();

    shot("01-home");

    b.invoke_open_room("Living room".into());
    // Put two scenes in so the scene row has something in it.
    b.set_colour_mode(true);
    b.set_hue(280.0);
    b.set_saturation(80.0);
    b.invoke_scene_save_requested();
    b.set_prompt_visible(false);
    b.invoke_prompt_accepted("Movie night".into());
    b.set_colour_mode(false);
    b.set_kelvin(2700.0);
    b.invoke_scene_save_requested();
    b.set_prompt_visible(false);
    b.invoke_prompt_accepted("Warm".into());
    let first = b.get_room_bulbs().row_data(0).unwrap();
    b.invoke_bulb_tapped(first.id);
    let second = b.get_room_bulbs().row_data(4).unwrap();
    b.invoke_bulb_tapped(second.id);
    shot("02-room-white");

    b.invoke_mode_set(true);
    b.set_hue(210.0);
    b.set_saturation(70.0);
    shot("03-room-colour");

    b.set_editing_layout(true);
    shot("04-room-arranging");
    b.set_editing_layout(false);

    b.set_scenes_open(true);
    shot("05-scene-manager");
    b.set_scenes_open(false);

    b.invoke_scene_save_requested();
    shot("06-save-scene-dialog");
    b.set_prompt_visible(false);
    b.invoke_go_back();

    b.invoke_open_bulbs();
    shot("07-bulb-list");

    b.invoke_add_bulb_requested();
    b.set_form_ip("192.168.1.77".into());
    b.set_form_name("Hall".into());
    b.set_form_room("Liv".into());
    shot("08-add-bulb");

    b.invoke_go_back();
    b.invoke_open_account();
    b.set_account_username("me@example.com".into());
    b.set_account_password("secret".into());
    shot("09-account");

    let _ = std::fs::remove_dir_all(&store_dir);
}
