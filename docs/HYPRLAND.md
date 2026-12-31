# nosbar on Hyprland

The same binary as on GNOME (`docs/GNOME.md`). There, an extension does what only the compositor can; here most of it is Hyprland's own or done in the process itself, and this file says how the two meet.

## Install and undo

```sh
hyprland/instalar.sh --ver    # what it would do, touching nothing
hyprland/instalar.sh          # builds and installs; --sin-compilar takes the binary that is there
hyprland/desinstalar.sh       # everything as it was
```

`./instalar` is the same with a window ([`INSTALADOR.md`](INSTALADOR.md)): it can put this session from GNOME, and the other way round. It needs Hyprland 0.57 or newer: nosbar writes the config in Lua, and nothing older was tried. The settings are one file for both desktops.

| What | Where |
| --- | --- |
| The binary, one for GNOME and Hyprland, and the script that runs it | `~/.local/lib/nosbar/nosbar`, `~/.local/bin/nosbar` |
| What the login entry gives to Hyprland (`hyprland/entrada.lua`) | `~/.config/hypr/hyprland-nosbar.lua`, the only file touched there; one that was not ours is kept beside it with its date |
| The session, written by nosbar from the settings | `~/.config/nosbar/hyprland` |
| Yours, read last and never written by us, nor created | `~/.config/nosbar/hyprland/user.lua` |
| Which portal answers the apps: Hyprland's, GTK's, and GNOME's only for the light, dark and accent of open apps | `~/.config/xdg-desktop-portal/hyprland-portals.conf` |
| What opens each kind of file: GNOME's list, which only counts there. What the user chose goes first | `~/.local/share/applications/hyprland-mimeapps.list` |
| What brings the session back after a crash | `~/.local/lib/nosbar/hyprland-rescate` and its unit in `~/.local/share/systemd/user` |
| The editors in the launcher, their icons, the avatar, kitty's include | as on GNOME |
| What was there before | `~/.local/state/nosbar/instalacion-hyprland` |

- **The login entry** is `/usr/share/wayland-sessions/hyprland-nosbar.desktop`, the only thing that asks for root and only the first time: the installer prints the command, the window has a button. If there is one that already gives Hyprland that file, it is used as it is.
- **Both desktops installed.** What they share stays until the last one goes, and what was there before the first comes back then. `gnome/instalacion-comun.sh` has the steps of both.
- **To update**, the same again. Inside the session the bar opens again by itself; its supervisor is the new one at the next login.

## The session

`entrada.lua` reads `~/.config/nosbar/hyprland/hyprland.lua` (without it, it asks nosbar to write it: `nosbar session config`), and runs what goes at the start once for each Hyprland. That is, at the end of `hyprland/session.lua`: `nosbar session`, holding the power button for the menu; the environment to D-Bus and systemd; the portals again (one that started before knows nothing of this session and cannot share the screen); the polkit agent; and, once the tray is up, the apps of `~/.config/autostart` that don't say they are only for another desktop (`nosbar session autostart`). The keyring is the login screen's, as on GNOME.

### Its files

All in `~/.config/nosbar/hyprland`, read in this order:

| File | Whose | What |
| --- | --- | --- |
| `hyprland.lua` | nosbar | the one Hyprland gets; it only loads the others |
| `nosbar.lua` | nosbar | everything: `hyprland/session.lua`, which never changes, and what comes from the settings (monitors, keyboard, look, shortcuts) |
| `nosbar-good.lua` | nosbar | the last `nosbar.lua` that ran without errors, for when that one is broken. If it is too, `hyprland.lua` itself has a few keys to get out |
| `user.lua` | yours | read last, and it wins also over what the bar says while it runs. Nobody writes it, nor creates it |
| `nosbar.json` | nosbar | what `settings.toml` doesn't have: shortcuts that were changed or added, monitors as they were left, border colors, and how GNOME had the keyboard and the pointer the first time |

A setting reaches Hyprland at once with `hyprctl eval`, and its file a moment later: what `eval` says is lost whenever Hyprland reads its files again. Every write is checked first with `Hyprland --verify-config` and one that does not pass is not put in place. The code is `services/hypr/config.rs` and its folder; the shortcuts are a table of its own (`services/hypr/atajos/table.rs`), because `hyprctl binds` does not say what a Lua bind runs.

