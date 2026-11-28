//! Waiting for the surface: a Bluetooth surface often connects after the bridge started.

#[cfg(target_os = "macos")]
#[test]
fn coremidi_sees_a_port_that_appears_after_the_first_look() {
    // On 2026-11-25 the bridge started before the SMC-Mixer paired over Bluetooth and logged "waiting
    // for a MIDI port" for three days while `mackie ports`, a new process, listed it. CoreMIDI only
    // updates a process's port list while that process runs its run loop (measured 2026-11-28).
    // The port here comes from a second process, this test binary run again, because ports a process
    // creates itself show up without the run loop.
    use std::process::Command;
    use std::time::{Duration, Instant};

    use mackie_control::run::{CoreMidi, Midi};
    use midir::os::unix::VirtualOutput;

    if let Ok(name) = std::env::var("MACKIE_TEST_SOURCE") {
        let _port = midir::MidiOutput::new("mackie-test").unwrap().create_virtual(&name).unwrap();
        std::thread::sleep(Duration::from_secs(5));
        return;
    }
    let name = format!("mackie-test-{}", std::process::id());
    let mut midi = CoreMidi;
    assert!(!midi.input_names().unwrap().contains(&name));
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["surface_port::coremidi_sees_a_port_that_appears_after_the_first_look", "--exact", "--quiet"])
        .env("MACKIE_TEST_SOURCE", &name)
        .spawn()
        .unwrap();
    let start = Instant::now();
    let mut seen = false;
    while !seen && start.elapsed() < Duration::from_secs(4) {
        std::thread::sleep(Duration::from_millis(200));
        seen = midi.input_names().unwrap().contains(&name);
    }
    child.kill().ok();
    child.wait().ok();
    assert!(seen, "{name} never showed up in this process");
}
