use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use freya::clipboard::Clipboard;
use freya::prelude::*;
use freya::terminal::{SelectionType, Terminal, TerminalHandle, TerminalMouseButton};
use rio_vt::crosswords::Mode;

use crate::broadcast;
use crate::split::{OpenSession, WorkspaceState};
use crate::{PANE, TEXT};

const FONT: &str = "DejaVu Sans Mono";
const FONT_SIZE: f32 = 14.;
const WHEEL_LINES: f64 = 3.;
/// Freya reports one step of a mouse wheel as this distance.
const WHEEL_STEP: f64 = 53.;
const MULTI_CLICK: Duration = Duration::from_millis(400);

/// Draws one session and sends the keyboard, pastes, and the mouse to it.
#[derive(Clone)]
pub struct SessionView {
    pub session: OpenSession,
    pub focus: AccessibilityId,
    pub workspace: WorkspaceState,
}

impl PartialEq for SessionView {
    fn eq(&self, other: &Self) -> bool {
        self.session.handle == other.session.handle && self.focus == other.focus
    }
}

#[derive(Clone, Copy)]
struct Click {
    at: Instant,
    cell: (i32, i32),
    count: u8,
}

/// The screen and the size of one cell, which turn a pointer position into a row and a column.
#[derive(Clone, Copy, Default, PartialEq)]
struct Screen {
    area: Area,
    cell: (f32, f32),
}

impl Screen {
    fn cell_at(&self, point: CursorPoint) -> (f32, f32) {
        let (width, height) = (self.cell.0.max(1.), self.cell.1.max(1.));
        (
            ((point.y as f32 - self.area.min_y()) / height).max(0.),
            ((point.x as f32 - self.area.min_x()) / width).max(0.),
        )
    }

    fn contains(&self, point: CursorPoint) -> bool {
        let (x, y) = (point.x as f32, point.y as f32);
        (self.area.min_x()..self.area.max_x()).contains(&x)
            && (self.area.min_y()..self.area.max_y()).contains(&y)
    }
}

fn cursor_cell(handle: &TerminalHandle) -> (usize, usize) {
    let position = handle.term().cursor().pos;
    (position.row.0.max(0) as usize, position.col.0)
}

impl Component for SessionView {
    fn render(&self) -> impl IntoElement {
        let workspace = self.workspace;
        let origin = self.session.clone();
        let handle = origin.handle.clone();
        let mut screen = use_state(Screen::default);
        let mut pressed = use_state(|| None::<TerminalMouseButton>);
        let mut last_click = use_state(|| None::<Click>);
        let mut wheel_rest = use_state(|| 0_f64);
        let mut composing = use_state(String::new);
        let mut cursor = use_state(|| (0_usize, 0_usize));
        // A pane can get another session. The task must then let go of the old one, or that session
        // would go on without a view.
        let mut follower = use_state(|| None::<TaskHandle>);
        use_side_effect_with_deps(&handle, move |handle| {
            if let Some(task) = follower.write().take() {
                task.try_cancel();
            }
            pressed.set_if_modified(None);
            composing.set_if_modified(String::new());
            let handle = handle.clone();
            let task = spawn(async move {
                loop {
                    cursor.set_if_modified(cursor_cell(&handle));
                    handle.output_received().await;
                }
            });
            follower.set(Some(task));
        });

        let (row, column) = *cursor.read();
        let cell = screen.read().cell;
        let text = composing.read().clone();
        // Freya offers input methods only to text fields, so a small field at the cursor has the
        // focus. An input method also opens its window there. The terminal stays a terminal for
        // screen readers.
        let input = rect()
            .position(
                Position::new_absolute()
                    .top(row as f32 * cell.1)
                    .left(column as f32 * cell.0),
            )
            .min_width(Size::px(cell.0.max(1.)))
            .height(Size::px(cell.1.max(1.)))
            .a11y_id(self.focus)
            .a11y_focusable(true)
            .a11y_role(AccessibilityRole::TextInput)
            .a11y_alt("Session input")
            .on_ime_preedit(move |event: Event<ImePreeditEventData>| {
                composing.set_if_modified(event.text.clone());
            })
            .on_key_up({
                let handle = handle.clone();
                move |event: Event<KeyboardEventData>| {
                    if event.key == Key::Named(NamedKey::Shift) {
                        handle.shift_pressed(false);
                    }
                }
            })
            .on_key_down({
                let origin = origin.clone();
                move |event: Event<KeyboardEventData>| {
                    composing.set_if_modified(String::new());
                    // The release of Shift is missed when another window takes the keyboard.
                    origin
                        .handle
                        .shift_pressed(event.modifiers.contains(Modifiers::SHIFT));
                    if is_copy_shortcut(&event.key, event.modifiers) {
                        if let Some(text) = selected_text(&origin.handle) {
                            let _ = Clipboard::set(text);
                        }
                        return;
                    }
                    broadcast::send_key(workspace, &origin, &event.key, event.modifiers);
                }
            })
            .maybe(!text.is_empty(), |input| {
                input.background(PANE).child(
                    label()
                        .text(text)
                        .font_family(FONT)
                        .font_size(FONT_SIZE)
                        .color(TEXT)
                        .text_decoration(TextDecoration::Underline)
                        .max_lines(1),
                )
            });

        rect()
            .expanded()
            .overflow(Overflow::Clip)
            .on_sized(move |event: Event<SizedEventData>| {
                let next = Screen { area: event.area, ..*screen.peek() };
                screen.set_if_modified(next);
            })
            .on_pointer_down({
                let origin = origin.clone();
                move |event: Event<PointerEventData>| {
                    let Some(button) = event.button().and_then(terminal_button) else {
                        return;
                    };
                    let handle = &origin.handle;
                    let (row, column) = screen.peek().cell_at(event.global_location());
                    if button == TerminalMouseButton::Middle && !reports_mouse(handle) {
                        broadcast::send_paste(workspace, &origin, &primary_text());
                        return;
                    }
                    let cell = (row as i32, column as i32);
                    let count = last_click
                        .peek()
                        .filter(|click| click.cell == cell && click.at.elapsed() < MULTI_CLICK)
                        .map_or(1, |click| click.count % 3 + 1);
                    last_click.set(Some(Click { at: Instant::now(), cell, count }));
                    // Another button must not replace a selection.
                    if button != TerminalMouseButton::Left && !reports_mouse(handle) {
                        return;
                    }
                    pressed.set(Some(button));
                    let selection = match count {
                        2 => SelectionType::Semantic,
                        3 => SelectionType::Lines,
                        _ => SelectionType::Simple,
                    };
                    handle.mouse_down(row, column, button, selection);
                }
            })
            // A selection goes on when the pointer leaves the view, so these are window-wide.
            .on_global_pointer_move({
                let handle = handle.clone();
                move |event: Event<PointerEventData>| {
                    let screen = *screen.peek();
                    let point = event.global_location();
                    if pressed.peek().is_some() || screen.contains(point) {
                        let (row, column) = screen.cell_at(point);
                        handle.mouse_move(row, column);
                    }
                }
            })
            .on_global_pointer_up({
                let handle = handle.clone();
                move |event: Event<PointerEventData>| {
                    let Some(button) = *pressed.peek() else {
                        return;
                    };
                    pressed.set(None);
                    let (row, column) = screen.peek().cell_at(event.global_location());
                    handle.mouse_up(row, column, button);
                    if let Some(text) = selected_text(&handle) {
                        set_primary_text(&text);
                    }
                }
            })
            .on_wheel({
                let handle = handle.clone();
                move |event: Event<WheelEventData>| {
                    let screen = *screen.peek();
                    let step = match event.source {
                        WheelSource::Line => WHEEL_STEP / WHEEL_LINES,
                        _ => f64::from(screen.cell.1.max(1.)),
                    };
                    let moved = *wheel_rest.peek() + event.delta_y / step;
                    let lines = moved.trunc();
                    wheel_rest.set(moved - lines);
                    if lines != 0. {
                        let (row, column) = screen.cell_at(event.global_location);
                        handle.wheel(lines, row, column);
                    }
                }
            })
            .child(
                Terminal::new(handle)
                    .font_family(FONT)
                    .font_size(FONT_SIZE)
                    .a11y_alt("Session view")
                    .on_measured(move |cell: (f32, f32)| {
                        let next = Screen { cell, ..*screen.peek() };
                        screen.set_if_modified(next);
                    }),
            )
            .child(input)
    }
}

