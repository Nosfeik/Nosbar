# Installing nosbar

*[En español](INSTALADOR.md)*

nosbar runs on **GNOME 51** and on **Hyprland 0.57 or newer**, on x86_64. It does not run on any other desktop, and the installer tells you before touching anything. These are the distributions that have those versions (I use it on Arch):

| | GNOME | Hyprland |
|---|---|---|
| Arch and its derivatives | Yes | Yes |
| Debian testing | Yes | Yes |
| openSUSE Tumbleweed | Yes | Yes |
| Fedora 45 | Yes | Hyprland is not in its repositories |
| Ubuntu 26.10 | Yes | It has 0.56 |
| Debian 13, Ubuntu 26.04 | Their GNOME is older | Same |

## Building it

There are no packages: it is built on your machine. You need Rust and about 5 GB of free memory.

```bash
git clone https://github.com/Nosfeik/Nosbar ~/Nosbar
~/Nosbar/instalar
```

It opens a window. From the terminal, use `gnome/instalar.sh` or `hyprland/instalar.sh`. Both can be installed. To update, `git pull` and run it again.

| Option | What it does |
|---|---|
| `--ver` | Says what it would do, touching nothing |
| `--sin-compilar` | Uses the binary that is already in `shell/target/release` |
| `--ajuste=notch.bar_position=left` | Starts with a setting already in place. It can be repeated |
| `--sin-atajos` | GNOME keeps the shortcuts that collide. Only the one of GNOME has it |

When it finishes, log out and back in: GNOME only looks for new extensions when it starts. On Hyprland one thing does need root, the entry of the login screen, and it gives you the command.

## What it checks

Little is **required**: the desktop, `gjs`, `libxkbcommon`, `fontconfig` and tools that are almost always there. It does not go on without them.

What is **optional** comes with what each thing is for, like `gpu-screen-recorder` to record the screen or `tesseract` to copy the text of a screenshot. The bar works without them, only that part is missing.

What is required and missing comes with the name of its package in your distribution (Arch, Debian, Ubuntu, Fedora, openSUSE and those based on them). It installs none of it, nor the fonts: it only tells you.

## What it writes

Everything in your user: the binary in `~/.local/lib/nosbar`, the command `nosbar` in `~/.local/bin`, and the extension or the session. If something was already there, it is kept in `~/.local/state/nosbar`. Your nosbar settings are never overwritten. On GNOME it also turns off the extensions it duplicates and takes the shortcuts that collide, and gives those back too.

## Removing it

```bash
gnome/desinstalar.sh       # or hyprland/desinstalar.sh
```

Everything goes back to how it was. Your settings, notes and history stay in `~/.config/nosbar`, `~/.local/share/nosbar` and `~/.local/state/nosbar`. It also works from a TTY.
