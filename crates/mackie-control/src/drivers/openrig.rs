//! Responsibility: drives JoVee's global mixer over JoVee's gRPC API, through whichever JoVee app is open
//! (see [`ADDRS`]).
//!
//! A fader here is one strip of JoVee's global mixer -- the level JoVee sends to an output (FRFR,
//! SYN-5050, ...) or takes from an input. With the HD 8 mixer in Bypass the HD 8's own aux buses ignore
//! writes, so this is where those levels are set (docs/openrig-bank/README.md).
//!
//! Transport: gRPC, service `jovee.v1.Jovee` (`proto/jovee/v1/jovee.proto` in xgodev/jovee). The mixer is
//! read with `Read { mixer_state }`, whose payload is the JSON `{"strips": [...]}`; a strip is changed with
//! `Dispatch` of a command JSON, `{"SetMixerFader": {"strip", "gain_db"}}` or
//! `{"SetMixerMute": {"strip", "muted"}}` (JoVee's `Command` is untagged: the leaf variant alone, measured
//! 2026-11-30). JoVee's MCP server is for AI agents, not for
//! connecting systems, so the bridge does not use it (2026-11-30).
//!
//! The strips change with every project and chain opened, so the driver's bank is live: its two scenes,
//! OUT and IN, take their faders from the mixer while the bridge runs, in the order JoVee lists them, and
//! address each strip by its id. Nothing about them is written in a profile.
//!
//! Targets name a strip the way the mixer lists it: the full id (`out:24,25@coreaudio:...`), the full
//! name, or the start of the name ("FRFR" matches "FRFR (ADAT out 11/12)"). A name that matches more than
//! one strip is refused rather than guessed. `mute:FRFR` is that strip's mute: it reads 1.0 / 0.0 and
//! toggles, which is how the bridge asks for a mute lamp.
//!
//! Fader travel is linear in dB over JoVee's own range, -60..+12 dB (the bottom is silence, as in JoVee);
//! unity sits at 5/6 of the travel.

use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{Driver, LiveFader, Result, Unsupported};

/// Where each JoVee app serves gRPC: Rig, Studio, Jam, Live, Tone, Lut -- 4124 plus 10 per app, from JoVee's
/// `AppIdentity::listen_on` (read 2026-11-30). The mixer is one for every app, so the bridge talks to
/// whichever app is open and answers the mixer read; the Tone refuses that read.
pub const ADDRS: [&str; 6] = [
    "http://127.0.0.1:4124",
    "http://127.0.0.1:4134",
    "http://127.0.0.1:4144",
    "http://127.0.0.1:4154",
    "http://127.0.0.1:4164",
    "http://127.0.0.1:4174",
];
pub const MIN_DB: f64 = -60.0;
pub const MAX_DB: f64 = 12.0;
pub const TIMEOUT: Duration = Duration::from_secs(2);

pub fn to_db(value: f64) -> f64 {
    MIN_DB + value.clamp(0.0, 1.0) * (MAX_DB - MIN_DB)
}

pub fn from_db(db: f64) -> f64 {
    ((db - MIN_DB) / (MAX_DB - MIN_DB)).clamp(0.0, 1.0)
}

#[derive(Debug, Clone, PartialEq)]
pub enum RemoteError {
    /// The app answered, and said no.
    Refused(String),
    /// The app could not be reached.
    Down(String),
}

/// What the driver needs from a JoVee app.
pub trait Remote: Send {
    fn connect(&mut self) -> std::result::Result<(), RemoteError>;
    /// The global mixer, `{"strips": [...]}`.
    fn mixer(&mut self) -> std::result::Result<Value, RemoteError>;
    /// One command, as JoVee's command JSON; answers the events it produced.
    fn dispatch(&mut self, command: Value) -> std::result::Result<Vec<Value>, RemoteError>;
}

mod wire {
    //! The few messages of `jovee.v1` the bridge uses, by hand: tags as in `proto/jovee/v1/jovee.proto`.

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct CommandRequest {
        #[prost(string, tag = "1")]
        pub command_json: String,
    }

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct CommandReply {
        #[prost(string, repeated, tag = "1")]
        pub events_json: Vec<String>,
    }

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct Empty {}

    /// `ReadRequest`'s `oneof kind`, with only the one case the bridge sends.
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct ReadRequest {
        #[prost(message, optional, tag = "26")]
        pub mixer_state: Option<Empty>,
    }

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct ReadReply {
        #[prost(string, tag = "1")]
        pub payload: String,
    }
}

/// A blocking gRPC client of one JoVee app.
pub struct Grpc {
    addr: String,
    timeout: Duration,
    rt: tokio::runtime::Runtime,
    chan: Option<tonic::transport::Channel>,
}

