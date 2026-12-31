-- What a recording of nosbar needs from inside Hyprland: the clicks and the
-- keys, which no protocol tells, and its shortcuts, which are the programs'
-- when nothing is recorded. Put in with `hyprctl eval` when it starts
-- (services/hypr/grabadora.rs) and gone when it ends, or 5 seconds after
-- nosbar stops saying that it goes on.
--
-- It all goes to a pipe that nosbar holds: Hyprland's event socket can be
-- read by any program of the user, and there what is typed would be public.
local ID, PIPE, SHORTCUTS = ...
if nosbar_rec then nosbar_rec.stop() end

local out = io.open(PIPE, "w")
if not out then error("nosbar: no pipe") end
out:setvbuf("no")

local r = { id = ID, limit = os.time() + 5 }
local mine, listening, watch = {}, nil, nil

function r.stop()
    if out then out:close() end
    out = nil
    if listening then listening:remove() end
    listening = nil
    for _, b in ipairs(mine) do b:remove() end
    mine = {}
    if watch then watch:set_enabled(false) end
    watch = nil
    if nosbar_rec == r then nosbar_rec = nil end
end

-- Never more than the pipe takes: with nobody reading, it stops first.
local function say(line)
    if out and os.time() <= r.limit then out:write(line .. "\n") end
end

-- Nosbar goes on.
function r.live(id)
    if id ~= r.id then return false end
    r.limit = os.time() + 5
    return true
end

watch = hl.timer(function()
    if os.time() > r.limit then r.stop() end
end, { timeout = 2000, type = "repeat" })

for button = 272, 274 do
    for _, down in ipairs({ 1, 0 }) do
        mine[#mine + 1] = hl.bind("mouse:" .. button, function()
            local p = hl.get_cursor_pos()
            if p then say(("b %d %d %.2f %.2f"):format(button, down, p.x, p.y)) end
        end, { release = down == 0, non_consuming = true, transparent = true, ignore_mods = true, description = "nosbar" })
    end
end
for keys, what in pairs(SHORTCUTS) do
    mine[#mine + 1] = hl.bind(keys, function() say("c " .. what) end, { description = "nosbar rec " .. what })
end

-- The keys that write nothing, which are shortcuts on their own, as on GNOME:
-- Escape, Backspace, Tab, Enter, the F ones, the arrows and their neighbours,
-- Pause, Menu and Super. Not the ones of the keypad, that also write numbers.
local ALONE = {}
for _, code in ipairs({ @alone@ }) do ALONE[code] = true end

local function held(a, b)
    return hl.is_key_down(a) or hl.is_key_down(b)
end

-- What is typed in something that is not a window (the launcher, a dialog
-- that takes the whole keyboard) is not of the recording.
local function to_a_window()
    local w = hl.get_active_window()
    if not w then return false end
    -- Hyprland doesn't say which field is a password: the programs that ask
    -- for one or keep them are left out whole.
    local class = (w.class or ""):lower()
    for _, secret in ipairs({ "polkit", "pinentry", "askpass", "gcr%-prompter", "seahorse", "kwallet", "keepass", "bitwarden", "1password", "enpass", "proton%-?pass" }) do
        if class:find(secret) then return false end
    end
    for _, l in ipairs(hl.get_layers()) do
        if l.mapped and l.keyboard_interactivity == 1 then return false end
    end
    return true
end

-- "off", "shortcuts" (only `ALONE` and what has Ctrl, Alt or Super leaves
-- Hyprland) or "all".
function r.keys(mode)
    if listening then listening:remove() end
    listening = nil
    if mode ~= "shortcuts" and mode ~= "all" then return end
    listening = hl.on("input.keyboard.key", function(code, _, state)
        if state == 0 then return end
        local mods = (held("Control_L", "Control_R") and 4 or 0) + (held("Alt_L", "Alt_R") and 8 or 0) + (held("Super_L", "Super_R") and 64 or 0)
        if mods == 0 and mode ~= "all" and not ALONE[code] then return end
        if held("Shift_L", "Shift_R") then mods = mods + 1 end
        if hl.is_key_down("ISO_Level3_Shift") then mods = mods + 128 end
        if to_a_window() then say(("k %d %d %d"):format(code, mods, state)) end
    end)
end

nosbar_rec = r
