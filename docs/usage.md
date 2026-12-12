# Using Stacked

`stacked` is a command-line launcher. It never opens a window of its own: it
finds Roblox, picks a profile, turns your settings into the client's
environment, starts `cordial-run`, and waits. The only window is the game's.
The reasons are in [ADR-043](adr/ADR-043-the-launcher-is-a-command-line.md).

`stacked help` prints the same command list as below.

## Commands

| Command | What it does |
|---|---|
| `stacked`, `stacked play` | Start Roblox on the current profile and wait for it to exit. The first time, this downloads Roblox. After that it installs a newer build first, if there is one (see [Updates](#updates)). |
| `stacked play --profile NAME` | Start Roblox on a different profile. |
| `stacked play --no-update` | Start the build you have without checking for a newer one. |
| `stacked play --run SECS` | Stop the client after SECS seconds. Useful for testing. |
| `stacked LINK` | Join a `roblox-player:` or `roblox:` link. This is what the desktop entry runs when you press Play on the website. |
| `stacked status` | Show which profile and Roblox build a launch would use. |
| `stacked install` | Find a Roblox build, or download one if there isn't one. A copy Sober has already downloaded counts. |
| `stacked update` | Download the newest build, if it's newer than the one you have. `--force` downloads it anyway. |
| `stacked versions` | List the builds kept on disk. `versions available` lists the ones you can download. `versions get V` downloads one, and `versions remove V` deletes one. |
| `stacked pin V`, `stacked unpin` | Make a profile always run build V, or go back to the current build. Both take `--profile`. |
| `stacked profiles` | List profiles. `profiles new NAME` creates one, `profiles use NAME` makes it the current one, and `profiles remove NAME` deletes one, including its saved sign-in in the keyring. `remove` asks you to type the name, or takes `--yes`. |
| `stacked config` | List every setting with its current value (see below). |
| `stacked flags` | List, set and remove the current profile's FastFlags (see [FastFlags](#fastflags)). |
| `stacked audio-outputs` | List the names `audio_output` accepts, each followed by its description. |
| `stacked audio-inputs` | List the microphones `audio_input` accepts. |
| `stacked plugins …` | Manage plugins (see below). |
| `stacked doctor` | Check this machine for what would stop Roblox working, and say what to run about each problem. `--offline` skips the update check. |
| `stacked desktop install` | Add Stacked to the app menu and make it what the website's Play button opens. `desktop remove` undoes it. Packages and the Flatpak do this themselves. |
| `stacked completions SHELL` | Print tab completion for `bash`, `zsh` or `fish`. |
| `stacked logs` | Show the last 50 lines of Roblox's own newest log. `--crash` shows the newest crash report instead, `--lines N` shows more, and `--path` prints where the file is. `--zip [FILE]` saves a redacted archive of the diagnostics, the newest crash report and engine logs to attach to an issue. |
| `stacked diagnostics` | Print the version, distribution and install method for a bug report. |

Exit status is 0 on success, 1 on failure, 2 for a usage mistake, 3 when
the profile is already open in another client, and 5 when Roblox started but
could not open a window. `stacked doctor` exits 1 when
it finds a problem that would stop Roblox starting.

A mistyped command or setting gets a suggestion: `stacked staus` answers "Did
you mean `stacked status`?".

### Tab completion

```bash
stacked completions bash > ~/.local/share/bash-completion/completions/stacked
stacked completions zsh  > "${fpath[1]}/_stacked"
stacked completions fish > ~/.config/fish/completions/stacked.fish
```

It completes commands, subcommands, options, setting names and profile names.
Profile names and settings are read when you press Tab, so the script doesn't
need regenerating when they change.

**Ctrl-C** stops the game the same way closing its window does. `stacked`
stays running until the client has exited, then reports whether it crashed.

**F11** toggles fullscreen in the game window.

## Settings

`stacked config set KEY VALUE` changes a setting. `stacked config unset KEY`
puts it back to the default. The settings live in
`~/.config/cordial/shell.json`, the same file Cordial used.

`set` refuses an unknown key or a value of the wrong kind rather than saving
something that silently does nothing. `stacked config` lists every key with the
values it accepts.

| Key | Default | Values |
|---|---|---|
| `profile` | `default` | Which profile `stacked` plays on. |
| `auto_update` | `true` | Install a newer Roblox build, if there is one, when you press Play. `false` leaves it to `stacked update`. |
| `theme` | `stacked` | `stacked` or `system`. The title bar colours. `system` follows your desktop. |
| `title_bar` | `default` | `default`, `compact` or `hidden`. It is always hidden in fullscreen. |
| `fullscreen_confine` | `true` | Keep the cursor on the window while it is fullscreen. |
| `fps_cap` | unset | Frame-rate target. Unset follows the refresh rate of the screen the game is on. `0` uses the engine's own target, 60. `1` to `1000` sets a fixed target. |
| `present_mode` | `mailbox` | `mailbox` (low latency), `fifo` (vsync, least power), `immediate` (tears), or `automatic`. |
| `graphics` | `automatic` | `automatic`, `vulkan` or `gles`. |
| `graphics_optimization_mode` | `balanced` | `balanced`, `roblox-app`, `mobile-tier`, `more-cores` or `fewer-cores`. None of these is measured to help. |
| `gamemode` | `true` | Ask Feral GameMode for the performance governor while you play. |
| `throttle` | `visible` | `visible`, `unfocused` or `off`. When the engine is allowed to slow down in the background. |
| `pointer_acceleration` | `always` | `always` or `unlockedcursor`. Whether desktop pointer acceleration also affects the camera; `unlockedcursor` gives raw camera movement. A config that already names `unlockedcursor` keeps it. |
| `gamepad` | `true` | Controllers. |
| `record_session` / `record_audio` | `false` | Record each session to a video file with `ffmpeg`, and its sound. Either one also makes F9 start and stop recording. See [recording.md](recording.md). |
| `audio_output` | empty | An output name from `stacked audio-outputs`. Empty follows the system. |
| `audio_input` | empty | A microphone name from `stacked audio-inputs`. Empty follows the system. Read at launch. |
| `close_on_leave` | `false` | Close Roblox when you leave an experience. |
| `mangohud` / `vkbasalt` | `false` | Overlays, if they're installed. See [shaders.md](shaders.md) for vkBasalt. |
| `carry_launch_ticket` | `false` | Hand a website Play button's one-use login ticket to the engine as well. |
| `unpacked_plugins` | `[]` | Plugin folders loaded in place, for developing a plugin. |
| `roblox.apk`, `roblox.lib_dir` | unset | Run a specific APK or extracted engine instead of the one Stacked finds. |

### About `fps_cap`

The engine thinks it is running on a phone and targets 60 fps whatever screen
it is on. So by default, Stacked reads your screen's refresh rate before the
game starts and sets that as the target instead. A 144 Hz monitor gets a
target of 144, and a 59.94 Hz one gets 60.

With several screens, the game's window doesn't exist yet when the target is
chosen, so the fastest screen's rate is used. It's also chosen once, at
launch: moving the window to a slower screen doesn't lower it. X11 isn't
covered either; there the engine keeps its own 60.

Setting `fps_cap` to a number replaces the automatic target with that number,
and `0` gives the engine's own target back. The target becomes
`DFIntTaskSchedulerTargetFps`, layered above plugins and below your own
`flags.json`, so a value in that file still wins.

That flag has been measured to **lower** the frame rate. Whether it can
**raise** the rate above 60 has not been measured here. It can't take the rate
past your screen's refresh rate under `fifo`.

### About `fullscreen_confine`

While the window is fullscreen and the game isn't locking the pointer, for
example in menus, Stacked asks the compositor to keep the cursor inside the
window. Alt-tab and your desktop's usual shortcuts still release it, because
the compositor controls that and not the game.

It is dropped when one of Stacked's own dialogs or the text editor is in
front, so the cursor can still reach them.

On Hyprland it goes on the window's main surface, because Hyprland keeps
pointer focus there. That path hasn't been run on Hyprland itself.

It has been checked against sway, which accepted the request and confined the
pointer. It has not been tried on a real multi-monitor desktop, or on X11. If
it misbehaves, run `stacked config set fullscreen_confine false`.

## Updates

Roblox stops letting old clients join, usually within a week or two of a new
build. So `stacked play` asks whether a newer build is available and, if there
is one, installs it before the game starts. The first launch on a new machine
downloads Roblox the same way.

The check takes one small request. It gives up after five seconds, and after a
check that found nothing new it doesn't ask again for ten minutes. If it can't
get an answer, or the download fails, the build you already have starts.

It doesn't run when:

- you chose the APK yourself (`roblox.apk` or `CORDIAL_APK`), since Stacked
  won't replace that
- the profile is pinned to a version (`stacked pin`)
- NetworkManager says the connection is metered. Stacked tells you a newer
  build exists, and `stacked update` gets it when you choose. The first
  download waits for `stacked install` in the same way
- `auto_update` is `false`, or you pass `--no-update`

`stacked status` says which of these applies.

## FastFlags

Each profile has its own FastFlags file. The commands below edit it, and each
takes `--profile NAME`. Changes apply the next time Roblox starts.

```bash
stacked flags                                   # list them
stacked flags set DFIntTaskSchedulerTargetFps 144
stacked flags set FFlagDebugDisplayFPS true     # written as True
stacked flags unset FFlagDebugDisplayFPS
stacked flags import ClientAppSettings.json     # merge a Bloxstrap or Fishstrap list; --replace to start over
stacked flags import --from sober               # copy the fflags from Sober's config.json
stacked flags edit                              # open it in $EDITOR
stacked flags path                              # where the file is
```

`set` checks the value against the type in the flag's name. `FFlag…` takes
`true` or `false`, `FInt…` takes a whole number, and `FString…` and `FLog…`
take any text (a log channel can be `7` or `Info`). A `D` or `S` in front doesn't change the type. A name without
one of those prefixes is saved with a warning.

`edit` saves nothing if any value is invalid, and says which one. `import`
skips an invalid entry, names it, and imports the rest.
`edit` works on a copy, so a half-finished edit never reaches the game. More on
what flags do, and which ones Stacked sets itself, is in
[fastflags.md](fastflags.md).

## Themes

The game window's title bar follows `theme`.

- **`stacked`** (the default) uses the icon's palette, shared with Headcount:
  a near-black bar with a red accent, always in dark mode.
- **`system`** uses your desktop's colours and light or dark setting,
  unchanged.

The title bar is hidden in fullscreen either way. `title_bar compact` makes
it shorter, and `title_bar hidden` removes it; [title-bar.md](title-bar.md)
says what Hidden leaves you without.

## Plugins

Plugins run as separate processes with named capabilities. They are
default-deny, and grants are per profile. See [plugins.md](plugins.md).

```bash
stacked plugins                       # what is installed, on or off, and what is granted
stacked plugins deno                  # plugins with code run on Deno; this installs it if it is missing
stacked plugins install thing.tar.zst # a plugin with code starts switched off
stacked plugins grant thing presence.set
stacked plugins enable thing
stacked plugins disable thing
stacked plugins revoke thing presence.set
stacked plugins prefs fps-flex mode mailbox
stacked plugins remove thing
```

`grant` accepts only the capabilities the plugin's manifest asks for;
`stacked plugins` lists them, and `enable` names any the profile has not
granted yet.

`stacked plugins prefs ID` lists a plugin's preferences with the values each
accepts. `stacked plugins prefs ID KEY VALUE` changes one, and `--reset` puts
them all back to their defaults. Like grants, preferences are per profile.

A plugin with code starts switched off in every profile, including profiles
you create later, and has to be enabled in each one where you want it.
`enable`, `disable`, `grant` and `revoke` take `--profile NAME`, and refuse a
profile that doesn't exist. A client that
is already running picks up the change within a second or two.

## Environment variables

These are read by the client. The settings above set most of them for you;
the rest are for testing and troubleshooting.

| Variable | Effect |
|---|---|
| `CORDIAL_NO_FULLSCREEN_CONFINE=1` | Don't confine the cursor in fullscreen. |
| `CORDIAL_NO_POINTER_LOCK=1` | Never capture the cursor, even for first-person or a camera drag. |
| `CORDIAL_DRAG_LOCK=0` | On Hyprland, don't hold the cursor still during a right-button camera drag ([ADR-060](adr/ADR-060-hyprland-takes-the-camera-button-when-the-lock-activates.md)). |
| `CORDIAL_NO_GAME_SEED=1` | Don't hand the engine pointer hovers while a game starts. They are there because movement keys were dead after a Play-button join without them ([movement-keys.md](analysis/movement-keys.md)). |
| `CORDIAL_FPS_CAP=N` | The same as `fps_cap`. `0` is the engine's own target; unset follows the screen. |
| `CORDIAL_UNFOCUSED_FPS=N` / `CORDIAL_MINIMIZED_FPS=N` | Cap Vulkan presents to `N` frames/s (`1`–`1000`) while unfocused or minimised. Unset or `0` leaves them uncapped. |
| `CORDIAL_NO_TRIM=1` | Don't trim the client's memory. 30 s after each join its memory is marked cold (the first to go if RAM runs short, no stutter); when the window is minimised or hidden it is paged out to swap, which costs a short frame dip on return. Without swap or zram paging out does nothing. |
| `CORDIAL_THEME=stacked\|system` | The same as `theme`. |
| `CORDIAL_SPLASH=off` | Don't show the loading window while the client starts. Wayland only; X11 never shows it. |
| `CORDIAL_PRESENT_MODE=…` | The same as `present_mode`, plus `uncapped` and `fifo-relaxed`. |
| `CORDIAL_GAMEMODE=0` | Don't ask for GameMode. |
| `CORDIAL_POLL_COALESCE_US=N` | How long the engine's main loop sleeps when it has nothing to do, in microseconds. The default is 250. `0` turns it off, which costs a whole CPU core. |
| `CORDIAL_TEARDOWN_TIMEOUT_S=N` | How long the engine gets to shut down before the client exits without it. The default is 10. |
| `CORDIAL_POST_GATE=0` | Don't hold the engine's settings call until its first render step ([ADR-065](adr/ADR-065-the-late-post-waits-for-the-first-render-step.md)). For testing whether a startup freeze is that race. |
| `CORDIAL_NO_FREEZE_RESTART=1` | Read by `stacked play`: don't stop and restart a client whose log shows it stuck starting. |
| `CORDIAL_APK=PATH` | Run this APK for this launch only. |
| `CORDIAL_TRACE_KEYS=1` | Log one line for every key passed to the game or held back from it. **It logs every key, including ones typed into a password box**, so read it before pasting it anywhere. |
| `CORDIAL_RESIZE_MAX_LAG_MS=N` | The longest the game waits to be told the window's new size during a resize, in milliseconds. The default is 100. |
| `CORDIAL_X11_NO_DETECTABLE_AUTOREPEAT=1` | X11 only: don't ask the X server to report a held key as one press; pair the repeats up in Stacked instead. For testing that fallback. |
| `XDG_DATA_HOME=DIR` | Move every profile and all client data somewhere else. |

Profiles and data are still stored under `~/.local/share/cordial`, and
downloads under `~/.cache/cordial`. Those paths are Cordial's, and they were
kept so that an existing sign-in carries over.
