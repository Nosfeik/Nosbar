nosbar = { bin = @bin@ }
-- What the binds are called, in the bar's language.
local function say(es, en) return @es@ and es or en end
-- Only counts with `ecosystem.enforce_permissions`: it would ask at every capture.
hl.permission({ binary = @real@, type = "screencopy", mode = "allow" })

-- ------------------------------------------------------------ the shortcuts

-- The bar is up: something of it is on a screen.
function nosbar.here()
    for _, layer in ipairs(hl.get_layers()) do
        if layer.namespace:sub(1, 7) == "nosbar-" then return true end
    end
    return false
end

-- Its words through the event socket, with no process in between; or with
-- one if it is not up, and that brings it back, its supervisor included.
function nosbar.bar(words)
    return function()
        if nosbar.here() then
            hl.dispatch(hl.dsp.event("nosbar " .. words))
        else
            hl.exec_cmd(nosbar.bin .. " " .. words .. " || exec " .. nosbar.bin .. " session")
        end
    end
end

function nosbar.bind(keys, run, name, how)
    how = how or {}
    how.description = name
    hl.bind(keys, run, how)
end

-- The page of the shortcuts shows what a key does instead of doing it: a
-- submap with nothing in it while it is open. If the bar goes away meanwhile
-- the shortcuts come back by themselves.
hl.define_submap("nosbar-mute", function()
    hl.bind("SUPER + Escape", hl.dsp.submap("reset"))
end)
local watch
function nosbar.mute(on)
    if watch then watch:set_enabled(false) end
    watch = on and hl.timer(function()
        if not nosbar.here() then nosbar.mute(false) end
    end, { timeout = 1000, type = "repeat" })
    hl.dispatch(hl.dsp.submap(on and "nosbar-mute" or "reset"))
end

-- ------------------------------------------------------------ windows

local minimized = "special:nosbar-min"
local order = {}

