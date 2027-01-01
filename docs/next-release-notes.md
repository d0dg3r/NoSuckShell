# NoSuckShell Next 0.1.0-alpha.1

The first preview of the Rust rewrite of NoSuckShell. It installs beside the current app, uses the command `nosuckshell-next`, and keeps its data in its own directory `NoSuckShell Next`. The SSH config stays the source of truth for hosts, so a host you change here also changes for the current app and for `ssh`.

## What works

- List, search, filter, and edit the hosts of the SSH config; favorites, tags, and saved views.
- SSH sessions through the system `ssh`, local sessions, and quick connect.
- Split workspace with resizable panes, and dropping a host on a pane.
- Broadcast of keyboard input and pastes to chosen sessions.
- Session view with selection, copy, sanitized paste, middle-click paste, mouse reporting, 1000 lines of scrollback, and input methods.
- Identity Store with encrypted keys.
- PROXMUX clusters, inventory, guest power actions, text consoles, and SPICE through an installed viewer.
- Hetzner Cloud projects, servers, and power actions.

## What is missing

- Saved workspaces and layouts, file panes, and SFTP.
- The graphical PROXMUX console, and the Hetzner SSH and console actions.
- Taking over data of the current app, encrypted backups, launch modes, additional windows, and the help screens.
- Font and scrollback settings.

## Known limits

- The packages are unsigned.
- The app is tested on Linux with Wayland. The macOS and Windows packages are built automatically and not tested by hand yet.
- PROXMUX is tested against a simulated cluster only.

## Requirements

An OpenSSH client. On Linux, middle-click paste also needs `wl-clipboard` (Wayland) or `xclip` (X11).
