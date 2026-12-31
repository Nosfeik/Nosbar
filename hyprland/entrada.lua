-- The session "Hyprland (nosbar)" as the login screen opens it: its entry gives this file to Hyprland.
-- Put here by nosbar (hyprland/instalar.sh): what is changed in it is lost with the next update.
-- Yours is ~/.config/nosbar/hyprland/user.lua.
local home, config = os.getenv("HOME"), os.getenv("XDG_CONFIG_HOME")
if not config or config == "" then config = home .. "/.config" end
local main = config .. "/nosbar/hyprland/hyprland"

-- The session is in files that nosbar writes. Without them there would not be a single shortcut.
local there = io.open(main .. ".lua")
if there then
    there:close()
else
    os.execute("'" .. home .. "/.local/bin/nosbar' session config >/dev/null 2>&1")
end

-- What goes at the start is kept for the end: after a crash this file is read when Hyprland has already
-- started (rescate.sh), and "hyprland.start" does not come again.
local on, start = hl.on, {}
hl.on = function(event, run)
    if event ~= "hyprland.start" then return on(event, run) end
    start[#start + 1] = run
end
pcall(require, main)
hl.on = on

-- Once for each Hyprland, not every time it reads its config again.
local function go()
    local now = os.getenv("HYPRLAND_INSTANCE_SIGNATURE") or "1"
    if os.getenv("NOSBAR_STARTED") == now then return end
    hl.env("NOSBAR_STARTED", now)
    for _, run in ipairs(start) do run() end
end
if #hl.get_monitors() > 0 then go() else on("hyprland.start", go) end
