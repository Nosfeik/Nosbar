# Sourced by x-run, wl-run and hypr-run. Display :0 belongs to the user's real
# Xorg: no test server may take it. A nested Xwayland that did not find
# /tmp/.X0-lock once took :0 and unlinked /tmp/.X11-unix/X0, so the real bar
# could not start any more.
#
#   x0_guard_start   before anything is launched
#   x0_guard_end     after everything is stopped; fails loudly if X0 went away

X0_SOCK=/tmp/.X11-unix/X0
X0_LOCK=/tmp/.X0-lock
X0_HAD_SOCK=

x0_guard_start() {
    local who=$1
    if [ -S "$X0_SOCK" ] || [ -e "$X0_SOCK" ]; then
        X0_HAD_SOCK=1
        # Socket without lock: any X server looking for a free display would
        # think :0 is free and unlink the socket. Refuse to run.
        if [ ! -e "$X0_LOCK" ]; then
            echo "$who: $X0_SOCK exists but $X0_LOCK is missing; refusing to run (a test X server could take :0)" >&2
            return 1
        fi
    fi
    return 0
}

x0_guard_end() {
    local who=$1
    if [ -n "$X0_HAD_SOCK" ] && [ ! -e "$X0_SOCK" ]; then
        echo "$who: ERROR: $X0_SOCK was there before this run and is gone now; the real display :0 lost its socket" >&2
        return 1
    fi
    return 0
}
