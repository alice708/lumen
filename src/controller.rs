//! Runs one background worker per bulb. Commands for a bulb go through its own queue, so they
//! are applied one at a time and in the order they were sent, while different bulbs work in
//! parallel. The controller knows nothing about the UI: it reports what happened as `Event`s.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::time::timeout;

use crate::device::{Command, Connector, Device};
use crate::model::Settings;
use crate::store::Credentials;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The bulb answered. It is online and this is how it is set.
    State { id: u32, settings: Settings },
    /// The bulb could not be reached or refused the command.
    Failed { id: u32, message: String },
}

pub type EventSink = Arc<dyn Fn(Event) + Send + Sync>;

pub struct Controller {
    handle: Handle,
    connector: Arc<dyn Connector>,
    credentials: Credentials,
    sink: EventSink,
    workers: HashMap<u32, Worker>,
}

struct Worker {
    ip: IpAddr,
    queue: UnboundedSender<Command>,
}

impl Controller {
    pub fn new(
        handle: Handle,
        connector: Arc<dyn Connector>,
        credentials: Credentials,
        sink: EventSink,
    ) -> Self {
        Self {
            handle,
            connector,
            credentials,
            sink,
            workers: HashMap::new(),
        }
    }

    /// Switches to a new account. All workers are stopped; call `sync_bulbs` to start them again.
    pub fn set_credentials(&mut self, credentials: Credentials) {
        self.credentials = credentials;
        self.workers.clear();
    }

    /// Makes the set of workers match the given bulbs. New bulbs get a worker that connects and
    /// reads the bulb's state straight away; removed bulbs lose theirs.
    pub fn sync_bulbs(&mut self, bulbs: &[(u32, IpAddr)]) {
        self.workers
            .retain(|id, worker| bulbs.iter().any(|(b, ip)| b == id && *ip == worker.ip));
        for &(id, ip) in bulbs {
            if self.workers.contains_key(&id) {
                continue;
            }
            let (queue, rx) = mpsc::unbounded_channel();
            self.handle.spawn(worker_loop(
                id,
                ip,
                self.connector.clone(),
                self.credentials.clone(),
                rx,
                self.sink.clone(),
            ));
            self.workers.insert(id, Worker { ip, queue });
        }
    }

    /// Queues a command for each of the bulbs.
    pub fn send(&self, ids: impl IntoIterator<Item = u32>, command: Command) {
        for id in ids {
            if let Some(worker) = self.workers.get(&id) {
                let _ = worker.queue.send(command);
            }
        }
    }
}

async fn worker_loop(
    id: u32,
    ip: IpAddr,
    connector: Arc<dyn Connector>,
    credentials: Credentials,
    mut queue: UnboundedReceiver<Command>,
    sink: EventSink,
) {
    let mut device: Option<Box<dyn Device>> = None;
    run(
        id,
        ip,
        &*connector,
        &credentials,
        &mut device,
        Command::Refresh,
        &sink,
    )
    .await;
    // The loop ends when the controller drops the sender (bulb removed, account changed).
    while let Some(command) = queue.recv().await {
        run(
            id,
            ip,
            &*connector,
            &credentials,
            &mut device,
            command,
            &sink,
        )
        .await;
    }
}

