# Rust terminal widgets for interactive SSH sessions

Research for [GitHub issue 157](https://github.com/d0dg3r/NoSuckShell/issues/157). This note records primary-source facts a later decision can use. It does not choose a widget.

Question: which Rust terminal widgets can replace the current xterm.js pane for interactive SSH and local shells? Compare PTY I/O, resize, selection, Unicode, and embedding in a Rust desktop UI. Platforms: Linux, macOS, Windows. The GUI toolkit is not chosen yet.

Sources checked on 2026-12-31. Crate versions are the versions those pages reported that day.

## Current pane this research compares against

NoSuckShell today renders interactive sessions with xterm.js in the Tauri webview. [`docs/architecture.md`](../architecture.md) states that the terminal is [xterm.js](https://xtermjs.org/) in [`TerminalPane.tsx`](../../apps/desktop/src/components/TerminalPane.tsx), and that SSH runs as the system `ssh` binary in a PTY in [`session.rs`](../../apps/desktop/src-tauri/src/session.rs).

The Rust backend already owns PTY lifetime through [`portable-pty`](https://docs.rs/portable-pty/latest/portable_pty/). [`session.rs`](../../apps/desktop/src-tauri/src/session.rs) imports `portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtyPair, PtySize}` and resizes with `MasterPty::resize`. [`TerminalPane.tsx`](../../apps/desktop/src/components/TerminalPane.tsx) fits the xterm grid with `@xterm/addon-fit` and calls `resizeSession` with the resulting columns and rows.

A replacement therefore has two separable jobs:

1. Drive or attach to a PTY (spawn, read, write, resize).
2. Parse terminal output, keep a grid, handle selection and Unicode, and draw that grid inside whatever Rust UI toolkit is later chosen.

Some candidates cover both jobs. Others cover only the emulator core and leave drawing to the host.

## How to read the candidates

| Kind | Meaning in this note |
| --- | --- |
| Emulator core | Parses bytes, keeps a grid, exposes selection and resize. Drawing and widget embedding are the host's job. |
| Toolkit widget | A GUI widget that already draws a terminal inside one toolkit. |
| Full terminal app | A shipped desktop terminal. Useful as evidence of platform support, not as an embeddable widget unless the project publishes one. |
| Parser only | Decodes escape sequences. Grid, PTY, selection, and drawing stay elsewhere. |

## Candidate facts

### `alacritty_terminal`

**Kind:** emulator core plus its own PTY and I/O loop. Not a GUI widget.

The crate page describes it as a "Library for writing terminal emulators" ([docs.rs crate page](https://docs.rs/crate/alacritty_terminal/latest), [crate docs](https://docs.rs/alacritty_terminal/latest/alacritty_terminal/)). Version on docs.rs: **0.26.0**. License: Apache-2.0 ([published Cargo.toml](https://docs.rs/crate/alacritty_terminal/latest/source/Cargo.toml)). The git tree currently names **0.26.1-dev** ([`alacritty_terminal/Cargo.toml`](https://github.com/alacritty/alacritty/blob/master/alacritty_terminal/Cargo.toml)).

The crate docs list modules for `event_loop` ("The main event loop which performs I/O on the pseudoterminal"), `grid`, `selection`, `term`, and `tty` ([crate docs](https://docs.rs/alacritty_terminal/latest/alacritty_terminal/)).

**PTY I/O.** [`tty::new`](https://docs.rs/alacritty_terminal/latest/alacritty_terminal/tty/fn.new.html) creates a TTY from `Options` and a `WindowSize`. [`tty/mod.rs`](https://github.com/alacritty/alacritty/blob/master/alacritty_terminal/src/tty/mod.rs) selects a Unix module when the target is not Windows and a Windows module otherwise. The Windows module creates a ConPTY backend ([`tty/windows/mod.rs`](https://github.com/alacritty/alacritty/blob/master/alacritty_terminal/src/tty/windows/mod.rs)). The published crate depends on Unix `rustix-openpty` and Windows `windows-sys` console APIs ([Cargo.toml](https://github.com/alacritty/alacritty/blob/master/alacritty_terminal/Cargo.toml)).

**Resize.** [`WindowSize`](https://docs.rs/alacritty_terminal/latest/alacritty_terminal/event/struct.WindowSize.html) carries `num_lines`, `num_cols`, `cell_width`, and `cell_height`. [`OnResize::on_resize`](https://docs.rs/alacritty_terminal/latest/alacritty_terminal/event/trait.OnResize.html) is the PTY-side resize hook. [`Term::resize`](https://docs.rs/alacritty_terminal/latest/alacritty_terminal/term/struct.Term.html) resizes the terminal grid.

**Selection.** The [`selection` module](https://docs.rs/alacritty_terminal/latest/alacritty_terminal/selection/index.html) stores a grid selection. [`Term::selection_to_string`](https://docs.rs/alacritty_terminal/latest/alacritty_terminal/term/struct.Term.html) converts the active selection to a `String`. [`Term::renderable_content`](https://docs.rs/alacritty_terminal/latest/alacritty_terminal/term/struct.Term.html) returns the content a renderer needs.

**Unicode.** The crate depends on `unicode-width` ([Cargo.toml](https://github.com/alacritty/alacritty/blob/master/alacritty_terminal/Cargo.toml)). [`term/mod.rs`](https://github.com/alacritty/alacritty/blob/master/alacritty_terminal/src/term/mod.rs) uses `UnicodeWidthChar`, stores zero-width characters on a cell, and treats a width of 2 as a fullwidth cell.

**Embedding.** The crate draws nothing. A host must render `RenderableContent` in its own toolkit. Alacritty the application is a separate GPU terminal; its site lists BSD, Linux, macOS, and Windows, and Windows ConPTY from Windows 10 version 1809 ([alacritty.org](https://alacritty.org/), [crate README on docs.rs](https://docs.rs/crate/alacritty_terminal/latest)).

**Toolkit dependency:** none.

Existing Rust terminals already wrap this crate: COSMIC Term ([README](https://github.com/pop-os/cosmic-term/blob/master/README.md), [`Cargo.toml`](https://github.com/pop-os/cosmic-term/blob/master/Cargo.toml) depends on `alacritty_terminal` 0.26.0), Zed's unpublished `terminal` crate ([`crates/terminal/Cargo.toml`](https://github.com/zed-industries/zed/blob/main/crates/terminal/Cargo.toml), [`crates/terminal/src/alacritty.rs`](https://github.com/zed-industries/zed/blob/main/crates/terminal/src/alacritty.rs)), `iced_term`, and `egui_term` (below).

### WezTerm crates: `wezterm-term`, `portable-pty`, `mux`, `wezterm-gui`

**Kind:** `wezterm-term` is an emulator core. `portable-pty` is a PTY library. `mux` and `wezterm-gui` are WezTerm internals.

[`term/README.md`](https://github.com/wezterm/wezterm/blob/main/term/README.md) says `wezterm-term` provides escape-sequence parsing, keyboard and mouse input encoding, a screen-cell model with scrollback, sixel and iTerm2 images, OSC 8 hyperlinks, and cell attributes. The same README says the crate "does not provide any kind of gui, nor does it directly manage a PTY": the host supplies a `std::io::Write` and feeds bytes through `advance_bytes`. License: MIT.

[`Terminal::new`](https://github.com/wezterm/wezterm/blob/main/term/src/terminal.rs) takes a `TerminalSize`, configuration, program identity, and a writer used "to send input to the connected program". [`Terminal::advance_bytes`](https://github.com/wezterm/wezterm/blob/main/term/src/terminal.rs) accepts partial chunks.

**Publication.** [`term/Cargo.toml`](https://github.com/wezterm/wezterm/blob/main/term/Cargo.toml) names the package `wezterm-term` version `0.1.0` and points documentation at `https://docs.rs/wezterm-term`. On 2026-12-31, [docs.rs/wezterm-term](https://docs.rs/wezterm-term/latest/wezterm_term/) returned HTTP 404. [crates.io API for wezterm-term](https://crates.io/api/v1/crates/wezterm-term) returned HTTP 404. [Issue 6663](https://github.com/wezterm/wezterm/issues/6663) is an open request to publish the crate; Wez Furlong wrote that he would publish with no particular API-stability promise, and that the crate's primary purpose remains WezTerm. Third-party republishes exist, including [`tattoy-wezterm-term`](https://crates.io/crates/tattoy-wezterm-term). Those republishes are not the upstream crate.

**PTY I/O.** [`portable-pty`](https://docs.rs/portable-pty/latest/portable_pty/) is published (docs.rs version **0.9.0**) and "is part of wezterm". It opens a PTY, spawns a command on the slave, reads the master, and writes to the master. [`pty/src/lib.rs`](https://github.com/wezterm/wezterm/blob/main/pty/src/lib.rs) uses `unix::UnixPtySystem` on Unix and `win::conpty::ConPtySystem` on Windows. NoSuckShell already uses this crate in [`session.rs`](../../apps/desktop/src-tauri/src/session.rs).

**Resize.** [`MasterPty::resize`](https://docs.rs/portable-pty/latest/portable_pty/trait.MasterPty.html) updates kernel winsize and signals the child. [`TerminalState::resize`](https://github.com/wezterm/wezterm/blob/main/term/src/terminalstate/mod.rs) resizes primary and alternate screens and records pixel size and DPI. The model resize and the PTY resize are separate calls.

**Selection.** `wezterm-term` holds clipboard hooks (`Clipboard`, `ClipboardSelection`) in [`terminal.rs`](https://github.com/wezterm/wezterm/blob/main/term/src/terminal.rs). Mouse selection geometry used by the WezTerm GUI lives in [`wezterm-gui/src/selection.rs`](https://github.com/wezterm/wezterm/blob/main/wezterm-gui/src/selection.rs), which talks to `mux::pane::Pane`. That GUI crate is `publish = false` ([`wezterm-gui/Cargo.toml`](https://github.com/wezterm/wezterm/blob/main/wezterm-gui/Cargo.toml)). [`mux/Cargo.toml`](https://github.com/wezterm/wezterm/blob/main/mux/Cargo.toml) is also `publish = false`.

**Unicode.** [`term/Cargo.toml`](https://github.com/wezterm/wezterm/blob/main/term/Cargo.toml) depends on `finl_unicode`, `unicode-normalization`, and `wezterm-bidi`. [`terminalstate/mod.rs`](https://github.com/wezterm/wezterm/blob/main/term/src/terminalstate/mod.rs) stores a `unicode_version` taken from config.

**Embedding.** `wezterm-term` has no widget. The WezTerm GUI uses its own [`window`](https://github.com/wezterm/wezterm/blob/main/window/Cargo.toml) crate ("Cross platform window setup and render") and `wezterm-font`. The product site says WezTerm runs on Linux, macOS, Windows 10, FreeBSD, and NetBSD ([wezterm.org](https://wezterm.org/)). That statement is about the WezTerm application.

**Toolkit dependency:** `wezterm-term` and `portable-pty` have none. `wezterm-gui` depends on WezTerm's own window and font stack.

### GNOME VTE (`vte` / `vte4`) via GTK 4

**Kind:** toolkit widget. This is the only candidate in the required list that is already a complete terminal widget: PTY, parser, grid, selection, and drawing.

GNOME VTE's README says "VTE provides a virtual terminal widget for GTK applications" ([`README.md`](https://gitlab.gnome.org/GNOME/vte/-/raw/master/README.md)). The GTK 4 API index lists the library as Vte 3.91, version **0.78.2**, license LGPL-3.0-or-later, with classes `Pty` and `Terminal` ([Vte gtk4 index](https://gnome.pages.gitlab.gnome.org/vte/gtk4/)).

The Rust binding is [`vte4`](https://docs.rs/vte4/latest/vte4/) **0.10.0**, "safe Rust bindings for vte4 Gtk-4.0" ([crates.io](https://crates.io/crates/vte4), [GitLab vte4-rs](https://gitlab.gnome.org/World/Rust/vte4-rs)). It re-exports `gtk` and depends on `gtk4` ([crates.io dependency table](https://crates.io/crates/vte4)).

The similarly named Rust crate [`vte`](https://docs.rs/vte/latest/vte/) **0.15.0** is a different project: "Parser for implementing virtual terminal emulators". `alacritty_terminal` uses that parser ([Cargo.toml](https://github.com/alacritty/alacritty/blob/master/alacritty_terminal/Cargo.toml)). The parser crate does not provide a widget.

**PTY I/O.** VTE can own the child: [`vte_terminal_spawn_async`](https://gnome.pages.gitlab.gnome.org/vte/gtk4/method.Terminal.spawn_async.html) creates the `VtePty` and spawns the command. The host can also feed bytes: [`vte_terminal_feed`](https://gnome.pages.gitlab.gnome.org/vte/gtk4/method.Terminal.feed.html) "Interprets data as if it were data received from a child process". [`vte_terminal_feed_child`](https://gnome.pages.gitlab.gnome.org/vte/gtk4/class.Terminal.html) sends UTF-8 text to the child as keyboard input. The Rust `Terminal` binding exposes `feed`, `feed_child`, `spawn_async`, `set_pty`, and `pty` ([`vte4::Terminal`](https://docs.rs/vte4/latest/vte4/struct.Terminal.html)).

**Resize.** [`vte_terminal_set_size`](https://gnome.pages.gitlab.gnome.org/vte/gtk4/class.Terminal.html) changes rows and columns. [`vte_pty_set_size`](https://gnome.pages.gitlab.gnome.org/vte/gtk4/method.Pty.set_size.html) resizes the PTY window; on success the kernel sends `SIGWINCH` to the child process group. The `rewrap-on-resize` property rewraps contents, including scrollback, when width changes ([Terminal properties](https://world.pages.gitlab.gnome.org/Rust/vte4-rs/stable/latest/docs/vte4/struct.Terminal.html)).

**Selection.** [`vte_terminal_get_text_selected`](https://gnome.pages.gitlab.gnome.org/vte/gtk4/method.Terminal.get_text_selected.html) returns selected text as UTF-8. The widget can copy to clipboard and primary selection, paste clipboard or primary, and emit `selection-changed` ([class.Terminal](https://gnome.pages.gitlab.gnome.org/vte/gtk4/class.Terminal.html)). The Rust binding exposes `copy_clipboard_format`, `copy_primary`, `paste_clipboard`, `paste_primary`, and `paste_text` ([`vte4::Terminal`](https://docs.rs/vte4/latest/vte4/struct.Terminal.html)).

**Unicode.** Default encoding is UTF-8 when `set_encoding` is given `NULL` ([class.Terminal](https://gnome.pages.gitlab.gnome.org/vte/gtk4/class.Terminal.html)). The `cjk-ambiguous-width` property chooses narrow or wide cells for ambiguous-width characters ([Terminal properties](https://world.pages.gitlab.gnome.org/Rust/vte4-rs/stable/latest/docs/vte4/struct.Terminal.html)).

**Embedding and platforms.** The widget is a GTK 4 widget. GTK 4 itself documents GNU/Linux and Unix, Windows, and macOS ([GTK overview](https://docs.gtk.org/gtk4/overview.html), [GTK installations](https://www.gtk.org/docs/installations/index)). The gtk4-rs book has installation pages for [Linux](https://gtk-rs.org/gtk4-rs/stable/latest/book/installation_linux.html), [macOS](https://gtk-rs.org/gtk4-rs/stable/latest/book/installation_macos.html), and [Windows](https://gtk-rs.org/gtk4-rs/stable/latest/book/installation_windows.html). The gtk4 crate describes GTK 4 as "a multi-platform GUI toolkit" ([docs.rs gtk4](https://docs.rs/gtk4/latest/gtk4/)).

VTE's own build file is a separate fact from GTK's platform list. [`meson.build`](https://gitlab.gnome.org/GNOME/vte/-/raw/master/meson.build) special-cases `freebsd`, `darwin`, `netbsd`, and `openbsd`, and requires the Unix symbol `TIOCGWINSZ`. That file contains no `windows` host-system branch. [`src/pty.cc`](https://gitlab.gnome.org/GNOME/vte/-/blob/master/src/pty.cc) uses `posix_openpty()`. A later decision still needs a Windows VTE build check; these sources document a Unix PTY path.

**Toolkit dependency:** GTK 4, through `vte4` and `gtk4`.

### `iced_term`

**Kind:** toolkit widget for [Iced](https://github.com/iced-rs/iced).

[`iced_term` 0.8.0](https://crates.io/crates/iced_term) describes itself as a "Terminal emulator widget powered by ICED framework and alacritty terminal backend." The [README](https://github.com/Harzu/iced_term/blob/master/README.md) says the Iced API is unstable, the widget is under development, and it does not provide full terminal features. Listed features include PTY content rendering, multiple instances, keyboard and mouse input, custom bindings, resizing, scrolling, focusing, selecting, font and color changes, and hyperlinks. The README says the widget was tested on macOS, Linux, and Windows.

[`Cargo.toml`](https://github.com/Harzu/iced_term/blob/master/Cargo.toml) depends on `alacritty_terminal` 0.25.1 and `iced` 0.14.0. Iced's README lists Windows, macOS, Linux, and the Web, and says Iced is experimental ([iced README](https://github.com/iced-rs/iced/blob/master/README.md)). docs.rs reported Iced **0.14.0**.

**PTY I/O.** [`src/backend.rs`](https://github.com/Harzu/iced_term/blob/master/src/backend.rs) builds `alacritty_terminal::tty::Options`, calls `tty::new`, and starts `EventLoop`. Writes go through the Alacritty notifier. The widget therefore uses Alacritty's PTY, not the `portable-pty` session path NoSuckShell already has.

**Resize.** The same backend converts layout size and font cell size into columns and rows, then calls `OnResize` on the PTY notifier and `Term::resize`.

**Selection.** Mouse drag updates an `alacritty_terminal::selection::Selection`. `selectable_content` returns `Term::selection_to_string`. The view reads and writes the Iced clipboard ([`src/view.rs`](https://github.com/Harzu/iced_term/blob/master/src/view.rs)).

**Unicode.** Rendering uses Iced font measurement and Alacritty's grid. This research did not find a separate Unicode policy in the `iced_term` README beyond that backend.

**Toolkit dependency:** Iced 0.14.

A second Iced crate, [`iced_terminal` 0.2.1](https://crates.io/crates/iced_terminal), draws a `zeughaus_mux` `TerminalView` with wgpu. It is tied to the Zeughaus mux client model, not to a generic PTY pane.

### `egui_term`

**Kind:** toolkit widget for [egui](https://github.com/emilk/egui).

[`egui_term` 0.1.0](https://crates.io/crates/egui_term) is the only crates.io release (published 2025-04-24). Its [crates.io README](https://crates.io/api/v1/crates/egui_term/0.1.0/readme) lists the same feature set as `iced_term` and says the widget "tested on MacOS and Linux and is not tested on Windows." The git [README on master](https://github.com/Harzu/egui_term/blob/master/README.md) later says the widget was tested on macOS, Linux, and Windows. The git [`Cargo.toml`](https://github.com/Harzu/egui_term/blob/master/Cargo.toml) still versions the package `0.1.0`, depends on `alacritty_terminal` 0.26 and workspace `egui` 0.35. The published crate README still names egui 0.31.0 and alacritty_terminal 0.25.0.

**PTY I/O.** [`src/backend/mod.rs`](https://github.com/Harzu/egui_term/blob/master/src/backend/mod.rs) imports `alacritty_terminal::tty` and builds `tty::Options`, the same Alacritty PTY path as `iced_term`.

**Resize and selection.** The backend imports Alacritty `Dimensions`, `selection`, and `Term` types, matching the `iced_term` backend shape.

egui's README says eframe supports Web, Linux, Mac, Windows, and Android ([egui README](https://github.com/emilk/egui/blob/master/README.md)).

**Toolkit dependency:** egui.

A newer crate, [`egui_xterm` 0.3.0](https://crates.io/crates/egui_xterm), describes a clean-room egui 0.37 terminal with optional `portable-pty`. It was created 2026-11-21. This research did not treat its README claims as a substitute for reading its source.

### `rio-vt` (Rio terminal core)

**Kind:** emulator core, with an optional PTY driver. Rio the application is a separate desktop terminal.

[`rio-vt` docs](https://docs.rs/rio-vt/latest/rio_vt/) version **0.6.1** describe "Rio's embeddable terminal core": VT state machine, parser, grid, selection, search, PTY-facing event model, and color palette. The crate "carries no rendering, GPU, or font-shaping dependencies". [Rio's own rio-vt page](https://rioterm.com/docs/rio-vt) repeats that split and says images (Sixel, Kitty, iTerm2) are decoded by the core and surfaced as events.

[`rio-vt/Cargo.toml`](https://github.com/raphamorim/rio/blob/main/rio-vt/Cargo.toml) enables the `pty` feature by default. That feature pulls `teletypewriter` and `corcovado`. Headless embedders can turn `pty` off.

**PTY I/O.** [`teletypewriter`](https://docs.rs/teletypewriter/latest/teletypewriter/) **2.0.1** creates a pseudoterminal. Its [`lib.rs`](https://github.com/raphamorim/rio/blob/main/teletypewriter/src/lib.rs) uses a Unix module off Windows and a Windows module on Windows. The Windows module is labelled "Windows Pseudo Console (ConPTY)" and implements `set_winsize` ([`windows/mod.rs`](https://github.com/raphamorim/rio/blob/main/teletypewriter/src/windows/mod.rs)). The default `rio-vt` docs example feeds bytes with no PTY ([docs.rs rio-vt](https://docs.rs/crate/rio-vt/latest)).

**Resize.** [`Crosswords::resize`](https://github.com/raphamorim/rio/blob/main/rio-vt/src/crosswords/mod.rs) resizes the grid. The crate ships a `resize` example ([docs.rs crate page](https://docs.rs/crate/rio-vt/latest)). PTY winsize is `teletypewriter`'s `set_winsize`.

**Selection.** The [`selection` module](https://docs.rs/rio-vt/latest/rio_vt/selection/index.html) matches the Alacritty-style selection description. [`Crosswords::selection_to_string`](https://github.com/raphamorim/rio/blob/main/rio-vt/src/crosswords/mod.rs) returns the selected text. [Rio's rio-vt page](https://rioterm.com/docs/rio-vt) shows constructing a `Selection` and reading `selection_to_string`.

**Unicode.** [`codepoint_width`](https://docs.rs/rio-vt/latest/rio_vt/codepoint_width/index.html) looks up cell width, including CJK and emoji. [`grapheme_lut`](https://docs.rs/rio-vt/latest/rio_vt/grapheme_lut/index.html) implements mode-2027 grapheme clustering and `cluster_width`.

**Embedding.** The host draws `visible_rows()`. Rio uses `sugarloaf` for that ([rio-vt lib.rs](https://github.com/raphamorim/rio/blob/main/rio-vt/src/lib.rs)). Rio's site ships macOS, Windows 10+, Linux, and FreeBSD builds of the Rio application ([rioterm.com](https://rioterm.com/)).

**Toolkit dependency:** none for `rio-vt`. A GPUI adapter exists as [`gpui-rio` 0.1.0](https://crates.io/crates/gpui-rio); its README says Windows, terminal graphics, and application mouse reporting are not implemented.

### Other widgets found while checking primary sources

These exist. They are thinner or more toolkit-specific than the required list.

| Candidate | What the primary source says | Toolkit |
| --- | --- | --- |
| [COSMIC Term](https://github.com/pop-os/cosmic-term) | Application built on `alacritty_terminal` and `cosmic-text`, with a libcosmic/iced-family UI ([README](https://github.com/pop-os/cosmic-term/blob/master/README.md), [Cargo.toml](https://github.com/pop-os/cosmic-term/blob/master/Cargo.toml)). License GPL-3.0-only. Not published as a standalone widget crate. | libcosmic |
| [Zed `terminal` / `terminal_view`](https://github.com/zed-industries/zed/blob/main/crates/terminal_view/README.md) | Unpublished Zed crates. `terminal` depends on `alacritty_terminal` and `gpui` ([Cargo.toml](https://github.com/zed-industries/zed/blob/main/crates/terminal/Cargo.toml)). The view README documents PTY event loop, keystroke paths, and IME `replace_text_in_range`. | GPUI |
| [`gpui-terminal` 0.1.0](https://crates.io/crates/gpui-terminal) | GPUI component using `alacritty_terminal`. README lists mouse selection and scrollback navigation as not yet implemented. Accepts any `Read`/`Write` streams. | GPUI |
| [`slint-term` 0.1.0-alpha.3](https://crates.io/crates/slint-term) | Slint viewport. README says Windows x64 is the tested platform for this preview. | Slint |
| [`termwiz` 0.23.3](https://docs.rs/termwiz/latest/termwiz/) | Parser, surface, and a `Terminal` trait over Unix ttys and Windows consoles. Its `widgets` feature is a terminal-cell widget layer, not a desktop GUI widget. | none (TUI) |

## Comparison table

| Candidate | Kind | PTY I/O | Resize | Selection | Unicode | Toolkit dependency | Linux / macOS / Windows evidence |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `alacritty_terminal` 0.26.0 | Core + own PTY | `tty::new`, Unix PTY or Windows ConPTY, `EventLoop` | `Term::resize` plus `OnResize` / `WindowSize` | Grid selection; `selection_to_string` | `unicode-width`; zero-width and fullwidth cells | None | Alacritty app: BSD, Linux, macOS, Windows. Crate has Unix and Windows tty modules. |
| `wezterm-term` | Core; host supplies writer | Host PTY; crate writes replies to `std::io::Write` | `TerminalState::resize` on the model | Clipboard traits in the core; GUI selection lives in unpublished `wezterm-gui` | `unicode_version`, `finl_unicode`, bidi | None for the core | WezTerm app: Linux, macOS, Windows 10, FreeBSD, NetBSD. Core crate unpublished on crates.io. |
| `portable-pty` 0.9.0 | PTY library only | Cross-platform open, spawn, read, write | `MasterPty::resize` | None | None | None | Unix and Windows ConPTY in source. Already used by NoSuckShell. |
| VTE + `vte4` 0.10.0 | GTK 4 widget | Widget can spawn a child, or `feed` external bytes | `Terminal::set_size` and `Pty::set_size` (`SIGWINCH`) | Built-in selection, clipboard, primary, paste | UTF-8 default; CJK ambiguous-width property | GTK 4 | GTK 4 documents Linux, Windows, macOS. VTE meson requires `TIOCGWINSZ` and has no Windows branch. |
| `iced_term` 0.8.0 | Iced widget | Spawns through `alacritty_terminal::tty` | Layout and font metrics to cols/rows, then Alacritty resize | Alacritty selection; Iced clipboard | Via Alacritty grid and Iced font measure | Iced 0.14 | README: tested on macOS, Linux, Windows. Iced itself lists those plus Web. |
| `egui_term` 0.1.0 | egui widget | Spawns through `alacritty_terminal::tty` | Same Alacritty backend pattern | Same Alacritty selection pattern | Via Alacritty grid | egui | crates.io README: tested on macOS and Linux, not Windows. Git README later claims Windows. |
| `rio-vt` 0.6.1 | Core + optional PTY | Default `pty` feature uses `teletypewriter` (Unix or ConPTY) | `Crosswords::resize`; PTY `set_winsize` | `selection_to_string` | Codepoint width tables; mode-2027 grapheme clusters | None | Rio app ships Linux, macOS, Windows, FreeBSD. |
| COSMIC Term | Full app | Via `alacritty_terminal` | App-owned | App-owned | Via Alacritty plus cosmic-text | libcosmic | Linux desktop project. Not a published embeddable widget. |
| Zed terminal view | Editor-internal widget | Alacritty PTY loop | App-owned | App-owned | App-owned | GPUI | Tied to Zed. Crates unpublished (`publish.workspace`). |

## Facts a decision still needs

These points are open. This research does not settle them.

1. **GUI toolkit.** Iced widgets require Iced. egui widgets require egui. VTE requires GTK 4. Core crates (`alacritty_terminal`, `wezterm-term`, `rio-vt`) can sit under any toolkit, and then the host must draw the grid, shape text, and map mouse and IME events.
2. **Who owns the PTY.** NoSuckShell already spawns system `ssh` and local shells through `portable-pty` in [`session.rs`](../../apps/desktop/src-tauri/src/session.rs). VTE, `alacritty_terminal`, `iced_term`, `egui_term`, and default `rio-vt` can spawn their own child. A later design needs to say whether the rewrite keeps the current session layer and only feeds bytes into a widget, or lets the widget spawn the child.
3. **Windows VTE.** GTK 4 documents Windows. VTE's meson build and PTY sources document a Unix `TIOCGWINSZ` / `posix_openpty` path. Windows support for the VTE widget itself is not established by those files.
4. **`wezterm-term` distribution.** The upstream crate is not on crates.io or docs.rs. Git dependency or a third-party republish are the available routes, with the API-stability statement in [issue 6663](https://github.com/wezterm/wezterm/issues/6663).
5. **Feature parity with the current pane.** Current UI work includes FitAddon resize, selection copy, primary-selection middle-click paste, OSC 7 working-directory updates, and batched PTY writes ([`TerminalPane.tsx`](../../apps/desktop/src/components/TerminalPane.tsx), [`docs/architecture.md`](../architecture.md)). Each candidate needs a feature-by-feature check against that list, including IME, mouse reporting, and scrollback search.
6. **Proxmox consoles.** The same xterm.js stack also draws Proxmox LXC and node consoles ([`ProxmoxLxcTermPane.tsx`](../../apps/desktop/src/components/ProxmoxLxcTermPane.tsx), [`ProxmoxNodeTermPane.tsx`](../../apps/desktop/src/components/ProxmoxNodeTermPane.tsx)). This ticket asked about interactive SSH and local shells. Whether those consoles share the replacement widget is a separate scope fact.
7. **License fit.** Apache-2.0 (`alacritty_terminal`), MIT (`wezterm-term`, `rio-vt`, `iced_term`, `egui_term`), and LGPL-3.0-or-later (VTE) are different obligations. COSMIC Term is GPL-3.0-only. Zed's terminal crates are GPL-3.0-or-later.
8. **Measured behavior.** This note does not include throughput, latency, IME, or HiDPI measurements on Linux, macOS, or Windows.
9. **`egui_term` Windows claim.** The published README and the git README disagree about Windows testing. The crate has one crates.io release, 0.1.0.
10. **Accessibility.** VTE is a GTK widget with GTK accessibility. Core-plus-custom-draw paths need an explicit accessibility plan in the chosen toolkit.

## Sources

- NoSuckShell: [`docs/architecture.md`](../architecture.md), [`apps/desktop/src/components/TerminalPane.tsx`](../../apps/desktop/src/components/TerminalPane.tsx), [`apps/desktop/src-tauri/src/session.rs`](../../apps/desktop/src-tauri/src/session.rs)
- Alacritty: [https://alacritty.org/](https://alacritty.org/), [https://docs.rs/alacritty_terminal/latest/alacritty_terminal/](https://docs.rs/alacritty_terminal/latest/alacritty_terminal/), [https://github.com/alacritty/alacritty](https://github.com/alacritty/alacritty)
- WezTerm: [https://wezterm.org/](https://wezterm.org/), [https://github.com/wezterm/wezterm](https://github.com/wezterm/wezterm), [https://docs.rs/portable-pty/latest/portable_pty/](https://docs.rs/portable-pty/latest/portable_pty/), [https://github.com/wezterm/wezterm/issues/6663](https://github.com/wezterm/wezterm/issues/6663)
- VTE: [https://gitlab.gnome.org/GNOME/vte](https://gitlab.gnome.org/GNOME/vte), [https://gnome.pages.gitlab.gnome.org/vte/gtk4/](https://gnome.pages.gitlab.gnome.org/vte/gtk4/), [https://docs.rs/vte4/latest/vte4/](https://docs.rs/vte4/latest/vte4/), [https://docs.rs/vte/latest/vte/](https://docs.rs/vte/latest/vte/)
- GTK: [https://docs.gtk.org/gtk4/overview.html](https://docs.gtk.org/gtk4/overview.html), [https://docs.rs/gtk4/latest/gtk4/](https://docs.rs/gtk4/latest/gtk4/)
- Iced / `iced_term`: [https://github.com/iced-rs/iced](https://github.com/iced-rs/iced), [https://crates.io/crates/iced_term](https://crates.io/crates/iced_term), [https://github.com/Harzu/iced_term](https://github.com/Harzu/iced_term)
- egui / `egui_term`: [https://github.com/emilk/egui](https://github.com/emilk/egui), [https://crates.io/crates/egui_term](https://crates.io/crates/egui_term), [https://github.com/Harzu/egui_term](https://github.com/Harzu/egui_term)
- Rio: [https://rioterm.com/docs/rio-vt](https://rioterm.com/docs/rio-vt), [https://docs.rs/rio-vt/latest/rio_vt/](https://docs.rs/rio-vt/latest/rio_vt/), [https://github.com/raphamorim/rio](https://github.com/raphamorim/rio), [https://docs.rs/teletypewriter/latest/teletypewriter/](https://docs.rs/teletypewriter/latest/teletypewriter/)
- COSMIC Term: [https://github.com/pop-os/cosmic-term](https://github.com/pop-os/cosmic-term)
- Zed: [https://github.com/zed-industries/zed/tree/main/crates/terminal](https://github.com/zed-industries/zed/tree/main/crates/terminal), [https://github.com/zed-industries/zed/blob/main/crates/terminal_view/README.md](https://github.com/zed-industries/zed/blob/main/crates/terminal_view/README.md)