impl Grpc {
    pub fn new(addr: &str, timeout: Duration) -> Self {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a tokio runtime");
        Grpc { addr: addr.into(), timeout, rt, chan: None }
    }

    fn unary<Q, R>(&mut self, path: &'static str, request: Q) -> std::result::Result<R, RemoteError>
    where
        Q: prost::Message + Send + Sync + 'static,
        R: prost::Message + Default + Send + Sync + 'static,
    {
        let chan = self.chan.clone().ok_or_else(|| RemoteError::Down(format!("{}: not connected", self.addr)))?;
        let addr = self.addr.clone();
        let result = self.rt.block_on(async move {
            let mut grpc = tonic::client::Grpc::new(chan);
            grpc.ready().await.map_err(|e| tonic::Status::unavailable(e.to_string()))?;
            let codec = tonic::codec::ProstCodec::<Q, R>::default();
            let path = tonic::codegen::http::uri::PathAndQuery::from_static(path);
            grpc.unary(tonic::Request::new(request), path, codec).await
        });
        match result {
            Ok(reply) => Ok(reply.into_inner()),
            Err(s) => {
                let msg = format!("{addr}: {}", s.message());
                match s.code() {
                    tonic::Code::Unavailable | tonic::Code::DeadlineExceeded | tonic::Code::Unknown => {
                        self.chan = None;
                        Err(RemoteError::Down(msg))
                    }
                    _ => Err(RemoteError::Refused(msg)),
                }
            }
        }
    }
}

impl Remote for Grpc {
    fn connect(&mut self) -> std::result::Result<(), RemoteError> {
        let endpoint = tonic::transport::Endpoint::from_shared(self.addr.clone())
            .map_err(|e| RemoteError::Down(e.to_string()))?
            .connect_timeout(self.timeout)
            .timeout(self.timeout);
        let chan =
            self.rt.block_on(endpoint.connect()).map_err(|e| RemoteError::Down(format!("{}: {e}", self.addr)))?;
        self.chan = Some(chan);
        Ok(())
    }

    fn mixer(&mut self) -> std::result::Result<Value, RemoteError> {
        let request = wire::ReadRequest { mixer_state: Some(wire::Empty {}) };
        let reply: wire::ReadReply = self.unary("/jovee.v1.Jovee/Read", request)?;
        serde_json::from_str(&reply.payload).map_err(|e| RemoteError::Down(format!("{}: {e}", self.addr)))
    }

    fn dispatch(&mut self, command: Value) -> std::result::Result<Vec<Value>, RemoteError> {
        let request = wire::CommandRequest { command_json: command.to_string() };
        let reply: wire::CommandReply = self.unary("/jovee.v1.Jovee/Dispatch", request)?;
        Ok(reply.events_json.iter().filter_map(|e| serde_json::from_str(e).ok()).collect())
    }
}

/// `SetMixerFader`, as JoVee's command JSON.
pub fn set_fader(strip: &str, gain_db: f64) -> Value {
    json!({"SetMixerFader": {"strip": strip, "gain_db": gain_db}})
}

/// `SetMixerMute`, as JoVee's command JSON.
pub fn set_mute(strip: &str, muted: bool) -> Value {
    json!({"SetMixerMute": {"strip": strip, "muted": muted}})
}

/// The first of several servers that serves the mixer, chosen again on every connect: the app that was open
/// may close and another open.
pub struct AnyOf {
    clients: Vec<Box<dyn Remote>>,
    at: usize,
}

impl AnyOf {
    pub fn new(clients: Vec<Box<dyn Remote>>) -> Self {
        AnyOf { clients, at: 0 }
    }
}

impl Remote for AnyOf {
    fn connect(&mut self) -> std::result::Result<(), RemoteError> {
        let mut last = RemoteError::Down("no JoVee app to ask".into());
        for (i, c) in self.clients.iter_mut().enumerate() {
            match c.connect().and_then(|()| c.mixer()) {
                Ok(_) => {
                    self.at = i;
                    return Ok(());
                }
                Err(e) => last = e,
            }
        }
        Err(RemoteError::Down(match last {
            RemoteError::Down(e) | RemoteError::Refused(e) => e,
        }))
    }

    fn mixer(&mut self) -> std::result::Result<Value, RemoteError> {
        self.clients[self.at].mixer()
    }

