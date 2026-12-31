//! nosbar: bar, popups and backend services in one process.
use nosbar::i18n::{tr, with};
use nosbar::{bus, ipc, services, ui, views};
use std::process::ExitCode;

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => {
            // Before any thread: SIGTERM restores gamma/DPMS (services::shutdown).
            services::shutdown::install();
            services::disk::start();
            let server = ipc::Server::bind()?;
            unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
            let _ = ui::scale::global();
            services::util::adopt_old_files();
            nosbar::theme::restore();
            services::start_all();
            server.start().map_err(|e| e.to_string())?;
            nosbar::supervisor::up();
            let done = ui::run(views::ShellApp::with_settings(nosbar::settings::load()));
            services::disk::flush();
            done
        }
        Some("-h" | "--help" | "help") => {
            let help = tr(
                "uso: nosbar [COMANDO ...]\n\
                Sin nada: abre los servicios y la barra. Un comando mal escrito dice qué lleva.\n\
                --version: cuál es\n\
                \n\
                Ventanas (--output NOMBRE: el monitor donde se abre):\n\
                toggle|open|close VENTANA, close-all, notch PÁGINA|dash|close\n\
                open welcome: la configuración inicial, otra vez\n\
                settings [toggle|open [SECCIÓN]|close|search PALABRAS]\n\
                lock: la pantalla de bloqueo, en su propio proceso (`nosbar lock --help`)\n\
                session [restart|stop]: abre la barra y la mantiene, para la configuración de la sesión\n\
                (Hyprland; en GNOME lo hace la extensión)\n\
                \n\
                Apariencia y ajustes (~/.config/nosbar/settings.toml; `dump settings` escribe los valores):\n\
                settings set CLAVE VALOR, settings reset SECCIÓN|all\n\
                bar left|top|right|bottom|toggle|default left|default top, theme dark|light|toggle\n\
                theme list|use TEMA|export TEMA [ARCHIVO]|import ARCHIVO|delete TEMA\n\
                rule [list], rule APP [WORKSPACE|any] [stay|follow] [float [small|medium|large]|tile], rule remove APP:\n\
                dónde se abren las ventanas de una aplicación\n\
                \n\
                Servicios:\n\
                volume, brightness, sound, player, outputs, display, keyboard, input,\n\
                wifi, vpn, bluetooth, rog, idle, notify, apps, wallpaper, clipboard, weather, timer, updates\n\
                target set IP|HOST, target clear|copy, vpn copy: la dirección de su túnel\n\
                power lock|suspend|hibernate|logout|reboot|poweroff|profile NOMBRE\n\
                caffeine|game|tiling on|off|toggle\n\
                gnome MÉTODO [JSON]: llama a la extensión de GNOME, o a lo que hace su trabajo en Hyprland\n\
                (gnome metodos: su lista), y escribe lo que contesta; i3 COMANDO\n\
                dump TEMA: escribe el último valor, en JSON\n\
                \n\
                Estos funcionan sin la barra (workspace no, en GNOME):\n\
                workspace <N|next|prev|next_on_output|prev_on_output> [--move|--send] [--dry-run]:\n\
                cambia y le dice a picom hacia dónde (_NOSBAR_WS_DIR).\n\
                screenshot <region|full> [--edit]: captura, guarda en ~/Pictures/Screenshots, copia y\n\
                avisa; region = se arrastra en la pantalla congelada, full = el monitor del puntero. --edit\n\
                abre la captura en el editor en vez de copiarla. WATERMARK_TEXT: su marca de agua.\n\
                screenshot edit ARCHIVO: el editor de capturas, en su propio proceso.\n\
                rec library, rec open CARPETA, rec keys: las grabaciones y su editor, igual.\n\
                rec captions CARPETA [--model tiny|base|small] [--language es|en|auto] [--clip ID]:\n\
                escribe los subtítulos de una grabación a partir de lo que se dice.\n\
                \n\
                Grabadora: una carpeta para el editor en ~/Videos/Nosbar; --quick: un MP4\n\
                rec start [--display NOMBRE|--window ID|--area X,Y,W,H] [--system] [--mic]\n\
                [--camera DISPOSITIVO] [--countdown SEGUNDOS] [--keys off|shortcuts|all]\n\
                [--quick], rec pause|mark|stop|status\n\
                \n\
                temas: {}",
                "usage: nosbar [COMMAND ...]\n\
                No arguments: start services and UI. Wrong arguments print what a command takes.\n\
                --version: which one this is\n\
                \n\
                Windows (--output NAME: the monitor to open on):\n\
                toggle|open|close WINDOW, close-all, notch PAGE|dash|close\n\
                open welcome: the first setup, again\n\
                settings [toggle|open [SECTION]|close|search WORDS]\n\
                lock: the lockscreen, its own process (see `nosbar lock --help`)\n\
                session [restart|stop]: start the bar and keep it up, for the session's config\n\
                (Hyprland; on GNOME the extension does it)\n\
                \n\
                Look and settings (~/.config/nosbar/settings.toml; `dump settings` prints the values):\n\
                settings set KEY VALUE, settings reset SECTION|all\n\
                bar left|top|right|bottom|toggle|default left|default top, theme dark|light|toggle\n\
                theme list|use THEME|export THEME [FILE]|import FILE|delete THEME\n\
                rule [list], rule APP [WORKSPACE|any] [stay|follow] [float [small|medium|large]|tile], rule remove APP:\n\
                where the windows of an app open\n\
                \n\
                Services:\n\
                volume, brightness, sound, player, outputs, display, keyboard, input,\n\
                wifi, vpn, bluetooth, rog, idle, notify, apps, wallpaper, clipboard, weather, timer, updates\n\
                target set IP|HOST, target clear|copy, vpn copy: the address of its tunnel\n\
                power lock|suspend|hibernate|logout|reboot|poweroff|profile NAME\n\
                caffeine|game|tiling on|off|toggle\n\
                gnome METHOD [JSON]: call the GNOME extension, or what does its work on Hyprland\n\
                (gnome metodos: its list), and print its answer; i3 COMMAND\n\
                dump TOPIC: print the latest JSON value\n\
                \n\
                These work without the daemon (workspace, not on GNOME):\n\
                workspace <N|next|prev|next_on_output|prev_on_output> [--move|--send] [--dry-run]:\n\
                switch and tell picom the direction (_NOSBAR_WS_DIR).\n\
                screenshot <region|full> [--edit]: capture, save to ~/Pictures/Screenshots, copy and\n\
                notify; region = drag on the frozen screen, full = monitor under the pointer. --edit\n\
                opens the capture in the editor instead of copying it. WATERMARK_TEXT: its watermark.\n\
                screenshot edit FILE: the screenshot editor, its own process.\n\
                rec library, rec open DIR, rec keys: the recordings and their editor, the same way.\n\
                rec captions DIR [--model tiny|base|small] [--language es|en|auto] [--clip ID]:\n\
                write the captions of a recording from its speech.\n\
                \n\
                Recorder: a folder for the editor in ~/Videos/Nosbar; --quick: one MP4\n\
                rec start [--display NAME|--window ID|--area X,Y,W,H] [--system] [--mic]\n\
                [--camera DEVICE] [--countdown SECONDS] [--keys off|shortcuts|all]\n\
                [--quick], rec pause|mark|stop|status\n\
                \n\
                topics: {}",
            );
            println!("{}", with(help, &bus::TOPICS.join(", ")));
            Ok(())
        }
        Some(_) => {
            if let Some(value) = ipc::run_client(&args)? {
                println!("{value}");
            }
            Ok(())
        }
    }
}

