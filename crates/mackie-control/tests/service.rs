//! The LaunchAgent, against a fake launchctl and a temporary home.

use std::path::Path;

use mackie_control::service::{self, agent_path, Ran};

struct Launchctl {
    calls: Vec<Vec<String>>,
    code: i32,
    stdout: String,
}

impl Launchctl {
    fn new(code: i32, stdout: &str) -> Self {
        Launchctl { calls: Vec::new(), code, stdout: stdout.into() }
    }

    fn run(&mut self) -> impl FnMut(&[&str]) -> Ran + '_ {
        move |args| {
            self.calls.push(args.iter().map(|s| s.to_string()).collect());
            Ran { code: self.code, stdout: self.stdout.clone() }
        }
    }
}

fn plant_agent(home: &Path) {
    let dest = agent_path(home);
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    std::fs::write(dest, "x").unwrap();
}

#[test]
fn install_writes_an_agent_that_restarts_the_bridge() {
    let home = tempfile::tempdir().unwrap();
    let profile = home.path().join("rig.yaml");
    std::fs::write(&profile, "surface: smc-mixer\n").unwrap();
    let mut l = Launchctl::new(0, "");
    let dest =
        service::install(profile.to_str().unwrap(), &mut l.run(), home.path(), Path::new("/bin/mackie")).unwrap();
    let data = plist::Value::from_file(&dest).unwrap().into_dictionary().unwrap();
    let args: Vec<&str> = data["ProgramArguments"].as_array().unwrap().iter().map(|v| v.as_string().unwrap()).collect();
    let canonical = profile.canonicalize().unwrap();
    assert_eq!(args, ["/bin/mackie", "bridge", canonical.to_str().unwrap(), "--gui"]);
    assert_eq!(data["KeepAlive"].as_boolean(), Some(true));
    assert_eq!(data["RunAtLoad"].as_boolean(), Some(true));
    let log = home.path().join("Library/Logs/mackie-control.log");
    assert_eq!(data["StandardOutPath"].as_string(), log.to_str());
    assert_eq!(l.calls[0][0], "bootout"); // old one out first
    assert_eq!(l.calls[1][0], "bootstrap");
}

#[test]
fn install_refuses_a_missing_profile() {
    let home = tempfile::tempdir().unwrap();
    let missing = home.path().join("nope.yaml");
    let mut l = Launchctl::new(0, "");
    assert!(service::install(missing.to_str().unwrap(), &mut l.run(), home.path(), Path::new("/bin/mackie")).is_err());
}

#[test]
fn uninstall_removes_the_agent() {
    let home = tempfile::tempdir().unwrap();
    plant_agent(home.path());
    service::uninstall(&mut Launchctl::new(0, "").run(), home.path());
    assert!(!agent_path(home.path()).exists());
}

#[test]
fn status() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(service::status(&mut Launchctl::new(0, "").run(), home.path()), "not installed");
    plant_agent(home.path());
    assert_eq!(service::status(&mut Launchctl::new(0, "\tpid = 42\n").run(), home.path()), "running (pid = 42)");
    assert_eq!(service::status(&mut Launchctl::new(113, "").run(), home.path()), "installed, not loaded");
}

#[test]
fn restart_kicks_the_running_agent() {
    let mut l = Launchctl::new(0, "");
    service::restart(&mut l.run()).unwrap();
    assert_eq!(l.calls[0][..2], ["kickstart", "-k"]);
}

fn agent_args(home: &Path) -> Vec<String> {
    let data = plist::Value::from_file(agent_path(home)).unwrap().into_dictionary().unwrap();
    data["ProgramArguments"].as_array().unwrap().iter().map(|v| v.as_string().unwrap().to_string()).collect()
}

#[test]
fn opening_the_app_the_first_time_writes_a_starter_profile_and_starts_the_agent() {
    let home = tempfile::tempdir().unwrap();
    let app = Path::new("/Applications/Mackie.app/Contents/MacOS/mackie");
    let profile = service::open_app(&mut Launchctl::new(0, "").run(), home.path(), app).unwrap();
    assert_eq!(profile, service::starter_profile_path(home.path()).canonicalize().unwrap());
    let text = std::fs::read_to_string(&profile).unwrap();
    assert!(text.contains("surface: smc-mixer"));
    let args = agent_args(home.path());
    assert_eq!(args[0], app.to_str().unwrap());
    assert_eq!(args[2], profile.to_str().unwrap());
}

#[test]
fn opening_the_app_again_keeps_the_profile_the_agent_already_runs() {
    let home = tempfile::tempdir().unwrap();
    let rig = home.path().join("rig.yaml");
    std::fs::write(&rig, "surface: smc-mixer\n").unwrap();
    service::install(rig.to_str().unwrap(), &mut Launchctl::new(0, "").run(), home.path(), Path::new("/bin/mackie"))
        .unwrap();
    let app = Path::new("/Applications/Mackie.app/Contents/MacOS/mackie");
    let profile = service::open_app(&mut Launchctl::new(0, "").run(), home.path(), app).unwrap();
    assert_eq!(profile, rig.canonicalize().unwrap());
    assert!(!service::starter_profile_path(home.path()).exists());
    assert_eq!(agent_args(home.path())[0], app.to_str().unwrap());
}

#[test]
fn opening_the_app_never_overwrites_an_edited_starter_profile() {
    let home = tempfile::tempdir().unwrap();
    let starter = service::starter_profile_path(home.path());
    std::fs::create_dir_all(starter.parent().unwrap()).unwrap();
    std::fs::write(&starter, "surface: smc-mixer\n# mine\n").unwrap();
    service::open_app(&mut Launchctl::new(0, "").run(), home.path(), Path::new("/bin/mackie")).unwrap();
    assert!(std::fs::read_to_string(&starter).unwrap().contains("# mine"));
}

#[test]
fn only_the_binary_inside_an_app_bundle_installs_itself_when_run_bare() {
    assert!(service::inside_app_bundle(Path::new("/Applications/Mackie.app/Contents/MacOS/mackie")));
    assert!(!service::inside_app_bundle(Path::new("/Users/x/.cargo/bin/mackie")));
    assert!(!service::inside_app_bundle(Path::new("/tmp/Contents/MacOS/mackie")));
}
