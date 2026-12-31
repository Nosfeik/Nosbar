-- What `sesion` starts Hyprland with: the session file nosbar installs (or the
-- one in CONF), with what a test must not do turned off after it.
local start = {}
local on = hl.on
hl.on = function(event, f)
    -- The outputs are made after Hyprland is up; the session starts once they are there.
    if event == "hyprland.start" then start[#start + 1] = f else return on(event, f) end
end
function nosbar_prueba_arranca()
    for _, f in ipairs(start) do f() end
end

dofile(os.getenv("NBH_CONF"))
hl.on = on

hl.config({
    misc = {
        disable_hyprland_logo = true,
        disable_splash_rendering = true,
        force_default_wallpaper = 0,
        disable_watchdog_warning = true,
        disable_xdg_env_checks = true,
    },
    ecosystem = { no_update_news = true, no_donation_nag = true },
    -- No Xwayland: it looks for a free X display and once took the user's :0.
    xwayland = { enabled = false },
})

-- The window of the hidden host compositor: Hyprland only needs it for its GPU.
hl.monitor({ output = "WAYLAND-1", disabled = true })
-- Only until they are there: from then on what nosbar has kept of them counts, as in a real session.
local there = {}
for _, m in ipairs(hl.get_monitors({ all = true })) do there[m.name] = true end
for name, mode, pos, scale in os.getenv("NBH_MONS"):gmatch("(%S+) (%S+) (%S+) (%S+);") do
    if not (there[name] and nosbar and nosbar.monitors and nosbar.monitors[name]) then
        hl.monitor({ output = name, mode = mode, position = pos, scale = tonumber(scale) })
    end
end