    fn dispatch(&mut self, command: Value) -> std::result::Result<Vec<Value>, RemoteError> {
        self.clients[self.at].dispatch(command)
    }
}

/// Why an operation failed: the server, or the driver itself.
enum Failure {
    Remote(RemoteError),
    Driver(Unsupported),
}

impl From<RemoteError> for Failure {
    fn from(e: RemoteError) -> Self {
        Failure::Remote(e)
    }
}

type Op<T> = std::result::Result<T, Failure>;

/// The view the faders show: (scene name, strip direction).
pub const SCENES: [(&str, &str); 2] = [("OUT", "output"), ("IN", "input")];

pub struct OpenRig {
    cli: Box<dyn Remote>,
    ready: bool,
    /// Which of SCENES the faders show.
    pub view: usize,
    /// The mixer as last read, and when. Every round trip to JoVee Studio took ~33 ms over MCP (measured
    /// 2026-11-30), and a bank change asks for 16 values: one read serves them all.
    cache: Option<(Instant, Vec<Value>)>,
    ttl: Duration,
    /// Writes go out from a thread of their own, the latest per strip, so a moving fader never waits on a
    /// round trip. None: written in place (the tests).
    writer: Option<Sender<(String, Value)>>,
    /// The mixer as a thread of its own keeps reading it; None inside while no JoVee app answers. When set,
    /// the driver never touches the network: a JoVee app that hangs or dies mid-call (a debug build being
    /// restarted did, 2026-11-30) froze the surface for seconds while a read waited out its timeout.
    mirror: Option<Mirror>,
}

/// The last mixer read by the mirror thread.
pub type Mirror = Arc<Mutex<Option<Vec<Value>>>>;

/// How often the mirror thread reads the mixer.
pub const POLL: Duration = Duration::from_millis(250);

/// How long a mixer read is trusted. The live bank reads it afresh once a second anyway.
pub const FRESH: Duration = Duration::from_secs(1);

impl OpenRig {
    /// The bridge's driver: one mirror thread and one writer thread for the whole process, shared by every
    /// instance (the bridge, the presence check).
    pub fn new() -> Self {
        static SHARED: OnceLock<(Mirror, Sender<(String, Value)>)> = OnceLock::new();
        let (mirror, tx) = SHARED.get_or_init(|| {
            let mirror: Mirror = Arc::new(Mutex::new(None));
            let m = mirror.clone();
            std::thread::spawn(move || mirror_from(any_app(), m, POLL));
            let (tx, rx) = channel();
            std::thread::spawn(move || write_from(any_app(), rx));
            (mirror, tx)
        });
        OpenRig {
            mirror: Some(mirror.clone()),
            writer: Some(tx.clone()),
            ready: false,
            ..OpenRig::cached(none(), FRESH)
        }
    }

    /// Reads through a mirror thread on `reader` and writes through a writer thread on `writer`, as the
    /// bridge does (the tests).
    pub fn mirroring(reader: Box<dyn Remote>, writer: Box<dyn Remote>, every: Duration) -> Self {
        let mirror: Mirror = Arc::new(Mutex::new(None));
        let m = mirror.clone();
        std::thread::spawn(move || mirror_from(reader, m, every));
        OpenRig { mirror: Some(mirror), ..OpenRig::writing_from(none(), writer) }
    }

    /// A client already connected (the tests): every read asks, every write waits.
    pub fn with(cli: Box<dyn Remote>) -> Self {
        OpenRig::cached(cli, Duration::ZERO)
    }

    /// A client already connected whose mixer read is trusted for `ttl`.
    pub fn cached(cli: Box<dyn Remote>, ttl: Duration) -> Self {
        OpenRig { cli, ready: true, view: 0, cache: None, ttl, writer: None, mirror: None }
    }

