# Rust GUI toolkits for a cross-platform desktop SSH manager

Research for [GitHub issue 156](https://github.com/d0dg3r/NoSuckShell/issues/156). This note records primary-source facts a later toolkit decision needs. It does not choose a toolkit.

Question: which Rust GUI toolkits can carry a desktop SSH manager on Linux, macOS, and Windows? Compare windowing, native look, accessibility, text input, and embedding a terminal view.

Sources checked on 2026-12-31. Crate versions are the versions crates.io reported that day.

## Current app this research compares against

NoSuckShell today is a Tauri 2 desktop app with a React UI. [`docs/architecture.md`](../architecture.md) lists Tauri 2, React 19 with Vite and TypeScript in the system webview, [xterm.js](https://xtermjs.org/) in [`TerminalPane.tsx`](../../apps/desktop/src/components/TerminalPane.tsx), and system `ssh` in a PTY in [`session.rs`](../../apps/desktop/src-tauri/src/session.rs).

The root [README.md](../../README.md) describes the product surface a rewrite still has to carry: a host list, a split workspace with recursive splits, resizable dividers, drag-and-drop panel reorder, settings, and embedded terminals for SSH and local shells.

That stack is inventory. The rewrite destination is a Rust UI and a Rust backend. React and TypeScript are not the target.

## How to read the candidates

| Kind | Meaning in this note |
| --- | --- |
| Native widget toolkit | Draws its own controls, or wraps a platform widget set, and opens desktop windows. |
| Webview shell | Opens a desktop window and renders HTML, CSS, and a script or WASM UI inside a system webview. |
| Experimental or pre-1.0 | The project's own docs say the API is experimental, maturing, or pre-1.0. |
| Terminal building block | A library or widget that can draw or host a terminal. It is not itself a full application toolkit. |

A toolkit can open windows on all three desktop platforms and still leave native look, screen-reader support, input methods, or a terminal widget as separate work.

## Shared infrastructure

Several Rust toolkits sit on the same windowing and accessibility libraries. Those libraries are facts about the platform layer. They are not a toolkit choice.

[winit](https://docs.rs/winit/latest/winit/) is a cross-platform windowing library. crates.io reported winit **0.30.13** on 2026-12-31. [`Window`](https://docs.rs/winit/latest/winit/window/struct.Window.html) exposes `set_ime_allowed`, `set_ime_cursor_area`, and `set_ime_purpose`, so a toolkit that uses winit still has to call those APIs for input-method composition.

[AccessKit](https://github.com/AccessKit/accesskit) is accessibility infrastructure for toolkits that draw their own controls. The [AccessKit README](https://raw.githubusercontent.com/AccessKit/accesskit/master/README.md) lists platform adapters for Android, iOS, macOS (`NSAccessibility`), Unix AT-SPI, and Windows UI Automation. It says the released adapters have rough feature parity, including single-line and multi-line text input, and that rich text and hypertext are not yet supported. It recommends the [AccessKit winit adapter](https://crates.io/crates/accesskit_winit) for toolkits that use winit. [accesskit.dev](https://accesskit.dev/) lists Bevy, egui, Freya, Slint, and Xilem as Rust projects that already integrate AccessKit. Other toolkits document AccessKit in their own sources even when that short list omits them.

## Comparison

| Toolkit | Windowing on Linux, macOS, Windows | Native look | Accessibility | Text input | Embedded terminal view |
| --- | --- | --- | --- | --- | --- |
| iced 0.14.0 | Yes. README lists Windows, macOS, Linux, and the Web. Windowing shell is winit. | Own renderer (`wgpu` or `tiny-skia`). No native-widget claim in the README. | Upstream issue 552 still open. AccessKit PRs are unmerged. | Built-in `text_input`, including secure input and paste. Master source requests an input method. | No official terminal widget. Third-party `iced_term` exists. |
| egui / eframe 0.38.1 | Yes. eframe supports Web, Linux, Mac, Windows, and Android. | README lists "Native looking interface" as a non-goal. | AccessKit, enabled by default in eframe on native platforms where an adapter is available. README FAQ still names only Windows and macOS. | `TextEdit` single-line and multiline, password, `lock_focus`. Non-Latin text needs an added font. | No official terminal widget. Third-party `egui_term` exists and targets an older egui. |
| gtk4-rs 0.11.5 | Yes. GDK backends for macOS, Wayland, Win32, and X11. | GTK documents native look and feel, and also documents that the builtin Windows theme looks like Windows 7. | `GtkAccessible`. Standard controls are accessible by default. Backends: AT-SPI, NSAccessibility, Active Accessibility. | `GtkEntry` plus `GtkIMContext` preedit. | No terminal widget in GTK itself. VTE `Vte.Terminal` is a GTK 4 terminal widget. Windows support for VTE was not confirmed. |
| Slint 1.19.1 | Yes. Desktop docs cover Windows, macOS, and Linux. Default backend is winit. | `fluent` is the default style on all platforms. `native` maps to cupertino, fluent, or Qt. Qt style needs Qt installed. | `accessibility` feature is on by default. accesskit.dev lists Slint. | `TextInput` and `LineEdit`, with input-method hints. | Std widget overview lists no Terminal and no Splitter. |
| Dioxus desktop 0.7.10 | Yes. Desktop guide says apps use the system WebView, built on wry. | HTML and CSS. Look follows the webview and the stylesheet. | Webview accessibility. This note did not find a Dioxus desktop screen-reader matrix. | HTML text controls inside the webview. | A web terminal can be hosted because the UI is HTML. That is a webview fact. |
| Dioxus Native 0.7.10 | Documented as a native HTML/CSS renderer. Desktop README still describes WebView as the desktop path, with WGPU experimental. | HTML and CSS painted by the native renderer. | `accessibility` feature enables AccessKit and is listed with the default feature set. | Same HTML/CSS model. Completeness of CSS and JS is a separate Blitz fact; see below. | No official terminal widget found. |
| Tauri 2.13.1 with a Rust frontend | Yes. TAO creates windows. WRY renders the webview. | Frontend compiles to HTML, JavaScript, and CSS. | Depends on the system webview. WebKitGTK states accessibility as a core value. WebView2 is Chromium/Edge. | HTML text controls inside the webview. | Same webview path as today, including a web terminal. A Rust frontend such as Leptos still compiles to web assets. |
| Floem 0.3.0 | Yes. README lists Windows, macOS, and Linux. | Own renderer. README does not claim native widgets. | `accessibility` module uses AccessKit types. The feature is optional and not in the default feature set. | Text editing is in the crate (`editor` is a default feature). IME behavior was not confirmed from the README. | No official terminal widget found. Virtual list example exists. |
| Xilem / Masonry 0.5.0 | Built on winit. README is experimental. Linux and BSD prerequisites are documented. | Vello and wgpu. No native-widget claim. | README lists AccessKit. accesskit.dev lists Xilem. | Parley and Fontique text stack. A finished desktop text-field matrix was not confirmed here. | No official terminal widget found. |
| GPUI 0.3.0 | Yes. README: macOS, Windows, Linux, FreeBSD, and WebAssembly. Pre-1.0. | Draws on Metal, DirectX 11, wgpu, and WebAssembly. Platforms page says windows, menus, and input methods behave as users expect. | AccessKit adapters for macOS, Windows UI Automation, and Linux AT-SPI on Wayland and X11. Roles and names are app-authored. | Official examples include text input. | No official terminal widget in the GPUI repo docs checked. Zed's own terminal is a separate product fact. |
| Freya 0.5.4 | Yes. Docs setup lists Windows, Linux, and MacOS. | Skia. README says cross-platform and native, meaning a native binary, not OS widgets. | `accessibility` feature enables AccessKit for winit and is enabled by default. | Freya docs list text among UI features. IME details were not confirmed from the pages checked. | `terminal` and `terminal-pty` features. README says terminal emulation with PTY support. |
| Vizia 0.5.0 | Yes. README: Windows, Linux, MacOS. | README says apps look and behave the same on those platforms. Skia. | AccessKit, stated in the README. | Built-in views. IME details were not confirmed from the README. | No official terminal widget found. |
| FLTK / fltk-rs 1.5.24 | Yes. FLTK intro: UNIX/Linux X11 and Wayland, Windows, macOS. | Own themes: Base, GTK, Plastic, Gleam, Oxy. | FLTK 1.4 docs index search found no accessibility or screen-reader match. | Text widgets with Unicode and international input methods. | No official terminal widget found. |
| Makepad | README: cross-platform UI runtime for native and web. crates.io `makepad` 0.1.0 is from 2019 and is not a current version signal. | Own GPU runtime and UI DSL. | Accessibility was not established from the README. | README does not document a desktop text-input matrix. | No official terminal widget found. |

## Candidate facts

### iced

The [iced README](https://raw.githubusercontent.com/iced-rs/iced/master/README.md) describes a cross-platform GUI library for Rust, inspired by Elm. It lists Windows, macOS, Linux, and the Web. Built-in widgets include text inputs and scrollables. Renderers are `iced_wgpu` (Vulkan, Metal, DX12) and `iced_tiny_skia`. Windowing is a separate shell. The README says iced is experimental software.

crates.io reported iced **0.14.0**, updated 2025-12-07. The [iced 0.14.0 crate docs](https://docs.rs/iced/0.14.0/iced/) also say iced is experimental. The master [`Cargo.toml`](https://raw.githubusercontent.com/iced-rs/iced/master/Cargo.toml) names **0.15.0-dev** and `rust-version` 1.93.

**Windowing.** The README points at the [windowing shell](https://github.com/iced-rs/iced/tree/master/winit). Master [`winit/Cargo.toml`](https://raw.githubusercontent.com/iced-rs/iced/master/winit/Cargo.toml) depends on `winit`. Default features include `x11` and `wayland`. That file has no `accesskit` dependency.

**Native look.** The README describes iced's own renderers. It does not claim OS-native widgets.

**Accessibility.** [Issue 552](https://github.com/iced-rs/iced/issues/552), "Implement accessibility support", is open and was updated 2026-02-04. Draft [PR 1849](https://github.com/iced-rs/iced/pull/1849), "WIP: Iced accessibility", is open and was updated 2026-12-10. [PR 3281](https://github.com/iced-rs/iced/pull/3281), "Accessibility support", was closed on 2026-03-14 and was not merged. Its description says follow-on keyboard navigation and focus work remains, that manual testing was on Linux, and that iced's custom winit fork conflicts with upstream `accesskit_winit`. Master `docs/accessibility.md` returned HTTP 404 on 2026-12-31. The [pop-os/iced README](https://raw.githubusercontent.com/pop-os/iced/master/README.md) does not advertise AccessKit.

**Text input.** [`text_input`](https://docs.rs/iced/0.14.0/iced/widget/text_input/struct.TextInput.html) documents `placeholder`, `secure`, `on_input`, `on_submit`, and `on_paste`. Master [`widget/src/text_input.rs`](https://raw.githubusercontent.com/iced-rs/iced/master/widget/src/text_input.rs) calls `shell.request_input_method`. That master file is 0.15.0-dev, not the published 0.14.0 crate.

**Host list and splits.** [`pane_grid`](https://docs.rs/iced/0.14.0/iced/widget/pane_grid/index.html) supports vertical and horizontal splits, tracking of the last active pane, mouse resizing, drag and drop to reorganize panes, hotkeys, and a `State` API for `split`, `swap`, and `resize`. [`scrollable`](https://docs.rs/iced/0.14.0/iced/widget/scrollable/index.html) lets users navigate content with a scrollbar. A dedicated virtualized list widget was not confirmed in the 0.14 docs checked.

**Terminal.** iced has no official terminal widget in the README or crate docs checked. [`iced_term`](https://github.com/Harzu/iced_term) is a third-party widget. See [Terminal building blocks](#terminal-building-blocks).

### egui and eframe

The [egui README](https://raw.githubusercontent.com/emilk/egui/master/README.md) describes an immediate-mode GUI library. [`eframe`](https://github.com/emilk/egui/tree/main/crates/eframe) is the official framework for Web, Linux, Mac, Windows, and Android. crates.io reported egui and eframe **0.38.1**, updated 2026-12-15. The README says new releases will have breaking changes.

**Windowing.** eframe is the native application framework. The README says the native backend is `egui-wgpu` and should work out of the box on Mac and Windows, with extra Linux packages for the demo app.

**Native look.** The README lists "Native looking interface" under non-goals, and says that if you want a GUI that looks native, egui is not for you.

**Accessibility.** The README lists AccessKit. The FAQ says egui includes optional AccessKit support, that AccessKit "currently implements the native accessibility APIs on Windows and macOS", and that the feature is enabled by default in eframe. The [accessibility guide](https://raw.githubusercontent.com/emilk/egui/master/docs/accessibility.md) says that when using eframe, AccessKit is enabled by default on native platforms where an adapter is available, and that text edits contribute to the AccessKit tree. The [eframe 0.38.1 docs](https://docs.rs/eframe/0.38.1/eframe/) list `accesskit` as enabled by default. The AccessKit README lists a Unix AT-SPI adapter. The README FAQ sentence and the AccessKit adapter list do not say the same thing.

**Text input.** The README lists multiline text editing, copy and paste, undo, and emoji. It also says non-Latin characters work if the application installs its own font with `Context::set_fonts`. Default fonts listed are emoji fonts and Ubuntu-Light. [`TextEdit`](https://docs.rs/egui/latest/egui/widgets/text_edit/struct.TextEdit.html) is a text region the user can edit, with `singleline`, `multiline`, `password`, and `lock_focus`. eframe's `system_fonts` feature, enabled by default, loads system fonts on demand for characters the installed fonts lack, on native targets ([eframe docs](https://docs.rs/eframe/0.38.1/eframe/)).

**Host list and splits.** The README lists resizing regions, vertical scrolling, and panels. The [containers module](https://docs.rs/egui/0.38.1/egui/containers/index.html) includes `Window`, `ScrollArea`, `Resize`, and `Panel`.

**Terminal.** egui has no official terminal widget in the README. [`egui_term`](https://github.com/Harzu/egui_term) is a third-party widget.

### gtk4-rs

The [gtk4-rs README](https://raw.githubusercontent.com/gtk-rs/gtk4-rs/main/README.md) describes Rust bindings for GTK 4. GDK backends listed are Macos, Wayland, Win32, and X11. Minimum supported Rust version is 1.83. crates.io reported gtk4 **0.11.5**, updated 2026-09-20.

[Relm4](https://raw.githubusercontent.com/Relm4/Relm4/main/README.md) is an Elm-inspired library on gtk4-rs, compatible with GTK 4 and libadwaita. Its README badge says minimum Rust 1.93. crates.io reported relm4 **0.11.0**, updated 2026-04-08.

**Windowing.** GTK itself opens the windows. The [GTK homepage](https://www.gtk.org/) calls GTK a free and open-source cross-platform widget toolkit and says projects built with GTK run on well known operating systems.

**Native look.** The GTK homepage lists "Native look and feel" among toolkit features. The [Windows installation docs](https://www.gtk.org/docs/installations/windows/) say an application needs a GTK theme, that builtin Windows theme support makes the app look like a Windows 7 app, and that a Windows 10 theme such as the Windows 10 Transformation Pack is preferable. Those docs also say a distributed app must ship GTK binaries and runtime dependencies. The [macOS installation docs](https://www.gtk.org/docs/installations/macos/) say the Quartz backend connects the application to the Mac display manager, keyboard, and pointing device, and that `gtk-mac-integration` can integrate menus with the Mac menu bar, manipulate the dock tile, and receive Finder open events.

**Accessibility.** The [GTK accessibility docs](https://docs.gtk.org/gtk4/section-accessibility.html) say standard GTK controls implement `GtkAccessible` and are accessible to assistive technologies by default, including `GtkButton`, `GtkEntry`, and `GtkListView`. The same page names AT-SPI on Linux/BSD, NSAccessibility on macOS, and Active Accessibility on Windows.

**Text input.** [`GtkEntry`](https://docs.gtk.org/gtk4/class.Entry.html) is a single-line text entry widget and has `reset_im_context`. [`GtkIMContext`](https://docs.gtk.org/gtk4/class.IMContext.html) maps key events to Unicode strings for GTK text widgets. An input method may consume several key events and show preedit text.

**Host list and splits.** [`GtkListView`](https://docs.gtk.org/gtk4/class.ListView.html) uses a factory to generate one row widget for each visible item. It uses the `GTK_ACCESSIBLE_ROLE_LIST` role, and list items use `GTK_ACCESSIBLE_ROLE_LIST_ITEM`. [`GtkPaned`](https://docs.gtk.org/gtk4/class.Paned.html) arranges two children in two panes, horizontally or vertically. The user can drag a handle to adjust the division.

**Terminal.** GTK does not ship a terminal widget. [VTE for GTK 4](https://gnome.pages.gitlab.gnome.org/vte/gtk4/class.Terminal.html) documents `Vte.Terminal` as a widget that implements `GtkAccessible` and `GtkAccessibleText`. The [`vte4` crate](https://docs.rs/vte4/latest/vte4/) version **0.10.0** contains safe VTE4 bindings. crates.io reported vte4 updated 2026-03-08. VTE master [`meson.build`](https://gitlab.gnome.org/GNOME/vte/-/raw/master/meson.build) special-cases FreeBSD and Darwin and checks `TIOCGWINSZ`. A search of that file for `windows`, `win32`, `cygwin`, and `mingw` found no match. Windows support for VTE was not confirmed from a VTE primary source.

### Slint

The [Slint README](https://raw.githubusercontent.com/slint-ui/slint/master/README.md) describes a declarative GUI toolkit. The UI is written in `.slint` and connected to Rust, C++, JavaScript, or Python. Desktop screenshots cover Windows, macOS, and Linux. The README says that when Qt is installed, the `qt` style becomes available and uses Qt's `QStyle` for native looking widgets. crates.io reported slint **1.19.1**, updated 2026-11-24.

**License.** The README offers the Royalty-free License, GNU GPLv3, or a commercial license. The [Royalty-free 2.0 license](https://raw.githubusercontent.com/slint-ui/slint/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md) covers desktop, mobile, and web applications. Distribution requires either the `AboutSlint` widget or the Slint attribution badge on a public webpage. The license does not permit embedded use, and it does not permit distributing an application that exposes Slint APIs.

**Windowing.** The [desktop platform docs](https://docs.slint.dev/latest/docs/slint/guide/platforms/desktop/general/) cover Windows, macOS, and Linux. The [Winit backend](https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backend_winit/) supports macOS, Windows, and Linux with Wayland and X11. Renderers include FemtoVG, Skia, and software. The published [`slint` Cargo.toml](https://docs.rs/crate/slint/latest/source/Cargo.toml) default features include `backend-default`, `renderer-femtovg`, `renderer-software`, and `accessibility`. `backend-qt` is a separate optional feature.

**Native look.** The [widget styles](https://docs.slint.dev/latest/docs/slint/reference/std-widgets/style/) page says that if no style is selected, `fluent` is the default on all platforms. The `native` alias is cupertino on macOS, fluent on Windows, and qt on Linux if Qt is available, otherwise fluent. The [Qt backend](https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backend_qt/) uses Qt for a native look and feel, supports macOS, Windows, and Linux, and currently supports software rendering only. The same page says the Qt backend is not enabled by default.

**Accessibility.** The published crate enables the `accessibility` feature by default. [accesskit.dev](https://accesskit.dev/) lists Slint among Rust projects that integrate AccessKit. [`TextInput`](https://docs.slint.dev/latest/docs/slint/reference/keyboard-input/textinput/) sets `accessible-role: text-input`.

**Text input.** `TextInput` documents `input-type`, `input-method-hints`, `single-line`, `read-only`, selection, and `read-only`. The [std widgets overview](https://docs.slint.dev/latest/docs/slint/reference/std-widgets/overview/) lists `LineEdit`, `TextEdit`, `ListView`, and `StandardListView`.

**Host list and splits.** [`ListView`](https://docs.slint.dev/latest/docs/slint/reference/std-widgets/views/listview/) instantiates elements only when they are visible. The std widgets overview checked on 2026-12-31 lists no `Splitter` and no `Terminal`.

**Terminal.** No official Slint terminal widget was found in the std widgets overview.

### Dioxus desktop and Dioxus Native

The [Dioxus README](https://raw.githubusercontent.com/DioxusLabs/dioxus/main/README.md) says apps are styled with HTML and CSS. Desktop rendering is WebView, or experimentally WGPU or Freya/Skia. crates.io reported dioxus **0.7.10**, updated 2026-11-27. The maximum version that day was 0.8.0-alpha.4.

**Windowing and look.** The [Dioxus 0.7 desktop guide](https://dioxuslabs.com/learn/0.7/guides/platforms/desktop/) says desktop apps use the system WebView, and that Dioxus desktop is built on wry. It says a future custom DOM renderer with WGPU integrations is planned (Blitz).

**Dioxus Native.** The [dioxus-native 0.7.10 docs](https://docs.rs/dioxus-native/0.7.10/dioxus_native/) describe a native renderer for Dioxus. `launch` starts an interactive HTML/CSS renderer driven by the Dioxus virtual DOM. The `accessibility` feature enables AccessKit. The crate docs list `default` as enabling the features below it, and the [features page](https://docs.rs/crate/dioxus-native/0.7.10/features) lists `accessibility` among those features.

**Accessibility, text input, terminal.** On the WebView path, text input and accessibility are webview facts. A web terminal can be embedded because the UI is HTML. No official Dioxus terminal widget was found. Dioxus Native is an HTML/CSS renderer, not a terminal widget.

### Tauri with a Rust frontend

The current app already uses Tauri with React. A Rust frontend on Tauri is a different UI language on the same shell.

[What is Tauri?](https://v2.tauri.app/start/) says developers can use any frontend framework that compiles to HTML, JavaScript, and CSS, and that Tauri uses the system's native webview. It says TAO creates windows and WRY renders the webview. crates.io reported tauri **2.13.1**, updated 2026-12-13.

[Frontend configuration](https://v2.tauri.app/start/frontend/) says Tauri acts as a static web host and needs a folder of HTML, CSS, JavaScript, and possibly WASM. The Rust section lists Leptos and Trunk.

[Webview versions](https://v2.tauri.app/reference/webview-versions/) says Windows uses WebView2, based on Microsoft Edge and Chromium; macOS uses WKWebView; Linux uses `webkit2gtk`.

[WebView2](https://learn.microsoft.com/en-us/microsoft-edge/webview2/) embeds HTML, CSS, and JavaScript and uses Microsoft Edge as the rendering engine. [WebKitGTK](https://webkitgtk.org/) is a port of the WebKit rendering engine and states that accessibility is one of its core values. A Microsoft WebView2 accessibility page returned HTTP 404 on 2026-12-31, so this note does not add WebView2 screen-reader details beyond WebView2 being the Edge/Chromium webview.

A Rust UI on Tauri can still host a web terminal, because the frontend is web content. That path keeps a webview in the product.

### Floem

The [Floem README](https://raw.githubusercontent.com/lapce/floem/main/README.md) describes a native Rust UI library. It says the project is still maturing and will make occasional breaking changes on the way to v1. It supports Windows, macOS, and Linux. Rendering uses wgpu via vger or vello, or Skia, with a tiny-skia CPU fallback. It documents a virtual list example. crates.io reported floem **0.3.0**, updated 2026-12-28.

The [floem 0.3.0 accessibility module](https://docs.rs/floem/0.3.0/floem/accessibility/index.html) describes the semantics tree of a window in AccessKit types. The Floem [`Cargo.toml`](https://raw.githubusercontent.com/lapce/floem/main/Cargo.toml) default features are `editor`, `default-image-formats`, `vger`, and `serde`. The `accessibility` feature depends on `accesskit_xplat` and is not in that default list.

No official Floem terminal widget was found in the README.

### Xilem and Masonry

The [Xilem README](https://raw.githubusercontent.com/linebender/xilem/main/README.md) says Xilem and Masonry are an experimental architecture for reactive UI. Masonry is a retained widget tree. Xilem is the higher-level framework. They are built on winit, Vello and wgpu, Parley and Fontique, and AccessKit. The README says this version has been verified with Rust 1.96 and later. crates.io reported xilem **0.5.0**, updated 2026-12-03. [accesskit.dev](https://accesskit.dev/) lists Xilem.

No official Xilem terminal widget was found in the README.

### GPUI

GPUI now lives in [zed-industries/gpui](https://github.com/zed-industries/gpui). The [GPUI README](https://raw.githubusercontent.com/zed-industries/gpui/main/README.md) describes a GPU-accelerated UI framework that runs natively on macOS, Windows, Linux, and FreeBSD, and in the browser via WebAssembly. It is pre-1.0, and releases can include breaking API changes. It draws on Metal, DirectX 11, wgpu, and WebAssembly. Official examples include text input, virtualized lists, and AccessKit. License: Apache-2.0. crates.io reported gpui **0.3.0**, updated 2026-12-09. The README says GPUI tracks the latest stable Rust and makes no MSRV guarantee.

The [platforms page](https://gpui.rs/docs/platforms/) says GPUI talks to macOS, Windows, and Linux directly, so windows, menus, shortcuts, file dialogs, the clipboard, and input methods behave the way users expect. The same page says GPUI reports accessibility information through AccessKit, and that VoiceOver, Narrator, and Orca can announce controls.

The [GPUI accessibility doc](https://raw.githubusercontent.com/zed-industries/gpui/main/docs/src/app/accessibility.md) says GPUI provides AccessKit adapters for macOS native accessibility, Windows UI Automation, and Linux AT-SPI, and that the Linux adapter is wired into both Wayland and X11. Roles, names, and actions are set by the application. A role does not add keyboard behavior by itself.

No official GPUI terminal widget was found in the GPUI README or the accessibility doc.

### Freya

The [Freya README](https://raw.githubusercontent.com/marc2332/freya/main/README.md) describes a cross-platform, native, declarative GUI library. crates.io reported Freya stable **0.5.4**, updated 2026-12-28, with a newer 0.6.0-alpha.6. The [freya 0.5.4 docs](https://docs.rs/freya/0.5.4/freya/) say Freya is powered by Skia. The setup docs list Windows, Linux, and MacOS.

The README says Freya 0.1 through 0.3 used Dioxus core crates, and that Freya 0.4 no longer uses Dioxus.

**Accessibility.** The 0.5.4 docs say the `accessibility` feature enables the AccessKit backend for winit and is enabled by default. [accesskit.dev](https://accesskit.dev/) lists Freya.

**Terminal.** The README says Freya includes terminal emulation with full PTY support, enabled with the `terminal-pty` feature. The crate docs list `terminal` and `terminal-pty`, and say `terminal-pty` implies `terminal`.

### Vizia

The [Vizia README](https://raw.githubusercontent.com/vizia/vizia/main/README.md) describes a declarative desktop GUI framework. It lists Windows, Linux, and MacOS, and says applications look and behave the same on those platforms. Accessibility is powered by AccessKit. Rendering uses Skia. crates.io reported vizia **0.5.0**, updated 2026-12-12.

No official Vizia terminal widget was found in the README.

### FLTK and fltk-rs

The [FLTK 1.4 introduction](https://www.fltk.org/doc-1.4/intro.html) describes a cross-platform C++ GUI toolkit for UNIX/Linux (X11 and Wayland), Windows, and macOS. It lists text widgets with cut and paste, undo, Unicode text, and international input methods.

The [fltk-rs README](https://raw.githubusercontent.com/fltk-rs/fltk-rs/master/README.md) describes Rust bindings for FLTK 1.4. Bundled libraries are available for x64 Windows, and for x64 and aarch64 Linux and macOS. Themes listed are Base, GTK, Plastic, Gleam, and Oxy. crates.io reported fltk **1.5.24**, updated 2026-11-22.

A search of the [FLTK 1.4 docs index](https://www.fltk.org/doc-1.4/index.html) for accessibility, screen reader, and AT-SPI returned no matches. Screen-reader support was not established from those sources. No official FLTK terminal widget was found.

### Makepad

The [Makepad README](https://raw.githubusercontent.com/makepad/makepad/master/README.md) describes a cross-platform UI runtime for native and web targets, a Rust-first framework with a scriptable UI DSL, and GPU-accelerated 2D and 3D rendering. crates.io `makepad` **0.1.0**, updated 2019-12-09, is a stale publication record and is not used here as the current project version.

Accessibility, a desktop text-input matrix, and a terminal widget were not established from the README.

## Terminal building blocks

These libraries matter because several toolkits have no official terminal widget. A later terminal decision is a separate ticket. This section only records what a GUI toolkit can already embed.

[`alacritty_terminal`](https://docs.rs/alacritty_terminal/latest/alacritty_terminal/) **0.26.0** is a library for writing terminal emulators. Its docs list an event loop that performs I/O on the pseudoterminal, a grid, and `Term`. crates.io reported it updated 2026-04-06. It draws nothing by itself.

[`iced_term` 0.8.0](https://github.com/Harzu/iced_term) is a terminal emulator widget powered by iced and an alacritty terminal backend. The README lists PTY rendering, keyboard input, mouse interaction, resizing, scrolling, selection, and multiple instances. It says the widget was tested on macOS, Linux, and Windows, and that the API stays unstable until iced 1.0. The published crate depends on iced ^0.14.0 and alacritty_terminal ^0.25.1 ([crates.io dependencies](https://crates.io/api/v1/crates/iced_term/0.8.0/dependencies)). The README includes a `split_view` example. crates.io reported iced_term updated 2026-03-27.

[`egui_term` 0.1.0](https://github.com/Harzu/egui_term) is a terminal emulator widget powered by egui and an alacritty terminal backend. The README lists PTY rendering, keyboard input, resizing, scrolling, focus, and selection, and says the widget was tested on macOS, Linux, and Windows. The published crate depends on egui ^0.31.0 and alacritty_terminal ^0.25.0 ([crates.io dependencies](https://crates.io/api/v1/crates/egui_term/0.1.0/dependencies)). Current egui on crates.io is 0.38.1. crates.io reported egui_term updated 2025-04-24. The master [`Cargo.toml`](https://raw.githubusercontent.com/Harzu/egui_term/master/Cargo.toml) depends on egui 0.35 and alacritty_terminal 0.26, which is newer than the published crate and still behind egui 0.38.1.

[VTE `Vte.Terminal`](https://gnome.pages.gitlab.gnome.org/vte/gtk4/class.Terminal.html) is a GTK 4 terminal widget and implements `GtkAccessible` and `GtkAccessibleText`. Rust bindings are in [`vte4`](https://docs.rs/vte4/latest/vte4/). Windows support was not confirmed; see gtk4-rs above.

Freya documents `terminal` and `terminal-pty` in its own crate docs and README.

Webview UIs, including current Tauri, Dioxus desktop, and a Tauri app with a Rust frontend, can host a web terminal because they render HTML. That does not create a native terminal widget.

For Slint, Dioxus Native, Floem, Xilem, GPUI, Vizia, FLTK, and Makepad, the primary sources checked for this note did not show an official terminal widget.

## Facts a decision still needs

- Whether the rewrite requires OS-native widgets, or whether a consistent custom look on all three platforms is acceptable. GTK, Slint's `native` style, and the custom-drawn toolkits answer that differently, and GTK's own Windows docs say the builtin theme looks like Windows 7.
- Whether screen-reader support on Linux, macOS, and Windows is a ship requirement. iced upstream has no merged AccessKit support. Floem's AccessKit feature is optional and off by default. FLTK and Makepad accessibility was not established from the sources checked. GPUI requires the application to author roles and names. GTK standard controls are accessible by default, and GTK's Windows backend is documented as Active Accessibility.
- Whether input-method composition for host names, settings fields, and the terminal must be proven on each platform before a toolkit is chosen. winit exposes IME APIs. iced master requests an input method. GTK documents `GtkIMContext` preedit. GPUI says input methods behave as users expect. Several READMEs do not document IME behavior.
- Whether the terminal must be a toolkit widget, a third-party widget, a from-scratch renderer on an emulator core, or a web terminal inside a webview. `iced_term` tracks iced 0.14. `egui_term` 0.1.0 tracks egui 0.31. VTE Windows support is unconfirmed. Freya documents a PTY terminal feature. Webview shells can host HTML terminals and keep a webview in the product.
- Whether a host list of realistic size needs a virtualized list. GTK `GtkListView`, Slint `ListView`, Floem's virtual list example, and GPUI's virtualized list examples are documented. iced 0.14 documents `scrollable` and `pane_grid`; a virtual list was not confirmed there.
- Whether split panes must match the current recursive split, resize, and drag-reorder behavior. iced `pane_grid` documents splits, resize, drag and drop, and programmatic split, swap, and resize. GTK `GtkPaned` documents two panes and a drag handle. Other toolkits would need a custom split layout unless a later check finds a built-in equivalent.
- License constraints. Slint's royalty-free license requires attribution and does not allow exposing Slint APIs. Other toolkits checked here publish ordinary open-source licenses on their crate or repository pages; a license review was not the job of this note.
- API stability. iced, Xilem, Floem, GPUI, egui, and Dioxus Native or Blitz each have primary-source statements that the API is experimental, maturing, pre-1.0, or still incomplete. Slint's README says it follows a stable 1.x API.
- Packaging. GTK Windows apps must ship GTK. Tauri and Dioxus desktop depend on the system webview, which differs by OS. Custom-drawn toolkits ship their own renderer and still depend on platform windowing and GPU or software fallbacks.
- The terminal-widget ticket and the GUI-toolkit ticket are separate. A toolkit without a terminal widget can still be viable if a later terminal decision supplies the view. A toolkit with a terminal widget still has to satisfy windowing, accessibility, text input, and the host list.

## Sources checked

Primary sources used above: project READMEs, crate docs, official platform docs, and the current NoSuckShell architecture and README. Secondary toolkit surveys were not used.

Pages that failed or were incomplete on 2026-12-31, and were therefore not used as evidence: iced master `docs/accessibility.md` (HTTP 404), `https://docs.gtk.org/vte-2.91-gtk4/` (HTTP 404), and the Microsoft WebView2 accessibility URL that returned HTTP 404. VTE facts come from [GNOME VTE GTK 4 docs](https://gnome.pages.gitlab.gnome.org/vte/gtk4/class.Terminal.html).
