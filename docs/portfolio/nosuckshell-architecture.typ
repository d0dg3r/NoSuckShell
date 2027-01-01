#import "theme.typ": *
#import "my-role.typ": author_name, author_role

#let repo-root = "../.."

#show: page-setup

#align(center)[
  #v(0.5cm)
  #image(repo-root + "/img/logo_terminal.png", width: 56pt)
  #v(0.35cm)
  #text(size: 24pt, weight: "bold", fill: bronze)[NoSuckShell]
  #v(0.15cm)
  #text(size: 12pt, fill: text-secondary)[Architecture Overview]
  #v(0.1cm)
  #text(size: 9.5pt, fill: text-muted)[Cross-platform SSH manager · Tauri 2 + React]
  #v(0.45cm)
]

#figure(
  image(repo-root + "/docs/media/screenshots/store-ms-snap/01-main.png", width: 92%),
  caption: [Split workspace — host list with embedded SSH session.],
)

#v(0.25cm)

#grid(
  columns: (1fr, 1fr, 1fr),
  gutter: 10pt,
  callout[
    #section-kicker[Problem]
    Power users juggle many SSH hosts, layouts, SFTP panes, and Proxmox consoles across tools.
  ],
  callout[
    #section-kicker[Solution]
    A Tauri desktop app unifies terminals, file panes, layout profiles, and Proxmox noVNC in one workspace.
  ],
  callout[
    #section-kicker[Platforms]
    Linux · macOS · Windows · Flatpak · AUR
  ],
)

#pagebreak()

= Product Features

NoSuckShell targets operators who live in SSH daily — terminals, files, and hypervisor consoles in one workspace.

#grid(
  columns: (1fr, 1fr),
  gutter: 12pt,
  feature-block("Terminal Workspace",
    [Recursive split panels with resizable dividers and drag-and-drop reorder],
    [Layout profiles: save geometry only or geometry plus host mapping],
    [Embedded xterm sessions via system #mono("ssh") in a PTY; local shell panes],
    [Quick connect, broadcast input to multiple sessions, favorites and tags],
  ),
  feature-block("Files & Hosts",
    [SFTP remote and local file panes with drag-and-drop transfers],
    [Import hosts from #mono("~/.ssh/config"); secure entity store for keys and bindings],
    [Host metadata: favorites, tags, last-used, strict host key policies],
    [Local commander and local terminal CLI launch profiles],
  ),
  feature-block("Proxmox & Hetzner Cloud",
    [Built-in Proxmox plugin: cluster inventory, noVNC/SPICE, local WebSocket proxy],
    [Built-in Hetzner Cloud plugin: projects, server list, power actions, VNC console],
    [Encrypted API token storage per provider; SSH jump from cloud inventory rows],
    [Plugin store catalog also lists AWS, Azure, GCP, DigitalOcean, Vault, Git sync add-ons],
  ),
  feature-block("Security & Delivery",
    [Password-protected encrypted backup export/import — plain JSON rejected],
    [Cross-platform: Linux, macOS, Windows · Flatpak · AUR],
    [Vitest, Playwright E2E, and Rust cargo tests in CI],
  ),
)

#callout[
  #text(weight: "semibold", fill: bronze)[Licensing model — MIT core + commercial add-ons]

  #v(0.35em)
  The *source code is MIT*. Official release binaries additionally gate a *small set of built-in plugins* behind *Ed25519-signed license tokens* — a separate commercial unlock, not a second copyright on the repo.

  #v(0.35em)
  + *Free:* full SSH workspace, SFTP, Proxmox sidebar (when configured), backups, layout profiles — no account required.
  + *Paid add-ons:* unlock entitlement strings in the token (e.g. NSS-Commander file panes, Hetzner Cloud plugin). Plugins ship *inside the binary*; the in-app plugin store is catalog + Ko-fi purchase link + paste-token activation — no remote plugin download.
  + *Offline-first:* the desktop verifies signatures locally (#mono("nosuckshell.license.json")); the private signing key never leaves the server.
  + *Trials & expiry:* tokens may carry an #mono("exp") timestamp; admin issue endpoint supports time-boxed eval licenses.
]

#styled-table(
  (1.1fr, 1.9fr),
  table-header[Add-on (examples), Entitlement],
  [NSS-Commander file panes], [#mono("dev.nosuckshell.addon.file-workspace")],
  [Hetzner Cloud integration], [#mono("dev.nosuckshell.addon.hetzner")],
  [Proxmox integration (catalog)], [#mono("dev.nosuckshell.addon.proxmox")],
  [AWS / Azure / GCP / DigitalOcean], [Catalog entitlements in plugin store],
)

#v(0.25em)
#set text(size: 9pt, fill: text-secondary)
Purchase flow: buyer pays via *Ko-fi* → webhook hits the license server → signed token delivered to the user → *Settings → Plugins → Activate*. See #mono("docs/licensing.md") and #mono("docs/terms-of-sale.md").

#pagebreak()

= Commercial Infrastructure

The optional commerce stack is separate from day-to-day SSH usage — only needed to mint customer tokens.

#diagram-box[
  #flow-three(
    diagram-node("Ko-fi shop", sub: "Donation · shop · membership"),
    diagram-node("Cloudflare", sub: "TLS · DNS · reverse proxy", accent: accent-vod),
    diagram-node("License server", sub: "Rust · Hetzner Cloud VPS", accent: accent-live),
  )
  #v(10pt)
  #align(center)[
    #box(width: 78%)[
      diagram-node("Desktop app", sub: "Offline Ed25519 verify · plugin entitlement gates", accent: bronze)
    ]
  ]
  #v(8pt)
  #set text(size: 9pt, fill: text-secondary)
  Production: #mono("services/license-server") holds #mono("LICENSE_SIGNING_SEED_HEX") (never in the app). Official builds embed #mono("NOSUCKSHELL_LICENSE_PUBKEY_HEX") at compile time. Cloudflare terminates HTTPS for #mono("/webhooks/kofi"); the Rust service listens behind the proxy on Hetzner.
]

