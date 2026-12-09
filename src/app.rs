//! Connects the Slint screens to the rest of the app: it owns the data, the bulb controller and
//! the selection, reacts to what you tap, and pushes the results back into the screens.
//!
//! Everything here runs on the UI thread. Bulb results arrive from background tasks and are
//! handed over with `slint::invoke_from_event_loop`.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use tokio::runtime::Handle;

use crate::controller::{Controller, Event, EventSink};
use crate::device::{Command, Connector};
use crate::model::{Data, EnvBulb, Mode, Settings};
use crate::selection;
use crate::store::{Credentials, Store};

slint::include_modules!();

/// Everything `start` needs. Kept in one struct so tests and the screenshot tool can build the
/// app with fake bulbs and no network.
pub struct Setup {
    pub handle: Handle,
    pub connector: Arc<dyn Connector>,
    pub store: Store,
    /// Account taken from the environment (`TAPO_USERNAME` and `TAPO_PASSWORD`). Wins over the
    /// account saved in the app, so testing from a `.env` file needs no typing.
    pub env_credentials: Option<Credentials>,
    /// Bulbs from `LUMEN_BULBS`. Added once; after that they are ordinary saved bulbs.
    pub env_bulbs: Vec<EnvBulb>,
    /// False for the fake bulbs, which need no Tapo account.
    pub needs_account: bool,
}

/// What the bulb last told us.
#[derive(Default, Clone)]
struct Live {
    settings: Option<Settings>,
    error: Option<String>,
}

impl Live {
    fn online(&self) -> bool {
        self.settings.is_some() && self.error.is_none()
    }
}

/// What a dialog that is currently open will do when it is accepted.
enum Pending {
    None,
    /// The look to show for the scene, and each bulb's own settings at the time of saving.
    SaveScene(Settings, BTreeMap<u32, Settings>),
    RenameScene(u32),
    DeleteScene(u32),
    DeleteBulb(u32),
}

struct App {
    ui: slint::Weak<MainWindow>,
    store: Store,
    data: Data,
    stored_credentials: Credentials,
    env_credentials: Option<Credentials>,
    needs_account: bool,
    controller: Controller,
    live: HashMap<u32, Live>,
    selected: HashSet<u32>,
    room: Option<String>,
    editing_bulb: Option<u32>,
    pending: Pending,
    /// A message that stays until something replaces it, for example a failed save.
    notice: Option<String>,
    /// While true, the control panel follows the real state of the first selected bulb. It stops
    /// following as soon as you touch a control, so a late reply never moves a slider under you.
    panel_follow: bool,
    room_model: Rc<VecModel<RoomBulb>>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app<R>(f: impl FnOnce(&mut App, &MainWindow) -> R) -> Option<R> {
    APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        let ui = app.ui.upgrade()?;
        Some(f(app, &ui))
    })
}

/// Handles a bulb event on the UI thread. The controller's events arrive here by way of the
/// event loop; the screenshot tool calls it directly.
pub fn deliver(event: Event) {
    with_app(|app, ui| app.on_event(ui, event));
}

fn colour_of(settings: &Settings) -> slint::Color {
    let (r, g, b) = settings.display_rgb();
    slint::Color::from_rgb_u8(r, g, b)
}