/// Runs one command. If the connection looks dead (bulb sessions expire) it reconnects once and
/// tries again before reporting a failure.
async fn run(
    id: u32,
    ip: IpAddr,
    connector: &dyn Connector,
    credentials: &Credentials,
    device: &mut Option<Box<dyn Device>>,
    command: Command,
    sink: &EventSink,
) {
    let mut last_error = String::new();
    for _attempt in 0..2 {
        if device.is_none() {
            match timeout(CONNECT_TIMEOUT, connector.connect(ip, credentials)).await {
                Ok(Ok(connected)) => *device = Some(connected),
                Ok(Err(e)) => {
                    return sink(Event::Failed {
                        id,
                        message: format!("could not connect: {e}"),
                    })
                }
                Err(_) => {
                    return sink(Event::Failed {
                        id,
                        message: "could not connect: timed out".into(),
                    })
                }
            }
        }
        let Some(connected) = device.as_mut() else {
            continue;
        };
        match timeout(COMMAND_TIMEOUT, connected.execute(command)).await {
            Ok(Ok(settings)) => return sink(Event::State { id, settings }),
            Ok(Err(e)) => last_error = e,
            Err(_) => last_error = "timed out".to_string(),
        }
        *device = None;
    }
    sink(Event::Failed {
        id,
        message: last_error,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_device::FakeConnector;
    use crate::model::Mode;

    type Events = UnboundedReceiver<Event>;

    fn ip(last: u8) -> IpAddr {
        format!("192.168.1.{last}").parse().unwrap()
    }

    fn setup(fake: &FakeConnector) -> (Controller, Events) {
        let (tx, rx) = mpsc::unbounded_channel();
        let sink: EventSink = Arc::new(move |event| {
            let _ = tx.send(event);
        });
        let controller = Controller::new(
            Handle::current(),
            Arc::new(fake.clone()),
            Credentials::default(),
            sink,
        );
        (controller, rx)
    }

    async fn next(events: &mut Events) -> Event {
        timeout(Duration::from_secs(3), events.recv())
            .await
            .expect("timed out waiting for an event")
            .expect("event channel closed")
    }

    /// Waits for the next State event, skipping anything else.
    async fn next_state(events: &mut Events) -> (u32, Settings) {
        loop {
            if let Event::State { id, settings } = next(events).await {
                return (id, settings);
            }
        }
    }

    #[tokio::test]
    async fn new_bulbs_report_their_state_straight_away() {
        let fake = FakeConnector::new();
        fake.set_state(
            ip(1),
            Settings {
                brightness: 33,
                ..Settings::default()
            },
        );
        let (mut controller, mut events) = setup(&fake);
        controller.sync_bulbs(&[(7, ip(1))]);
        let (id, settings) = next_state(&mut events).await;
        assert_eq!((id, settings.brightness), (7, 33));
    }

    #[tokio::test]
    async fn commands_are_applied_in_order_and_only_to_the_chosen_bulbs() {
        let fake = FakeConnector::new();
        let (mut controller, mut events) = setup(&fake);
        controller.sync_bulbs(&[(1, ip(1)), (2, ip(2))]);
        next_state(&mut events).await;
        next_state(&mut events).await;

        controller.send([1], Command::Power(false));
        controller.send([1], Command::Brightness(30));
        controller.send([1], Command::White(4000));
        for _ in 0..3 {
            let (id, _) = next_state(&mut events).await;
            assert_eq!(id, 1);
        }

        let one = fake.state(ip(1)).unwrap();
        assert!(
            one.on,
            "brightness and temperature commands turn the bulb on"
        );
        assert_eq!(
            (one.brightness, one.kelvin, one.mode),
            (30, 4000, Mode::White)
        );
        assert_eq!(fake.state(ip(2)).unwrap(), Settings::default());

        let commands: Vec<Command> = fake.log().into_iter().map(|(_, c)| c).collect();
        assert_eq!(
            commands,
            vec![
                Command::Power(false),
                Command::Brightness(30),
                Command::White(4000)
            ]
        );
    }

    #[tokio::test]
    async fn scenes_apply_in_one_command() {
        let fake = FakeConnector::new();
        let (mut controller, mut events) = setup(&fake);
        controller.sync_bulbs(&[(1, ip(1))]);
        next_state(&mut events).await;

        let scene = Settings {
            on: true,
            brightness: 20,
            mode: Mode::Colour,
            hue: 280,
            saturation: 90,
            ..Settings::default()
        };
        controller.send([1], Command::Apply(scene));
        let (_, settings) = next_state(&mut events).await;
        assert_eq!(settings, scene);
        assert_eq!(fake.log().len(), 1);
    }

    #[tokio::test]
    async fn offline_bulbs_report_failure_and_recover() {
        let fake = FakeConnector::new();
        fake.set_offline(ip(1), true);
        let (mut controller, mut events) = setup(&fake);
        controller.sync_bulbs(&[(1, ip(1))]);
        match next(&mut events).await {
            Event::Failed { id, message } => {
                assert_eq!(id, 1);
                assert!(message.contains("could not connect"), "{message}");
            }
            other => panic!("expected a failure, got {other:?}"),
        }

        fake.set_offline(ip(1), false);
        controller.send([1], Command::Brightness(10));
        let (_, settings) = next_state(&mut events).await;
        assert_eq!(settings.brightness, 10);
    }

    #[tokio::test]
    async fn a_dropped_session_is_reconnected_once() {
        let fake = FakeConnector::new();
        let (mut controller, mut events) = setup(&fake);
        controller.sync_bulbs(&[(1, ip(1))]);
        next_state(&mut events).await;

        // The bulb drops off, then comes back before the retry.
        fake.set_offline(ip(1), true);
        controller.send([1], Command::Brightness(55));
        assert!(matches!(next(&mut events).await, Event::Failed { .. }));
        fake.set_offline(ip(1), false);
        controller.send([1], Command::Brightness(55));
        assert_eq!(next_state(&mut events).await.1.brightness, 55);
    }

    #[tokio::test]
    async fn removed_bulbs_stop_receiving_commands() {
        let fake = FakeConnector::new();
        let (mut controller, mut events) = setup(&fake);
        controller.sync_bulbs(&[(1, ip(1)), (2, ip(2))]);
        next_state(&mut events).await;
        next_state(&mut events).await;

        controller.sync_bulbs(&[(2, ip(2))]);
        controller.send([1, 2], Command::Brightness(77));
        let (id, _) = next_state(&mut events).await;
        assert_eq!(id, 2);
        assert_eq!(fake.log(), vec![(ip(2), Command::Brightness(77))]);
    }

    #[tokio::test]
    async fn changing_account_restarts_the_workers() {
        let fake = FakeConnector::new();
        let (mut controller, mut events) = setup(&fake);
        controller.sync_bulbs(&[(1, ip(1))]);
        next_state(&mut events).await;

        controller.set_credentials(Credentials {
            username: "a@b.c".into(),
            password: "x".into(),
        });
        controller.send([1], Command::Brightness(5));
        controller.sync_bulbs(&[(1, ip(1))]);
        // The restarted worker reads the state again.
        next_state(&mut events).await;
        assert!(
            fake.log().is_empty(),
            "commands sent while no worker existed are dropped"
        );
    }
}
