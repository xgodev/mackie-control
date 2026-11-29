//! Responsibility: `handle` through `drop` of the module that talks to ucdaemon for the interface's device session.

#[allow(unused_imports)]
use super::*;

impl Client {
    pub(super) fn handle(&mut self, m: &Message) -> Option<&'static str> {
        match m.code.as_str() {
            "ZM" | "ZB" => {
                // A wrong session answers junk or a tree with no parameter (measured 2026-11-01): neither
                // counts as state.
                let state = flatten(&ucnet::parse_state(m)?);
                if state.is_empty() {
                    return None;
                }
                self.state = state;
                Some("state")
            }
            "FD" => {
                self.scenes = parse_scene_list(m);
                Some("scenes")
            }
            "PV" => {
                let (path, value) = ucnet::parse_pv(m)?;
                self.state.insert(path, value.into());
                Some("pv")
            }
            "PL" => {
                let (path, value, labels) = ucnet::parse_pl(m)?;
                self.lists.insert(path.clone(), labels);
                self.state.insert(path, value.into());
                Some("pl")
            }
            _ => None,
        }
    }

    /// A parameter's normalized value, from the state the daemon keeps sending.
    pub fn get(&self, path: &str) -> Result<f64> {
        self.state
            .get(path)
            .and_then(Value::as_f64)
            .ok_or_else(|| Error::Unknown(path.to_owned()))
    }

    /// Take in what the daemon sent since the last read or write, waiting at most [`CATCH_UP`] for more.
    /// A client that only reads needs this: the state moves only while messages are read, and nothing else
    /// reads them between writes.
    pub fn catch_up(&mut self) -> Result<()> {
        self.drain_until(|_| false, CATCH_UP).map(drop)
    }

    /// Send a normalized value without waiting for its echo, which lands in the state on a later read.
    /// The daemon takes 35 to 55 ms to echo a write (measured 2026-11-28), so a fader that waits on each
    /// one runs behind the hand. True when it was sent: a value the state already holds is not.
    pub fn send_raw(&mut self, path: &str, normalized: f64) -> Result<bool> {
        if let Some(current) = self.state.get(path).and_then(Value::as_f64) {
            if (normalized - current).abs() < NOOP_TOLERANCE {
                return Ok(false);
            }
        }
        self.send(&ucnet::encode(
            "PV",
            &ucnet::pv_payload(path, normalized as f32),
            self.device_cb,
        ))?;
        Ok(true)
    }

    /// Write a normalized value and wait for the daemon's echo of it. A value the state already holds is
    /// not sent: the daemon would not echo it, and the write would look refused.
    pub fn set_raw(&mut self, path: &str, normalized: f64) -> Result<f64> {
        if !self.send_raw(path, normalized)? {
            return self.get(path);
        }
        // A stale PV for the same path (re-sent by a recall in flight) updates the state but is not the echo.
        let echo = self.drain_until(
            |m| {
                m.code == "PV"
                    && ucnet::parse_pv(m)
                        .is_some_and(|(p, v)| p == path && (v - normalized).abs() < ECHO_TOLERANCE)
            },
            WRITE_TIMEOUT,
        )?;
        echo.and_then(|m| ucnet::parse_pv(&m))
            .map(|(_, v)| v)
            .ok_or_else(|| Error::WriteNotConfirmed(path.into()))
    }

    /// Load a stored scene and wait for RecalledPreset. With `keep_gains`, every analogue preamp gain the
    /// scene changed is put back: loading a scene resets the gains on the rig.
    pub fn load_scene(&mut self, name: &str, keep_gains: bool) -> Result<SceneLoad> {
        let preset_file = if name.ends_with(".scene") {
            name.to_owned()
        } else {
            format!("{name}.scene")
        };
        let gain_paths: Vec<String> = (1..=8)
            .map(|ch| format!("line/ch{ch}/preampgain"))
            .collect();
        let before: Vec<(String, f64)> = if keep_gains {
            gain_paths
                .iter()
                .filter_map(|p| Some((p.clone(), self.get(p).ok()?)))
                .collect()
        } else {
            Vec::new()
        };

        let target = format!("scene/{preset_file}");
        let json = ucnet::py_object(
            &[
                ("id", Py::Str("RestorePreset")),
                ("url", Py::Str("presets")),
                ("presetTarget", Py::Str("")),
                ("presetTargetSlave", Py::Int(0)),
                ("presetFile", Py::Str(&target)),
            ],
            ",",
            ": ",
        );
        self.send(&ucnet::encode(
            "JM",
            &ucnet::json_payload(&json),
            self.device_cb,
        ))?;
        let recalled = self.drain_until(
            |m| {
                m.code == "JM"
                    && ucnet::parse_json(m).and_then(|j| j.get("id").cloned())
                        == Some(Value::from("RecalledPreset"))
            },
            SCENE_LOAD_TIMEOUT,
        )?;
        if recalled.is_none() {
            return Err(Error::SceneLoadTimeout(name.into()));
        }
        // The daemon re-sends every PV after RecalledPreset: read until the link is quiet before comparing.
        self.drain_quiet(self.scene_quiet, self.scene_settle_max)?;

        let mut load = SceneLoad {
            preset_file,
            ..SceneLoad::default()
        };
        for (path, b) in before {
            let Ok(a) = self.get(&path) else { continue };
            if a == b {
                continue;
            }
            match self.set_raw(&path, b) {
                Ok(_) => load.gains.push((path, b, a)),
                Err(e @ Error::WriteNotConfirmed(_)) => {
                    load.failed.push((path, b, a, e.to_string()))
                }
                Err(e) => return Err(e),
            }
        }
        Ok(load)
    }

    pub(super) fn drain_quiet(&mut self, quiet: Duration, max_total: Duration) -> Result<()> {
        let deadline = Instant::now() + max_total;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            let Recv::Data(data) = self.conn()?.recv(quiet.min(left))? else {
                return Ok(());
            };
            for m in self.decoder.feed(&data) {
                self.handle(&m);
            }
        }
    }

    /// Read, keeping the state current, until `wanted` matches a message (returned) or the time is up.
    pub(super) fn drain_until(
        &mut self,
        wanted: impl Fn(&Message) -> bool,
        timeout: Duration,
    ) -> Result<Option<Message>> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            let Recv::Data(data) = self.conn()?.recv(left)? else {
                return Ok(None);
            };
            // Every message of the read updates the state, even those after the wanted one.
            let mut found = None;
            for m in self.decoder.feed(&data) {
                self.handle(&m);
                if found.is_none() && wanted(&m) {
                    found = Some(m);
                }
            }
            if found.is_some() {
                return Ok(found);
            }
        }
    }

    pub(super) fn start_keepalive(&mut self) {
        let Some(conn) = self.conn.clone() else {
            return;
        };
        let cb = self.device_cb;
        let (stop, wait) = mpsc::channel::<()>();
        let thread = thread::spawn(move || {
            while let Err(RecvTimeoutError::Timeout) = wait.recv_timeout(KEEPALIVE_INTERVAL) {
                if conn.send(&ucnet::encode("KA", b"", cb)).is_err() {
                    return;
                }
            }
        });
        self.keepalive = Some(Keepalive { stop, thread });
    }

    pub fn close(&mut self) {
        if let Some(k) = self.keepalive.take() {
            drop(k.stop);
            let _ = k.thread.join();
        }
        self.conn = None;
        self.decoder = Decoder::new();
    }
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.close();
    }
}
