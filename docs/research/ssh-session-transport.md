# OpenSSH in a PTY versus a Rust SSH library

Research for [GitHub issue 158](https://github.com/d0dg3r/NoSuckShell/issues/158). This note records facts a later transport decision needs. It does not choose a transport.

Standing preference used as context, not as a decision: SSH config remains the source of truth, and saving a host must not destroy the config file. See the map issue [GitHub issue 155](https://github.com/d0dg3r/NoSuckShell/issues/155).

Sources are the current app, OpenSSH manuals, and crate or library documentation. Local `ssh -G` output is included only as a check of OpenSSH `Host` matching on this workstation (`OpenSSH_10.6p2`).

## Current terminal session path

The architecture overview states that the terminal uses system `ssh` in a PTY, and that SFTP uses `ssh2` over direct TCP. See [docs/architecture.md](../architecture.md).

[`apps/desktop/src-tauri/src/session.rs`](../../apps/desktop/src-tauri/src/session.rs) allocates a PTY with `portable-pty`, builds an `ssh` command, and spawns that command on the PTY slave. The master side is the byte pipe to the UI: output is emitted as `session-output`, input is written to the master, and resize changes the local PTY size.

`build_ssh_command` always passes:

- `-o StrictHostKeyChecking=...` from host metadata or quick connect
- `-o UserKnownHostsFile=<effective SSH dir>/known_hosts`
- `-o ConnectTimeout=...` and `-o ConnectionAttempts=1`
- `-p <port>`
- `-i <identity>` when an identity file is set
- `-J <proxyJump>` when ProxyJump is set
- `-o ProxyCommand=...` when ProxyCommand is set
- destination `user@HostName`, or `HostName` when user is empty

It does not pass the `Host` alias as the destination. It does not pass `-F`. On Unix the program is `ssh` from `PATH`. On Windows it prefers `%WINDIR%\System32\OpenSSH\ssh.exe`, then Git's `ssh.exe`.

The UI refuses to connect a saved host unless both alias and `HostName` are set. See `connectToHost` in [`apps/desktop/src/App.tsx`](../../apps/desktop/src/App.tsx).

Before spawn, [`resolve_host_config_for_session`](../../apps/desktop/src-tauri/src/secure_store.rs) merges the Identity Store binding and linked user onto the parsed host: user, HostName, identity file, ProxyJump, ProxyCommand.

The PTY child environment sets `TERM=xterm-256color`. `portable-pty` `CommandBuilder` defaults to making the PTY the controlling terminal. See [portable-pty CommandBuilder](https://docs.rs/portable-pty/0.9.0/portable_pty/cmdbuilder/struct.CommandBuilder.html).

Host-key confirmation in the terminal is not a structured SSH callback. The reader thread sets `host_key_prompt` when a chunk contains `Are you sure you want to continue connecting`. Password, passphrase, and keyboard-interactive prompts travel as ordinary PTY text.

## Current SFTP path

[`apps/desktop/src-tauri/src/sftp.rs`](../../apps/desktop/src-tauri/src/sftp.rs) is a separate transport. It opens TCP to `HostName:port`, starts libssh2 through the `ssh2` crate, verifies the host key, then authenticates.

If `proxy_jump` or `proxy_command` is non-empty, SFTP returns an error and does not connect. The file comment and [docs/architecture.md](../architecture.md) both record that limitation.

SFTP authentication uses the identity file when one is set (`userauth_pubkey_file` with passphrase `None`). Otherwise it uses `userauth_agent`. There is no password or keyboard-interactive path in `authenticate`.

## What spawning system `ssh` in a PTY currently provides

### Interactive terminal behaviour

OpenSSH requests a remote pseudo-terminal for an interactive session only when the client itself has a TTY, unless `-t` or `-T` overrides that. See [ssh(1)](https://man.openbsd.org/ssh). A GUI process has no controlling terminal of its own. Spawning `ssh` on a PTY slave gives the client a local TTY, so a login session can allocate a remote PTY, receive window-size changes from the local PTY, and show TTY prompts.

The same `ssh(1)` page says that if `ssh` needs a passphrase, it reads it from the current terminal when it was run from a terminal. `SSH_ASKPASS` is the fallback when there is no terminal.

OpenSSH also documents escape sequences such as `~.` only after a pseudo-terminal has been requested. See [ssh(1)](https://man.openbsd.org/ssh).

### ProxyJump and ProxyCommand

`-J destination` is a shortcut for `ProxyJump`. Multiple hops are comma-separated. Command-line options generally apply to the destination host, not to jump hosts; jump-host settings come from `~/.ssh/config`. See [ssh(1)](https://man.openbsd.org/ssh).

`ProxyJump` connects to each jump host and then forwards TCP to the next hop. `ProxyCommand` runs a user command whose stdin/stdout become the transport. The two options compete: whichever is specified first prevents later instances of the other. See [ssh_config(5)](https://man.openbsd.org/ssh_config).

The current terminal path can therefore use OpenSSH's own jump and proxy implementation, including multi-hop `-J`, as long as the resolved `HostConfig` supplies those fields. Jump-host `User`, `Port`, and identity still depend on OpenSSH reading a config file, because the app does not pass jump-specific flags.

The current SFTP path does not use that implementation.

### Agent authentication

`ssh` uses `SSH_AUTH_SOCK` to find the agent. See [ssh(1)](https://man.openbsd.org/ssh) and [ssh-agent(1)](https://man.openbsd.org/ssh-agent). `IdentityAgent` can override that socket. See [ssh_config(5)](https://man.openbsd.org/ssh_config).

The session spawn does not clear the environment, so a GUI process that inherited `SSH_AUTH_SOCK` can pass it to `ssh`. If no identity file is passed, OpenSSH tries default identity files and agent identities unless `IdentitiesOnly` is set. See [ssh_config(5)](https://man.openbsd.org/ssh_config) `IdentityFile`.

SFTP agent auth is a separate libssh2/`ssh2` call, not OpenSSH.

### known_hosts

OpenSSH stores user keys in `~/.ssh/known_hosts` and also checks `/etc/ssh/ssh_known_hosts`. `StrictHostKeyChecking` controls unknown or changed keys. Default user files are `~/.ssh/known_hosts` and `~/.ssh/known_hosts2`. Default global files are `/etc/ssh/ssh_known_hosts` and `/etc/ssh/ssh_known_hosts2`. See [ssh(1)](https://man.openbsd.org/ssh) and [ssh_config(5)](https://man.openbsd.org/ssh_config).

The terminal path overrides only `UserKnownHostsFile` to the effective SSH directory. It does not override `GlobalKnownHostsFile`, so system files remain whatever the local `ssh` would use.

`UpdateHostKeys` is enabled by default only if the user has not overridden the default `UserKnownHostsFile`. See [ssh_config(5)](https://man.openbsd.org/ssh_config). The current `-o UserKnownHostsFile=...` is such an override, even when the path is the usual user file.

Hashed host names, `@cert-authority`, `@revoked`, host certificates, `HostKeyAlias`, and `KnownHostsCommand` are OpenSSH client behaviours. A library path would have to reproduce the subset the product needs.

SFTP already reimplements a subset: it loads user and system known-hosts files, checks several host-name forms, and falls back to `ssh-keygen -F` for hashed lines. See [`sftp.rs`](../../apps/desktop/src-tauri/src/sftp.rs). Unknown keys are not accepted on the SFTP path; the error tells the user to connect once in the terminal.

### Config fidelity on the current terminal path

OpenSSH reads configuration in this order: command-line options, user config, system config. For each directive, the first obtained value wins, except where a directive documents additive behaviour such as `IdentityFile`. `Host` patterns match the hostname argument given on the command line, unless canonicalisation changes that. See [ssh_config(5)](https://man.openbsd.org/ssh_config).

Because `build_ssh_command` uses `HostName` as the destination, OpenSSH matches `Host` blocks against that name, not against the NoSuckShell alias. A local check with `ssh -G -F` on this workstation showed `Host prod` / `HostName 10.0.0.5` applying when the destination was `prod`, and not applying `User`, `ProxyJump`, `IdentityFile`, or `ForwardAgent` from that block when the destination was `10.0.0.5`. `Host *` still applied.

The app compensates for a few fields by putting resolved values on the command line: user, port, identity, ProxyJump, ProxyCommand, StrictHostKeyChecking. Directives the narrow parser never reads, such as `ForwardAgent`, `LocalForward`, `IdentityAgent`, `ControlMaster`, `Include`, and `Match`, apply only if OpenSSH matches them against the destination string actually passed. `Host *` can still apply. An alias-only block does not apply when the destination is a different `HostName`.

The user config OpenSSH reads by default is `~/.ssh/config`. `-F` selects another user file and skips the system file. See [ssh(1)](https://man.openbsd.org/ssh). The app can override the SSH directory used for its own parser and for `UserKnownHostsFile` ([`ssh_home.rs`](../../apps/desktop/src-tauri/src/ssh_home.rs)), but the spawned `ssh` is not given `-F`. If the override is not `~/.ssh`, OpenSSH still reads the default user config.

The app parser keeps only non-wildcard `Host` stanzas and the keys `HostName`, `User`, `Port`, `IdentityFile`, `ProxyJump`, and `ProxyCommand`. See [`ssh_config.rs`](../../apps/desktop/src-tauri/src/ssh_config.rs). `Include`, `Match`, `Host *`, and unknown directives are not represented in `HostConfig`. Saving a host currently rewrites the file through `write_hosts` / `render_hosts`. That save behaviour is a separate config-preservation issue; it is recorded here because transport fidelity depends on what remains in the file OpenSSH actually reads.

Command-line values win over config. A resolved Identity Store value passed as `-i` or `-J` therefore overrides a different value in the config file for that connection.

## What a Rust SSH library would change

A library client would speak SSH itself. Interactive PTY allocation, window-change, authentication prompts, host-key policy, jump hops, proxy commands, agent use, and config evaluation would become application code, unless the chosen stack already implements that piece.

The current SFTP path is already a library path. Its missing ProxyJump/ProxyCommand support is evidence of work a library terminal would also have to do, not evidence that every library lacks the protocol hooks.

### russh

[russh](https://docs.rs/russh/latest/russh/) is an async Tokio SSH client and server library. The [README](https://github.com/Eugeny/russh) describes it as a low-level protocol library: channels, authentication, key exchange, forwarding. It began as a fork of Thrussh and is maintained separately.

Relevant client facts from russh 0.67.1 docs:

- `client::connect` opens TCP; `client::connect_stream` accepts any `AsyncRead + AsyncWrite` stream. See [client module](https://docs.rs/russh/latest/russh/client/index.html) and [connect_stream](https://docs.rs/russh/latest/russh/client/fn.connect_stream.html).
- `Handler::check_server_key` must be implemented. The default rejects all keys. russh does not apply OpenSSH `known_hosts` policy by itself. See [Handler](https://docs.rs/russh/latest/russh/client/trait.Handler.html).
- `keys::known_hosts` can check or record keys at the default location or a given path, including `check_known_hosts(host, port, pubkey)`. See [known_hosts](https://docs.rs/russh/latest/russh/keys/known_hosts/index.html) and [check_known_hosts](https://docs.rs/russh/latest/russh/keys/known_hosts/fn.check_known_hosts.html). The README lists hashed `known_hosts` entries under the `hash-sha1` feature.
- Authentication helpers include password, keyboard-interactive, public key, OpenSSH certificates, and agent signing through `authenticate_publickey_with` and the `Signer` impl on `AgentClient`. See [Handle](https://docs.rs/russh/latest/russh/client/struct.Handle.html) and [AgentClient](https://docs.rs/russh/latest/russh/keys/agent/client/struct.AgentClient.html). `AgentClient::connect_env` uses `SSH_AUTH_SOCK`.
- A session channel can `request_pty`, `request_shell`, and `window_change`. See [Channel](https://docs.rs/russh/latest/russh/struct.Channel.html).
- `channel_open_direct_tcpip` is the protocol hook for forwarding through an already authenticated jump host. See [Handle](https://docs.rs/russh/latest/russh/client/struct.Handle.html).
- russh does not document an OpenSSH `ssh_config` parser in the core crate.

[russh-config](https://docs.rs/russh-config/latest/russh_config/) 0.67.0 is a separate, partial config layer. Its [`HostConfig`](https://docs.rs/russh-config/latest/russh_config/struct.HostConfig.html) stores `user`, `hostname`, `port`, `identity_file`, `proxy_command`, `proxy_jump`, `add_keys_to_agent`, `user_known_hosts_file`, and `strict_host_key_checking`. The published [source](https://docs.rs/russh-config/latest/src/russh_config/lib.rs.html) shows:

- `Host` glob and negated patterns, first-value merge, additive `IdentityFile`
- no `Include` handling
- no `Match` handling
- `StrictHostKeyChecking` stored as a bool: `no` becomes false, every other value becomes true
- `Config::stream()` uses `ProxyCommand` or direct TCP; it does not open a `ProxyJump` chain
- `ProxyCommand` is split on spaces and executed without a shell ([proxy.rs](https://docs.rs/russh-config/latest/src/russh_config/proxy.rs.html))

OpenSSH `ProxyCommand` is executed through the user's shell and accepts tokens such as `%h` and `%p`. See [ssh_config(5)](https://man.openbsd.org/ssh_config). russh-config expands `%u`, `%h`, `%H`, `%p`, and `%%`, then rejects some unsafe host or user values.

Using russh for the terminal would therefore keep protocol control in-process, including PTY requests and jump forwarding as `direct-tcpip`, and would require the app to own host-key UI, prompt UI, agent policy, and a config evaluator at least as complete as the product requires. russh-config is not a drop-in OpenSSH config implementation.

### ssh2 and libssh2

The app already depends on [`ssh2` 0.9](https://docs.rs/ssh2/latest/ssh2/) with `vendored-openssl`. See [`apps/desktop/src-tauri/Cargo.toml`](../../apps/desktop/src-tauri/Cargo.toml). `ssh2` is a Rust binding to [libssh2](https://www.libssh2.org/), a client-side SSH2 C library.

libssh2 documents key exchange, host keys, ciphers, password / public-key / keyboard-interactive authentication, shell/exec/direct-tcpip channels, PTY requests, and SFTP. The application supplies the socket. See [libssh2](https://www.libssh2.org/).

`ssh2::Session` takes an already connected stream, then `handshake`. See [Session](https://docs.rs/ssh2/latest/ssh2/struct.Session.html). Jump or proxy support is therefore possible only if the app first obtains a stream to the target, for example by connecting to a jump host and opening `channel_direct_tcpip`, or by wiring a proxy process. The current SFTP code does not do that.

`ssh2` can talk to an agent (`Agent::connect`, `userauth_agent`), read OpenSSH known-hosts files, request a PTY, change PTY size, and request agent forwarding. See [Agent](https://docs.rs/ssh2/latest/ssh2/struct.Agent.html), [KnownHosts](https://docs.rs/ssh2/latest/ssh2/struct.KnownHosts.html), and [Channel](https://docs.rs/ssh2/latest/ssh2/struct.Channel.html).

`userauth_agent` tries the first identity in the agent. The `ssh2` docs say to use `Agent` directly when more control is needed. See [Session::userauth_agent](https://docs.rs/ssh2/latest/ssh2/struct.Session.html).

libssh2 `libssh2_userauth_publickey_fromfile_ex` describes authentication with a public key file or a PEM-encoded private key file. See [libssh2_userauth_publickey_fromfile_ex](https://www.libssh2.org/libssh2_userauth_publickey_fromfile_ex.html). The current SFTP path calls that family of API with passphrase `None`. Whether a given OpenSSH-format encrypted key works is a compatibility fact to measure against the libssh2 build in use; the public libssh2 page cited here describes PEM.

libssh2 known-host check compares a host name and key against a loaded collection and returns match, mismatch, not found, or failure. See [libssh2_knownhost_check](https://libssh2.org/libssh2_knownhost_check.html). The current SFTP code already treats hashed entries as a special case and shells out to `ssh-keygen -F`.

Neither libssh2 nor `ssh2` documents an OpenSSH config parser. Algorithm lists on the libssh2 site are the library's own, not the local OpenSSH client's.

A blocking `ssh2` session serialises operations on that session. See [Session](https://docs.rs/ssh2/latest/ssh2/struct.Session.html). The current SFTP path is already blocking, as noted in [docs/performance.md](../performance.md).

### thrussh

[thrussh](https://docs.rs/thrussh/latest/thrussh/) 0.49.0 is still published. Its crate docs describe the same handler/channel client model and point to `thrussh-config` for `ProxyCommand`-style streams. The [crates.io page](https://crates.io/crates/thrussh) lists later 0.4x releases in 2026.

[thrussh-config 0.6.0](https://docs.rs/thrussh-config/latest/thrussh_config/struct.Config.html) exposes `user`, `host_name`, `port`, `identity_file`, `proxy_command`, and `add_keys_to_agent`. That published struct does not include `proxy_jump`.

The russh README states that russh started as a Thrussh fork and has since been reworked independently. For a new library evaluation, thrussh remains a living crate, and its config helper is narrower than current russh-config on ProxyJump. This note does not treat thrussh as abandoned, and it does not treat the two crates as interchangeable.

## Comparison

| Concern | Current terminal: system `ssh` in a PTY | russh (+ russh-config) | ssh2 / libssh2 | thrussh (+ thrussh-config) |
| --- | --- | --- | --- | --- |
| Who speaks SSH | Local OpenSSH binary | In-process Rust | In-process libssh2 via `ssh2` | In-process Rust |
| Interactive remote PTY | Yes, because the client has a local PTY; OpenSSH requests a remote PTY when the client has a TTY | App must `request_pty` / `request_shell` and bridge bytes to the UI terminal | App must `request_pty` / `shell` and bridge bytes | Same handler/channel model as russh docs |
| Password / passphrase / keyboard-interactive | OpenSSH prompts on the PTY | App must drive auth APIs and UI | Library has password and keyboard-interactive APIs; current SFTP path uses neither | Client auth APIs exist; app still owns UI |
| ProxyJump | OpenSSH `-J` / `ProxyJump`, including multi-hop | Parsed by russh-config; `stream()` does not implement jumps. App can use `direct-tcpip` after a jump login | No config or jump client. `channel_direct_tcpip` exists as a building block | thrussh-config 0.6.0 does not expose `proxy_jump` |
| ProxyCommand | OpenSSH runs the configured command | russh-config can spawn a space-split command and use its stdio as the stream | App must supply the stream | thrussh docs point to thrussh-config `proxy_command` |
| Agent auth | OpenSSH uses `SSH_AUTH_SOCK` / `IdentityAgent` and default identity search | `AgentClient` + `authenticate_publickey_with` | `userauth_agent` or explicit `Agent` identities | Agent client appears in thrussh docs examples |
| known_hosts | OpenSSH policy, hashed names, system files, `StrictHostKeyChecking` | App must implement policy in `check_server_key`; helpers can read/write known_hosts files | `KnownHosts` read/check/add; current SFTP already wraps this and still uses `ssh-keygen -F` for hashes | Handler must check the server key; no OpenSSH policy in the core docs cited here |
| Config fidelity | Full local OpenSSH evaluation, but only for the destination string and `-F` file actually used. Current spawn uses `HostName`, default `~/.ssh/config`, and a few CLI overrides | russh-config reads a subset: Host patterns, a handful of keys, no `Include`/`Match` | No parser in libssh2/`ssh2` | thrussh-config subset, no `proxy_jump` field in 0.6.0 |
| Host-key prompt UX | OpenSSH ask text on the PTY; UI greps one English prompt string | Structured callback; UI must be built | App inspects check results; SFTP already has mismatch/unknown payloads | Structured callback |
| Extra runtime dependency | Requires a usable `ssh` binary; Windows search path is hardcoded in `session.rs` | Crypto backend feature required by russh | Already vendored for SFTP | Tokio client/server crate |
| SFTP today | Not used for SFTP | Could share one stack with a future SFTP client (`russh-sftp` is listed by russh) | Already the SFTP stack; still no jump/proxy | Possible, not present in this app |

## Facts a decision still needs

These are open measurements or product choices. They are not recommendations.

1. Whether terminal sessions must honour alias-keyed `Host` blocks, `Include`, `Match`, `ControlMaster`, forwards, and `IdentityAgent`, or only the fields the app already resolves onto `HostConfig`.
2. Whether the destination passed to OpenSSH should stay `HostName` or become the alias, and whether an SSH-directory override must be passed with `-F`.
3. Whether jump-host settings must come from the same config file the app edits, including when the SSH directory is overridden.
4. Whether SFTP must gain the same ProxyJump and ProxyCommand behaviour as the terminal, and whether both paths must share one transport.
5. Which host-key cases are in scope: hashed names, certificates, `@revoked`, `HostKeyAlias`, changed keys, and `UpdateHostKeys`.
6. Which auth cases are in scope for a GUI: agent, encrypted identity files, password, keyboard-interactive, certificates, PKCS#11, and FIDO keys.
7. Whether Windows and macOS can assume a compatible OpenSSH client, and what happens when only Git's `ssh` is present.
8. Whether a library path must match the local OpenSSH algorithm set for the servers this product actually reaches. libssh2 and russh publish their own algorithm lists.
9. How much of OpenSSH config russh-config or another parser would have to grow before config can remain the source of truth.
10. Whether the rewrite keeps a PTY-backed terminal widget fed by raw bytes, which both the current `ssh` path and a library PTY channel can provide.
11. The current save path rewrites the config file. A later config-preservation decision is independent of transport, but any transport that re-reads the file inherits whatever save leaves behind.

## Sources

- Current app: [`apps/desktop/src-tauri/src/session.rs`](../../apps/desktop/src-tauri/src/session.rs), [`apps/desktop/src-tauri/src/sftp.rs`](../../apps/desktop/src-tauri/src/sftp.rs), [`apps/desktop/src-tauri/src/ssh_config.rs`](../../apps/desktop/src-tauri/src/ssh_config.rs), [`apps/desktop/src-tauri/src/ssh_home.rs`](../../apps/desktop/src-tauri/src/ssh_home.rs), [`apps/desktop/src-tauri/src/secure_store.rs`](../../apps/desktop/src-tauri/src/secure_store.rs), [`apps/desktop/src-tauri/src/host_metadata.rs`](../../apps/desktop/src-tauri/src/host_metadata.rs), [`apps/desktop/src/App.tsx`](../../apps/desktop/src/App.tsx), [`docs/architecture.md`](../architecture.md), [`docs/performance.md`](../performance.md)
- OpenSSH: [ssh(1)](https://man.openbsd.org/ssh), [ssh_config(5)](https://man.openbsd.org/ssh_config), [ssh-agent(1)](https://man.openbsd.org/ssh-agent)
- russh: [crate docs](https://docs.rs/russh/latest/russh/), [README](https://github.com/Eugeny/russh), [Handler](https://docs.rs/russh/latest/russh/client/trait.Handler.html), [Handle](https://docs.rs/russh/latest/russh/client/struct.Handle.html), [Channel](https://docs.rs/russh/latest/russh/struct.Channel.html), [known_hosts](https://docs.rs/russh/latest/russh/keys/known_hosts/index.html), [AgentClient](https://docs.rs/russh/latest/russh/keys/agent/client/struct.AgentClient.html)
- russh-config: [crate docs](https://docs.rs/russh-config/latest/russh_config/), [HostConfig](https://docs.rs/russh-config/latest/russh_config/struct.HostConfig.html), [lib.rs](https://docs.rs/russh-config/latest/src/russh_config/lib.rs.html), [proxy.rs](https://docs.rs/russh-config/latest/src/russh_config/proxy.rs.html)
- ssh2 / libssh2: [ssh2 crate](https://docs.rs/ssh2/latest/ssh2/), [Session](https://docs.rs/ssh2/latest/ssh2/struct.Session.html), [Channel](https://docs.rs/ssh2/latest/ssh2/struct.Channel.html), [KnownHosts](https://docs.rs/ssh2/latest/ssh2/struct.KnownHosts.html), [libssh2](https://www.libssh2.org/), [libssh2_knownhost_check](https://libssh2.org/libssh2_knownhost_check.html), [libssh2_userauth_publickey_fromfile_ex](https://www.libssh2.org/libssh2_userauth_publickey_fromfile_ex.html)
- thrussh: [crate docs](https://docs.rs/thrussh/latest/thrussh/), [crates.io](https://crates.io/crates/thrussh), [thrussh-config Config](https://docs.rs/thrussh-config/latest/thrussh_config/struct.Config.html)
- PTY helper: [portable-pty CommandBuilder](https://docs.rs/portable-pty/0.9.0/portable_pty/cmdbuilder/struct.CommandBuilder.html)
