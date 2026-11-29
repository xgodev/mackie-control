//! Responsibility: talks to ucdaemon for the interface's device session.
//! The ucdaemon client for the Quantum HD 8's device session.
//!
//! Two UCNet sessions matter: the root session (endpoints only) and the device session, which carries the
//! HD 8's parameter tree, scene list and live events. This client only ever opens the device session.

mod tcp_connector;
#[allow(unused_imports)]
pub use tcp_connector::*;
mod handle;

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::ucnet::{self, Decoder, Message, Py};

/// cbytes for the UM (UDP-port announce) message: the root session's pair.
pub const UM_CB: [u8; 4] = [0x00, 0x00, 0x69, 0x00];
/// cbytes for the HD 8 device session (client -> daemon).
pub const DEVICE_CB: [u8; 4] = [0x6a, 0x00, 0x69, 0x00];
/// What the daemon replies with on the device session (the pair swapped).
pub const DEVICE_REPLY_CB: [u8; 4] = [0x69, 0x00, 0x6a, 0x00];

pub const DEFAULT_PORT: u16 = 59791;
pub const UDP_DISCOVERY_PORT: u16 = 47809;
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// s per (port, session) probe; the right one answers in ~0.06 s.
pub const DISCOVER_TIMEOUT: Duration = Duration::from_millis(250);
pub const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(1);
/// After RecalledPreset the daemon re-sends every PV: a scene load reads until the link is quiet this
/// long, bounded by SCENE_SETTLE_MAX, before comparing gains.
pub const SCENE_QUIET: Duration = Duration::from_millis(300);
pub const SCENE_SETTLE_MAX: Duration = Duration::from_secs(3);
pub const SCENE_LOAD_TIMEOUT: Duration = Duration::from_secs(3);
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(1);
/// How long [`Client::catch_up`] waits for more once nothing is waiting: short, since a read can run on
/// the MIDI thread.
pub const CATCH_UP: Duration = Duration::from_millis(2);
/// Echo tolerance: the daemon answers a write with a PV rounded to four places.
pub const ECHO_TOLERANCE: f64 = 1e-3;
/// A write equal to the current value is not echoed, so it is not sent.
pub const NOOP_TOLERANCE: f64 = 1e-4;
const INITIAL_FR_COUNTER: u16 = 1;

pub const NOT_RESPONDING: &str =
    "ucdaemon did not answer: is Universal Control installed and its daemon running?";

#[derive(Debug)]
pub enum Error {
    /// The socket is gone (the interface was switched off, ucdaemon restarted): reconnect.
    Io(io::Error),
    /// Nothing answered on any port and session.
    NotResponding,
    /// A PV write was sent but no echo of it arrived in time.
    WriteNotConfirmed(String),
    /// RestorePreset was sent but no RecalledPreset arrived.
    SceneLoadTimeout(String),
    /// A parameter the state does not hold, or holds as something other than a number.
    Unknown(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// What one read off the socket gave.
pub enum Recv {
    Data(Vec<u8>),
    Closed,
    Timeout,
}

/// The daemon's TCP session. `send` is called from the keepalive thread too, so both take `&self`.
pub trait Conn: Send + Sync {
    fn send(&self, data: &[u8]) -> io::Result<()>;
    fn recv(&self, timeout: Duration) -> io::Result<Recv>;
}

/// Opens a session to (host, port) within a timeout.
pub type Connector = Box<dyn Fn(&str, u16, Duration) -> io::Result<Arc<dyn Conn>> + Send>;

struct Tcp {
    read: Mutex<TcpStream>,
    write: Mutex<TcpStream>,
}

/// What a scene load did to the preamp gains it was asked to keep.
#[derive(Debug, Default, PartialEq)]
pub struct SceneLoad {
    pub preset_file: String,
    /// (path, before, after) of every gain put back.
    pub gains: Vec<(String, f64, f64)>,
    /// (path, before, after, error) of every gain that could not be put back.
    pub failed: Vec<(String, f64, f64, String)>,
}

struct Keepalive {
    stop: mpsc::Sender<()>,
    thread: thread::JoinHandle<()>,
}

pub struct Client {
    pub host: String,
    pub port: u16,
    pub device_cb: [u8; 4],
    pub state: BTreeMap<String, Value>,
    pub scenes: Vec<String>,
    pub lists: BTreeMap<String, Vec<String>>,
    pub connect_timeout: Duration,
    pub scene_quiet: Duration,
    pub scene_settle_max: Duration,
    connector: Connector,
    discover: bool,
    ports_finder: Box<dyn Fn() -> Vec<u16> + Send>,
    session_cache: Option<PathBuf>,
    conn: Option<Arc<dyn Conn>>,
    decoder: Decoder,
    keepalive: Option<Keepalive>,
}
