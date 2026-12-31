# Service port contracts

All original topics keep their field names, types, units, ordering and limits.
`number` below means a JSON number; nullable fields are explicitly marked `?`.

| Topic | JSON shape |
| --- | --- |
| `wm` | `{workspaces:[{id:number,windows:number,apps:[{class:string,instance:string,title:string,window:number}],top:number?}],active:number,active_empty:bool,fullscreen:bool,bar_fullscreen:bool,sharing:bool,mode:string}` (`fullscreen`: the focused workspace, for do-not-disturb; `bar_fullscreen`: the workspace shown on i3's primary output, for the bar's autohide; workspaces 1–10; `apps` in tree order, `top` = index of the window focused last there, from i3's `focus` lists). GNOME (`gnome_wm.rs`): `class` is the desktop id of the app and `instance` its WM_CLASS; also `urgent:bool` in each workspace, `fullscreen_on:[output]`, `overview:bool` and `monitors:{[output]:{active:number,from:number,to:number}}` (the workspace each monitor shows and the ones that are its own, with `workspaces.split`; empty when all are of the primary one). `active` is the one where the user is |
| `wsicons` | `{names:{id:string},icons:{key:string}}`: app names and PNGs of the workspace icons (`services/wsicons.rs`; `id` = WM_CLASS class, `key` = `id\|px\|color` or `id\|px\|grey-rrggbb`, empty path = no icon) |
| `volume` | `{level:number,icon:string,muted:bool,type_icon:string,output:{id:string,name:string,kind:string,bluetooth:bool}?,mute:{state:"on"\|"off",icon:string,level:number?}}` (`output` is the default one, with the `kind` of `audio_devices`; `mute` is the microphone; `level` null = no microphone) |
| `sys` | `{cpu:number,ram:number,ram_used:string,ram_total:string,disk:number,disk_used:string,disk_total:string,uptime:string,clock:{hour:string,minutes:string,date:string,panel:string},network:{type:"none"\|"wifi"\|"wired",iface:string,icon:string,style:string,label:string,ssid:string,rx:string,tx:string}}` |
| `notifications` | `{dnd:{enabled:bool,state:"on"\|"off",active:bool,reason:string?,icon:string},count:number,icon:string,notifications:[Notification],popups:[Notification]}` (`enabled`/`state`: the switch; `active`: quiet right now, also by schedule, fullscreen or sharing) |
| `media` | `{preferred:Player,players:[Player]}`; preferred is an empty/default Player when none exist. Players stopped and without a title are left out. Player also has `canSeek`, `volumeWritable`, `identity`, `appIcon`, `track` (`mpris:trackid`) and `canLike`/`liked` (only spotifast, null = not known). `app` `{id,name,icon}`: the preferred player's application, only when nothing runs |
| `media_positions` | `{[playerName]:{position:number,positionStr:string,length:number,lengthStr:string}}` (seconds, rounded), and one entry per bus name `{exact,at,playing,rate,length}` for `media::position_at` (`at` on `media::clock`) |
| `media_art` | `{key:string,seq:number}`: the dashboard's cover worker finished that cover (`views/notch/widgets/art.rs`) |
| `apps` | `[{name:string,desktop:string,description:string?,icon:string}]` |
| `wallpapers` | `{dir:string,count:number,rows:[[{index:number,name:string,path:string,thumb:string,color:string,rgb:"#rrggbb",active:bool,broken:bool}]]}` (three columns; `thumb` is empty and `color`/`rgb` are null until its thumbnail is made, `color` is one of `settings::ACCENTS`) |
| `clipboard` | `{count:number,filter:"all"\|"text"\|"images"\|"pinned",items:[{id:number,kind:"TXT"\|"URL"\|"HEX"\|"IMG",icon:string,preview:string,meta:string,pinned:bool,mono:bool,image:string\|null,text:string\|null}]}`; also, for the notch: `query`, and per item `type:"text"\|"code"\|"link"\|"color"\|"files"\|"image"`, `mime`, `bytes`, `at` (unix time, 0 = unknown), `sum`, `title`, `name?` (given by the user), `lines` and, by type, `w`, `h`, `thumb`, `domain`, `color:[r,g,b,a]`, `files:number`. On GNOME `text` is always null |
| `clipboard_view` | `{id:number,gen:number}`: `clipboard::detail::shown()` has a new preview |
| `display` | `{output:string,ready:bool,current:string,modes:[{index:number,name:string,res:string,current:bool,w:string,h:string}],auto:{available:bool,enabled:bool}}` (w/h are CSS pixel strings; `ready`: the list is the output the menu opened on, and that output is still there; rows send `display set OUTPUT NAME`) |
| `keyboard` | `{layout:string,short:string,layouts:[{index:number,code:string,name:string,active:bool}],caps:bool,num:bool}` |
| `weather` | `null`, `{error:"not_found",query:string}` or `{city:string,query:string,region:string,lat:number,lon:number,temp:number,feels_like:number,code:number,is_day:bool,description:string,icon:string,updated:number,offset?:number,hours?:[{at,temp,code,is_day,rain}],days?:[{at,code,max,min,rain,sunrise,sunset}]}` (see below; `query` is the city of Ajustes → Otros, empty = the one of the time zone) |
| `machine` | `{cameras:number,radios:{wifi:bool,bluetooth:bool},programs:{[name]:bool}}`: what the machine has that no other topic tells (`services/machine.rs`, which every view asks before it offers something: `has`, `lacks`). `radios`: the kernel has one, whoever drives it; `programs`: the optional ones |
| `updates` | `null` without a known package manager, or `{count:number,checking:bool,failed:[{from:"repo"\|"aur",why:string}],list:[{name:string,old:string,new:string,from:"repo"\|"aur",core:"shell"\|"kernel"\|"graphics"\|"base"\|null,at:number,end:number,rebuild:bool}]}` (what the system stands on first; `at..end`: the bytes of `new` that change; `services/updates.rs`) |
| `backdrop` | `{seq:number}`: how light the wallpaper is was read (`backdrop.rs`); only while `notch.outline` is on `auto` |
| `wallpaper_accent` | `{accent:string,color:"#rrggbb",path:string,seq:number}`: accent (`settings::ACCENTS`) nearest to the current wallpaper's dominant color; only while Ajustes → Wallpaper → Acento is on |
| `access` | `{text:number,contrast:bool,still:bool}`: what the system is asked for in its accessibility (`services/access.rs`), each time it changes: the size of its text in percent (100 to 150), more contrast, less motion. From GSettings, which is only read; without its schemas, from the portal if it is running. The bar does the same while `accessibility.text`, `accessibility.contrast` and `animations.reduced` are `auto` |
| `metrics` | the machine for the notch's metrics page, see `services/metrics.rs`; only while that page is open, `null` before |
| `kanban` | `{seq:number,board:{todo:[Card],doing:[Card],done:[Card]},damaged:string\|null}`, Card = `{text:string,color?:string}`; sent each time the board opens (`services/kanban.rs`; `damaged`: copy of a file that could not be read) |

Weather (`services/weather.rs`, `views/weather.rs`): Open-Meteo `/v1/forecast`,
now, the next hours and the week in one request, for one city: the one of the time zone
(its place is in tzdata's table; none in UTC) unless Ajustes → Otros names another, which its geocoding API
finds. `temp`/`feels_like` are rounded °C, `code`
is the WMO code, `description` its Spanish text and `icon` a day/night
nf-md-weather glyph; `updated` is the fetch time (Unix seconds). The request
runs `curl -fsS` (connect 8 s, total 20 s) on the service thread: no HTTP/TLS
crate is linked and curl is already installed by install.sh. Schedule: startup,
every 15 min (wall clock re-checked every 5 min, so a resume from suspend
catches up), and `weather refresh` over IPC (the card's icon button; queued
clicks collapse). Failures back off 30 s → 15 min and, while failing, a new
default route (`/proc/net/route`, `/proc/net/ipv6_route`, read every 10 s)
retries immediately. The last good topic is cached in `bar-daemon/weather.json`
and published at startup if younger than 6 h; once the shown value is 6 h old
and a fetch fails, `null` is published. `null` hides the card (no error text).
`scripts/dev/cargo-prueba test weather` covers parsing of a sample response, WMO mapping and the
backoff; `cargo run --release --example weather` writes the calendar with the
card (clear night, rain, storm, no data) at 1x and 1.6x to `target/shots/weather/`.

Notifications posted by nosbar itself (`notifications::post_local`, used by
`screenshot`) carry `local:true`; only those may have `xdg-open:<path>` action
keys, which `notify action` runs with xdg-open instead of emitting
`ActionInvoked`. D-Bus clients cannot set `local`. `xdg-open:nosbar:<words>` runs
our own binary with those words instead.

`sys` additionally contains `battery: null` when no system battery is present,
or `battery: {name:string,percent:number,status:string,on_ac:bool,seconds_remaining:number?,watts:number?,health:number?}`
(`watts` in or out now; `health`: full capacity over the design's, percent).
Status preserves sysfs (`Charging`, `Discharging`, `Full`, `Not charging`, or
`Unknown`). `Not charging` at a charge limit is normal, with no time estimate.
Percent is clamped to 0–100. Time is seconds until empty while discharging or
until `energy_full` / `charge_full` while charging (not the configured charge
limit); missing measurements or zero rate produce null. Energy/power is preferred,
with charge/current as fallback, using matching sysfs units.

At startup the sys thread probes `/sys/class/power_supply` for a system battery
(`type=Battery`, `scope!=Device`). Without one, battery stays null and no uevent
socket is opened; attaching the first system battery then requires restarting
the shell. A battery with `present=0` or unreadable capacity still enables monitoring.
When enabled, the existing sys thread reads power supplies with each sample.
It also polls a nonblocking libc `NETLINK_KOBJECT_UEVENT` socket (multicast group 1)
and immediately resamples on `SUBSYSTEM=power_supply`, including AC changes.
No extra thread or dependency is used. If the socket cannot be opened/bound,
only the samples below remain. Only `type=Battery`, `scope!=Device`,
present entries with readable capacity qualify; the first in name order is used
when multiple system batteries exist. `on_ac` is true if any `type=Mains` supply
is online (e.g. ACAD); ucsi/USB sources are ignored. Hot removal publishes null.

Reproduce injected 80% Not charging, 15% Discharging and 50% Charging renders:
`cargo run --release --example battery_shots`. PNGs for both bar orientations
and their date menus go to `target/battery-shots/`, alongside injected JSON.
Sources: Aylur's `.config/eww/scripts/myshell/battery.js`,
`yuck/widgets/{bar_widgets,sysprogress}.yuck`, and `scss/windows/datemenu.scss`.
Aylur's battery.js glyphs, hover-revealed percent and bar success colors are
retained; the low threshold is <20% while discharging. The date ring follows
CPU/RAM/disk, with the original 7px counterclockwise arc, 1.3em icon, 3.4em
minimum box and accent/red colors. Without a battery no element is inserted.

Notification = `{id:number,app_name:string,app_icon:string,summary:string,body:string,actions:[{id:string,label:string,index:number}],time:{hour:string,minute:string},timestamp:number,image:string?,urgency:"low"|"normal"|"critical"}`.
Only when they apply: `transient`, `resident`, `default_action` (true),
`app_id` (desktop file), `symbol` (one-color icon name), `gnome` (the
extension's id while GNOME still has it). `popups` go in the order they show;
the notch has room for three and the rest wait their turn. `notify` commands:
`close ID...`, `dismiss ID` (only the popup), `activate ID` (its app),
`action ID INDEX`, `hold on|off` (the pointer is over the popups: their time
stops), `seen`, `clear`, `dnd [on|off]`.

On GNOME the shell is the server: the extension sends its list (topic
`avisos`, modulos/avisos.js) and `notifications/gnome.rs` mirrors it. Text and
pictures only go through the pipe and a private folder of the runtime dir;
the history file is the same as always (0600).

Player = `{busName:string,name:string,icon:string,artist:string,title:string,cover:string,status:string,canNext:bool,canPrev:bool,canPlay:bool,shuffle:bool?,loop:string?,volume:number,length:number,lengthStr:string}`.
Volume is percent; unknown volume/length is -1. Covers remain local file paths.

Additional events are fully documented on `bus::TOPICS` in ../bus.rs:

- `osd`: `{"kind":"volume","seq":1}`. On GNOME everything its own OSD would
  show (services/osd.rs): `kind` volume, mic, brightness, keyboard, other or
  none (hide), `icon` (its name), `muted`, `level?` (percent) and `label?`.
- `privacy` (GNOME): `{"mic":[apps]|null,"camera":bool,"screen":bool,"recorded":bool,"fullscreen":bool}`.
- `claude`: `{"sessions":[{"id":string,"name":string,"folder":string,"phase":"permission"|"question"|"done"|"working"|"background"|"idle","since":number,"agents":number}],"waiting":number}`,
  or null without sessions of Claude Code (services/claude.rs; `since` in Unix ms, the first three phases wait for the user and go first).
- `lock_osd`: `{"caps":true,"num":false,"seq":1}`.
- `screen`: `{"width":1920,"height":1080,"seq":1}`.
- `wallpaper_background`: `{"path":"/home/user/.config/eww/assets/wallpaper.png","seq":1}`.

The UI owns visibility, position, OSD expiry (2000ms volume / 1200ms lock),
compositor readiness, and full-screen expose after resizing (the old VM
workaround waited 1200ms). It must ignore lock OSD until a bar exists. Only Caps
Lock transitions trigger lock OSD, matching the existing daemon; Num Lock stays
in the keyboard payload. On Hyprland the payload is the main real keyboard's
(a virtual one, `hl-virtual-keyboard-*` from an input method or `wtype`, is main
while it types and has its own keymap) and `keyboard set N` switches each real
keyboard that has layout N (`switchxkblayout all` stops at the first that
can't). `screen` arrives 800ms after the last RandR size change;
wallpaper repaint remains backend work. Events are coalesced to the latest value.

IPC runs the services' commands (`ipc::dispatch`) on client threads. Window
commands (`theme`, `bar`, `toggle`, `open`, `close`, `close-all`, `settings`,
`notch`) wait for `App::on_command` through `bus::command`. Before toggling menus,
views should call `apps::query("")`, `wallpaper::refresh()`,
`clipboard::reset_query()` or `display::refresh()` as appropriate. For bar
commands the UI selects the position, writes the gaps into the generated i3
include (`settings::write_i3_include`, reloaded when it changes; `i3::set_bar_gaps`
only without `~/.config/i3-local`), and remembers
explicit choices/toggles in the `bar.position` setting and, without the notch,
with `i3::remember_bar_position`; `bar default` uses the setting, then
`i3::saved_bar_position` (with the notch, the top), then its fallback, without
overwriting any. As before, a
failure to set gaps can be logged without preventing the bar from opening.

Socket paths: `$XDG_RUNTIME_DIR/nosbar.sock`, or
`/tmp/nosbar-<uid>.sock`. Clients use the old retry intervals (250ms;
40 retries for bar, 4 otherwise). `dump <topic>` queries the running process's
`bus::last` and returns raw JSON; unpublished/unknown topics report an error.
No `listen`, hub subscribers, eww processes or eww stdout relays remain.

Existing cache paths under `$XDG_CACHE_HOME/bar-daemon` (or
`~/.cache/bar-daemon`) are retained, including `bar-position`, notification
history, clipboard pins and thumbnails. Launcher background generation still
writes the legacy `eww/assets/wallpaper.png` asset, but emits an invalidation
event rather than reloading eww CSS. Pulse and notification server identities
now report nosbar.

Performance changes:

- No JSON socket relays/stdout fan-out for services → UI; the existing bus
  coalesces values and wakes the UI through its pipe.
- No eww clients, daemon pings, compositor polling or per-key OSD sleeper threads
  in services; OSD expiry belongs to the UI event loop.
- Cache lowercase app names for sorting and per-keystroke ranking.
- Position sampling reads track length directly rather than building the full
  Player JSON (artists, cover, capabilities, etc.) for each player every second.
- Clipboard preview truncation checks at most 141 Unicode characters instead of
  counting the full flattened selection again.

The sys sampler (`sys.rs`, its wait in `sys/wake.rs`) publishes every two seconds
only while something shows more than the clock and the charge: whoever does says so
with `sys::watch(who, on)` when it opens and closes. Otherwise it publishes when the
minute changes (a timerfd on the wall clock, which also fires if the clock is set)
and for a few seconds after a power uevent or a change of route (rtnetlink). The
notch's graphs of CPU and RAM take their history from `sys::loads()`, noted every
five seconds without waking the UI.
`/proc/net/wireless` stays cheap; the fallback `iw dev IFACE link` result,
including failure, is cached for ten seconds and invalidated when the interface changes.
Playback-position sampling waits on a generation-counted condition variable while
paused or without players; properties/name changes wake it, and only active playback
uses a one-second deadline. A signal racing with sampling cannot be lost.
Keyboard (XKB), display (RandR), clipboard (XFixes), tray (D-Bus), gestures (XI2),
and i3 (IPC subscription) block on events in normal operation; retry sleeps only
apply after a connection failure. The UI blink has no deadline without a focused input;
clock content arrives on sys samples, and OSD timers are armed only while visible.

Timer (`services/timer.rs`): `timer` =
`{running,mode:"focus"|"break"|"timer"|"watch",fresh,left,total,until?,since?}`,
once a second and only while it runs. `timer toggle|start|pause|reset|skip`,
`timer mode M`, `timer add MIN`, `timer MIN`.

Presets (`services/presets.rs`): `presets` =
`{presets:[{id,name,settings,modes,wallpaper?,thumb?}],active,before,last}`, kept in
`presets.json` beside the settings. `nosbar notch preset NAME` applies one.
The last one deleted stays in memory (`Job::Undelete`) until the popup's undo expires.

Agenda (`services/agenda.rs`, GNOME): `agenda` = `[{title,from,to}]` of the month
on screen, from GNOME Shell's calendar source while the clock's popup is open.

StatusNotifier tray (`services/tray.rs`, zbus, no XEmbed):

- `tray`: `{items:[{id,service,path,title,status,app,attention,icon:{name?,theme_path?,png_path?,dark?,light?}}]}`.
  The service waits in line for `org.kde.StatusNotifierWatcher`, exports
  `/StatusNotifierWatcher`, and registers the process-specific
  `org.kde.StatusNotifierHost-<pid>` name. While another watcher owns the name,
  it imports its registered items and follows registration/removal signals;
  when that one leaves (GNOME's AppIndicator extension turned off) the bus
  hands the name over, and the programs already running are found by their
  `*.StatusNotifierItem-*` names and by libappindicator's object path.
  An item is its connection's unique name + object path, so one registered
  twice shows once. `app` is what Ajustes remembers it by
  (`notch.tray_hidden`, `notch.tray_order`). `dark`/`light` are 64 px PNGs ready to draw on each
  theme (`tray_icon.rs`: overlay included, and an icon almost the color of the
  background is inverted or lightened). GetAll reads the SNI
  properties, and SNI/PropertiesChanged signals refresh them without polling.
  Every match rule names its sender (the watcher, or an item once it is
  registered), so the rest of the session bus never wakes this thread.
  Passive items stay in the topic but produce no bar widget. NeedsAttention
  selects the attention icon, falling back to the normal icon. ToolTip is read
  as a fallback title; the bar tooltip is the plain title.
- IconPixmap/AttentionIconPixmap are network-order ARGB32, converted to straight
  RGBA PNGs in `$XDG_CACHE_HOME/bar-daemon/tray` (or `~/.cache/bar-daemon/tray`).
  Content-addressed paths let the existing image cache detect each new icon.
  Named icons use the engine's existing freedesktop icon lookup, including
  absolute paths; IconThemePath supplies app-private icon files.
- `tray_menu`: `{key,title,root,seq}`, an internal popup request. `key` is the
  service concatenated with its object path. `root` recursively contains
  `{id,label,separator,enabled,visible,toggle,checked,submenu,children}`. Dbusmenu
  calls AboutToShow before GetLayout and Event(id,"clicked",variant(0),0) for
  actions. Submenu pages have a Back action. A transparent managed popup canvas uses
  outside clicks, focus-out and Escape to dismiss the menu. Its colors,
  border, radius and shadow come from `theme::floating_widget`.
- `tray_tree`: the same menu for the notch's bar, whole (submenus included) and
  live: `menu_open`/`menu_enter`/`menu_click`/`menu_close`, `null` when its
  program leaves. Its nodes also carry `{shortcut,alert,dark?,light?}`.
- GNOME gives focus only to who was clicked: before Activate and menu clicks
  the item gets a token from the extension (`bandeja.token`).
- Left click calls Activate with physical X11 root-pointer coordinates; an
  ItemIsMenu or an Activate error requests the menu. Middle calls
  SecondaryActivate; right requests the menu; wheel calls Scroll(±120,"vertical").
  A client without a usable dbusmenu falls back to its ContextMenu method.
  Remote calls run on service/command threads, never on the UI thread.

Validation: `scripts/dev/cargo-prueba test --test tray_bus` starts a private dbus-daemon and a
fake SNI/dbusmenu peer, checking registration, pixels, menu flags, submenu,
click/secondary/scroll calls, Passive/attention signals and disconnection.
`cargo run --example tray -- --item` exposes that peer on the current session
until Ctrl-C; `--host` runs only the tray service (no bar, socket or i3 gaps).
`XDG_CACHE_HOME=$PWD/target/tray/cache dbus-run-session -- cargo run --example
tray -- --shots` exercises the service and writes `target/tray/bar-tray.png`,
`bar-tray-vertical.png`, `tray-menu.png` and `topic.json` offscreen. The same
`--shots` works on the real session without starting a second bar.

Visual source: Aylur's `ags/widget/bar/buttons/SysTray.ts` (individual
PanelButton icons with hover and tooltip) and Aylur's right-side system group.
The i3 eww port omitted systemtray; the Rust tray sits before the system/power
buttons in that group and inserts no element or spacing when empty.

ROG Control Center (`services/rog.rs`, `views/rog.rs`, system-bus zbus):

- `rog`: `{available:false}` without asusd. Otherwise
  `{available:true,model,profile,profile_name,profiles:[{id,name}],on_ac,on_battery,
  auto_ac,auto_battery,charge_limit,ppt_enabled,keyboard,attrs,fans,error}`.
  Optional property reads become null, never fabricated zeroes. `keyboard` is null
  or `{path,brightness,levels:[u32],static_colour,colour:[r,g,b]?}`;
  `attrs[name]` is `{value:i32?,min:i32?,max:i32?,possible:[i32],step:i32,
  writable:bool,hint:string}`. `fans` is null or
  `[{name,pwm:[u8;8],temp:[u8;8],enabled,chart_path:string?}]` for the active
  profile. Firmware returns PWM first, then temperatures. PWM uses 0–255;
  charts show it against 0–110°C and rasterize SVG directly at the display scale.
  Battery telemetry stays in `sys.battery` and is reused by the dialog.
- IDs are mapped explicitly: 0 Balanced/Equilibrado, 1 Performance/Rendimiento,
  2 Quiet/Silencioso, 3 LowPower/Bajo consumo, 4 Custom/Personalizado. Preserve
  the daemon's choice order (on some models 2,0,1; busctl prefixes the array with
  its length 3). Checked against local
  `asusctl profile list/get` and upstream's
  [PlatformProfile enum](https://github.com/OpenGamingCollective/asusctl/blob/main/rog-platform/src/platform.rs).
- The service subscribes before the initial snapshot and refreshes on
  PropertiesChanged beneath `/xyz/ljones` and asusd NameOwnerChanged, including
  daemon disappearance/reappearance. No polling timer. All calls and disk caches
  stay off the UI thread; reads/writes are serialized and proxies disable property
  caches. The view requests a fresh snapshot on opening.
- Backend IPC: `rog profile <id>`, `rog on-ac <id>`, `rog on-battery <id>`,
  `rog auto <true|false>` (asusd's own AC/battery switch),
  `rog charge-limit <60|80|100>`, `rog full-charge`, `rog brightness <0..3>`,
  `rog colour <r> <g> <b>`, `rog attr <name> <integer>`, `rog ppt <true|false>`,
  `rog fans <true|false>`, `rog fan-curve <id> <JSON>`, `rog fan-defaults <id>`,
  `rog osd` (shows the profile).
  Uses Properties.Set or asusd methods only, with fresh supported values/ranges
  checked before writes. Firmware errors appear in `error` and in the dialog.
  `gpu_mux_mode`, `dgpu_disable`, and informational `nv_base_tgp` are blocked
  by the backend as well as the view; MUX/dGPU require reboot. Controls with no
  readable current value or usable bounds are disabled. The PPT group only
  changes with its own switch. Curves can be edited point by point, or put back
  to the factory's, for the profile in use. AC/battery selectors set the stored
  target profiles; `rog auto` sets asusd's auto-switch flags.
- `toggle rog` opens a focused managed dialog, with Escape, focus-out, close
  button and transparent-background clicks dismissing it. The laptop profile
  binds it to M4 (`XF86Launch1`).

Validation: `scripts/dev/cargo-prueba test --test rog_bus` launches an isolated dbus-daemon as a
fake system bus and checks absent/restarting asusd, profile mapping, failed
firmware reads, Aura structure parsing, external PropertiesChanged, writes and
read-only/range guards. No hardware is touched by tests.
`cargo run --release --example rog -- --shots` writes `target/rog/rog-panel.png`
(1x), `rog-panel-1.6x.png`, disabled/unavailable variants and `fixture.json`.
`--dump` prints a fresh read-only real topic; `--brightness-test` explicitly
checks medium→low→medium with readback and unconditional restoration after the
first call (requires initial brightness 2). `--watch` runs only the ROG service.

## Ajustes: Pantalla, Red, Sonido

New topics; all of them only change while the matching Settings page is open,
except `outputs` (RandR events) and `nightlight`. `wifi` also refreshes while
the Wi-Fi list of quick settings is open (`network::watch_menu`).

| Topic | JSON shape |
| --- | --- |
| `outputs` | `{gnome:bool,dpi:number,outputs:[{name,primary:bool,enabled:bool,turned:bool,x,y,w,h,mode:"WxH"?,mode_name:string?,rate:number?,scale:number,scales:[number],sink:bool,preferred:"WxH"?,resolutions:[{res:"WxH",rates:[number]}]}],layout:string,store:string?,pending:{seconds:number,failed:bool}?,error:string?,save_seq:number}` (`failed`: going back did not work and is retried) |
| `nightlight` | `{active:bool,available:bool}` (`available` is probed again when the outputs change: RandR events on X11, the UI's Wayland registry otherwise); on GNOME also `gnome:{mode,temp,start,end}`, what `gsd-color` has |
| `wifi` | `{available,manager:bool,device?,enabled,scanning,connecting?,networks:[{ssid,signal,security,secure,active,saved,uuid?,auto}],saved:[{name,uuid,active}],busy?,error?,failed?,need_password:string?}` (`manager`: NetworkManager is running; `failed`: SSID/UUID whose action ended in `error`) |
| `vpn` | `{connections:[{name,uuid,type,active}],busy?,error?}` |
| `tunnel` | `{links:[{name,address}],target?}`: tunnels that are up, from the kernel (`tun0` first), and the pinned target |
| `netspeed` | `{iface,rx_bps,tx_bps,rx,tx,hist_rx:[number],hist_tx:[number],total_rx,total_tx}` (1 s samples, last 60) |
| `bluetooth` | `{available,powered,blocked,discovering,discoverable,alias,doing?,devices:[{address,name,unnamed,icon,paired,connected,trusted,class:"paired"/"known"/"available",battery?}],busy?,error:{code,address?,name?}?,request:{id,kind,address,name,code,entered?,service?}?}` |
| `audio_devices` | `{available,default_sink,default_source,sinks:[Device],sources:[Device],apps:[{index,app,media,icon,volume,muted,output:string?,sink,fixed}],players:{busName:{output:string?,sink}}}`, Device = `{name,description,volume,muted,bluetooth,kind:"headphones"/"hdmi"/"bluetooth"/"speaker"}` (`output`: the device it was sent to, null = follows the default; `sink`: where it sounds now; `fixed`: its app does not let it move, and such a player is not in `players`; what is part of the computer is called by its port, and a card with two ports plugged in is two devices, `NAME#PORT`) |

- `outputs.rs`: RandR read on its own thread (the display service forwards
  RandR events), changes through `xrandr --output … --mode --rate --scale --pos`.
  Scale `s` per output = RandR transform `D ÷ s`, with `D = Xft.dpi/96` snapped
  to a preset within 1 % (154/96 → 1.6, so the laptop at 1.6 is identity) and
  any transform within 1 % of 1 applied as `1x1`. Mode/rate/scale changes keep
  a snapshot and revert after 10 s unless `outputs confirm` (the snapshot,
  with each output's RandR mode name, is written to `$XDG_RUNTIME_DIR` before
  any change, and nothing changes if it can't be; one file per display server,
  `nosbar-outputs-pending-<session>`: X11's display plus a token the first
  bar leaves on the server's root window (`_NOSBAR_SERVER`), Hyprland's
  instance signature, so the next login never reverts to, or deletes, the
  snapshot of a server that is gone; it stays until a read
  shows it back; a change that fails halfway goes back the same way; a
  failed revert is retried every 2 s, then every 30 s, and the next start
  tries it too); arranging, `outputs primary NAME` and the Pantalla menu
  apply directly, done once a read shows every output (primary included,
  `--noprimary` when none is). Other outputs keep their mode by name
  (`mode_name`). A CRTC at 90°/270° is `turned`. Sizes follow the server:
  RandR rounds a fractional CRTC up (`x_size`); on Hyprland a scale that
  gives no whole logical size becomes the one Hyprland takes (`hypr_scale`,
  nearest 1/120 step that does) before the neighbours move, `scales` only
  offers those, and if it still takes another the neighbours follow it.
  Hyprland answers a monitor rule before it applies it: rules go one output
  at a time, each shown (up to 1.5 s) before the next, in an order where
  no monitor lands on another (`apply_order`: the one that shrinks first);
  the result is read until it shows, also up to 1.5 s. An output still at
  its old scale is a rule not applied yet, never "another scale" to send
  back (`around_real`); not shown by then is an error and the layout goes
  back. Confirmed/arranged/extended layouts
  bump `save_seq`; `store` has every saved layout (one per set of outputs,
  `|` between them, `+p` marks the primary) and the UI stores it as
  `display.outputs`. At startup and whenever the set of connected outputs
  changes, `hotplug_plan` applies the saved layout for that set (fixing
  near-miss transforms and seams under 1 %), or extends an unknown monitor to
  the right at its preferred mode and scale 1; disconnected outputs that keep
  a CRTC get `--off`, and the panel becomes primary if the primary is gone.
  That includes `xrandr --noprimary` by hand: with the service running
  there is always a primary (the bar and i3's workspace placement follow
  it), put back on the next RandR event (during a countdown, once it ends).
  Outputs on a PRIME sink (`prime_sink_outputs`: outputs of RandR providers
  after the first, e.g. an HDMI output on the discrete GPU in hybrid mode)
  only take scale D: the X server crops any transform there (xserver MR !567).
  Every `xrandr` call and `hotplug_plan` clamp them (`clamp_sinks`), `outputs scale` refuses
  another value and Ajustes hides their scale.
  In a VM the saved layout is not applied: `vm-resolution --output NAME fixed
  MODE` keeps the mode. `--mode` gets the RandR name of the mode (the menu's
  row, or the output's mode of that size when it is not called `WxH`).
  On GNOME all of this is `outputs/mutter.rs` instead (docs/GNOME.md).
- `screens.rs`: which workspaces go where (1-5 on the panel, 6-10 on the
  external monitor, by name prefix, moved over IPC on i3 `output` and
  workspace `init` events) and which ones get no bar gap (`off_bar`).
- `nightlight.rs`: CRTC gamma ramps × a blackbody whitepoint (Tanner Helland
  fit, normalized to 6500 K). Originals are restored when it turns off, on
  SIGTERM/SIGINT/SIGHUP (`shutdown.rs`) and, after a crash, on the next start
  from `$XDG_RUNTIME_DIR/nosbar-gamma`.
- `idle.rs`: XScreenSaver `ms_since_user_input`, polled only while a timer is
  set (every 2–60 s). Lock = `~/.config/i3-local/bin/lock` (Super+L's script)
  or `nosbar lock || i3lock -n -e -f -c 171717`; screen off = DPMS
  ForceLevel Off, DPMS state and timeouts restored on input. A playing MPRIS
  player counts as activity. Lock-on-suspend (`idle/sleep.rs`, a logind delay
  inhibitor) is the bar's unless xss-lock (X11) or hypridle (Wayland) of this
  session runs.
- `network.rs`: `nmcli -t` lists; new secured Wi-Fi goes through
  NetworkManager's D-Bus `AddAndActivateConnection` so the PSK never is an
  argument; a profile that fails to activate is deleted.
- `bluetooth.rs`: BlueZ over D-Bus (ObjectManager, Adapter1, Device1). Its own
  pairing agent (`org.bluez.Agent1`, KeyboardDisplay, registered while the bar
  runs; the default one too, except with blueman's applet, where it only is
  while a menu is open, something pairs or the computer was made visible from
  here): the question goes to `request` and the Settings dialog answers it
  (`bluetooth agent accept|reject ID`, or the typed code); 30 s without an answer
  cancels. `AuthorizeService` only passes without asking for paired + trusted
  devices. BlueZ `PropertiesChanged` refreshes the open page. Errors are codes
  (`key_missing`, `auth_failed`, `page_timeout`...); the raw text is only logged.
- `sound.rs`: `pactl -f json` lists, `set-default-sink/source`,
  `set-sink-input-volume/mute`; refreshed from pulse subscription events.
  `sound/face.rs` finds the app of each stream (`id`, `name` and `file`, its
  icon) in the desktop entries; `playing` is false for a paused one and for
  the sound of a notification.
  `sound.volume_step` sets `volume up/down`. An app is sent to a device with
  `pw-metadata` (`target.object`): `pactl move-sink-input` to today's default
  device means "follow the default". WirePlumber remembers it by application
  and gives it to the next stream; `$XDG_STATE_HOME/nosbar/audio-outputs.json`
  is for what it does not do: go back to a device that was unplugged, and what
  is chosen for a player that is paused without a stream. A choice made with
  another program wins. A player is matched with its streams by process (its
  own or an ancestor), then by name. Sinks with `node.hidden` (Spotifast's
  equalizer) and what plays into them are left out.

IPC: `outputs refresh|mode NAME WxH|rate NAME HZ|scale NAME S|arrange NAME=X,Y…|primary NAME|confirm|revert`
(`primary` not on Hyprland; on GNOME also `on|off NAME`, `rotate NAME 0|90|180|270` and `mirror on|off`; `off NAME` on Hyprland too),
`wifi refresh|scan|on|off|toggle|connect SSID|disconnect UUID|autoconnect UUID on|off|forget UUID|cancel`,
`vpn up|down UUID`, `vpn copy [INTERFACE]`, `target set IP|HOST|clear|copy`,
`bluetooth refresh|on|off|toggle|scan|scan-stop|discoverable on|off|pair|connect|disconnect|trust|untrust|forget ADDR|agent accept|reject ID`,
`sound refresh|output NAME|input NAME|input-volume N|input-mute|app-volume I N|app-mute I [on|off]|app-unmute I|app-output APP NAME`
(`I` can be several, `7,9`: the streams of an app)
(for an output, `bluetooth:ADDRESS` connects a paired device and uses it once it is there)
(APP: an app, a player or a stream's index; NAME: the device's, a part of what it is called, or `default`),
`brightness set-quiet N` (no osd), `volume mic-set N|unmute|mic-unmute`,
`player NAME raise|like|saved` (`like` runs `spotifast like`, `saved` only asks).

## Test mode (`guard.rs`)

The dev harnesses (`scripts/dev/x-run`, `hypr-run`, `wl-run`) set
`NOSBAR_HEADLESS_TEST=1`. Then the bar never touches the machine, the user's
real session or files outside its XDG dirs (config, cache, state, runtime):
each such effect is appended to `$XDG_RUNTIME_DIR/nosbar-test-effects.log`
(`<unix ms> <pid> <what>`, Wi-Fi passwords hidden) and reported as done
without running; reads still run.

- Processes: at startup every nosbar process links the guarded programs
  that exist (`guard::PROGRAMS`: brightnessctl, pactl/wpctl/pw-*, powerprofilesctl,
  asusctl, nmcli, bluetoothctl, rfkill, systemctl, loginctl, pkill/killall,
  X and Wayland clients, recorders...) to its own binary in
  `$XDG_RUNTIME_DIR/nosbar-test-guard/<hash>/` and puts that folder first in
  PATH. Started by name from anywhere (the bar, `sh -c` lines, scripts), the
  binary sees the link's name, `guard::classify` reads the arguments and the
  child's environment, and it either logs the line or execs the real program
  in place. Writes are guarded (`brightnessctl set`, `pactl set-*`,
  `systemctl suspend`, `nmcli radio wifi off`, `i3-msg exit`,
  `hyprctl dispatch exit`, `pkill` by name...), and so is any client aimed at
  an X display other than the test one or a socket outside the test runtime
  dir, and any recorder or screenshot path outside the XDG dirs. A program
  started by absolute path skips the links.
- D-Bus and libpulse writes ask `guard::side_effects_allowed`: volume and
  mute (`pulse.rs`), power profile, asusd, BlueZ (power, pair, connect,
  trust, scan, forget) and NetworkManager's add-and-activate.
- File writes that can leave the XDG dirs (screenshots, the editor's export)
  ask `guard::may_write`. Point Ajustes → Capturas → Carpeta inside `.cfg` to
  get the files in a test.

Outside test mode none of this runs and nothing changes.
`scripts/dev/cargo-prueba test guard` covers the classification; `tests/test_guard.rs` runs the
real binary through a link.