pub fn start(setup: Setup) -> Result<MainWindow, slint::PlatformError> {
    let ui = MainWindow::new()?;

    let (mut data, warning) = setup.store.load_data();
    if setup.env_bulbs_added(&mut data) > 0 {
        if let Err(e) = setup.store.save_data(&data) {
            eprintln!("could not save bulbs from the environment: {e}");
        }
    }
    let stored_credentials = setup.store.load_credentials();
    let effective = effective_credentials(&setup.env_credentials, &stored_credentials);

    let sink: EventSink = Arc::new(|event| {
        let _ = slint::invoke_from_event_loop(move || deliver(event));
    });
    let mut controller = Controller::new(
        setup.handle.clone(),
        setup.connector.clone(),
        effective,
        sink,
    );
    controller.sync_bulbs(&bulb_list(&data));

    let room_model = Rc::new(VecModel::<RoomBulb>::default());
    let backend = ui.global::<Backend>();
    backend.set_room_bulbs(ModelRc::from(room_model.clone()));

    let app = App {
        ui: ui.as_weak(),
        store: setup.store,
        data,
        stored_credentials,
        env_credentials: setup.env_credentials,
        needs_account: setup.needs_account,
        controller,
        live: HashMap::new(),
        selected: HashSet::new(),
        room: None,
        editing_bulb: None,
        pending: Pending::None,
        notice: warning,
        panel_follow: false,
        room_model,
    };
    APP.with(|cell| *cell.borrow_mut() = Some(app));

    bind_callbacks(&ui);
    with_app(|app, ui| app.refresh_home(ui));
    Ok(ui)
}

impl Setup {
    fn env_bulbs_added(&self, data: &mut Data) -> usize {
        data.merge_env_bulbs(&self.env_bulbs)
    }
}

fn effective_credentials(env: &Option<Credentials>, stored: &Credentials) -> Credentials {
    match env {
        Some(c) if !c.is_empty() => c.clone(),
        _ => stored.clone(),
    }
}

fn bulb_list(data: &Data) -> Vec<(u32, std::net::IpAddr)> {
    data.bulbs.iter().map(|b| (b.id, b.ip)).collect()
}

fn bind_callbacks(ui: &MainWindow) {
    let b = ui.global::<Backend>();

    // Navigation
    b.on_open_room(|name| {
        with_app(|a, ui| a.open_room(ui, name.as_str()));
    });
    b.on_open_bulbs(|| {
        with_app(|a, ui| a.open_bulbs(ui));
    });
    b.on_add_bulb_requested(|| {
        with_app(|a, ui| a.open_bulb_form(ui, None));
    });
    b.on_edit_bulb_requested(|id| {
        with_app(|a, ui| a.open_bulb_form(ui, Some(id as u32)));
    });
    b.on_open_account(|| {
        with_app(|a, ui| a.open_account(ui));
    });
    b.on_go_back(|| {
        with_app(|a, ui| a.go_back(ui));
    });

    // Room: selection and layout
    b.on_bulb_tapped(|id| {
        with_app(|a, ui| a.bulb_tapped(ui, id as u32));
    });
    b.on_select_all(|_| {
        with_app(|a, ui| a.select_all(ui));
    });
    b.on_bulb_moved(|id, x, y| {
        with_app(|a, ui| a.bulb_moved(ui, id as u32, x, y));
    });
    b.on_layout_committed(|| {
        with_app(|a, _| a.save());
    });

    // Room: controls
    b.on_power_set(|on| {
        with_app(|a, ui| a.control(ui, Command::Power(on)));
    });
    b.on_brightness_committed(|v| {
        with_app(|a, ui| a.control(ui, Command::Brightness(v.clamp(1, 100) as u8)));
    });
    b.on_mode_set(|colour| {
        with_app(|a, ui| a.set_mode(ui, colour));
    });
    b.on_white_committed(|k| {
        with_app(|a, ui| a.control(ui, Command::White(k.clamp(2500, 6500) as u16)));
    });
    b.on_colour_committed(|h, s| {
        with_app(|a, ui| {
            a.control(
                ui,
                Command::Colour {
                    hue: h.clamp(0, 360) as u16,
                    saturation: s.clamp(1, 100) as u8,
                },
            )
        });
    });

    // Scenes
    b.on_scene_apply(|id| {
        with_app(|a, ui| a.scene_apply(ui, id as u32));
    });
    b.on_scene_save_requested(|| {
        with_app(|a, ui| a.scene_save_requested(ui));
    });
    b.on_scene_rename_requested(|id| {
        with_app(|a, ui| a.scene_rename_requested(ui, id as u32));
    });
    b.on_scene_delete_requested(|id| {
        with_app(|a, ui| a.scene_delete_requested(ui, id as u32));
    });

    // Bulbs and account
    b.on_delete_bulb_requested(|id| {
        with_app(|a, ui| a.delete_bulb_requested(ui, id as u32));
    });
    b.on_bulb_form_submitted(|| {
        with_app(|a, ui| a.submit_bulb_form(ui));
    });
    b.on_account_submitted(|| {
        with_app(|a, ui| a.submit_account(ui));
    });

    // Dialogs
    b.on_prompt_accepted(|text| {
        with_app(|a, ui| a.prompt_accepted(ui, text.as_str()));
    });
    b.on_confirm_accepted(|| {
        with_app(|a, ui| a.confirm_accepted(ui));
    });
}