    /// Writes through `writer` from a thread, as the bridge does (the tests).
    pub fn writing_from(cli: Box<dyn Remote>, writer: Box<dyn Remote>) -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || write_from(writer, rx));
        OpenRig { writer: Some(tx), ..OpenRig::with(cli) }
    }

    /// The strips, from the cache while it is fresh.
    fn mixer(&mut self) -> Result<Vec<Value>> {
        if let Some(m) = &self.mirror {
            return m
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| Unsupported("openrig: no JoVee app serves the mixer".into()));
        }
        if let Some((at, strips)) = &self.cache {
            if at.elapsed() < self.ttl {
                return Ok(strips.clone());
            }
        }
        let strips = self.retry(strips)?;
        self.cache = Some((Instant::now(), strips.clone()));
        Ok(strips)
    }

    /// Keep the cache saying what was just sent, so a read right after a write answers it.
    fn remember(&mut self, id: &str, key: &str, value: Value) {
        if let Some(m) = &self.mirror {
            if let Some(s) = m.lock().unwrap().as_mut().and_then(|all| all.iter_mut().find(|s| text(s, "id") == id)) {
                s[key] = value;
            }
            return;
        }
        if let Some((_, strips)) = &mut self.cache {
            if let Some(s) = strips.iter_mut().find(|s| text(s, "id") == id) {
                s[key] = value;
            }
        }
    }

    /// Connect on first use -- JoVee may start after the bridge -- and reconnect once when the session is
    /// gone (JoVee restarted). A refused command or an unreachable server is Unsupported, never a crash.
    fn retry<T>(&mut self, mut operation: impl FnMut(&mut dyn Remote) -> Op<T>) -> Result<T> {
        for attempt in 1..=2 {
            let result = if self.ready {
                operation(self.cli.as_mut())
            } else {
                self.cli.connect().map_err(Failure::Remote).and_then(|()| {
                    self.ready = true;
                    operation(self.cli.as_mut())
                })
            };
            match result {
                Ok(v) => return Ok(v),
                Err(Failure::Driver(u)) => return Err(u),
                Err(Failure::Remote(RemoteError::Refused(e))) => return Err(Unsupported(format!("openrig: {e}"))),
                Err(Failure::Remote(RemoteError::Down(e))) => {
                    self.ready = false;
                    if attempt == 2 {
                        return Err(Unsupported(format!("openrig: no JoVee app serves the mixer ({e})")));
                    }
                }
            }
        }
        unreachable!("the second attempt always returns")
    }
}

impl Default for OpenRig {
    fn default() -> Self {
        Self::new()
    }
}

fn strips(c: &mut dyn Remote) -> Op<Vec<Value>> {
    let mixer = c.mixer()?;
    Ok(mixer.get("strips").and_then(Value::as_array).cloned().unwrap_or_default())
}

fn text<'a>(s: &'a Value, key: &str) -> &'a str {
    s.get(key).and_then(Value::as_str).unwrap_or("")
}

fn any_app() -> Box<dyn Remote> {
    Box::new(AnyOf::new(ADDRS.iter().map(|a| Box::new(Grpc::new(a, TIMEOUT)) as Box<dyn Remote>).collect()))
}

/// The mirror thread: reads the mixer every `every`, reconnecting (to whichever app is open) when a read
/// fails, and leaves None while no app answers.
fn mirror_from(mut cli: Box<dyn Remote>, mirror: Mirror, every: Duration) {
    let mut ready = false;
    loop {
        let mut read = || -> Option<Vec<Value>> {
            if !ready {
                ready = cli.connect().is_ok();
            }
            let got = strips(cli.as_mut()).ok();
            ready = got.is_some();
            got
        };
        let mut got = read();
        if got.is_none() {
            got = read();
        }
        *mirror.lock().unwrap() = got;
        std::thread::sleep(every);
    }
}

/// A client for an instance that never asks JoVee itself (it has a mirror).
fn none() -> Box<dyn Remote> {
    struct Nobody;
    impl Remote for Nobody {
        fn connect(&mut self) -> std::result::Result<(), RemoteError> {
            Err(RemoteError::Down("this driver reads through its mirror".into()))
        }
        fn mixer(&mut self) -> std::result::Result<Value, RemoteError> {
            self.connect().map(|()| Value::Null)
        }
        fn dispatch(&mut self, _: Value) -> std::result::Result<Vec<Value>, RemoteError> {
            self.connect().map(|()| Vec::new())
        }
    }
    Box::new(Nobody)
}

/// The writer thread: waits for a write, takes every other one queued behind it, and sends only the last
/// value of each strip.
fn write_from(mut cli: Box<dyn Remote>, rx: Receiver<(String, Value)>) {
    let mut ready = false;
    while let Ok(first) = rx.recv() {
        let mut latest: Vec<(String, Value)> = vec![first];
        for (key, command) in rx.try_iter() {
            match latest.iter_mut().find(|(k, _)| *k == key) {
                Some(w) => w.1 = command,
                None => latest.push((key, command)),
            }
        }
        for (id, command) in latest {
            for _ in 0..2 {
                if !ready {
                    ready = cli.connect().is_ok();
                }
                match cli.dispatch(command.clone()) {
                    Ok(_) => break,
                    Err(RemoteError::Refused(e)) => {
                        eprintln!("  !! openrig: {id}: {e}");
                        break;
                    }
                    Err(RemoteError::Down(e)) => {
                        if !ready {
                            eprintln!("  !! openrig: {id}: {e}");
                            break;
                        }
                        ready = false;
                    }
                }
            }
        }
    }
}