fn terminal_button(button: MouseButton) -> Option<TerminalMouseButton> {
    match button {
        MouseButton::Left => Some(TerminalMouseButton::Left),
        MouseButton::Middle => Some(TerminalMouseButton::Middle),
        MouseButton::Right => Some(TerminalMouseButton::Right),
        _ => None,
    }
}

/// Whether the remote program asked for the mouse. It then gets every button.
fn reports_mouse(handle: &TerminalHandle) -> bool {
    handle.term().mode().intersects(Mode::MOUSE_MODE)
}

fn selected_text(handle: &TerminalHandle) -> Option<String> {
    handle.get_selected_text().filter(|text| !text.is_empty())
}

fn is_copy_shortcut(key: &Key, modifiers: Modifiers) -> bool {
    let control = modifiers.contains(Modifiers::CONTROL);
    let shift = modifiers.contains(Modifiers::SHIFT);
    match key {
        Key::Character(character) => {
            character.eq_ignore_ascii_case("c")
                && ((control && shift) || modifiers.contains(Modifiers::META))
        }
        Key::Named(NamedKey::Insert) => control && !shift,
        _ => false,
    }
}

/// The programs that read and set the selection of the middle mouse button.
fn primary_command(write: bool) -> Command {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        let mut command = Command::new(if write { "wl-copy" } else { "wl-paste" });
        command.args(if write { &["--primary"][..] } else { &["--primary", "-n"] });
        return command;
    }
    let mut command = Command::new("xclip");
    command.args(["-selection", "primary", if write { "-in" } else { "-out" }]);
    command
}

/// The text a middle click pastes. Only Linux has a selection apart from the clipboard.
fn primary_text() -> String {
    if !cfg!(target_os = "linux") {
        return Clipboard::get().unwrap_or_default();
    }
    primary_command(false)
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .unwrap_or_default()
}

fn set_primary_text(text: &str) {
    if !cfg!(target_os = "linux") {
        return;
    }
    let child = primary_command(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    // The program goes on in the background by itself, so this returns at once.
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_c_stays_with_the_session() {
        let key = |text: &str| Key::Character(text.into());
        assert!(is_copy_shortcut(&key("C"), Modifiers::CONTROL | Modifiers::SHIFT));
        assert!(is_copy_shortcut(&key("c"), Modifiers::META));
        assert!(is_copy_shortcut(&Key::Named(NamedKey::Insert), Modifiers::CONTROL));
        assert!(!is_copy_shortcut(&key("c"), Modifiers::CONTROL));
        assert!(!is_copy_shortcut(&Key::Named(NamedKey::Insert), Modifiers::SHIFT));
    }
}