/// The version of `Cargo.toml` and, when whoever built it said so (`packaging/`),
/// the commit: "nosbar 0.1.0 (0123abc)".
fn version() -> String {
    let commit = option_env!("NOSBAR_COMMIT").map(|c| format!(" ({c})")).unwrap_or_default();
    format!("nosbar {}{commit}", env!("CARGO_PKG_VERSION"))
}

fn main() -> ExitCode {
    // Before anything else: the installers ask it with no session around.
    if let Some("--version" | "-V") = std::env::args().nth(1).as_deref() {
        println!("{}", version());
        return ExitCode::SUCCESS;
    }
    ui::tune_heap();
    services::gnome::init();
    nosbar::supervisor::adopt();
    if std::env::args().nth(1).as_deref() == Some("session") {
        match std::env::args().nth(2).as_deref() {
            // The files of the session, before there is one.
            Some("config") => return services::hypr::config::main(),
            // And the user's apps, once it is up.
            Some("autostart") => return services::hypr::config::autostart::main(),
            _ => {}
        }
        return nosbar::supervisor::main(&std::env::args().skip(2).collect::<Vec<_>>());
    }
    // Test mode (scripts/dev/*-run): started through a guarded program's
    // link, this process is that program's guard; otherwise it puts the
    // links in PATH before any thread starts.
    if let Some(name) = services::guard::shim_name() {
        return services::guard::trampoline(&name);
    }
    services::guard::install();
    // Which session this is, before any Wayland connection (see `lock::own_env`).
    nosbar::lock::session_env_init();
    nosbar::lock::point_children_at_session();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The lockscreen decides its own exit status: 0 only after unlocking.
    if args.first().map(String::as_str) == Some("lock") {
        return nosbar::lock::main(&args[1..]);
    }
    // How a new wallpaper comes in: the bar starts it, for as long as it lasts.
    if args.first().map(String::as_str) == Some(services::hypr::fondo::PROCESS) {
        return services::hypr::fondo::main(&args[1..]);
    }
    // The screenshot editor is its own process too (one window, no daemon).
    if args.first().map(String::as_str) == Some("screenshot") && args.get(1).map(String::as_str) == Some("edit") {
        return nosbar::editor::main(&args[2..]);
    }
    // And the recorder's: its recordings and the video being edited.
    if args.first().map(String::as_str) == Some("rec") && args.get(1).is_some_and(|v| nosbar::studio::VERBS.contains(&v.as_str())) {
        return nosbar::studio::main(&args[1..]);
    }
    // The recorder's captions: minutes of work, in their own process.
    if args.first().map(String::as_str) == Some("rec") && args.get(1).map(String::as_str) == Some("captions") {
        return services::recorder::voice::cli::main(&args[2..]);
    }
    // So are the recorder's commands that only read and write files.
    if args.first().map(String::as_str) == Some("rec") {
        if let Some(code) = services::recorder::render::cli::main(&args[1..]) {
            return code;
        }
    }
    // Where the windows of each app open: read and written here, and only what
    // changes goes to the bar.
    if args.first().map(String::as_str) == Some("rule") {
        return services::rules::main(&args[1..]);
    }
    // The wallpapers of our own, before there is a bar to draw them.
    if let ["wallpaper", "draw", dir] = args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        return match services::drawn::draw(std::path::Path::new(dir)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("nosbar: {e}");
                ExitCode::FAILURE
            }
        };
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nosbar: {}", nosbar::i18n::errors::said(&e));
            ExitCode::FAILURE
        }
    }
}
