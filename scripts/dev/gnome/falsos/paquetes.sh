#!/bin/bash
# pacman, checkupdates, yay y sudo de mentiras para una sesión de prueba, con paquetes inventados:
#   PAQUETES=pocos FALSOS=1 sesion …                 al arrancar (si no, nada)
#   sesion NOMBRE corre …/falsos/paquetes.sh CASO    ya abierta; luego `cmd updates check`
# Casos: nada, pocos, muchos, aur, falla (los repos sí y el AUR no), falla-todo.
# `yay -Syu` pide una contraseña cualquiera y «actualiza» esta base, con su candado como pacman.
set -e
R=$XDG_RUNTIME_DIR; P=$R/paquetes
case $R in */gnome-sesion/*/run|/tmp/nbh-*) ;; *) echo "no es una sesión de prueba: $R"; exit 1;; esac
mkdir -p "$P/db/local" "$R/bin"

pocos() { cat <<X
biblioteca 2.6.3-1 -> 2.6.4-1
editor 1:48.6-1 -> 1:48.7-1
git 1.0.1-1 -> 2.0.0-1
glibc 1.44-1 -> 1.44-2
gnome-shell 1:51.1-1 -> 1:51.2-1
juego 1:8.1.0-1 -> 1:8.1.0-2
linux 1.3.9.arch1-1 -> 1.3.10.arch1-1
mutter 51.1-1 -> 51.2-1
nvidia-open 100.44-3 -> 100.51-1
visor 5.88-1 -> 5.89-1
X
}
aur() { cat <<X
algo-bin 19.9903.1-1 -> 20.3155.1-1 [17m]
otra-extension-git 80.r20.g0123abcd-1 -> latest-commit [32d1h]
yay 1.1.0-1 -> 1.1.1-1 [3d13h]
un-navegador-bin 1.27.1b-1 -> 1.28b-1 [1d]
X
}
muchos() { pocos; for i in $(seq 60); do echo "haskell-lib$i 1.$i.0-1 -> 1.$i.0-2"; echo "python-mod$i 3.$i.1-1 -> 3.$((i + 1)).0-1"; done; }
rm -f "$P/falla-repos" "$P/falla-aur"
case $1 in
nada) r=; a=;;
pocos) r=$(pocos); a=$(aur);;
muchos) r=$(muchos); a=$(aur);;
aur) r=; a=$(aur);;
falla|falla-todo)
    r=$(pocos); a=
    echo ' -> request failed: Get "https://aur.archlinux.org/rpc?v=5": dial tcp: lookup aur.archlinux.org: Temporary failure in name resolution' > "$P/falla-aur"
    [ "$1" = falla ] || echo '==> ERROR: Cannot fetch updates' > "$P/falla-repos";;
*) sed -n 2,7p "$0"; exit 2;;
esac
printf '%s' "${r:+$r
}" > "$P/repos"; printf '%s' "${a:+$a
}" > "$P/aur"
while read -r n v _; do [ -z "$n" ] || mkdir -p "$P/db/local/$n-$v"; done < <(cat "$P/repos" "$P/aur")
mkdir -p "$P/db/local/algo-1.0-1"

cat > "$R/bin/checkupdates" <<'X'
#!/bin/sh
P=$XDG_RUNTIME_DIR/paquetes; echo "checkupdates $* db=$CHECKUPDATES_DB" >> "$XDG_RUNTIME_DIR/falsos.log"
sleep "${TARDA:-.4}"
[ -s "$P/falla-repos" ] && { cat "$P/falla-repos" >&2; exit 1; }
[ -s "$P/repos" ] || exit 2
cat "$P/repos"
X
cat > "$R/bin/pacman-conf" <<'X'
#!/bin/sh
echo "$XDG_RUNTIME_DIR/paquetes/db/"
X
cat > "$R/bin/pacman" <<'X'
#!/bin/sh
echo "pacman $*" >> "$XDG_RUNTIME_DIR/falsos.log"
X
cp "$R/bin/pacman" "$R/bin/sudo"
cat > "$R/bin/yay" <<'X'
#!/bin/bash
P=$XDG_RUNTIME_DIR/paquetes; echo "yay $*" >> "$XDG_RUNTIME_DIR/falsos.log"
case $1 in
-Qua) [ -s "$P/falla-aur" ] && { cat "$P/falla-aur" >&2; exit 1; }; cat "$P/aur"; exit 0;;
-Syu) ;;
*) exit 1;;
esac
echo ":: yay de mentiras"; read -rsp "[sudo] password for nadie: " _; echo
for lista in repos aur; do
    : > "$P/db/db.lck"
    while read -r n v _ w _; do
        [ -z "$n" ] || { echo "upgrading $n"; mv "$P/db/local/$n-$v" "$P/db/local/$n-$w"; sleep .02; }
    done < "$P/$lista"
    : > "$P/$lista"; rm "$P/db/db.lck"; sleep 1
done
X
chmod +x "$R/bin/checkupdates" "$R/bin/pacman-conf" "$R/bin/pacman" "$R/bin/sudo" "$R/bin/yay"
