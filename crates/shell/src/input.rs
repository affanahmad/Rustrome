//! Translating winit's input events into Servo's.

use std::str::FromStr;

use servo::{
    Code, Cursor, Key, KeyState, KeyboardEvent, Location, Modifiers, MouseButton, NamedKey,
    TouchEventType,
};
use winit::event::{ElementState, KeyEvent, TouchPhase};
use winit::keyboard::{
    Key as WinitKey, KeyLocation, ModifiersState, NamedKey as WinitNamedKey, PhysicalKey,
};

pub fn modifiers(state: ModifiersState) -> Modifiers {
    let mut modifiers = Modifiers::empty();
    modifiers.set(Modifiers::CONTROL, state.control_key());
    modifiers.set(Modifiers::SHIFT, state.shift_key());
    modifiers.set(Modifiers::ALT, state.alt_key());
    modifiers.set(Modifiers::META, state.super_key());
    modifiers
}

pub fn keyboard_event(event: &KeyEvent, state: ModifiersState) -> KeyboardEvent {
    KeyboardEvent::new_without_event(
        match event.state {
            ElementState::Pressed => KeyState::Down,
            ElementState::Released => KeyState::Up,
        },
        key(&event.logical_key),
        code(&event.physical_key),
        match event.location {
            KeyLocation::Standard => Location::Standard,
            KeyLocation::Left => Location::Left,
            KeyLocation::Right => Location::Right,
            KeyLocation::Numpad => Location::Numpad,
        },
        modifiers(state),
        event.repeat,
        false,
    )
}

/// winit and Servo both name keys after the UI Events standard, so the names carry over.
/// Only the few that differ need to be listed.
fn key(key: &WinitKey) -> Key {
    match key {
        WinitKey::Character(text) => Key::Character(text.to_string()),
        WinitKey::Named(WinitNamedKey::Space) => Key::Character(" ".into()),
        WinitKey::Named(WinitNamedKey::Super) => Key::Named(NamedKey::Meta),
        WinitKey::Named(named) => {
            Key::from_str(&format!("{named:?}")).unwrap_or(Key::Named(NamedKey::Unidentified))
        }
        WinitKey::Dead(_) => Key::Named(NamedKey::Dead),
        WinitKey::Unidentified(_) => Key::Named(NamedKey::Unidentified),
    }
}

fn code(key: &PhysicalKey) -> Code {
    let PhysicalKey::Code(code) = key else {
        return Code::Unidentified;
    };
    match format!("{code:?}").as_str() {
        "SuperLeft" => Code::MetaLeft,
        "SuperRight" => Code::MetaRight,
        name => Code::from_str(name).unwrap_or(Code::Unidentified),
    }
}

pub fn mouse_button(button: winit::event::MouseButton) -> MouseButton {
    match button {
        winit::event::MouseButton::Left => MouseButton::Primary,
        winit::event::MouseButton::Right => MouseButton::Secondary,
        winit::event::MouseButton::Middle => MouseButton::Auxiliary,
        winit::event::MouseButton::Back => MouseButton::Back,
        winit::event::MouseButton::Forward => MouseButton::Forward,
        winit::event::MouseButton::Other(number) => MouseButton::Other(number),
    }
}

pub fn touch_phase(phase: TouchPhase) -> TouchEventType {
    match phase {
        TouchPhase::Started => TouchEventType::Down,
        TouchPhase::Moved => TouchEventType::Move,
        TouchPhase::Ended => TouchEventType::Up,
        TouchPhase::Cancelled => TouchEventType::Cancel,
    }
}

/// The cursor a page asked for. egui owns the window's cursor, so this goes through it.
pub fn cursor(cursor: Cursor) -> egui::CursorIcon {
    use egui::CursorIcon as Icon;
    match cursor {
        Cursor::None => Icon::None,
        Cursor::Pointer => Icon::PointingHand,
        Cursor::ContextMenu => Icon::ContextMenu,
        Cursor::Help => Icon::Help,
        Cursor::Progress => Icon::Progress,
        Cursor::Wait => Icon::Wait,
        Cursor::Cell => Icon::Cell,
        Cursor::Crosshair => Icon::Crosshair,
        Cursor::Text => Icon::Text,
        Cursor::VerticalText => Icon::VerticalText,
        Cursor::Alias => Icon::Alias,
        Cursor::Copy => Icon::Copy,
        Cursor::Move => Icon::Move,
        Cursor::NoDrop => Icon::NoDrop,
        Cursor::NotAllowed => Icon::NotAllowed,
        Cursor::Grab => Icon::Grab,
        Cursor::Grabbing => Icon::Grabbing,
        Cursor::EResize => Icon::ResizeEast,
        Cursor::NResize => Icon::ResizeNorth,
        Cursor::NeResize => Icon::ResizeNorthEast,
        Cursor::NwResize => Icon::ResizeNorthWest,
        Cursor::SResize => Icon::ResizeSouth,
        Cursor::SeResize => Icon::ResizeSouthEast,
        Cursor::SwResize => Icon::ResizeSouthWest,
        Cursor::WResize => Icon::ResizeWest,
        Cursor::EwResize => Icon::ResizeHorizontal,
        Cursor::NsResize => Icon::ResizeVertical,
        Cursor::NeswResize => Icon::ResizeNeSw,
        Cursor::NwseResize => Icon::ResizeNwSe,
        Cursor::ColResize => Icon::ResizeColumn,
        Cursor::RowResize => Icon::ResizeRow,
        Cursor::AllScroll => Icon::AllScroll,
        Cursor::ZoomIn => Icon::ZoomIn,
        Cursor::ZoomOut => Icon::ZoomOut,
        Cursor::Default => Icon::Default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::KeyCode;

    #[test]
    fn key_names_carry_over() {
        assert_eq!(
            key(&WinitKey::Named(WinitNamedKey::Enter)),
            Key::Named(NamedKey::Enter)
        );
        assert_eq!(
            key(&WinitKey::Named(WinitNamedKey::ArrowLeft)),
            Key::Named(NamedKey::ArrowLeft)
        );
        assert_eq!(
            key(&WinitKey::Named(WinitNamedKey::F12)),
            Key::Named(NamedKey::F12)
        );
        assert_eq!(
            key(&WinitKey::Named(WinitNamedKey::Space)),
            Key::Character(" ".into())
        );
        assert_eq!(
            key(&WinitKey::Named(WinitNamedKey::Super)),
            Key::Named(NamedKey::Meta)
        );
        assert_eq!(
            key(&WinitKey::Character("é".into())),
            Key::Character("é".into())
        );
        assert_eq!(code(&PhysicalKey::Code(KeyCode::KeyA)), Code::KeyA);
        assert_eq!(code(&PhysicalKey::Code(KeyCode::SuperLeft)), Code::MetaLeft);
        assert_eq!(
            code(&PhysicalKey::Code(KeyCode::NumpadEnter)),
            Code::NumpadEnter
        );
    }
}
