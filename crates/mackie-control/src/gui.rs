//! Responsibility: `mackie bridge --gui` -- the bridge on a thread of its own and the windows on the main one.

use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};

use crate::defaults::expand;
use crate::editor;
use crate::profile::load_profile;
use crate::run::{run as run_bridge, Deps, Panel};
use crate::view::{snapshot_with, Drivers, Facts, SceneNames};

/// Never returns while the windows are up; a bridge that fails ends the process, so launchd restarts it.
pub fn run(profile_path: &str, port: Option<&str>) -> Result<(), String> {
    let profile = expand(load_profile(profile_path)?)?;
    let facts = Arc::new(Mutex::new(Facts::default()));
    let (changes, changed) = channel();
    let (commands, commanded) = channel();
    let panel = Panel { facts: facts.clone(), changes, commands: commanded };

    let path = profile_path.to_string();
    let port = port.map(str::to_string);
    std::thread::spawn(move || {
        let mut deps = Deps::real();
        deps.panel = Some(panel);
        let code = match run_bridge(&path, port.as_deref(), deps) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        };
        std::process::exit(code);
    });

    let reader: mackie_gui::Reader = Box::new(move || {
        let mut drivers = Drivers::new();
        let mut factory = (Deps::real().factory)();
        let mut names = SceneNames::background(std::sync::Arc::new(|| (Deps::real().factory)()));
        Box::new(move || {
            let now = facts.lock().map(|f| f.clone()).unwrap_or_default();
            snapshot_with(&profile, &now, &mut drivers, &mut factory, &mut names)
        })
    });
    let written = load_profile(profile_path)?;
    let path = profile_path.to_string();
    let edit = mackie_gui::EditLink {
        draft: editor::draft(&written),
        save: Box::new(move |draft| {
            editor::save(&path, draft)?;
            restart()
        }),
    };
    mackie_gui::run(mackie_gui::Link { reader, changes: changed, commands, edit: Some(edit) })
}

/// The bridge and the windows start over on the saved profile. Under launchd the process just ends and
/// launchd (`KeepAlive`) starts a fresh one: an `exec` in place kept the pid but the menu bar icon never
/// came back (2026-11-30). Run by hand, the same command runs again in place of this process.
fn restart() -> Result<(), String> {
    if under_launchd(std::env::var_os("XPC_SERVICE_NAME").as_deref()) {
        std::process::exit(0);
    }
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let err = std::process::Command::new(exe).args(std::env::args_os().skip(1)).exec();
    Err(format!("restart: {err}"))
}

/// Whether this process is the LaunchAgent's: launchd names it in `XPC_SERVICE_NAME`, while a terminal
/// sets that variable to something of its own.
fn under_launchd(service: Option<&std::ffi::OsStr>) -> bool {
    service.is_some_and(|s| s == crate::service::LABEL)
}

#[cfg(test)]
mod tests {
    use super::under_launchd;
    use std::ffi::OsStr;

    #[test]
    fn only_the_agent_leaves_the_restart_to_launchd() {
        assert!(under_launchd(Some(OsStr::new(crate::service::LABEL))));
        assert!(!under_launchd(Some(OsStr::new("0"))));
        assert!(!under_launchd(Some(OsStr::new("application.com.googlecode.iterm2.1"))));
        assert!(!under_launchd(None));
    }
}
