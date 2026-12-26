//! Keyboard shortcuts, following Chrome's.

use rustrome_core::internal::InternalPage;
use servo::{Key, KeyState, KeyboardEvent, Modifiers, NamedKey};

use crate::command::Command;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Priority {
    /// Handled before the page sees the key, so that no page can trap the user in a tab.
    Reserved,
    /// The page goes first and can keep the key to itself with `preventDefault()`.
    Page,
}

const PRIMARY: Modifiers = if cfg!(target_os = "macos") {
    Modifiers::META
} else {
    Modifiers::CONTROL
};

pub fn find(event: &KeyboardEvent) -> Option<(Command, Priority)> {
    let event = &event.event;
    if event.state != KeyState::Down {
        return None;
    }
    let relevant = Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT | Modifiers::META;
    let modifiers = event.modifiers & relevant;
    let shift = modifiers.contains(Modifiers::SHIFT);
    let without_shift = modifiers - Modifiers::SHIFT;

    let (command, priority) = match &event.key {
        Key::Named(NamedKey::Tab) if without_shift == Modifiers::CONTROL => {
            let command = if shift {
                Command::PreviousTab
            } else {
                Command::NextTab
            };
            (command, Priority::Reserved)
        }
        Key::Named(NamedKey::PageDown) if modifiers == Modifiers::CONTROL => {
            (Command::NextTab, Priority::Reserved)
        }
        Key::Named(NamedKey::PageUp) if modifiers == Modifiers::CONTROL => {
            (Command::PreviousTab, Priority::Reserved)
        }
        Key::Named(NamedKey::ArrowLeft) if modifiers == Modifiers::ALT => {
            (Command::Back, Priority::Page)
        }
        Key::Named(NamedKey::ArrowRight) if modifiers == Modifiers::ALT => {
            (Command::Forward, Priority::Page)
        }
        Key::Named(NamedKey::Home) if modifiers == Modifiers::ALT => {
            (Command::Home, Priority::Page)
        }
        Key::Named(NamedKey::F4) if modifiers == Modifiers::CONTROL => {
            (Command::CloseActiveTab, Priority::Reserved)
        }
        Key::Named(NamedKey::Delete) if modifiers == Modifiers::CONTROL | Modifiers::SHIFT => {
            (Command::AskToClearData, Priority::Page)
        }
        Key::Named(NamedKey::Escape) if modifiers.is_empty() => (Command::Dismiss, Priority::Page),
        Key::Named(NamedKey::F3) if modifiers.is_empty() => (Command::FindNext, Priority::Page),
        Key::Named(NamedKey::F3) if modifiers == Modifiers::SHIFT => {
            (Command::FindPrevious, Priority::Page)
        }
        Key::Named(NamedKey::F5) if modifiers.is_empty() => (Command::Reload, Priority::Page),
        Key::Named(NamedKey::F6) if modifiers.is_empty() => {
            (Command::FocusOmnibox, Priority::Reserved)
        }
        Key::Named(NamedKey::F11) if modifiers.is_empty() => {
            (Command::ToggleFullscreen, Priority::Reserved)
        }
        Key::Named(NamedKey::F12) if modifiers.is_empty() => {
            (Command::ToggleConsole, Priority::Page)
        }
        Key::Character(text) => {
            let character = text.chars().next()?.to_ascii_lowercase();
            if without_shift == Modifiers::ALT && !shift && character == 'd' {
                return Some((Command::FocusOmnibox, Priority::Page));
            }
            if without_shift != PRIMARY {
                return None;
            }
            character_shortcut(character, shift)?
        }
        _ => return None,
    };
    Some((command, priority))
}

fn character_shortcut(character: char, shift: bool) -> Option<(Command, Priority)> {
    use Priority::{Page, Reserved};
    Some(match (character, shift) {
        ('t', false) => (Command::NewTab, Reserved),
        ('t', true) => (Command::ReopenClosedTab, Reserved),
        ('n', false) => (Command::NewWindow, Reserved),
        ('n', true) => (Command::NewIncognitoWindow, Reserved),
        ('w', false) => (Command::CloseActiveTab, Reserved),
        ('w', true) => (Command::CloseWindow, Reserved),
        ('q', false) => (Command::Quit, Reserved),
        ('1'..='8', false) => (
            Command::ActivateIndex(character as usize - '1' as usize),
            Page,
        ),
        ('9', false) => (Command::ActivateLast, Page),
        ('l', false) => (Command::FocusOmnibox, Page),
        ('r', _) => (Command::Reload, Page),
        ('f', false) => (Command::Find, Page),
        ('g', false) => (Command::FindNext, Page),
        ('g', true) => (Command::FindPrevious, Page),
        ('d', false) => (Command::ToggleBookmark, Page),
        ('b', true) => (Command::ToggleBookmarksBar, Page),
        ('o', true) => (Command::OpenPage(InternalPage::Bookmarks), Page),
        ('h', false) => (Command::OpenPage(InternalPage::History), Page),
        ('j', false) => (Command::OpenPage(InternalPage::Downloads), Page),
        ('u', false) => (Command::ViewSource, Page),
        ('i' | 'j', true) => (Command::ToggleConsole, Page),
        // On most layouts "+" needs Shift, but people press the key without it.
        ('=' | '+', _) => (Command::ZoomIn, Page),
        ('-' | '_', _) => (Command::ZoomOut, Page),
        ('0', false) => (Command::ZoomReset, Page),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use servo::{Code, Location};

    fn press(key: Key, modifiers: Modifiers) -> Option<(Command, Priority)> {
        find(&KeyboardEvent::new_without_event(
            KeyState::Down,
            key,
            Code::Unidentified,
            Location::Standard,
            modifiers,
            false,
            false,
        ))
    }

    fn character(text: &str, modifiers: Modifiers) -> Option<Command> {
        press(Key::Character(text.into()), modifiers).map(|(command, _)| command)
    }

    #[test]
    fn letters() {
        assert_eq!(character("t", PRIMARY), Some(Command::NewTab));
        // Holding Shift makes the letter upper case.
        assert_eq!(
            character("T", PRIMARY | Modifiers::SHIFT),
            Some(Command::ReopenClosedTab)
        );
        assert_eq!(character("3", PRIMARY), Some(Command::ActivateIndex(2)));
        assert_eq!(
            character("+", PRIMARY | Modifiers::SHIFT),
            Some(Command::ZoomIn)
        );
        assert_eq!(character("t", Modifiers::empty()), None);
        assert_eq!(character("t", PRIMARY | Modifiers::ALT), None);
        // These belong to text fields and pages.
        for key in ["a", "c", "v", "x", "z"] {
            assert_eq!(character(key, PRIMARY), None);
        }
    }

    #[test]
    fn pages_cannot_block_leaving() {
        for key in ["t", "w", "n"] {
            let (_, priority) = press(Key::Character(key.into()), PRIMARY).unwrap();
            assert_eq!(priority, Priority::Reserved);
        }
        let (command, priority) = press(Key::Named(NamedKey::Tab), Modifiers::CONTROL).unwrap();
        assert_eq!((command, priority), (Command::NextTab, Priority::Reserved));
        let (_, priority) = press(Key::Character("f".into()), PRIMARY).unwrap();
        assert_eq!(priority, Priority::Page);
        assert!(press(Key::Named(NamedKey::Tab), Modifiers::empty()).is_none());
    }
}
