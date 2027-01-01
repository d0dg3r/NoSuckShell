use std::process::Command;

use freya::clipboard::Clipboard;
use freya::prelude::*;
use freya::terminal::{TerminalError, TerminalId};

use crate::split::{OpenSession, WorkspaceState, pane_button};
use crate::{SIDE, TEXT};

const ACTIVE: (u8, u8, u8) = (74, 52, 18);

/// Broadcast of one window. Nothing of it is saved, so a restart begins with broadcast off.
#[derive(Clone, Copy)]
pub struct Broadcast {
    on: State<bool>,
    targets: State<Vec<TerminalId>>,
    pub failure: State<Option<String>>,
}

pub fn use_broadcast() -> Broadcast {
    Broadcast {
        on: use_state(|| false),
        targets: use_state(Vec::new),
        failure: use_state(|| None),
    }
}

impl Broadcast {
    pub fn is_on(&self) -> bool {
        *self.on.read()
    }

    pub fn is_target(&self, session: TerminalId) -> bool {
        self.targets.read().contains(&session)
    }

    pub fn toggle_target(mut self, session: TerminalId) {
        self.failure.set(None);
        if self.is_target(session) {
            self.targets.write().retain(|target| *target != session);
        } else {
            self.targets.write().push(session);
        }
    }

    /// Forget targets whose session is gone.
    pub fn keep_open(mut self, open: &[TerminalId]) {
        self.targets.write().retain(|target| open.contains(target));
    }

    fn toggle(mut self) {
        let on = !*self.on.peek();
        self.on.set(on);
        if !on {
            self.targets.set(Vec::new());
            self.failure.set(None);
        }
    }

    /// Make every session of the window a target, or none when all are targets already.
    fn toggle_all(mut self, open: Vec<TerminalId>) {
        self.failure.set(None);
        let all = open.iter().all(|session| self.is_target(*session));
        self.targets.set(if all { Vec::new() } else { open });
    }
}

/// Send the keyboard or a paste of `origin` to the selected targets, or to `origin` without any.
/// A failed target does not keep the input from the others.
fn send(
    workspace: WorkspaceState,
    origin: &OpenSession,
    input: impl Fn(&OpenSession) -> Result<(), TerminalError>,
) {
    let mut broadcast = workspace.broadcast;
    let sessions = workspace.sessions();
    let targets: Vec<_> = sessions
        .iter()
        .filter(|session| broadcast.is_on() && broadcast.is_target(session.handle.id()))
        .collect();
    if targets.is_empty() {
        let _ = input(origin);
        return;
    }
    let mut failed = Vec::new();
    for target in targets {
        if let Err(error) = input(target) {
            failed.push(target.title());
            if matches!(error, TerminalError::Closed) {
                // The session has ended, so it is no target any longer.
                broadcast.toggle_target(target.handle.id());
            }
        }
    }
    // The message stays until the targets change, or the next key would already remove it.
    if !failed.is_empty() {
        let message = format!("Broadcast could not send input to {}.", failed.join(", "));
        broadcast.failure.set(Some(message));
    }
}

pub fn send_key(workspace: WorkspaceState, origin: &OpenSession, key: &Key, modifiers: Modifiers) {
    if is_paste_shortcut(key, modifiers) {
        let text = sanitize_paste(&clipboard_text());
        if !text.is_empty() {
            send(workspace, origin, |session| session.handle.paste(&text));
        }
        return;
    }
    if matches!(key, Key::Named(NamedKey::Shift)) {
        // Shift only changes how the mouse selects text in the view that has it.
        let _ = origin.handle.write_key(key, modifiers);
        return;
    }
    send(workspace, origin, |session| {
        session.handle.write_key(key, modifiers).map(|_| ())
    });
}

fn is_paste_shortcut(key: &Key, modifiers: Modifiers) -> bool {
    let shift = modifiers.contains(Modifiers::SHIFT);
    match key {
        Key::Character(character) => {
            shift
                && character.eq_ignore_ascii_case("v")
                && modifiers.intersects(Modifiers::CONTROL | Modifiers::META)
        }
        Key::Named(NamedKey::Insert) => shift,
        _ => false,
    }
}

fn clipboard_text() -> String {
    if let Ok(text) = Clipboard::get()
        && !text.is_empty()
    {
        return text;
    }
    if !cfg!(target_os = "linux") {
        return String::new();
    }
    // Some Wayland compositors give the clipboard only to wl-paste.
    Command::new("wl-paste")
        .arg("-n")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .unwrap_or_default()
}

/// Drop control characters, so pasted text cannot send escape sequences to a session.
fn sanitize_paste(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_control() || matches!(character, '\n' | '\r' | '\t'))
        .collect()
}

pub fn broadcast_bar(workspace: WorkspaceState) -> impl IntoElement {
    let broadcast = workspace.broadcast;
    let on = broadcast.is_on();
    let open: Vec<_> = workspace
        .sessions()
        .iter()
        .map(|session| session.handle.id())
        .collect();
    let count = open
        .iter()
        .filter(|session| broadcast.is_target(**session))
        .count();
    let status = if on { "Broadcast on" } else { "Broadcast off" };
    let targets = format!("Targets {count}");
    let text = |text: String| label().text(text).color(TEXT).font_size(14.).max_lines(1);
    rect()
        .horizontal()
        .width(Size::fill())
        .cross_align(Alignment::Center)
        .spacing(12.)
        .padding(Gaps::new(4., 10., 4., 10.))
        .overflow(Overflow::Clip)
        .background(if on { ACTIVE } else { SIDE })
        .a11y_role(AccessibilityRole::Group)
        .a11y_alt(format!("{status}, {targets}"))
        .child(text(status.to_string()))
        .child(text(targets))
        .child(pane_button(
            if on { "Turn off broadcast" } else { "Turn on broadcast" },
            move || {
                broadcast.toggle();
                workspace.refocus();
            },
        ))
        .maybe_child((on && !open.is_empty()).then(|| {
            pane_button("All visible", move || {
                broadcast.toggle_all(open.clone());
                workspace.refocus();
            })
        }))
        .maybe_child((count > 0).then(|| {
            pane_button("Clear targets", move || {
                broadcast.keep_open(&[]);
                workspace.refocus();
            })
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paste_loses_control_characters_but_keeps_its_lines() {
        assert_eq!(
            sanitize_paste("ls\u{1b}[201~\0 -l\u{7f}\u{9b}\n\tü\r\n"),
            "ls[201~ -l\n\tü\r\n"
        );
    }

    #[test]
    fn only_the_terminal_shortcuts_paste() {
        let key = |text: &str| Key::Character(text.into());
        assert!(is_paste_shortcut(&key("V"), Modifiers::CONTROL | Modifiers::SHIFT));
        assert!(is_paste_shortcut(&Key::Named(NamedKey::Insert), Modifiers::SHIFT));
        assert!(!is_paste_shortcut(&key("v"), Modifiers::CONTROL));
        assert!(!is_paste_shortcut(&key("V"), Modifiers::SHIFT));
    }
}