impl App {
    // ----- small helpers -----

    fn room_ids(&self) -> Vec<u32> {
        match &self.room {
            Some(room) => self.data.bulbs_in_room(room).iter().map(|b| b.id).collect(),
            None => Vec::new(),
        }
    }

    /// Selected bulbs, in the order they appear in the room.
    fn selected_ids(&self) -> Vec<u32> {
        self.room_ids()
            .into_iter()
            .filter(|id| self.selected.contains(id))
            .collect()
    }

    fn online(&self, id: u32) -> bool {
        self.live.get(&id).map(Live::online).unwrap_or(false)
    }

    fn save(&mut self) {
        if let Err(e) = self.store.save_data(&self.data) {
            self.notice = Some(format!("Could not save: {e}"));
        }
    }

    fn effective_credentials(&self) -> Credentials {
        effective_credentials(&self.env_credentials, &self.stored_credentials)
    }

    /// The line shown at the bottom of the home, bulb list and room screens.
    fn status_text(&self) -> String {
        if let Some(notice) = &self.notice {
            return notice.clone();
        }
        let scope: Vec<_> = match &self.room {
            Some(room) => self.data.bulbs_in_room(room),
            None => self.data.bulbs.iter().collect(),
        };
        if scope.is_empty() {
            return String::new();
        }
        if self.needs_account && self.effective_credentials().is_empty() {
            return "Set your Tapo account (Bulbs, then Account) so the bulbs can be controlled."
                .to_string();
        }
        let failed: Vec<_> = scope
            .iter()
            .filter_map(|b| {
                let err = self.live.get(&b.id)?.error.as_ref()?;
                Some(format!("{}: {err}", b.display_name()))
            })
            .collect();
        match failed.len() {
            0 => String::new(),
            1 => failed[0].clone(),
            n => format!("{n} bulbs unreachable. {}", failed[0]),
        }
    }

    // ----- pushing data into the screens -----

    fn refresh_home(&self, ui: &MainWindow) {
        let rooms: Vec<RoomItem> = self
            .data
            .rooms()
            .into_iter()
            .map(|name| {
                let bulbs = self.data.bulbs_in_room(&name);
                RoomItem {
                    bulb_count: bulbs.len() as i32,
                    online_count: bulbs.iter().filter(|b| self.online(b.id)).count() as i32,
                    name: name.into(),
                }
            })
            .collect();
        let backend = ui.global::<Backend>();
        backend.set_rooms(ModelRc::new(VecModel::from(rooms)));
        backend.set_status(self.status_text().into());
    }

    fn refresh_bulb_list(&self, ui: &MainWindow) {
        let mut bulbs: Vec<_> = self.data.bulbs.iter().collect();
        bulbs.sort_by_key(|b| (b.room.to_lowercase(), b.display_name().to_lowercase()));
        let rows: Vec<ConfigBulb> = bulbs
            .into_iter()
            .map(|b| ConfigBulb {
                id: b.id as i32,
                name: b.display_name().into(),
                ip: b.ip.to_string().into(),
                room: b.room.clone().into(),
                online: self.online(b.id),
            })
            .collect();
        let backend = ui.global::<Backend>();
        backend.set_bulbs(ModelRc::new(VecModel::from(rows)));
        backend.set_status(self.status_text().into());
    }