`hyprland.lua` notes what `user.lua` sets (options, animations, curves, gestures, the rules of layers with a name, and each device's), and what the bar says with `eval` leaves that out (`nosbar_ours`, `hyprland::apply`): in Ajustes it moves nothing. The game mode does turn the animations off while it is on. Monitors, workspace rules and shortcuts are not noted: what was said last counts. `scripts/dev/hypr/user-lua` checks it in a session. Where each one is set:

- **Animations and their curves:** `services/hypr/aspecto.rs`, `motion`. Everything goes with `nosbar`; the change of workspace, with `nosbar-workspaces`: GNOME's 250 ms and its ease-out cubic. In `nosbar.lua`, and with `eval` when the bar starts or a setting or a color changes.
- **The three-finger gesture:** `services/input_hypr.rs`, only with `eval`, at the start and after each reload. The same one in `user.lua` takes its place, and there `action = "unset"` is to have none.
- **Its distance** (`gestures.workspace_swipe_distance`, 300 divided by the sensitivity) and the empty workspaces (`workspace_swipe_use_r`): the same file and moments, the distance only if the sensitivity was changed.

### Where the windows open

Ajustes → Ventanas → Apps, or `nosbar rule`: the workspace an app opens on, whether that takes the user along, and whether it floats and how big. It is one line, `windows.rules` in `settings.toml`; its format is at the top of `services/rules.rs`.

- They are window rules in `nosbar.lua` (`services/hypr/reglas.rs`), for every name the windows of the app may have. Never `eval`: for Hyprland the last rule counts, and `user.lua` is read after. A change is there half a second later, for the next window.
- After them goes `nosbar.dialogs()` (`session.lua`): dialogs, file choosers, whoever asks for a password and the browsers' little video float, whatever is said of their app, and on the workspace where the user is. There is nothing to turn on.
- If the app has one window open when its rule changes, it goes to its workspace, or floats, at once, without taking the user along. With several they stay where they are. A rule that is taken away moves nothing.

In `user.lua` there are also `nosbar.bar("words")` (a function that runs a command of the bar), `nosbar.bind(keys, run, name)`, `nosbar.minimize()` and `nosbar.restore()`:

```lua
nosbar.bind("SUPER + B", nosbar.bar("notch notes"), "Notes")
hl.on("hyprland.start", function() hl.exec_cmd("some-daemon") end)
```

### When something breaks

**After a crash** `start-hyprland` opens Hyprland in safe mode, which reads `recoverycfg.lua` of the new instance and not the file of `-c`. Hyprland starts `hyprland-session.target` each time it opens, so `nosbar-rescate.service` runs then: if it is our session in safe mode it writes our file in that one, asks for a reload, opens the lock again if it was locked and takes away the notice, which says the config is not loaded. The third crash in two minutes stays in safe mode. In a Hyprland that is not ours, or did not crash, it does nothing.

**What else starts.** That target brings `graphical-session.target`, so the user's own units that are in it start too, also the ones they made for GNOME.

## Who does what the extension does

`shell/src/services/gnome.rs` is one door with two ends. On GNOME the calls go down a pipe to the extension; on Hyprland they reach `shell/src/services/hypr`, in the same process, with the same method and topic names and the same JSON. Views and services don't know which one it is.

| To ask | Is true |
| --- | --- |
| `session::full()` | nosbar is the whole desktop: GNOME or Hyprland. The notch, the dock's edge, always up to date Wi-Fi… |
| `gnome::serves(method)` | somebody answers that method now. Ask before `call` or `send`; without anybody, the caller keeps the way it had (`wl-copy`, `xdg-open`, `grim`…) |
| `gnome::offers(method)` | what a page or a button shows: on GNOME always, on Hyprland once it is served |
| `gnome::bridged()` | there is another end that publishes topics |
| `session::is_gnome()`, `gnome::connected()` | only for what is really Mutter's, gsd's or the extension's |

A part of Hyprland's end is a file in `services/hypr` with an `init` that registers its methods (`serve`) and publishes its topics (`publish`); the header of `services/hypr/mod.rs` says what a handler can count on, and `METHODS`, `TOPICS` and `NOT_HERE` which file has each name or why there is none. Registering a method is what turns on its rows in Ajustes and its buttons.

`nosbar gnome METHOD [JSON]` calls one from a terminal, and `nosbar gnome metodos` lists the ones there are.

A shortcut is `hl.bind(KEYS, hl.dsp.event("nosbar notch dash"))`: the words of the terminal through Hyprland's event socket, without starting a process.

`services/hypr/cliente.rs` takes pictures of monitors, windows and workspaces, on screen or not. Looking raises Hyprland's `screencast` event like a call that shares the screen: `cliente::ours()` tells them apart.

## Start, and stay up

The session's config runs `nosbar session`. It is a small process that starts the bar and

- starts it again when it dies: after 0.1, 0.5, 1, 2, 5 and 10 s. A run of a minute counts as new. After the last one it stops trying and Hyprland says so on the screen; the next `nosbar …` command tries again;
- kills it and starts it again when its UI takes more than 4.5 s with something it was asked. Nothing is watched, and nothing runs, while nobody asks;
- ends with the compositor.

`nosbar session restart` starts the binary that is installed now (an update). `nosbar session stop` ends both. Logs go to its standard error.

## How each part is made

| Part | Here |
| --- | --- |
| Windows of the bar | layer-shell. A popup is a clear pixel stretched over the whole monitor that catches the clicks outside, with the content in subsurfaces over it; the bars and the dock are holes in it, so one click goes from pill to pill. A one-pixel layer (`nosbar-room`) keeps the room of a bar. Names: `ui/wayland/wl.rs`, `namespace` |
| Keyboard of a popup | all of it or none. Opened by a shortcut it takes it; opened with the mouse, once it has a text field, as on GNOME. Until then Escape is a shortcut of ours that Hyprland has only meanwhile |
| Workspaces, `Super+Tab` | `services/hyprland.rs`, `services/hypr/{espacios,vistas}.rs`, `views/notch/switcher.rs`. The pictures come from Hyprland's capture protocol, a few a second and only while they are seen |
| Dock | `views/dock`, `services/hypr/dock.rs`. Drawn by nosbar; the push against the edge is felt by a strip of one pixel (`dock/orilla.rs`) |
| Captures | the same code as on GNOME (`services/screenshot/freeze.rs`) with another `Desk`: `services/hypr/captura.rs`. With `ecosystem.enforce_permissions`, the config already lets nosbar's binary take pictures |
| Wallpaper | `services/wallpaper_wl.rs`. The transitions are the extension's shaders, in a process that only lives while one is on (`services/hypr/fondo.rs`); a picture is read when the pointer rests on it, so the click finds it ready |
| Notices, OSD | the notification server is nosbar's. They come out on the monitor in use |
| Who uses the microphone, the camera or the screen | `services/hypr/privacidad.rs`: PipeWire's graph (`pw-dump`), who has `/dev/video*` open, and Hyprland's own word for who takes the screen without the portal. A single picture of the screen is not told |
| Lock, idle, night light, log out | `lock/`, `services/hypr/sesion.rs`, `services/leave/goodbye.rs`. Hyprland asks the apps nothing when it ends, so their windows are closed first and who stays is named, with a button to leave all the same |
| Clipboard | `services/hypr/portapapeles.rs`; see below |
| Recorder | see below |

### Several monitors

`services/places.rs` says which monitor has what, and everybody asks it.

- **The main one** is the one chosen in Ajustes → Pantalla (`display.main`, or `nosbar outputs primary NAME`) while it is there, else the laptop's panel, else the first by name. It has workspaces 1 to 5, and the next one 6 to 10 (`workspaces.split`).
- **The bar and the dock** are on every monitor, or only on the main one: `bar.outputs` (`all`, `main`) and `dock.outputs` (`true`, `false`). With one monitor there is nothing to choose and Ajustes says nothing of it.
- Each bar shows the workspaces of its monitor. The accent is whole on the current one of the monitor in use, and soft on the others.
- **What opens** does so in one place: the monitor of the bar that was clicked, or the one with the pointer for a shortcut. Notices and the OSD come out on the one in use. On a monitor without a bar a menu floats by its edge and the notch comes out of the edge.
- Every window is drawn at the scale of its monitor (`ui/wayland.rs`, `place_on`).
- **One that goes away** takes its bar, its dock and the menu that was open on it. Only Ajustes and the first setup go on in the main one: they may be what turned it off.
- An edge of the dock with another monitor past it is no end for the pointer, so there is nothing to push: there the strip is 3 px and staying on it a quarter of a second is enough.
- **The file and the monitors.** `nosbar.lua` says how the monitors are, and Hyprland reads it as soon as it changes. With one from before a change, the change would be undone. So nothing is written while a monitor moves (1.5 s without a change, and no countdown), what is about to go in is compared with `monitors all` right before, and nosbar does not move a monitor while Hyprland reads it (`hypr/config.rs`, `write_in_turn`).

### The clipboard and passwords

On Wayland a copy dies with its app; nosbar goes on offering it, as GNOME does. Nothing is read with the screen locked. These copies are never kept nor put in the history:

- the ones marked as a password (`x-kde-passwordManagerHint`, which KeePassXC and others put on theirs);
- the ones made in a password manager's window or in a browser's private window;
- the ones that say they come from a page of an extension (`chromium/x-source-url`);
- from any browser, a bare text of one word that looks like a made-up password (8 to 128 characters with three of: small letters, capitals, digits, signs) or like a code (6 to 8 digits). Bare: without the HTML that comes with what is selected in a page.

The last one is a guess, there because an extension's little window does not show in Hyprland's lists. **It does not cover** a password that is a plain word, a phrase or only digits of another length, nor a user name; and it leaves out of the history some things that are not secret (a token copied with a button). What is left out can still be pasted.

### The recorder

A recording for the editor is the same folder as on GNOME. What changes is where things come from:

- **The picture** (`recorder/take/share.rs`): a stream of Hyprland's portal backend, from a copy of it that belongs to the recording: a private bus, a settings folder of its own in the runtime folder, and a script in the place of the chooser that says what was already chosen. The desktop's portal and its chooser are not touched. A window is found by its address and comes from its own buffer, whatever covers it. That backend follows one change of a window's size and then gives pictures in memory, which gpu-screen-recorder refuses: when the window has been still for 120 ms a new stream takes the place of the old one. While it is being resized the video holds still.
- **The pointer** (`services/hypr/grabadora.rs`): place and point from the capture protocol's cursor session. Its picture comes empty for the pointers of the theme, so which one it is, is seen in what it changes on the screen. An output that can't show it apart has it painted in the video: the clip says so (`baked`) and the editor draws no other, but keeps the zooms and the clicks.
- **Clicks, keys and the shortcuts of a recording** (`grabadora.lua`): a few lines inside Hyprland, put in when it starts and gone when it ends (or 5 s after nosbar stops answering), that write to a pipe of nosbar. Never the event socket, which any program of the user can read. The keys: only while a recording takes them, not in its pauses, not with the session locked, not in a layer that takes the whole keyboard, nor in the programs that ask for passwords or keep them. With `shortcuts`, only what has Ctrl, Alt or Super and the keys that write nothing (Enter, Escape, the arrows, F1…) leave Hyprland. With `all`, a password typed in a web page is written like the rest: Hyprland does not say which field is one.
- **Nothing can be left out of the video of a monitor or an area.** The controls and the camera go to another monitor if there is one. Without it, they go beside the area; if they would be in it, only a dot stays and the camera hides. With a window, both are where they always are.
- A quick video (without the editor) goes straight to gpu-screen-recorder, which reads the screen itself and needs `cap_sys_admin` (its package gives it).

## What is not as on GNOME

| | Why |
| --- | --- |
| No capsule with the buttons over the windows | only the compositor can paint over another app's window, and it would take a plugin, which breaks with each release. The active one has a border in the accent |
| Tiling is Hyprland's | Ajustes → Ventanas chooses its layout instead of turning it on |
| A minimized window waits in `special:nosbar-min` | Hyprland has no such thing. The dock brings it back, or `Super+Shift+H` |
| A window chosen with the keyboard does not take the pointer there | `cursor.no_warps`, as GNOME |
| X11 apps (the ones in Java, for example) look soft on a monitor at 4/3 | Hyprland draws them at 1 and stretches them. `hl.config({ xwayland = { force_zero_scaling = true } })` in `user.lua` leaves them sharp and small, for the app to make itself bigger |
| The three-finger swipe stops at empty workspaces that `user.lua` made `persistent` | Hyprland only skips the others |
| Workspaces with a name have no place in the bar | nosbar's are numbers. They work, and it is only `user.lua` that can make them |
| A monitor turned off in Ajustes is on again at the next login | the other one may not be there then. If the last one that is on goes away, the ones that were off come back |
| The colors, the shape and the gaps change at once; Hyprland redraws the monitor while a panel moves | each commit of a layer damages all of its box |

## Try it without leaving your session

`scripts/dev/hypr/sesion` opens a private Hyprland with nothing on the screen, nested in a hidden kwin, with its own buses, home and fake system services (its header has all the verbs):

```sh
cd shell && ../scripts/dev/cargo-prueba build --profile prueba && cd ..
scripts/dev/hypr/sesion prueba arranca --monitores 2      # 2560x1600 at 4/3, and a 1920x1080
MONS="2560x1600 0x0 1.25;1920x1080 0x-1080 1" scripts/dev/hypr/sesion prueba arranca     # or each as you say
scripts/dev/hypr/sesion prueba cmd scripts/dev/hypr/vueltas 10                            # they come and go
scripts/dev/hypr/sesion prueba ev 'key SUPER+D; sleep 500; type kitty; key RETURN'
scripts/dev/hypr/sesion prueba cmd nosbar notch dash      # any program, inside
scripts/dev/hypr/sesion prueba foto /tmp/hypr.png
scripts/dev/hypr/sesion prueba para                       # has to say «quedan 0»
```

It uses the config that nosbar writes, only the integrated GPU, a drawn webcam and none of the machine's sound or microphone. What it can't show: a real monitor (240 Hz, HDR, NVIDIA), gamma, unlocking, suspend, and what logind and the user's systemd do at a login.