fn strip(strips: &[Value], target: &str) -> Op<Value> {
    if let Some(s) = strips.iter().find(|s| text(s, "id") == target || text(s, "name") == target) {
        return Ok(s.clone());
    }
    let want = target.to_lowercase();
    let found: Vec<&Value> = strips.iter().filter(|s| text(s, "name").to_lowercase().starts_with(&want)).collect();
    match found.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(Failure::Driver(Unsupported(format!("openrig: no mixer strip called '{target}'")))),
        many => {
            let names: Vec<String> = many.iter().map(|s| format!("'{}'", text(s, "name"))).collect();
            Err(Failure::Driver(Unsupported(format!("openrig: '{target}' matches {}", names.join(", ")))))
        }
    }
}

/// One strip, by id or name, as the driver's error.
fn one(strips: &[Value], target: &str) -> Result<Value> {
    strip(strips, target).map_err(|f| match f {
        Failure::Driver(u) => u,
        Failure::Remote(RemoteError::Down(e) | RemoteError::Refused(e)) => Unsupported(format!("openrig: {e}")),
    })
}

fn muted(s: &Value) -> bool {
    s.get("muted").and_then(Value::as_bool).unwrap_or(false)
}

impl Driver for OpenRig {
    fn name(&self) -> &str {
        "openrig"
    }

    /// JoVee is there when it answers: the mixer read on the open session, else a fresh connect.
    fn present(&mut self) -> Option<bool> {
        if let Some(m) = &self.mirror {
            return Some(m.lock().unwrap().is_some());
        }
        if self.ready && strips(self.cli.as_mut()).is_ok() {
            return Some(true);
        }
        self.ready = self.cli.connect().is_ok();
        Some(self.ready)
    }

    fn scenes(&mut self) -> Result<Vec<String>> {
        Ok(SCENES.iter().map(|(n, _)| n.to_string()).collect())
    }

    fn current_scene(&mut self) -> Result<Option<usize>> {
        Ok(Some(self.view))
    }

    fn load_scene(&mut self, index: usize) -> Result<()> {
        if index >= SCENES.len() {
            return Err(Unsupported(format!("openrig: no scene {}", index + 1)));
        }
        self.view = index;
        Ok(())
    }

    /// The first eight strips of one direction ("output" / "input"), as OpenRig lists them now; "mixer" is
    /// whichever the current scene shows.
    fn live_faders(&mut self, which: &str) -> Result<BTreeMap<u32, LiveFader>> {
        let which = if which == "mixer" { SCENES[self.view].1 } else { which }.to_string();
        let all = if self.mirror.is_some() {
            self.mixer()?
        } else {
            let all = self.retry(strips)?;
            self.cache = Some((Instant::now(), all.clone()));
            all
        };
        let group = if which == "input" { "in" } else { "out" };
        Ok(all
            .iter()
            .filter(|s| text(s, "direction") == which)
            .take(8)
            .zip(1..)
            .map(|(s, n)| {
                let id = text(s, "id");
                let fader = LiveFader {
                    target: id.into(),
                    label: text(s, "name").into(),
                    group: group.into(),
                    mute: Some(format!("mute:{id}")),
                    knobs: Vec::new(),
                };
                (n, fader)
            })
            .collect())
    }

    fn read(&mut self, target: &str) -> Result<Option<f64>> {
        let strips = self.mixer()?;
        if let Some(name) = target.strip_prefix("mute:") {
            return Ok(Some(if muted(&one(&strips, name)?) { 1.0 } else { 0.0 }));
        }
        Ok(Some(from_db(one(&strips, target)?.get("gain_db").and_then(Value::as_f64).unwrap_or(MIN_DB))))
    }

    fn write(&mut self, target: &str, value: f64) -> Result<()> {
        let id = text(&one(&self.mixer()?, target)?, "id").to_string();
        let db = to_db(value);
        match &self.writer {
            Some(w) => drop(w.send((format!("fader:{id}"), set_fader(&id, db)))),
            None => self.retry(|c| c.dispatch(set_fader(&id, db)).map_err(Into::into)).map(drop)?,
        }
        self.remember(&id, "gain_db", json!(db));
        Ok(())
    }

    fn toggle(&mut self, target: &str) -> Result<bool> {
        let target = target.strip_prefix("mute:").unwrap_or(target);
        let s = one(&self.mixer()?, target)?;
        let (id, now) = (text(&s, "id").to_string(), !muted(&s));
        match &self.writer {
            Some(w) => drop(w.send((format!("mute:{id}"), set_mute(&id, now)))),
            None => self.retry(|c| c.dispatch(set_mute(&id, now)).map_err(Into::into)).map(drop)?,
        }
        self.remember(&id, "muted", json!(now));
        Ok(now)
    }
}
