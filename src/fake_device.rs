//! Pretend bulbs. Used by the tests, and by the app when `LUMEN_FAKE=1` so the whole UI can be
//! tried on a desktop without any hardware.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;

use crate::device::{Command, Connector, Device};
use crate::model::Settings;
use crate::store::Credentials;

#[derive(Default)]
struct World {
    bulbs: HashMap<IpAddr, Settings>,
    offline: HashSet<IpAddr>,
    log: Vec<(IpAddr, Command)>,
}

/// A fake network of bulbs. Clones share the same state, so a test can keep one handle and give
/// another to the code under test.
#[derive(Clone, Default)]
pub struct FakeConnector {
    world: Arc<Mutex<World>>,
    latency: Duration,
}

impl FakeConnector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Delay every command, to make the demo feel like real hardware.
    pub fn with_latency(mut self, latency: Duration) -> Self {
        self.latency = latency;
        self
    }

    pub fn set_offline(&self, ip: IpAddr, offline: bool) {
        let mut world = self.world.lock().unwrap();
        if offline {
            world.offline.insert(ip);
        } else {
            world.offline.remove(&ip);
        }
    }

    pub fn set_state(&self, ip: IpAddr, settings: Settings) {
        self.world.lock().unwrap().bulbs.insert(ip, settings);
    }

    pub fn state(&self, ip: IpAddr) -> Option<Settings> {
        self.world.lock().unwrap().bulbs.get(&ip).copied()
    }

    /// Every command that reached a bulb, in order (refreshes excluded).
    pub fn log(&self) -> Vec<(IpAddr, Command)> {
        self.world.lock().unwrap().log.clone()
    }
}

#[async_trait]
impl Connector for FakeConnector {
    async fn connect(&self, ip: IpAddr, _: &Credentials) -> Result<Box<dyn Device>, String> {
        if !self.latency.is_zero() {
            tokio::time::sleep(self.latency).await;
        }
        let mut world = self.world.lock().unwrap();
        if world.offline.contains(&ip) {
            return Err("connection refused (fake bulb is offline)".to_string());
        }
        world.bulbs.entry(ip).or_default();
        drop(world);
        Ok(Box::new(FakeDevice {
            ip,
            world: self.world.clone(),
            latency: self.latency,
        }))
    }
}

struct FakeDevice {
    ip: IpAddr,
    world: Arc<Mutex<World>>,
    latency: Duration,
}

#[async_trait]
impl Device for FakeDevice {
    async fn execute(&mut self, command: Command) -> Result<Settings, String> {
        if !self.latency.is_zero() {
            tokio::time::sleep(self.latency).await;
        }
        let mut world = self.world.lock().unwrap();
        if world.offline.contains(&self.ip) {
            return Err("fake bulb went offline".to_string());
        }
        if command != Command::Refresh {
            world.log.push((self.ip, command));
        }
        let settings = world.bulbs.entry(self.ip).or_default();
        command.apply_to(settings);
        Ok(*settings)
    }
}