#bullet-list(
  [Endpoints: #mono("GET /health"), #mono("POST /admin/issue-license"), #mono("POST /webhooks/kofi")],
  [Ko-fi verification handshake via #mono("KOFI_VERIFICATION_TOKEN"); map shop tiers to entitlement lists],
  [Dev vs prod signing keys — shared dev seed for contributors only, never for paying customers],
  [Privacy: webhook payloads may contain email; production should hash/log minimally (GDPR-aware ops)],
)

#pagebreak()

= Executive Summary

NoSuckShell is an open-source (MIT) SSH manager built with *Tauri 2* — React UI plus Rust backend for sessions, crypto, and OS integration.

= System Context

#diagram-box[
  #align(center)[
    #diagram-node("React UI", sub: "xterm · Monaco · noVNC", accent: accent-vod)
  ]
  #arrow-down
  #grid(
    columns: (1fr, 1fr, 1fr),
    gutter: 8pt,
    diagram-node("Tauri IPC", sub: "invoke + events"),
    diagram-node("Rust backend", sub: "apps/desktop/src-tauri"),
    diagram-node("OS / SSH", sub: "PTY · ssh2 SFTP"),
  )
  #v(8pt)
  #set text(size: 9pt, fill: text-secondary)
  Terminal sessions spawn system #mono("ssh") in a PTY; SFTP file operations use libssh2 over direct TCP. All host metadata and encrypted stores stay on disk under the user's SSH directory.
]

= Frontend Architecture

