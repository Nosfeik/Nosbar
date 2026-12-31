//! Icons of our own, for what the icon font has no clear glyph for: an SVG
//! each in `assets/icons/`, drawn as `STYLE.md` there says. Each one is a
//! character like the glyphs of the font, in a range no font uses, and the
//! text engine draws it from here whatever the font is: a constant of this
//! file goes anywhere one of the font goes, with its color, its size, its
//! place on the line and its cache.

use cosmic_text::{SwashContent, SwashImage};
use resvg::usvg;

/// The constant, its code point and its file.
macro_rules! icons {
    ($($(#[$doc:meta])* $name:ident $code:literal $file:literal;)*) => {
        $($(#[$doc])* pub const $name: &str = $code;)*
        /// (code point, file name, what is in it)
        pub const ALL: &[(&str, &str, &str)] =
            &[$(($code, $file, include_str!(concat!("../../assets/icons/", $file, ".svg")))),*];
    };
}

// U+100000 on: the capture bar and what is there while it records.
// U+100100 on: the editor.
icons! {
    PHOTO "\u{100000}" "photo";
    VIDEO "\u{100001}" "video";
    /// What is taken: the whole screen, a window, a rectangle, any shape.
    DISPLAY "\u{100002}" "display";
    WINDOW "\u{100003}" "window";
    AREA "\u{100004}" "area";
    FREEHAND "\u{100005}" "freehand";
    /// A recording to edit, and one that is done when it stops.
    PROJECT "\u{100006}" "project";
    QUICK_VIDEO "\u{100007}" "quick-video";
    COUNTDOWN "\u{100008}" "countdown";
    COUNTDOWN_3 "\u{100009}" "countdown-3";
    COUNTDOWN_5 "\u{10000a}" "countdown-5";
    COUNTDOWN_10 "\u{10000b}" "countdown-10";
    POINTER "\u{10000c}" "pointer";
    POINTER_OFF "\u{10000d}" "pointer-off";
    /// Move the edges of the selection before it is taken.
    ADJUST "\u{10000e}" "adjust";
    SYSTEM_SOUND "\u{10000f}" "system-sound";
    SYSTEM_SOUND_OFF "\u{100010}" "system-sound-off";
    MIC "\u{100011}" "mic";
    MIC_OFF "\u{100012}" "mic-off";
    /// You, in a corner of the video.
    WEBCAM "\u{100013}" "webcam";
    WEBCAM_OFF "\u{100014}" "webcam-off";
    /// The controls of a recording, in sight or not.
    CONTROLS "\u{100015}" "controls";
    CONTROLS_HIDDEN "\u{100016}" "controls-hidden";
    RECORD "\u{100017}" "record";
    PAUSE "\u{100018}" "pause";
    RESUME "\u{100019}" "resume";
    STOP "\u{10001a}" "stop";
    /// The editor will zoom here.
    ZOOM_MARK "\u{10001b}" "zoom-mark";
    /// It ended before it was stopped.
    RECORDING_CUT "\u{10001c}" "recording-cut";
    /// Throw the take away and begin again.
    TAKE_AGAIN "\u{1002a0}" "take-again";
    /// The room there is left for it.
    DISK_LOW "\u{1002a1}" "disk-low";
    /// You, in the window that only you see while it records, and its size.
    SELF_VIEW "\u{100290}" "self-view";
    SELF_VIEW_OFF "\u{100291}" "self-view-off";
    SELF_VIEW_SIZE "\u{100292}" "self-view-size";
    BACK_TO_LIBRARY "\u{100100}" "recorder/back-to-library";
    LIBRARY "\u{100101}" "recorder/library";
    UNDO "\u{100102}" "recorder/undo";
    REDO "\u{100103}" "recorder/redo";
    EXPORT "\u{100104}" "recorder/export";
    PANEL_OPEN "\u{100105}" "recorder/panel-open";
    PANEL_CLOSED "\u{100106}" "recorder/panel-closed";
    MORE "\u{100107}" "recorder/more";
    BACKGROUND "\u{100108}" "recorder/background";
    CAPTIONS "\u{100109}" "recorder/captions";
    SPLIT "\u{10010a}" "recorder/split";
    TRIM_START "\u{10010b}" "recorder/trim-start";
    TRIM_END "\u{10010c}" "recorder/trim-end";
    ZOOM "\u{10010d}" "recorder/zoom";
    ZOOM_SUGGEST "\u{10010e}" "recorder/zoom-suggest";
    TEXT "\u{10010f}" "recorder/text";
    ARROW "\u{100110}" "recorder/arrow";
    IMAGE "\u{100111}" "recorder/image";
    BLUR "\u{100112}" "recorder/blur";
    SOUND "\u{100113}" "recorder/sound";
    SOUND_ADD "\u{100114}" "recorder/sound-add";
    CLIP "\u{100115}" "recorder/clip";
    CLIP_ADD "\u{100116}" "recorder/clip-add";
    CAPTIONS_GENERATE "\u{100117}" "recorder/captions-generate";
    ANNOTATIONS "\u{100118}" "recorder/annotations";
    TO_START "\u{100119}" "recorder/to-start";
    TO_END "\u{10011a}" "recorder/to-end";
    FRAME_BACK "\u{10011b}" "recorder/frame-back";
    FRAME_ON "\u{10011c}" "recorder/frame-on";
    SECOND_BACK "\u{10011d}" "recorder/second-back";
    SECOND_ON "\u{10011e}" "recorder/second-on";
    TIMELINE_CLOSER "\u{10011f}" "recorder/timeline-closer";
    TIMELINE_FURTHER "\u{100120}" "recorder/timeline-further";
    TIMELINE_FIT "\u{100121}" "recorder/timeline-fit";
    DUPLICATE "\u{100122}" "recorder/duplicate";
    DELETE "\u{100123}" "recorder/delete";
    VOLUME "\u{100124}" "recorder/volume";
    MUTE "\u{100125}" "recorder/mute";
    SPEED "\u{100126}" "recorder/speed";
    SLOWER "\u{100127}" "recorder/slower";
    FASTER "\u{100128}" "recorder/faster";
    NORMAL_SPEED "\u{100129}" "recorder/normal-speed";
    MOVE_BACK "\u{10012a}" "recorder/move-back";
    MOVE_ON "\u{10012b}" "recorder/move-on";
    ZOOM_AMOUNT "\u{10012c}" "recorder/zoom-amount";
    ZOOM_FOLLOW "\u{10012d}" "recorder/zoom-follow";
    ZOOM_AIM "\u{10012e}" "recorder/zoom-aim";
    ZOOM_SUGGESTED "\u{10012f}" "recorder/zoom-suggested";
    ZOOM_KEEP "\u{100130}" "recorder/zoom-keep";
    ZOOM_DROP "\u{100131}" "recorder/zoom-drop";
    ZOOM_KEEP_ALL "\u{100132}" "recorder/zoom-keep-all";
    ZOOM_DROP_ALL "\u{100133}" "recorder/zoom-drop-all";
    ZOOM_MOTION "\u{100200}" "recorder/zoom-motion";
    ZOOM_CLEAR "\u{100201}" "recorder/zoom-clear";
    BACKGROUND_WALLPAPER "\u{100134}" "recorder/background-wallpaper";
    BACKGROUND_GRADIENT "\u{100135}" "recorder/background-gradient";
    BACKGROUND_COLOR "\u{100136}" "recorder/background-color";
    VIDEO_FILE "\u{100137}" "recorder/video-file";
    COLORS "\u{100138}" "recorder/colors";
    COLOR_ADD "\u{100139}" "recorder/color-add";
    COLOR_REMOVE "\u{10013a}" "recorder/color-remove";
    GRADIENT_ANGLE "\u{10013b}" "recorder/gradient-angle";
    PADDING "\u{10013c}" "recorder/padding";
    PADDING_SIDES "\u{10013d}" "recorder/padding-sides";
    CORNER_RADIUS "\u{10013e}" "recorder/corner-radius";
    SHADOW "\u{10013f}" "recorder/shadow";
    CROP "\u{100140}" "recorder/crop";
    CROP_ALL "\u{100141}" "recorder/crop-all";
    ASPECT_ORIGINAL "\u{100142}" "recorder/aspect-original";
    ASPECT_16_9 "\u{100143}" "recorder/aspect-16-9";
    ASPECT_9_16 "\u{100144}" "recorder/aspect-9-16";
    ASPECT_1_1 "\u{100145}" "recorder/aspect-1-1";
    ASPECT_4_3 "\u{100146}" "recorder/aspect-4-3";
    ASPECT_4_5 "\u{1001d0}" "recorder/aspect-4-5";
    /// Four of the one of 1080 in it.
    ASPECT_4K "\u{1001d1}" "recorder/aspect-4k";
    /// The screen in a tall frame: all of it across, filling it and going
    /// sideways, or with you over or under it.
    LAYOUT_FIT "\u{1001d2}" "recorder/layout-fit";
    LAYOUT_FILL "\u{1001d3}" "recorder/layout-fill";
    LAYOUT_BELOW "\u{1001d4}" "recorder/layout-below";
    LAYOUT_ABOVE "\u{1001d5}" "recorder/layout-above";
    POINTER_SYSTEM "\u{100147}" "recorder/pointer-system";
    POINTER_SOLID "\u{100148}" "recorder/pointer-solid";
    POINTER_ROUND "\u{100149}" "recorder/pointer-round";
    POINTER_DOT "\u{10014a}" "recorder/pointer-dot";
    POINTER_RING "\u{10014b}" "recorder/pointer-ring";
    POINTER_SIZE "\u{10014c}" "recorder/pointer-size";
    POINTER_CONSTANT "\u{10014d}" "recorder/pointer-constant";
    POINTER_SMOOTH "\u{10014e}" "recorder/pointer-smooth";
    POINTER_BLUR "\u{10014f}" "recorder/pointer-blur";
    POINTER_SWAY "\u{100150}" "recorder/pointer-sway";
    POINTER_BOUNCE "\u{100151}" "recorder/pointer-bounce";
    POINTER_LOOP "\u{100152}" "recorder/pointer-loop";
    CLICK_NONE "\u{100153}" "recorder/click-none";
    CLICK_RIPPLE "\u{100154}" "recorder/click-ripple";
    CLICK_SPOTLIGHT "\u{100155}" "recorder/click-spotlight";
    CLICK_BURST "\u{100156}" "recorder/click-burst";
    CLICK_RINGS "\u{100157}" "recorder/click-rings";
    DURATION "\u{100158}" "recorder/duration";
    OPACITY "\u{100159}" "recorder/opacity";
    CAMERA_CIRCLE "\u{10015a}" "recorder/camera-circle";
    CAMERA_ROUNDED "\u{10015b}" "recorder/camera-rounded";
    CAMERA_SIZE "\u{10015c}" "recorder/camera-size";
    CAMERA_MIRROR "\u{10015d}" "recorder/camera-mirror";
    CAMERA_CROP "\u{10015e}" "recorder/camera-crop";
    CROP_WIDTH "\u{10015f}" "recorder/crop-width";
    CROP_HEIGHT "\u{100160}" "recorder/crop-height";
    CAMERA_MOVE_X "\u{100161}" "recorder/camera-move-x";
    CAMERA_MOVE_Y "\u{100162}" "recorder/camera-move-y";
    CAMERA_MARGIN "\u{100163}" "recorder/camera-margin";
    /// What is behind you is out of focus around you.
    CAMERA_HALO "\u{1001c0}" "recorder/camera-halo";
    /// What it does with a zoom, and all of the frame.
    CAMERA_ZOOM "\u{100230}" "recorder/camera-zoom";
    CAMERA_SHRINK "\u{100231}" "recorder/camera-shrink";
    CAMERA_GROW "\u{100232}" "recorder/camera-grow";
    CAMERA_FULL "\u{100233}" "recorder/camera-full";
    /// What is behind you: as it was, out of focus, or gone.
    CAMERA_ROOM "\u{100240}" "recorder/camera-room";
    CAMERA_ROOM_BLUR "\u{100241}" "recorder/camera-room-blur";
    CAMERA_ROOM_NONE "\u{100242}" "recorder/camera-room-none";
    CAMERA_REPLACE "\u{100164}" "recorder/camera-replace";
    CAPTIONS_MODEL "\u{100165}" "recorder/captions-model";
    CAPTIONS_LANGUAGE "\u{100166}" "recorder/captions-language";
    /// Captions in a file of their own.
    CAPTIONS_FILE "\u{100260}" "recorder/captions-file";
    /// Where they are in the picture.
    CAPTIONS_TOP "\u{100261}" "recorder/captions-top";
    CAPTIONS_MIDDLE "\u{100262}" "recorder/captions-middle";
    CAPTIONS_BOTTOM "\u{100263}" "recorder/captions-bottom";
    /// Said in one language, written in another.
    CAPTIONS_TRANSLATE "\u{100264}" "recorder/captions-translate";
    ENTRANCE_FADE "\u{100167}" "recorder/entrance-fade";
    ENTRANCE_RISE "\u{100168}" "recorder/entrance-rise";
    ENTRANCE_POP "\u{100169}" "recorder/entrance-pop";
    /// What the words of a caption do as they are said: nothing, the one being
    /// said is on a color, or they come one by one.
    WORDS_WHOLE "\u{100250}" "recorder/words-whole";
    WORDS_MARK "\u{100251}" "recorder/words-mark";
    WORDS_BUILD "\u{100252}" "recorder/words-build";
    CAPTION_ADD "\u{100253}" "recorder/caption-add";
    FONT "\u{10016a}" "recorder/font";
    TEXT_SIZE "\u{10016b}" "recorder/text-size";
    BLUR_STRENGTH "\u{10016c}" "recorder/blur-strength";
    FORMAT_MP4 "\u{10016d}" "recorder/format-mp4";
    FORMAT_GIF "\u{10016e}" "recorder/format-gif";
    EXPORT_SIZE "\u{10016f}" "recorder/export-size";
    FRAME_RATE "\u{100170}" "recorder/frame-rate";
    QUALITY "\u{100171}" "recorder/quality";
    LOOP "\u{100172}" "recorder/loop";
    SMALLER "\u{100173}" "recorder/smaller";
    SAVE_TO "\u{100174}" "recorder/save-to";
    WATCH "\u{100175}" "recorder/watch";
    IMPORT "\u{100176}" "recorder/import";
    RECORDING_OPEN "\u{100177}" "recorder/recording-open";
    FOLDER "\u{100178}" "recorder/folder";
    FOLDER_OPEN "\u{100179}" "recorder/folder-open";
    SEARCH "\u{10017a}" "recorder/search";
    SORT "\u{10017b}" "recorder/sort";
    RENAME "\u{10017c}" "recorder/rename";
    DROP "\u{10017d}" "recorder/drop";
    DOWNLOAD "\u{10017e}" "recorder/download";
    FULLSCREEN "\u{10017f}" "recorder/fullscreen";
    FULLSCREEN_EXIT "\u{100180}" "recorder/fullscreen-exit";
    KEYS "\u{100181}" "recorder/keys";
    MENU "\u{100182}" "recorder/menu";
    CLOSE "\u{100183}" "recorder/close";
    CHECK "\u{100184}" "recorder/check";
    RESET "\u{100185}" "recorder/reset";
    /// What is behind the voice, and how much of it goes.
    NOISE "\u{100190}" "recorder/noise";
    NOISE_STRENGTH "\u{100191}" "recorder/noise-strength";
    /// The picture is blurred while a zoom moves it.
    ZOOM_BLUR "\u{100210}" "recorder/zoom-blur";
    /// Always the arrow, whatever is under it.
    POINTER_FIXED "\u{100211}" "recorder/pointer-fixed";
    // U+100220 to 22F: the timeline.
    /// The part of a wave where nothing is heard, cut out of it.
    SILENCES "\u{100220}" "recorder/silences";
    /// What is left at each side of a voice.
    SILENCE_AIR "\u{100221}" "recorder/silence-air";
    /// A picture, and the cold that keeps it.
    FREEZE "\u{100222}" "recorder/freeze";
    /// The picture that is looked at, and what is sharp of it.
    PREVIEW "\u{100223}" "recorder/preview";
    // What goes out, and the library.
    RANGE "\u{1002b0}" "recorder/range";
    MARK_IN "\u{1002b1}" "recorder/mark-in";
    MARK_OUT "\u{1002b2}" "recorder/mark-out";
    MARK_NONE "\u{1002b3}" "recorder/mark-none";
    WEIGHT "\u{1002b4}" "recorder/weight";
    COPY_FILE "\u{1002b5}" "recorder/copy-file";
    EXPORTED "\u{1002b6}" "recorder/exported";
    MOVE_TO "\u{1002b7}" "recorder/move-to";
    DATE "\u{1002b8}" "recorder/date";
    QUEUE "\u{1002b9}" "recorder/queue";
    SELECT_ALL "\u{1002ba}" "recorder/select-all";
    // U+100280 to U+10028F: the keys that were pressed, in the video.
    PRESSED "\u{100280}" "recorder/pressed";
    PRESSED_DROP "\u{100281}" "recorder/pressed-drop";
    /// Where they go on it.
    PRESSED_TOP_LEFT "\u{100282}" "recorder/pressed-top-left";
    PRESSED_TOP "\u{100283}" "recorder/pressed-top";
    PRESSED_TOP_RIGHT "\u{100284}" "recorder/pressed-top-right";
    PRESSED_BOTTOM_LEFT "\u{100285}" "recorder/pressed-bottom-left";
    PRESSED_BOTTOM "\u{100286}" "recorder/pressed-bottom";
    PRESSED_BOTTOM_RIGHT "\u{100287}" "recorder/pressed-bottom-right";
    // U+100300 on (settings/): the identity of each feature, for all of the shell, and the settings.
    /// The bar on an edge of the screen: its two ends, and the notch deeper between them.
    BAR_TOP "\u{100300}" "settings/bar-top";
    BAR_LEFT "\u{100301}" "settings/bar-left";
    BAR_RIGHT "\u{100302}" "settings/bar-right";
    /// The top edge of the screen and the notch that hangs from it.
    NOTCH "\u{100303}" "settings/notch";
    /// Three apps on their shelf, the one under the pointer bigger.
    DOCK "\u{100304}" "settings/dock";
    /// The ghost on the current one, among the others.
    WORKSPACES "\u{100305}" "settings/workspaces";
    TILING "\u{100306}" "settings/tiling";
    WINDOWS "\u{100307}" "settings/windows";
    /// The panel that hangs from the edge, with its tiles.
    DASHBOARD "\u{100308}" "settings/dashboard";
    /// The search over the list of apps.
    LAUNCHER "\u{100309}" "settings/launcher";
    /// All the windows at once, and the one in use.
    OVERVIEW "\u{10030a}" "settings/overview";
    /// A look that is kept, over another one.
    PRESETS "\u{10030b}" "settings/presets";
    THEME "\u{10030c}" "settings/theme";
    PALETTE "\u{10030d}" "settings/palette";
    NIGHT_LIGHT "\u{10030e}" "settings/night-light";
    WALLPAPERS "\u{10030f}" "settings/wallpapers";
    RECORDER "\u{100310}" "settings/recorder";
    /// Its apps, and the arrow the others wait behind.
    TRAY "\u{100311}" "settings/tray";
    /// A window on its way.
    ANIMATIONS "\u{100312}" "settings/animations";
    OTHER "\u{100314}" "settings/other";
    BAR_BOTTOM "\u{100315}" "settings/bar-bottom";
    /// `notch.place`: the same gap at both sides of the notch, wherever it ends up.
    BAR_TOP_EVEN "\u{100316}" "settings/bar-top-even";
    BAR_LEFT_EVEN "\u{100317}" "settings/bar-left-even";
    BAR_RIGHT_EVEN "\u{100318}" "settings/bar-right-even";
    /// The notch on the middle line, whatever the ends.
    BAR_TOP_CENTER "\u{100319}" "settings/bar-top-center";
    BAR_SIDE_CENTER "\u{10031a}" "settings/bar-side-center";
    /// `dock.length`.
    DOCK_SHORT "\u{10031c}" "settings/dock-short";
    DOCK_WHOLE_EDGE "\u{10031d}" "settings/dock-whole-edge";
    /// What is under the icon of an open app.
    MARK_DASHES "\u{10031e}" "settings/mark-dashes";
    MARK_DOTS "\u{10031f}" "settings/mark-dots";
    MARK_LINE "\u{100320}" "settings/mark-line";
    /// A click on the app in use.
    NEXT_WINDOW "\u{100321}" "settings/next-window";
    MINIMIZE "\u{100322}" "settings/minimize";
    PREVIEWS "\u{100323}" "settings/previews";
    /// `notch.place`: the two ends as long as each other.
    BAR_TOP_SYM "\u{100325}" "settings/bar-top-sym";
    BAR_LEFT_SYM "\u{100326}" "settings/bar-left-sym";
    BAR_RIGHT_SYM "\u{100327}" "settings/bar-right-sym";
    /// Signs the font has too, drawn here so that all the categories move.
    WIFI "\u{100328}" "settings/wifi";
    BLUETOOTH "\u{100329}" "settings/bluetooth";
    BELL "\u{10032a}" "settings/bell";
    KEYBOARD "\u{10032b}" "settings/keyboard";
    ENERGY "\u{10032c}" "settings/energy";
    // The bar, its islands and what opens from them. U+100400 to U+1004FF.
    /// How much the laptop gives: a leaf, scales, a rocket.
    PROFILE_QUIET "\u{100400}" "bar/profile-quiet";
    PROFILE_BALANCED "\u{100401}" "bar/profile-balanced";
    PROFILE_FAST "\u{100402}" "bar/profile-fast";
    /// The battery is charged up to a mark, or this once to its top.
    CHARGE_LIMIT "\u{100403}" "bar/charge-limit";
    CHARGE_FULL "\u{100404}" "bar/charge-full";
    BATTERY_HEALTH "\u{100405}" "bar/battery-health";
    /// The watts the processor and the graphics may take.
    POWER_LIMITS "\u{100406}" "bar/power-limits";
    /// Back to the curves of the fans the laptop came with.
    CURVES_FACTORY "\u{100407}" "bar/curves-factory";
    KEY_LIGHT "\u{100408}" "bar/key-light";
    /// Views of the metrics, and since when the laptop is on.
    SENSORS "\u{100409}" "bar/sensors";
    PROCESSES "\u{10040a}" "bar/processes";
    UPTIME "\u{10040b}" "bar/uptime";
    /// The popup of the sound, the light and the screens.
    CONTROLS_PANEL "\u{10040e}" "bar/controls";
    VPN "\u{10040f}" "bar/vpn";
    VPN_OFF "\u{100410}" "bar/vpn-off";
    UPDATES "\u{100411}" "bar/updates";
    /// What of the system has a new version: the desktop, what all stands on.
    CORE_DESKTOP "\u{100412}" "bar/core-desktop";
    CORE_BASE "\u{100413}" "bar/core-base";
    /// Sessions of Claude Code, and one with a command still running.
    CLAUDE "\u{100414}" "bar/claude";
    CLAUDE_BACKGROUND "\u{100415}" "bar/claude-background";
    POMODORO "\u{100416}" "bar/pomodoro";
    /// Where it sounds: the laptop itself, or a screen.
    SOUND_LAPTOP "\u{100417}" "bar/sound-laptop";
    SOUND_SCREEN "\u{100418}" "bar/sound-screen";
    // U+100500 on: the dashboard, the tools, the dock, the launcher, the power menu and the keys.
    /// How the machine is: its processor, its memory, its sensors.
    SYSTEM "\u{100500}" "dash/system";
    ROG "\u{100501}" "dash/rog";
    TASKS "\u{100502}" "dash/tasks";
    SHORTCUTS "\u{100503}" "dash/shortcuts";
    TOOLS "\u{100504}" "dash/tools";
    /// Copy the text there is on screen.
    READ_TEXT "\u{100505}" "dash/read-text";
    FOLDER_PICTURES "\u{100506}" "dash/folder-pictures";
    FOLDER_VIDEOS "\u{100507}" "dash/folder-videos";
    HIBERNATE "\u{100508}" "dash/hibernate";
    DOCK_PIN "\u{100509}" "dash/dock-pin";
    DOCK_UNPIN "\u{10050a}" "dash/dock-unpin";
    NEW_WINDOW "\u{10050b}" "dash/new-window";
    WEB_SEARCH "\u{10050c}" "dash/web-search";
    WALLPAPER_RANDOM "\u{10050d}" "dash/wallpaper-random";
    /// How a new wallpaper comes in.
    WALLPAPER_TRANSITION "\u{10050e}" "dash/wallpaper-transition";
    /// Signs the font has too, drawn here with their parts apart.
    HOME "\u{10050f}" "dash/home";
    COLOR_PICKER "\u{100510}" "dash/color-picker";
    LOCK "\u{100511}" "dash/lock";
    SUSPEND "\u{100512}" "dash/suspend";
    LOG_OUT "\u{100513}" "dash/log-out";
    RESTART "\u{100514}" "dash/restart";
    SHUT_DOWN "\u{100515}" "dash/shut-down";
    CLIPBOARD "\u{100516}" "dash/clipboard";
    EMOJI "\u{100517}" "dash/emoji";
    NOTES "\u{100518}" "dash/notes";
    CAFFEINE "\u{100519}" "dash/caffeine";
    GAME_MODE "\u{10051a}" "dash/game-mode";
    SETTINGS "\u{10051b}" "dash/settings";
    /// A broom on the floor, and the speck it is about to take away.
    CLEAR_ALL "\u{10051c}" "dash/clear-all";
}

const FIRST: char = '\u{100000}';

/// What is drawn for this text, if it is one of ours.
pub(super) fn find(text: &str) -> Option<&'static str> {
    text.starts_with(|c| c >= FIRST).then(|| ALL.iter().find(|i| i.0 == text)).flatten().map(|i| i.2)
}

/// The box of the drawings, and in it the one the centre lines of the
/// strokes at the edges make, which is fitted to whole pixels.
const GRID: f32 = 24.0;
const EDGE: f32 = 3.0;
const LIVE: f32 = GRID - 2.0 * EDGE;
const STROKE: f32 = 2.25;

/// How much of each pixel it covers at `size` px, in the middle of a box of
/// `w` x `h`. None: it is not one of ours.
pub(super) fn raster(text: &str, size: f32, room: (f32, f32)) -> Option<SwashImage> {
    still(find(text)?, size, room)
}

/// By itself a mask reaches a tenth past the lines of what it is on, less than
/// half a stroke in a small one: its edges would be cut. All of the box,
/// unless the file says how far.
fn tree(svg: &str) -> Result<usvg::Tree, usvg::Error> {
    if svg.contains("maskUnits") {
        return usvg::Tree::from_str(svg, &usvg::Options::default());
    }
    let svg = svg.replace("<mask ", r#"<mask maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24" "#);
    usvg::Tree::from_str(&svg, &usvg::Options::default())
}

/// The same of any drawing.
pub(super) fn still(svg: &str, size: f32, (w, h): (f32, f32)) -> Option<SwashImage> {
    let tree = tree(svg).ok()?;
    let mut pm = tiny_skia::Pixmap::new(w.ceil().max(1.0) as u32, h.ceil().max(1.0) as u32)?;
    resvg::render(&tree, fit(size, (w, h)), &mut pm.as_mut());
    Some(coverage(&pm))
}

/// The box from 3 to 21 in pixels: whole ones. With 16 the strokes are 2 px
/// wide and the grid they are on is the one of the pixels; one more or one
/// less and most are grey at a side, so those are 16 too. Two more would be
/// seen beside a glyph of the font.
fn live(size: f32) -> f32 {
    const SHARP: f32 = 16.0;
    let live = (size * LIVE / GRID).round().max(1.0);
    if (live - SHARP).abs() <= 1.0 { SHARP } else { live }
}

/// Where the grid goes in the box: the same for one that moves
/// (`icon_motion`), so that it ends on its still picture.
pub(super) fn fit(size: f32, room: (f32, f32)) -> tiny_skia::Transform {
    fit_to(live(size), room)
}

fn fit_to(live: f32, (w, h): (f32, f32)) -> tiny_skia::Transform {
    let k = live / LIVE;
    // A stroke of an odd number of pixels goes through the middle of one.
    let half = if (STROKE * k).round() as u32 % 2 == 1 { 0.5 } else { 0.0 };
    let from = |room: f32| ((room - live) / 2.0 - half - 0.5).ceil() + half - EDGE * k;
    tiny_skia::Transform::from_row(k, 0.0, 0.0, k, from(w), from(h))
}

/// How much of each pixel it covers in a square of `n`, `live` px from 3 to
/// 21 (None: what it is for `size`), to compare (`icon_shots::how_sharp`).
#[cfg(test)]
pub fn covers(text: &str, size: f32, live: Option<f32>, n: u32) -> Vec<u8> {
    let tree = tree(find(text).unwrap()).unwrap();
    let mut pm = tiny_skia::Pixmap::new(n, n).unwrap();
    resvg::render(&tree, fit_to(live.unwrap_or(self::live(size)), (n as f32, n as f32)), &mut pm.as_mut());
    coverage(&pm).data
}

pub(super) fn coverage(pm: &tiny_skia::Pixmap) -> SwashImage {
    let mut img = SwashImage::new();
    img.content = SwashContent::Mask;
    (img.placement.width, img.placement.height) = (pm.width(), pm.height());
    img.data = pm.pixels().iter().map(|p| p.alpha()).collect();
    img
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::element::{Color, Ellipsize, Font, FontWeight};
    use crate::ui::text::{TextEngine, TextSpec};

    #[test]
    fn each_one_has_its_name_and_its_place() {
        for (i, (code, file, svg)) in ALL.iter().enumerate() {
            assert!(code.chars().count() == 1 && *code >= "\u{100000}", "{file}");
            assert!(!ALL[..i].iter().any(|o| o.0 == *code || o.1 == *file), "{file} is twice");
            assert_eq!(find(code), Some(*svg));
        }
        assert!(find("\u{e4da}").is_none() && find("").is_none() && find("\u{10fffd}").is_none());
        // None is left in the folder, nor in the ones inside it.
        let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons"));
        let mut dirs = vec![root.to_owned()];
        while let Some(dir) = dirs.pop() {
            for path in std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path()) {
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "svg") {
                    let name = path.with_extension("");
                    let name = name.strip_prefix(root).unwrap().to_str().unwrap();
                    assert!(ALL.iter().any(|i| i.1 == name), "{name}.svg is not in the list");
                }
            }
        }
    }

    #[test]
    fn they_are_drawn_as_the_style_says() {
        let head = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.25" stroke-linecap="round" stroke-linejoin="round">"#;
        for (_, file, svg) in ALL {
            assert!(svg.starts_with(head), "{file}");
            for no in ["<text", "<style", "<image", "<use", "opacity", "Gradient"] {
                assert!(!svg.contains(no), "{file}: {no}");
            }
            // One color; black and white are of the masks.
            for paint in svg.split("fill=\"").skip(1).chain(svg.split("stroke=\"").skip(1)) {
                let paint = paint.split('"').next().unwrap();
                assert!(["none", "currentColor", "#fff", "#000"].contains(&paint), "{file}: {paint}");
            }
            let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).unwrap_or_else(|e| panic!("{file}: {e}"));
            assert_eq!((tree.size().width(), tree.size().height()), (GRID, GRID), "{file}");
        }
    }

    /// At the sizes and scales there are, and at any in between.
    #[test]
    fn they_stay_in_their_box_and_are_always_the_same() {
        for (code, file, _) in ALL {
            for size in [12.0, 14.0, 16.0, 18.0, 20.0, 64.0 / 3.0, 24.0, 25.0, 88.0 / 3.0, 32.0, 44.0, 96.0] {
                let n = f32::ceil(size);
                let img = raster(code, size, (n, n)).unwrap();
                let ink = img.data.iter().map(|a| f32::from(*a)).sum::<f32>() / 255.0;
                assert!(ink > size * size * 0.03, "{file} at {size} is almost nothing");
                // With a border, to see what goes out (more than a rounding).
                let wide = n as usize + 8;
                let around = raster(code, size, (n + 8.0, n + 8.0)).unwrap();
                let out = |i: usize| i < 4 || i >= wide - 4;
                let cut = around.data.iter().enumerate().any(|(i, a)| *a > 16 && (out(i % wide) || out(i / wide)));
                assert!(!cut, "{file} at {size} is cut");
                assert_eq!(img.data, raster(code, size, (n, n)).unwrap().data);
            }
        }
    }

    /// A straight line at the edge has no grey beside it where the bar is used.
    #[test]
    fn straight_lines_are_sharp_at_the_scale_of_the_laptop() {
        let img = raster(DISPLAY, 16.0 * 4.0 / 3.0, (22.0, 22.0)).unwrap();
        let row: Vec<u8> = img.data[8 * 22..9 * 22].to_vec();
        let mut wanted = [0u8; 22];
        for x in [2, 3, 18, 19] {
            wanted[x] = 255;
        }
        assert_eq!(row, wanted);
    }

    /// The engine gives them the box of a glyph of the font, any color, and
    /// draws each one once.
    #[test]
    fn they_take_the_place_of_a_glyph() {
        let mut engine = TextEngine::new();
        let spec = |text, size| TextSpec { text, font: Font::Phosphor, size, weight: FontWeight::Normal, wrap: false, ellipsize: Ellipsize::None };
        for size in [14.0, 16.0, 64.0 / 3.0, 88.0 / 3.0] {
            assert_eq!(engine.measure(&spec(DISPLAY, size), None), engine.measure(&spec("\u{e4f6}", size), None));
            let red = Color::rgb(255, 0, 0);
            let first = engine.pixmap(&spec(DISPLAY, size), None, red, 0.0).unwrap();
            let (at, was) = (first.pixmap.data().as_ptr(), first.pixmap.clone());
            assert!(was.pixels().iter().all(|p| (p.red(), p.green(), p.blue()) == (p.alpha(), 0, 0)));
            assert!(was.pixels().iter().any(|p| p.alpha() > 180));
            let again = engine.pixmap(&spec(DISPLAY, size), None, red, 0.0).unwrap();
            assert_eq!(at, again.pixmap.data().as_ptr(), "it was kept");
            assert_eq!(was, TextEngine::new().pixmap(&spec(DISPLAY, size), None, red, 0.0).unwrap().pixmap);
        }
    }
}
