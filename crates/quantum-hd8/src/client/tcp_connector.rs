//! Responsibility: `fmt` through `connect_once` of the module that talks to ucdaemon for the interface's device session.

#[allow(unused_imports)]
use super::*;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::NotResponding => f.write_str(NOT_RESPONDING),
            Error::WriteNotConfirmed(p) => {
                write!(f, "{p}: the daemon did not confirm the write in 1 s")
            }
            Error::SceneLoadTimeout(s) => write!(f, "scene {s}: no RecalledPreset in 3 s"),
            Error::Unknown(p) => write!(f, "unknown parameter: {p}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

impl Conn for Tcp {
    fn send(&self, data: &[u8]) -> io::Result<()> {
        use std::io::Write;
        self.write
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write_all(data)
    }

    fn recv(&self, timeout: Duration) -> io::Result<Recv> {
        use std::io::Read;
        let mut s = self.read.lock().unwrap_or_else(|e| e.into_inner());
        s.set_read_timeout(Some(timeout.max(Duration::from_millis(1))))?;
        let mut buf = [0u8; 4096];
        match s.read(&mut buf) {
            Ok(0) => Ok(Recv::Closed),
            Ok(n) => Ok(Recv::Data(buf[..n].to_vec())),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                Ok(Recv::Timeout)
            }
            Err(e) => Err(e),
        }
    }
}

pub fn tcp_connector() -> Connector {
    Box::new(|host, port, timeout| {
        let addr = (host, port)
            .to_socket_addrs()?
            .next()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{host}:{port}")))?;
        let s = TcpStream::connect_timeout(&addr, timeout)?;
        s.set_nodelay(true)?;
        Ok(Arc::new(Tcp {
            write: Mutex::new(s.try_clone()?),
            read: Mutex::new(s),
        }) as Arc<dyn Conn>)
    })
}

/// TCP ports ucdaemon listens on at 127.0.0.1, from `netstat -anv -p tcp` output.
pub fn daemon_ports_from(netstat: &str) -> Vec<u16> {
    let mut ports = Vec::new();
    for line in netstat.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.contains(&"LISTEN")
            && line.contains("ucdaemon")
            && cols.len() > 3
            && cols[3].starts_with("127.0.0.1.")
        {
            if let Some(port) = cols[3].rsplit('.').next().and_then(|p| p.parse().ok()) {
                if !ports.contains(&port) {
                    ports.push(port);
                }
            }
        }
    }
    ports
}

pub fn daemon_ports() -> Vec<u16> {
    std::process::Command::new("netstat")
        .args(["-anv", "-p", "tcp"])
        .output()
        .map(|o| daemon_ports_from(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

/// Where the last discovery found the daemon, so the full scan is paid once per UC reopen, not per call.
pub fn default_session_cache() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".quantum-hd8").join("session.json"))
}

/// Flatten a Synchronize-shaped tree (`values` + `children`, recursively) into path -> value.
pub fn flatten(tree: &Value) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    walk(tree, "", &mut out);
    out
}

pub(super) fn walk(node: &Value, prefix: &str, out: &mut BTreeMap<String, Value>) {
    let join = |k: &str| {
        if prefix.is_empty() {
            k.to_owned()
        } else {
            format!("{prefix}/{k}")
        }
    };
    if let Some(values) = node.get("values").and_then(Value::as_object) {
        for (k, v) in values {
            out.insert(join(k), v.clone());
        }
    }
    if let Some(children) = node.get("children").and_then(Value::as_object) {
        for (k, child) in children {
            walk(child, &join(k), out);
        }
    }
}