#styled-table(
  (1fr, 1.35fr, 2.65fr),
  table-header[Area, Path, Role],
  [Root state], [#mono("App.tsx")], [Hosts, sessions, workspaces, settings modal],
  [Components], [#mono("src/components/")], [Sidebar, panes, modals, TerminalPane],
  [Features], [#mono("src/features/")], [Split layout, DnD, backup types, filters],
  [IPC facade], [#mono("tauri-api.ts")], [Single entry for all invoke calls],
  [Types], [#mono("types.ts")], [DTOs aligned with Rust Serde models],
)

= Rust Backend Modules

#styled-table(
  (1.1fr, 2.9fr),
  table-header[Module, Role],
  [#mono("session")], [PTY allocation, ssh/local shell, output events],
  [#mono("ssh_config") + #mono("secure_store")], [Parse SSH config, merge bindings, encrypted entity store],
  [#mono("host_metadata")], [Favorites, tags, last-used timestamps],
  [#mono("sftp")], [Remote/local file ops via ssh2],
  [#mono("layout_profiles")], [Persist split geometry and host mapping],
  [#mono("backup") + #mono("key_crypto")], [Password-protected encrypted backup envelope],
  [#mono("plugins/hetzner")], [Hetzner Cloud API: inventory, power, VNC console, encrypted tokens],
  [#mono("license")], [Offline Ed25519 verify, activate token, check entitlements per plugin],
  [#mono("proxmux_ws_proxy")], [Local WS bridge to Proxmox console endpoints],
)

== Technology Stack

#grid(
  columns: (1fr, 1fr),
  gutter: 12pt,
  styled-table(
    (1fr, 1.2fr),
    table-header[Area, Choice],
    [Shell], [Tauri 2],
    [UI], [React 19 · Vite 8 · TypeScript],
    [Terminal], [#mono("@xterm/xterm")],
    [Backend], [Rust · tokio · ssh2 · portable-pty],
    [Tests], [Vitest · Playwright · cargo test],
  ),
  [
    #section-kicker[Security]
    #v(0.2em)
    Backup export/import is encrypted by design; legacy plain JSON backups are rejected.

    #v(0.4em)
    #section-kicker[Workspace model]
    #v(0.2em)
    Layout profiles save geometry with or without host bindings; CLI launch profiles support one-shot local commander/terminal modes.
  ],
)

= Engineering & Quality

#styled-table(
  (1.2fr, 2.8fr),
  table-header[Gate, Practice],
  [Frontend tests], [#mono("npm test") · Vitest in #mono("apps/desktop")],
  [E2E], [Playwright under #mono("apps/desktop/e2e/")],
  [Rust checks], [#mono("cargo test") + #mono("cargo check") in src-tauri],
  [Release], [SemVer tags · aligned package.json / Cargo.toml / tauri.conf.json],
)

#v(0.3cm)
#grid(
  columns: (1fr, 1fr, 1fr),
  gutter: 8pt,
  align(center)[#pill("Ed25519 licenses", color: accent-vod)],
  align(center)[#pill("Hetzner + CF", color: bronze)],
  align(center)[#pill("Ko-fi webhooks", color: accent-live)],
)

= My Role & Contributions

#callout[
  #grid(
    columns: (auto, 1fr),
    column-gutter: 16pt,
    align(top)[
      #block(
        width: 52pt,
        height: 52pt,
        fill: bg-panel-alt,
        radius: 50%,
        stroke: 1pt + bronze,
        align(center + horizon)[
          #text(size: 18pt, fill: bronze)[JM]
        ],
      )
    ],
    [
      #text(size: 14pt, weight: "bold")[#author_name]
      #v(2pt)
      #text(size: 11pt, fill: text-secondary)[#author_role]
    ],
  )
]

#v(0.35cm)
#line(length: 100%, stroke: 0.5pt + border-subtle)
#v(0.3cm)
#align(center)[
  #set text(size: 8.5pt, fill: text-muted)
  Document generated from repository sources · NoSuckShell · MIT License\
  github.com/d0dg3r/NoSuckShell
]
