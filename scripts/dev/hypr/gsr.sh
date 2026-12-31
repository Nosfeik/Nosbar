#!/bin/sh
# gpu-screen-recorder in a test session (bin/gpu-screen-recorder). From the portal's stream it is the real one, with
# the AMD card's node back in its place, for it and nobody else: it doesn't encode without it. A monitor by its name
# would be read from the card, and the monitors of the card are the REAL ones of this machine: never. There it is a
# drawn video, that pauses with nothing and ends with SIGINT like the real one.
echo "$(date +%s.%N) $*" >> "$T/gsr.args"
case " $* " in
*" -w portal "*)
    [ -s "$R/card-amd.name" ] || exec /usr/bin/gpu-screen-recorder "$@"
    exec unshare --user --map-current-user --mount --keep-caps sh -c 'mount --bind "$R/card-amd" "/dev/dri/$(cat "$R/card-amd.name")" && exec setpriv --ambient-caps -all --inh-caps -all /usr/bin/gpu-screen-recorder "$@"' sh "$@";;
esac
for a; do [ "$antes" = -o ] && salida=$a; antes=$a; done
trap '' USR2
ffmpeg -v error -y -re -f lavfi -i testsrc2=size=1280x800:rate=30 -c:v libx264 -preset ultrafast "$salida" &
hijo=$!
trap 'kill -INT $hijo' INT TERM
wait $hijo; wait $hijo
exit 0