    /// Updates the room screen in place. Rows are changed rather than replaced while the same
    /// bulbs are showing, so a bulb you are dragging is not destroyed under your finger.
    fn sync_room_model(&self) {
        let Some(room) = &self.room else { return };
        let desired: Vec<RoomBulb> = self
            .data
            .bulbs_in_room(room)
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let settings = self
                    .live
                    .get(&b.id)
                    .and_then(|l| l.settings)
                    .unwrap_or_default();
                RoomBulb {
                    id: b.id as i32,
                    label: (i + 1).to_string().into(),
                    caption: b.display_name().into(),
                    x: b.x,
                    y: b.y,
                    selected: self.selected.contains(&b.id),
                    on: settings.on,
                    online: self.online(b.id),
                    tint: colour_of(&settings),
                }
            })
            .collect();

        let model = &self.room_model;
        let same_bulbs = model.row_count() == desired.len()
            && desired
                .iter()
                .enumerate()
                .all(|(i, d)| model.row_data(i).map(|r| r.id) == Some(d.id));
        if same_bulbs {
            for (i, row) in desired.into_iter().enumerate() {
                if model.row_data(i).as_ref() != Some(&row) {
                    model.set_row_data(i, row);
                }
            }
        } else {
            model.set_vec(desired);
        }
    }

    fn refresh_room(&mut self, ui: &MainWindow) {
        let Some(room) = self.room.clone() else {
            return;
        };
        if !self.data.rooms().contains(&room) {
            // The last bulb left this room.
            return self.leave_room(ui);
        }
        let ids = self.room_ids();
        selection::prune(&mut self.selected, &ids);
        self.sync_room_model();

        let scenes: Vec<SceneItem> = self
            .data
            .scenes_in_room(&room)
            .into_iter()
            .map(|s| SceneItem {
                id: s.id as i32,
                name: s.name.clone().into(),
                tint: colour_of(&s.settings),
                on: s.settings.on,
            })
            .collect();
        let backend = ui.global::<Backend>();
        backend.set_selected_count(self.selected.len() as i32);
        backend.set_scenes(ModelRc::new(VecModel::from(scenes)));
        backend.set_status(self.status_text().into());
    }

    fn refresh_current(&mut self, ui: &MainWindow) {
        match ui.global::<Backend>().get_screen() {
            Screen::Home => self.refresh_home(ui),
            Screen::Room => self.refresh_room(ui),
            Screen::Bulbs => self.refresh_bulb_list(ui),
            Screen::BulbForm | Screen::Account => {}
        }
    }

    fn push_panel(&self, ui: &MainWindow, s: Settings) {
        let backend = ui.global::<Backend>();
        backend.set_power(s.on);
        backend.set_brightness(f32::from(s.brightness));
        backend.set_colour_mode(s.mode == Mode::Colour);
        backend.set_kelvin(f32::from(s.kelvin));
        backend.set_hue(f32::from(s.hue));
        backend.set_saturation(f32::from(s.saturation));
    }

    /// Settings as currently shown in the control panel.
    fn read_panel(&self, ui: &MainWindow) -> Settings {
        let b = ui.global::<Backend>();
        Settings {
            on: b.get_power(),
            brightness: b.get_brightness().round() as u8,
            mode: if b.get_colour_mode() {
                Mode::Colour
            } else {
                Mode::White
            },
            kelvin: b.get_kelvin().round() as u16,
            hue: b.get_hue().round() as u16,
            saturation: b.get_saturation().round() as u8,
        }
        .clamped()
    }

    /// Shows the first selected bulb's real settings in the control panel, if they are known.
    fn follow_selection(&mut self, ui: &MainWindow) {
        self.panel_follow = true;
        let known = self
            .selected_ids()
            .into_iter()
            .find_map(|id| self.live.get(&id).and_then(|l| l.settings));
        if let Some(settings) = known {
            self.push_panel(ui, settings);
        }
    }

    // ----- events from the bulbs -----

    fn on_event(&mut self, ui: &MainWindow, event: Event) {
        let changed_id = match event {
            Event::State { id, settings } => {
                self.live.insert(
                    id,
                    Live {
                        settings: Some(settings),
                        error: None,
                    },
                );
                id
            }
            Event::Failed { id, message } => {
                self.live.entry(id).or_default().error = Some(message);
                id
            }
        };
        let in_room = self.room_ids().contains(&changed_id);
        if self.panel_follow && in_room && self.selected_ids().first() == Some(&changed_id) {
            if let Some(settings) = self.live.get(&changed_id).and_then(|l| l.settings) {
                self.push_panel(ui, settings);
            }
        }
        self.refresh_current(ui);
    }

    // ----- navigation -----

    fn set_screen(&self, ui: &MainWindow, screen: Screen) {
        ui.global::<Backend>().set_screen(screen);
    }

    fn open_room(&mut self, ui: &MainWindow, name: &str) {
        self.room = Some(name.to_string());
        let ids = self.room_ids();
        selection::select_all(&mut self.selected, &ids);
        self.notice = None;
        let backend = ui.global::<Backend>();
        backend.set_current_room(name.into());
        backend.set_editing_layout(false);
        backend.set_scenes_open(false);
        self.refresh_room(ui);
        self.follow_selection(ui);
        self.set_screen(ui, Screen::Room);
    }

    fn leave_room(&mut self, ui: &MainWindow) {
        if ui.global::<Backend>().get_editing_layout() {
            self.save();
        }
        let backend = ui.global::<Backend>();
        backend.set_editing_layout(false);
        backend.set_scenes_open(false);
        self.room = None;
        self.refresh_home(ui);
        self.set_screen(ui, Screen::Home);
    }

    fn open_bulbs(&mut self, ui: &MainWindow) {
        self.notice = None;
        self.refresh_bulb_list(ui);
        self.set_screen(ui, Screen::Bulbs);
    }

    fn go_back(&mut self, ui: &MainWindow) {
        let backend = ui.global::<Backend>();
        if backend.get_prompt_visible() || backend.get_confirm_visible() {
            backend.set_prompt_visible(false);
            backend.set_confirm_visible(false);
            return;
        }
        if backend.get_scenes_open() {
            backend.set_scenes_open(false);
            return;
        }
        match backend.get_screen() {
            Screen::Home => {}
            Screen::Room => self.leave_room(ui),
            Screen::Bulbs => {
                self.refresh_home(ui);
                self.set_screen(ui, Screen::Home);
            }
            Screen::BulbForm | Screen::Account => {
                self.refresh_bulb_list(ui);
                self.set_screen(ui, Screen::Bulbs);
            }
        }
    }

    // ----- room: selection and layout -----

    fn bulb_tapped(&mut self, ui: &MainWindow, id: u32) {
        let ids = self.room_ids();
        selection::tap(&mut self.selected, &ids, id);
        self.sync_room_model();
        ui.global::<Backend>()
            .set_selected_count(self.selected.len() as i32);
        self.follow_selection(ui);
    }

    fn select_all(&mut self, ui: &MainWindow) {
        let ids = self.room_ids();
        selection::select_all(&mut self.selected, &ids);
        self.sync_room_model();
        ui.global::<Backend>()
            .set_selected_count(self.selected.len() as i32);
        self.follow_selection(ui);
    }

    fn bulb_moved(&mut self, _ui: &MainWindow, id: u32, x: f32, y: f32) {
        self.data.set_position(id, x, y);
        self.sync_room_model();
    }

    // ----- room: controls -----

    fn control(&mut self, ui: &MainWindow, command: Command) {
        self.panel_follow = false;
        let ids = self.selected_ids();
        self.controller.send(ids, command);
        // Keep the panel's own copy consistent with what the command implies, for example
        // turning on when a slider is moved.
        let mut shown = self.read_panel(ui);
        command.apply_to(&mut shown);
        self.push_panel(ui, shown);
    }

    /// The White / Colour button: switch the selected bulbs to the other mode, using the values
    /// the panel already holds for it.
    fn set_mode(&mut self, ui: &MainWindow, colour: bool) {
        let panel = self.read_panel(ui);
        let command = if colour {
            Command::Colour {
                hue: panel.hue,
                saturation: panel.saturation.max(1),
            }
        } else {
            Command::White(panel.kelvin)
        };
        self.control(ui, command);
    }

    // ----- scenes -----

    fn scene_apply(&mut self, ui: &MainWindow, id: u32) {
        let Some(scene) = self.data.scene(id).cloned() else {
            return;
        };
        // A scene belongs to the whole room, whichever bulbs are selected, and each bulb gets
        // its own saved values.
        for bulb_id in self.room_ids() {
            if let Some(settings) = scene.settings_for(bulb_id) {
                self.controller.send([bulb_id], Command::Apply(settings));
            }
        }
        // Show the first selected bulb's values in the panel now, then keep following the real
        // state as the bulbs answer.
        if let Some(settings) = self
            .selected_ids()
            .into_iter()
            .find_map(|bulb_id| scene.settings_for(bulb_id))
        {
            self.push_panel(ui, settings);
        }
        self.panel_follow = true;
    }

    fn scene_save_requested(&mut self, ui: &MainWindow) {
        let Some(room) = self.room.clone() else {
            return;
        };
        // Each bulb's own current settings, as it last reported them. A bulb that is not
        // reachable has nothing to save, so the scene leaves it alone.
        let bulbs: BTreeMap<u32, Settings> = self
            .room_ids()
            .into_iter()
            .filter(|id| self.online(*id))
            .filter_map(|id| Some((id, self.live.get(&id)?.settings?)))
            .collect();
        // The scene's colour dot shows the first bulb; with nothing known, the panel will do.
        let look = self
            .room_ids()
            .into_iter()
            .find_map(|id| bulbs.get(&id).copied())
            .unwrap_or_else(|| self.read_panel(ui));
        let number = self.data.scenes_in_room(&room).len() + 1;
        self.pending = Pending::SaveScene(look, bulbs);
        self.show_prompt(
            ui,
            "Save the lights as they are now",
            &format!("Scene {number}"),
            "Save",
        );
    }

    fn scene_rename_requested(&mut self, ui: &MainWindow, id: u32) {
        let Some(scene) = self.data.scene(id) else {
            return;
        };
        let name = scene.name.clone();
        self.pending = Pending::RenameScene(id);
        self.show_prompt(ui, "Rename scene", &name, "Rename");
    }

    fn scene_delete_requested(&mut self, ui: &MainWindow, id: u32) {
        let Some(scene) = self.data.scene(id) else {
            return;
        };
        let message = format!("Delete the scene \"{}\"?", scene.name);
        self.pending = Pending::DeleteScene(id);
        self.show_confirm(ui, &message, "Delete");
    }

    // ----- dialogs -----

    fn show_prompt(&self, ui: &MainWindow, title: &str, text: &str, ok_label: &str) {
        let b = ui.global::<Backend>();
        b.set_prompt_title(title.into());
        b.set_prompt_text(text.into());
        b.set_prompt_ok_label(ok_label.into());
        b.set_prompt_visible(true);
    }

    fn show_confirm(&self, ui: &MainWindow, message: &str, ok_label: &str) {
        let b = ui.global::<Backend>();
        b.set_confirm_message(message.into());
        b.set_confirm_ok_label(ok_label.into());
        b.set_confirm_visible(true);
    }

    fn prompt_accepted(&mut self, ui: &MainWindow, text: &str) {
        match std::mem::replace(&mut self.pending, Pending::None) {
            Pending::SaveScene(look, bulbs) => {
                if let Some(room) = self.room.clone() {
                    self.data.add_scene(&room, text, look, bulbs);
                    self.save();
                }
            }
            Pending::RenameScene(id) => {
                if let Err(e) = self.data.rename_scene(id, text) {
                    self.notice = Some(e);
                } else {
                    self.save();
                }
            }
            _ => {}
        }
        self.refresh_room(ui);
    }

    fn confirm_accepted(&mut self, ui: &MainWindow) {
        match std::mem::replace(&mut self.pending, Pending::None) {
            Pending::DeleteScene(id) => {
                self.data.delete_scene(id);
                self.save();
                self.refresh_room(ui);
            }
            Pending::DeleteBulb(id) => {
                self.data.delete_bulb(id);
                self.live.remove(&id);
                self.selected.remove(&id);
                self.save();
                self.controller.sync_bulbs(&bulb_list(&self.data));
                self.refresh_bulb_list(ui);
            }
            _ => {}
        }
    }

    // ----- bulbs -----

    fn delete_bulb_requested(&mut self, ui: &MainWindow, id: u32) {
        let Some(bulb) = self.data.bulb(id) else {
            return;
        };
        let message = format!(
            "Delete {} ({})? Scenes in its room are kept.",
            bulb.display_name(),
            bulb.ip
        );
        self.pending = Pending::DeleteBulb(id);
        self.show_confirm(ui, &message, "Delete");
    }

    fn open_bulb_form(&mut self, ui: &MainWindow, id: Option<u32>) {
        let b = ui.global::<Backend>();
        let existing = id.and_then(|id| self.data.bulb(id)).cloned();
        self.editing_bulb = existing.as_ref().map(|bulb| bulb.id);
        b.set_form_is_new(existing.is_none());
        b.set_form_ip(
            existing
                .as_ref()
                .map(|x| x.ip.to_string())
                .unwrap_or_default()
                .into(),
        );
        b.set_form_name(
            existing
                .as_ref()
                .map(|x| x.name.clone())
                .unwrap_or_default()
                .into(),
        );
        b.set_form_room(
            existing
                .as_ref()
                .map(|x| x.room.clone())
                .unwrap_or_default()
                .into(),
        );
        b.set_form_error(SharedString::new());
        let names: Vec<SharedString> = self.data.rooms().into_iter().map(Into::into).collect();
        b.set_room_names(ModelRc::new(VecModel::from(names)));
        self.set_screen(ui, Screen::BulbForm);
    }

    fn submit_bulb_form(&mut self, ui: &MainWindow) {
        let b = ui.global::<Backend>();
        let (ip, name, room) = (b.get_form_ip(), b.get_form_name(), b.get_form_room());
        let result = match self.editing_bulb {
            Some(id) => self.data.update_bulb(id, name.as_str(), room.as_str()),
            None => self
                .data
                .add_bulb(ip.as_str(), name.as_str(), room.as_str())
                .map(|_| ()),
        };
        match result {
            Err(message) => b.set_form_error(message.into()),
            Ok(()) => {
                self.save();
                self.controller.sync_bulbs(&bulb_list(&self.data));
                self.refresh_bulb_list(ui);
                self.set_screen(ui, Screen::Bulbs);
            }
        }
    }

    // ----- account -----

    fn open_account(&mut self, ui: &MainWindow) {
        let b = ui.global::<Backend>();
        b.set_account_username(self.stored_credentials.username.clone().into());
        b.set_account_password(self.stored_credentials.password.clone().into());
        let note = match &self.env_credentials {
            Some(c) if !c.is_empty() => {
                "An account from the environment (.env) is in use, and takes priority over the one saved here."
            }
            _ => "",
        };
        b.set_account_note(note.into());
        self.set_screen(ui, Screen::Account);
    }

    fn submit_account(&mut self, ui: &MainWindow) {
        let b = ui.global::<Backend>();
        self.stored_credentials = Credentials {
            username: b.get_account_username().trim().to_string(),
            password: b.get_account_password().to_string(),
        };
        self.notice = match self.store.save_credentials(&self.stored_credentials) {
            Ok(()) => None,
            Err(e) => Some(format!("Could not save the account: {e}")),
        };
        // Log everything in again with the new account.
        self.live.clear();
        let credentials = self.effective_credentials();
        self.controller.set_credentials(credentials);
        self.controller.sync_bulbs(&bulb_list(&self.data));
        self.refresh_bulb_list(ui);
        self.set_screen(ui, Screen::Bulbs);
    }
}
