-- Minimal Hyprland config for the headless tests (scripts/dev/hypr-run, and scripts/dev/hypr/sesion
-- without a bar).
-- Independent from the user's dotfiles. Hyprland 0.57 only reads Lua configs.
hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 1 })

hl.config({
    misc = {
        disable_hyprland_logo = true,
        disable_splash_rendering = true,
        force_default_wallpaper = 0,
        disable_watchdog_warning = true,
        disable_xdg_env_checks = true,
    },
    ecosystem = {
        no_update_news = true,
        no_donation_nag = true,
    },
    animations = { enabled = false },
    cursor = { invisible = true },
    decoration = { rounding = 0 },
    general = { gaps_in = 0, gaps_out = 0, border_size = 0 },
    -- No Xwayland: it looks for a free X display and once took the user's :0.
    xwayland = { enabled = false },
})
