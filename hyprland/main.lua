-- Written by nosbar: don't change this file. Yours is user.lua, next to it.
--
-- nosbar.lua is the session, written again when a setting changes. If it is
-- broken, the last one that worked goes in its place; if that one is too, a
-- few keys to find the way out. A broken user.lua takes nothing else down.
local dir = @dir@
nosbar_ours, nosbar_user = nil, nil

local function session(name)
    -- Hyprland's own `require` says nothing of an error: only a file that
    -- ran to its last line gives this back.
    local ok, said = pcall(require, dir .. name)
    return ok and said == "nosbar"
end

nosbar_from = nil
for _, name in ipairs({ "nosbar", "nosbar-good" }) do
    if session(name) then
        nosbar_from = name
        break
    end
    -- What it did before breaking: two binds on a key would both run.
    hl.unbind("all")
end

if not nosbar_from then
    nosbar_from = "rescue"
    local bar = @bin@
    local terminal = "for t in kitty foot alacritty ptyxis kgx gnome-terminal konsole xterm; do command -v $t >/dev/null && exec $t; done"
    hl.on("hyprland.start", function() hl.exec_cmd(bar .. " session") end)
    hl.bind("SUPER + Return", hl.dsp.exec_cmd(terminal))
    hl.bind("SUPER + D", hl.dsp.exec_cmd(bar .. " toggle app_launcher"))
    hl.bind("SUPER + Q", hl.dsp.window.close())
    hl.bind("SUPER + L", hl.dsp.exec_cmd(bar .. " lock || hyprlock"))
    hl.bind("CTRL + ALT + Delete", hl.dsp.exit())
    for i = 1, 10 do
        hl.bind("SUPER + " .. i % 10, hl.dsp.focus({ workspace = i }))
        hl.bind("SUPER + SHIFT + " .. i % 10, hl.dsp.window.move({ workspace = i }))
    end
end

-- user.lua has the last word, also over what the bar says while it runs. What
-- it sets is noted from here on, in its handlers and timers too, and the bar
-- speaks through `nosbar_ours`, which leaves that out.
local yours = {}
local ours = setmetatable({ force = hl.config }, { __index = hl })

-- `{ general = { gaps_in = 4 } }` and `{ ["general.gaps_in"] = 4 }` are the
-- same. A list is a value; what an option is under is noted as "part".
local function note(path, value)
    if type(value) == "table" and value[1] == nil then
        for key, inner in pairs(value) do note(path .. "." .. tostring(key), inner) end
        return
    end
    yours[path] = "all"
    for dot in path:gmatch("()%.") do
        local above = path:sub(1, dot - 1)
        yours[above] = yours[above] or "part"
    end
end

-- What is left of `options` without yours; nil if it is nothing.
local function rest(path, options)
    local left = {}
    for key, value in pairs(options) do
        local at = path .. "." .. key
        if yours[at] == "part" and type(value) == "table" and value[1] == nil then
            left[key] = rest(at, value)
        elseif not yours[at] then
            left[key] = value
        end
    end
    return next(left) ~= nil and left or nil
end

-- Hyprland says where a mistake is by who called it, and that is this file:
-- `call(...)` from the line of yours.
local me = debug.getinfo(1, "S").source
local function as_you(call, ...)
    local level = 2
    while (debug.getinfo(level, "S") or {}).source == me do level = level + 1 end
    local at = debug.getinfo(level, "Sl") or { source = "eval", currentline = 1 }
    return load(("\n"):rep(at.currentline - 1) .. "local call = ... return call(select(2, ...))", at.source)(call, ...)
end

local config, device = hl.config, hl.device
function hl.config(options)
    if type(options) == "table" then note("config", options) end
    return as_you(config, options)
end
function ours.config(options)
    local left = rest("config", options)
    if left then return config(left) end
end
function hl.device(spec)
    if type(spec) == "table" then note("device " .. tostring(spec.name), spec) end
    return as_you(device, spec)
end
function ours.device(spec)
    local left = rest("device " .. spec.name, spec)
    if left then
        left.name = spec.name
        return device(left)
    end
end

-- The ones that are one thing, by their name.
local function called(call, what)
    if type(what) ~= "table" then return call .. " " .. tostring(what) end
    local name = what.leaf or what.name
    if call == "gesture" then name = ("%s %s %s"):format(what.fingers, what.direction, what.mods or "") end
    return call .. " " .. tostring(name)
end
for _, call in ipairs({ "animation", "curve", "gesture", "layer_rule" }) do
    local say = hl[call]
    hl[call] = function(what, ...)
        local name = called(call, what)
        local new = not yours[name]
        yours[name] = "all"
        -- The bar adds its gesture later: "unset" is to have none, not a mistake.
        if call == "gesture" and new and nosbar_user == nil and type(what) == "table" and what.action == "unset" then return end
        return as_you(say, what, ...)
    end
    ours[call] = function(what, ...)
        if not yours[called(call, what)] then return say(what, ...) end
    end
end
nosbar_ours = ours

nosbar_user = pcall(require, dir .. "user")
