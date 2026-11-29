# The `media` driver — media keys

`media` drives whatever player macOS has in control, without naming an app.
It presses the keyboard's media keys; macOS decides which player gets them.

```yaml
buttons:
  play: {driver: media, command: playpause}
```

With no `buttons:` entry, a bank whose driver is `media` gets
`play` → play/pause, `forward` → next, `rewind` → previous. There is no `stop`.

| Command | Key |
|---|---|
| `playpause` (`play`, `toggle`) | play/pause |
| `next` (`next track`) | next |
| `previous` (`previous track`) | previous |
| anything else (`stop`, `pause`) | `Unsupported`: macOS has no such key |

The `app` driver's command names are accepted, so a profile moves from
`app` to `media` by changing the driver alone.

## Measured 2026-11-28, macOS 26.1 (25B78), MacBook

A probe in Swift tried the two ways a process can reach Now Playing.

**MediaRemote (private framework) — does not work.**
`MRMediaRemoteGetNowPlayingApplicationIsPlaying` answered `false`,
`MRMediaRemoteGetNowPlayingApplicationPID` answered `0` and
`MRMediaRemoteGetNowPlayingInfo` answered nil, also while Spotify was playing.
`MRMediaRemoteSendCommand(kMRTogglePlayPause)` returned `true` and Spotify kept
playing. So macOS gives this process **no player state**: the transport lamps
of a `media` button stay off (`playing` answers None), and there is no
pause-only or stop command to fall back on.

**A system-defined key event — works.** An `NSEvent` of type
`NSSystemDefined` (14), subtype 8, `data1 = (NX_KEYTYPE << 16) | (state << 8)` with
state `0xa` (down) then `0xb` (up), turned into a `CGEvent` and posted to the HID event tap
(`kCGHIDEventTap`). `NX_KEYTYPE_PLAY` = 16, `NEXT` = 17, `PREVIOUS` = 18.

| Player | play/pause | next | previous |
|---|---|---|---|
| Music.app (library track) | ✔ paused and resumed | ✔ | ✔ (back to the earlier track) |
| Spotify (desktop app) | ✔ paused and resumed | ✔ (next track) | — |
| YouTube in Chrome | ✔ paused and resumed | — | — |

"—" = not tried. Spotify was measured a second time through the driver's own
Rust code (`Media::new().command(...)` in a throwaway binary): `playpause` paused
and resumed it, `next` changed the track, `stop` answered `Unsupported`. State was read back each time: `player state` by AppleScript
for Music and Spotify, `video.paused` in the page for YouTube.

Which player answers is macOS's choice, not the driver's:

- While Music.app was open (even paused), the play key went to Music, not to
  a YouTube tab that was playing. With Music quit, it went to Spotify, then —
  with Spotify paused — to YouTube.
- Spotify, after sitting paused for a long time, did not answer the first key;
  after it had played once (started from its own AppleScript), it answered
  every key.

**Permission.** Posting to the HID tap needs the process to be allowed to post
events (Accessibility). The probe ran under a terminal that has it
(`AXIsProcessTrusted` = true). The driver checks
`CGPreflightPostEventAccess()` before each press and, when it is false, answers
`Unsupported` with "allow mackie in System Settings > Privacy & Security >
Accessibility" — a dropped event would otherwise fail silently.

Not measured yet: whether the LaunchAgent's `~/.cargo/bin/mackie` has that
permission. If it does not, the first press logs the message above.

A press is a pair of `CGEventPost` calls in-process: no AppleScript, no child
process, nothing for the MIDI thread to wait on.