pub(super) fn parse_scene_list(m: &Message) -> Vec<String> {
    // FD payload: 14-byte binary header, then a JSON body (measured).
    m.payload
        .get(14..)
        .and_then(|b| serde_json::from_slice::<Value>(b).ok())
        .and_then(|v| v.get("files").and_then(Value::as_array).cloned())
        .map(|files| {
            files
                .iter()
                .filter_map(|f| f.get("name")?.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn subscribe_json() -> String {
    // Same client fields as a real, working capture (probe-device-tx.bin), spelled the way Python wrote it.
    ucnet::py_object(
        &[
            ("id", Py::Str("Subscribe")),
            ("clientName", Py::Str("quantum-hd8")),
            ("clientInternalName", Py::Str("ucapp")),
            ("clientType", Py::Str("Mac")),
            ("clientDescription", Py::Str("quantum-hd8")),
            ("clientIdentifier", Py::Str("quantum-hd8")),
            ("clientOptions", Py::Str("")),
            ("clientEncoding", Py::Int(23117)),
        ],
        ", ",
        ": ",
    )
}

pub(super) fn list_scenes(counter: u16) -> Vec<u8> {
    let mut p = counter.to_le_bytes().to_vec();
    p.extend_from_slice(b"Listscene\x00\x00");
    p
}
impl Client {
    /// A client for the real daemon: TCP, with discovery and the session cache in the home directory.
    pub fn new() -> Self {
        Self::with(
            tcp_connector(),
            true,
            Box::new(daemon_ports),
            default_session_cache(),
        )
    }

    /// Everything injected (the tests): discovery only when asked for, and no cache unless given one.
    pub fn with(
        connector: Connector,
        discover: bool,
        ports_finder: Box<dyn Fn() -> Vec<u16> + Send>,
        session_cache: Option<PathBuf>,
    ) -> Self {
        let mut c = Client {
            host: "127.0.0.1".into(),
            port: DEFAULT_PORT,
            device_cb: DEVICE_CB,
            state: BTreeMap::new(),
            scenes: Vec::new(),
            lists: BTreeMap::new(),
            connect_timeout: CONNECT_TIMEOUT,
            scene_quiet: SCENE_QUIET,
            scene_settle_max: SCENE_SETTLE_MAX,
            connector,
            discover,
            ports_finder,
            session_cache,
            conn: None,
            decoder: Decoder::new(),
            keepalive: None,
        };
        c.load_session_cache();
        c
    }

    /// A client already holding a session (the tests drive one without the connect handshake).
    pub fn attach(&mut self, conn: Arc<dyn Conn>) {
        self.conn = Some(conn);
    }

    pub(super) fn conn(&self) -> Result<&Arc<dyn Conn>> {
        self.conn
            .as_ref()
            .ok_or_else(|| Error::Io(io::Error::new(io::ErrorKind::NotConnected, "not connected")))
    }

    pub(super) fn send(&self, data: &[u8]) -> Result<()> {
        Ok(self.conn()?.send(data)?)
    }

    pub fn connect(&mut self) -> Result<()> {
        match self.connect_once() {
            Ok(()) => Ok(()),
            Err(e @ (Error::Io(_) | Error::NotResponding)) => {
                if !self.discover {
                    return Err(e);
                }
                self.close();
                self.rediscover()
            }
            Err(e) => Err(e),
        }
    }

    /// Find the (port, session) the daemon answers on now. The port and the session byte move (measured
    /// 2026-09-23 and 2026-10-21), so every session byte is tried, nearest to the last known one first.
    pub fn rediscover(&mut self) -> Result<()> {
        let current = (self.port, self.device_cb);
        self.close();
        let mut ports = vec![self.port];
        ports.extend(
            (self.ports_finder)()
                .into_iter()
                .filter(|&p| p != self.port),
        );
        let last = self.device_cb[2] as i32;
        let mut sessions: Vec<u8> = (0..=255).collect();
        sessions.sort_by_key(|&b| ((b as i32 - last).abs(), b));
        let timeout = std::mem::replace(&mut self.connect_timeout, DISCOVER_TIMEOUT);
        for port in ports {
            for &b in &sessions {
                self.port = port;
                self.device_cb = [DEVICE_CB[0], 0, b, 0];
                if self.connect_once().is_ok() {
                    self.connect_timeout = timeout;
                    self.save_session_cache();
                    return Ok(());
                }
                self.close();
            }
        }
        self.connect_timeout = timeout;
        (self.port, self.device_cb) = current;
        Err(Error::NotResponding)
    }

    pub(super) fn load_session_cache(&mut self) {
        let Some(path) = &self.session_cache else {
            return;
        };
        let Some(saved) = std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            return;
        };
        let port = saved.get("port").and_then(Value::as_u64);
        let session = saved.get("session").and_then(Value::as_u64);
        if let (Some(port), Some(session)) = (port, session) {
            if (1..65536).contains(&port) && session < 256 {
                self.port = port as u16;
                self.device_cb = [DEVICE_CB[0], 0, session as u8, 0];
            }
        }
    }

    pub(super) fn save_session_cache(&self) {
        let Some(path) = &self.session_cache else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // A cache that cannot be written only costs a rescan.
        let _ = std::fs::write(
            path,
            format!(
                "{{\"port\": {}, \"session\": {}}}",
                self.port, self.device_cb[2]
            ),
        );
    }

    pub(super) fn connect_once(&mut self) -> Result<()> {
        let conn = (self.connector)(&self.host, self.port, self.connect_timeout)?;
        self.conn = Some(conn);
        self.decoder = Decoder::new();
        self.send(&ucnet::encode(
            "UM",
            &UDP_DISCOVERY_PORT.to_le_bytes(),
            UM_CB,
        ))?;
        self.send(&ucnet::encode(
            "JM",
            &ucnet::json_payload(&subscribe_json()),
            self.device_cb,
        ))?;
        self.send(&ucnet::encode(
            "FR",
            &list_scenes(INITIAL_FR_COUNTER),
            self.device_cb,
        ))?;

        // State (ZM/ZB) and the scene list (FD) can arrive split across reads at any byte. Wait for both
        // under one deadline, so a daemon that answers state but never sends FD does not hang connect().
        let (mut got_state, mut got_scenes) = (false, false);
        let deadline = Instant::now() + self.connect_timeout;
        while !(got_state && got_scenes) {
            let left = deadline.saturating_duration_since(Instant::now());
            let data = if left.is_zero() {
                Recv::Timeout
            } else {
                self.conn()?.recv(left)?
            };
            let Recv::Data(data) = data else {
                if !got_state {
                    return Err(Error::NotResponding);
                }
                break; // scenes never arrived: carry on with none
            };
            for m in self.decoder.feed(&data) {
                match self.handle(&m) {
                    Some("state") => got_state = true,
                    Some("scenes") => got_scenes = true,
                    _ => {}
                }
            }
        }
        self.start_keepalive();
        Ok(())
    }
}