function nosbar.minimize()
    local w = hl.get_active_window()
    if not w then return end
    order[#order + 1] = w.address
    hl.dispatch(hl.dsp.window.move({ window = w, workspace = minimized, follow = false }))
end

-- The last one that was minimized, here.
function nosbar.restore()
    local there = {}
    for _, w in ipairs(hl.get_windows()) do
        if w.workspace and w.workspace.name == minimized then
            there[w.address] = w
            there.any = there.any or w
        end
    end
    local w
    while not w and #order > 0 do w = there[table.remove(order)] end
    w = w or there.any
    local here = hl.get_active_workspace()
    if w and here then
        hl.dispatch(hl.dsp.window.move({ window = w, workspace = here, follow = false }))
        hl.dispatch(hl.dsp.focus({ window = w }))
    end
end

-- Alt+Tab, by who had the focus last. While the modifier is held the list
-- stays as it was, and only the one it stops at counts as used: the next
-- Alt+Tab goes back to where this one started.
local used = {}
local turn

local function use(address)
    for i, a in ipairs(used) do
        if a == address then
            table.remove(used, i)
            break
        end
    end
    table.insert(used, 1, address)
end
hl.on("window.active", function(w)
    if w and not turn then use(w.address) end
end)
hl.on("window.destroy", function(w)
    if not w then return end
    for i, a in ipairs(used) do
        if a == w.address then return table.remove(used, i) end
    end
end)

local function let_go()
    if not turn then return end
    turn.keys:remove()
    if turn.all[turn.at + 1] then use(turn.all[turn.at + 1]) end
    turn = nil
end

-- The keycodes of both Alt and both Super. Only heard here, and only while
-- the windows go round: nothing of it leaves Hyprland.
local held = { [64] = true, [108] = true, [133] = true, [134] = true }

function nosbar.recent(step, same)
    if turn and turn.same ~= same then let_go() end
    if not turn then
        local active = hl.get_active_window()
        local place, all = {}, {}
        for i, a in ipairs(used) do place[a] = i end
        for _, w in ipairs(hl.get_windows()) do
            local away = w.workspace and w.workspace.name:sub(1, 8) == "special:"
            if w.mapped and not away and (not same or active and w.class == active.class) then
                all[#all + 1] = { w.address, place[w.address] or 1000 + w.focus_history_id }
            end
        end
        table.sort(all, function(a, b) return a[2] < b[2] end)
        -- With nothing focused the first one is the next one.
        turn = { all = {}, at = active and 0 or -1, same = same }
        for i, w in ipairs(all) do turn.all[i] = w[1] end
        turn.keys = hl.on("input.keyboard.key", function(code, _, state)
            if state == 0 and held[code] then let_go() end
        end)
    end
    if #turn.all == 0 then return let_go() end
    turn.at = (turn.at + step) % #turn.all
    local w = "address:" .. turn.all[turn.at + 1]
    hl.dispatch(hl.dsp.focus({ window = w }))
    hl.dispatch(hl.dsp.window.alter_zorder({ window = w, mode = "top" }))
end

-- What the layout of now has for "these two, the other way".
function nosbar.turn()
    local layout = hl.get_config("general.layout")
    if layout == "master" then
        hl.dispatch(hl.dsp.layout("swapwithmaster"))
    elseif layout == "scrolling" then
        hl.dispatch(hl.dsp.layout("consume_or_expel prev"))
    else
        hl.dispatch(hl.dsp.layout("togglesplit"))
    end
end

-- ------------------------------------------------------------ workspaces and monitors

local function panel(m)
    return m.name:match("^eDP") or m.name:match("^LVDS") or m.name:match("^DSI")
end

-- The last one with windows on this monitor.
function nosbar.last()
    local here, last = hl.get_active_monitor(), nil
    for _, w in ipairs(hl.get_workspaces()) do
        if w.id and w.id > 0 and w.monitor and here and w.monitor.name == here.name and (not last or w.id > last) then
            last = w.id
        end
    end
    return last
end

-- 1 to 5 on the main monitor, 6 to 10 on the other one. The main one is the
-- one of Ajustes, the laptop's or the first by name (services/places.rs). Of
-- the ones there are; before there is any, of the last ones there were.
function nosbar.split(inside, outside, main)
    local names, here, there = {}, nil, nil
    for _, m in ipairs(hl.get_monitors()) do
        if m.name ~= "FALLBACK" then names[#names + 1] = m.name end
    end
    table.sort(names)
    for _, name in ipairs(names) do if name == main then here = name end end
    for _, name in ipairs(names) do if panel({ name = name }) then here = here or name end end
    here = here or (#names > 1 and names[1]) or nil
    for _, name in ipairs(names) do if name ~= here then there = there or name end end
    here, there = here or inside, there or outside
    for i = 1, 10 do
        local where = there and i > 5 and there or here
        if here and there then
            hl.workspace_rule({ workspace = tostring(i), monitor = where, default = i == 1 or i == 6 })
        end
    end
end

-- The speed of the touchpads alone: the one of `input` is the mice's.
function nosbar.touchpads(speed)
    for _, d in ipairs(hl.get_devices()) do
        if d.type == "pointer" and d.name:lower():find("touchpad") then
            (nosbar_ours or hl).device({ name = d.name, sensitivity = speed })
        end
    end
end

-- Lid down with another monitor on: the laptop's goes off. Alone, the
-- session sleeps (logind), and there is nothing to do here.
function nosbar.lid(down)
    local inside, others
    for _, m in ipairs(hl.get_monitors({ all = true })) do
        if panel(m) then inside = m.name elseif m.enabled then others = true end
    end
    if inside and (others or not down) then
        local rule = { output = inside, mode = "preferred", position = "auto", scale = "auto" }
        for k, v in pairs(nosbar.monitors[inside] or {}) do rule[k] = v end
        rule.disabled = down
        hl.monitor(rule)
    end
end

-- The ones that were turned off in Ajustes, in this same Hyprland: reading the
-- files again doesn't bring them back. Never the last one.
function nosbar.off(session, names)
    if os.getenv("HYPRLAND_INSTANCE_SIGNATURE") ~= session then return end
    for _, name in ipairs(names) do
        for _, m in ipairs(hl.get_monitors()) do
            if m.name ~= name and m.name ~= "FALLBACK" then
                hl.monitor({ output = name, disabled = true })
                break
            end
        end
    end
end

-- The last monitor that was on went away: the ones that were off come back.
function nosbar.lit()
    local all = hl.get_monitors({ all = true })
    for _, m in ipairs(all) do
        if m.enabled and m.name ~= "FALLBACK" then return end
    end
    for _, m in ipairs(all) do
        if m.name ~= "FALLBACK" then
            local rule = { output = m.name, mode = "preferred", position = "auto", scale = "auto" }
            for k, v in pairs(nosbar.monitors[m.name] or {}) do rule[k] = v end
            rule.disabled, rule.mirror = false, ""
            hl.monitor(rule)
        end
    end
end

-- ------------------------------------------------------------ what never changes

-- What is seen until the bar draws the wallpaper: its color, left there by it.
local color = "rgb(181e36)"
local file = io.open((os.getenv("XDG_CACHE_HOME") or (os.getenv("HOME") or "") .. "/.cache") .. "/bar-daemon/wallpaper-color")
if file then
    color = (file:read("a") or ""):match("^rgb%(%x%x%x%x%x%x%)$") or color
    file:close()
end

hl.config({
    misc = {
        background_color = color,
        disable_hyprland_logo = true,
        disable_splash_rendering = true,
        force_default_wallpaper = 0,
        -- A lockscreen that crashed can be put back.
        allow_session_lock_restore = true,
        mouse_move_enables_dpms = true,
        key_press_enables_dpms = true,
        disable_hyprland_guiutils_check = true,
    },
    ecosystem = { no_update_news = true, no_donation_nag = true },
    -- What Hyprland says of a broken user.lua, off the bar.
    debug = { error_position = 1 },
    -- With nothing on that side the focus stays: it does not go to any other.
    general = { resize_on_border = true, no_focus_fallback = true },
    -- A bar made again does not go over a full screen window.
    layers = { allow_new_top_layers_over_existing_fullscreen = false },
    -- A window chosen with the keyboard or in the bar doesn't take the pointer
    -- with it; and the pointer only takes the focus when it gets to another one.
    cursor = { no_warps = true },
    input = { mouse_refocus = false },
    dwindle = { preserve_split = true },
    master = { new_status = "slave" },
    binds = { movefocus_cycles_fullscreen = false },
})

-- Nobody's window goes over all of it because it asks when it opens.
hl.window_rule({ name = "nosbar-maximize", match = { class = ".*" }, suppress_event = "maximize" })
-- What is dragged between X11 windows is one too, with no name.
hl.window_rule({
    name = "nosbar-xwayland-drag",
    match = { class = "^$", title = "^$", xwayland = true, float = true, fullscreen = false, pin = false },
    no_focus = true,
})
-- Its editors, as big as they ask: a tile is too small for them.
hl.window_rule({ name = "nosbar-editors", match = { class = "^nosbar-(editor|recorder)$" }, float = true, center = true })

-- What floats without anybody saying so. Called after the rules of the apps
-- (Ajustes → Ventanas): the file chooser of a browser is not one more window
-- of its workspace, and it is as big as a file chooser.
function nosbar.dialogs()
    local function float(name, match, more)
        -- Not on the workspace of its app: where the user is.
        local rule = { name = "nosbar-" .. name, match = match, float = true, center = not (more and more.move) or nil, workspace = "unset" }
        for key, value in pairs(more or {}) do rule[key] = value end
        hl.window_rule(rule)
    end
    -- By their title, in the languages of the bar; the dots, of the ones that end so.
    local function called(...) return { title = "^(" .. table.concat({ ... }, "|") .. ")(\\.\\.\\.|…)?$" } end

    -- The ones an app opens on top of its own window, whatever it is.
    float("modal", { modal = true })
    -- Who asks for a password or a permission, and the little windows of the scripts.
    float("prompts", { class = "^(hyprpolkitagent|polkit-gnome-authentication-agent-1|org\\.kde\\.polkit-kde-authentication-agent-1|pinentry(-.*)?"
        .. "|gcr-prompter|gcr-viewer|org\\.gnome\\.seahorse.*|nm-connection-editor|nm-applet|zenity|org\\.gnome\\.Zenity|yad)$" })
    float("little", called("Color Picker", "Selector de color", "Network", "Preferences", "Preferencias"))
    local files = { size = { "monitor_w * 0.65", "monitor_h * 0.70" } }
    float("portal", { class = "^(xdg-desktop-portal(-gtk|-gnome|-kde|-hyprland)?|org\\.freedesktop\\.impl\\.portal\\..*)$" }, files)
    float("files", called("Open Files?", "Open Folder", "Save File", "Save As", "(Select|Choose) (a )?(File|Folder)", "File (Upload|Download)"), files)
    float("archivos", called("Abrir archivos?", "Abrir carpeta", "Guardar archivo", "Guardar como", "(Seleccionar|Elegir) (un |una )?(archivo|carpeta)"), files)
    -- The little video of the browsers: on every workspace, in its corner.
    float("pip", called("Picture.in.[Pp]icture", "Imagen en imagen", "Imagen incrustada"), {
        pin = true,
        keep_aspect_ratio = true,
        size = { "monitor_w * 0.28", "monitor_h * 0.27" },
        move = { "monitor_w - window_w - 24", "monitor_h - window_h - 24" },
    })
end

-- With Super held a window goes by any part of it, as on GNOME.
hl.bind("SUPER + mouse:272", hl.dsp.window.drag(), { mouse = true, description = say("Mover ventana", "Move window") })
hl.bind("SUPER + mouse:273", hl.dsp.window.resize(), { mouse = true, description = say("Cambiar de tamaño", "Resize window") })
hl.bind("SUPER + mouse_down", nosbar.bar("workspace prev_on_output"), { description = say("Workspace anterior", "Previous workspace") })
hl.bind("SUPER + mouse_up", nosbar.bar("workspace next_on_output"), { description = say("Workspace siguiente", "Next workspace") })
hl.bind("switch:on:Lid Switch", function() nosbar.lid(true) end, { locked = true, description = say("Tapa cerrada", "Lid closed") })
hl.bind("switch:off:Lid Switch", function() nosbar.lid(false) end, { locked = true, description = say("Tapa abierta", "Lid open") })

-- The bar keeps the monitors as they were left.
hl.on("monitor.layout_changed", function() hl.dispatch(hl.dsp.event("nosbar-monitors")) end)
hl.on("monitor.removed", function() hl.timer(nosbar.lit, { timeout = 300, type = "oneshot" }) end)

hl.on("hyprland.start", function()
    if nosbar_started then return end
    nosbar_started = true
    -- The power button is the menu's while the bar is up: without somebody
    -- holding it, logind turns the machine off too.
    local hold = "systemd-inhibit --what=handle-power-key --who=nosbar --why='Power menu' "
    hl.exec_cmd("if " .. hold .. "true 2>/dev/null; then exec " .. hold .. nosbar.bin .. " session; else exec " .. nosbar.bin .. " session; fi")
    -- The portals started before this session have no idea of it, and then
    -- nothing can share the screen.
    hl.exec_cmd("dbus-update-activation-environment --systemd WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE HYPRLAND_INSTANCE_SIGNATURE XCURSOR_THEME XCURSOR_SIZE"
        .. "; systemctl --user restart xdg-desktop-portal-hyprland.service xdg-desktop-portal.service"
        .. "; systemctl --user start hyprpolkitagent.service"
        -- The user's apps last: they want all of that, and the tray.
        .. "; exec " .. nosbar.bin .. " session autostart")
end)
