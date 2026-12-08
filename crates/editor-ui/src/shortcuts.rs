//! Rebindable application shortcuts.
//!
//! Only command shortcuts are editable. Plain keys stay reserved for tools, and the settings
//! store just the differences from the defaults so a future default change reaches users who
//! never customized that action.

use std::fmt;

use egui::{InputState, Key};
use serde::{Deserialize, Serialize};

macro_rules! shortcut_keys {
    ($($variant:ident => $key:expr, $label:expr;)*) => {
        /// A key that can be part of a shortcut binding.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum ShortcutKey {
            $($variant),*
        }

        impl ShortcutKey {
            pub const ALL: &'static [Self] = &[$(Self::$variant),*];

            pub fn key(self) -> Key {
                match self {
                    $(Self::$variant => $key),*
                }
            }

            pub fn label(self) -> &'static str {
                match self {
                    $(Self::$variant => $label),*
                }
            }
        }
    };
}

shortcut_keys! {
    A => Key::A, "A";
    B => Key::B, "B";
    C => Key::C, "C";
    D => Key::D, "D";
    E => Key::E, "E";
    F => Key::F, "F";
    G => Key::G, "G";
    H => Key::H, "H";
    I => Key::I, "I";
    J => Key::J, "J";
    K => Key::K, "K";
    L => Key::L, "L";
    M => Key::M, "M";
    N => Key::N, "N";
    O => Key::O, "O";
    P => Key::P, "P";
    Q => Key::Q, "Q";
    R => Key::R, "R";
    S => Key::S, "S";
    T => Key::T, "T";
    U => Key::U, "U";
    V => Key::V, "V";
    W => Key::W, "W";
    X => Key::X, "X";
    Y => Key::Y, "Y";
    Z => Key::Z, "Z";
    Num0 => Key::Num0, "0";
    Num1 => Key::Num1, "1";
    Num2 => Key::Num2, "2";
    Num3 => Key::Num3, "3";
    Num4 => Key::Num4, "4";
    Num5 => Key::Num5, "5";
    Num6 => Key::Num6, "6";
    Num7 => Key::Num7, "7";
    Num8 => Key::Num8, "8";
    Num9 => Key::Num9, "9";
    Minus => Key::Minus, "-";
    Equals => Key::Equals, "=";
    OpenBracket => Key::OpenBracket, "[";
    CloseBracket => Key::CloseBracket, "]";
    Semicolon => Key::Semicolon, ";";
    Quote => Key::Quote, "'";
    Comma => Key::Comma, ",";
    Period => Key::Period, ".";
    Slash => Key::Slash, "/";
    Backspace => Key::Backspace, "Backspace";
    Delete => Key::Delete, "Delete";
    Enter => Key::Enter, "Enter";
    Space => Key::Space, "Space";
    Tab => Key::Tab, "Tab";
    Home => Key::Home, "Home";
    End => Key::End, "End";
    PageUp => Key::PageUp, "Page Up";
    PageDown => Key::PageDown, "Page Down";
    ArrowLeft => Key::ArrowLeft, "Left";
    ArrowRight => Key::ArrowRight, "Right";
    ArrowUp => Key::ArrowUp, "Up";
    ArrowDown => Key::ArrowDown, "Down";
    F1 => Key::F1, "F1";
    F2 => Key::F2, "F2";
    F3 => Key::F3, "F3";
    F4 => Key::F4, "F4";
    F5 => Key::F5, "F5";
    F6 => Key::F6, "F6";
    F7 => Key::F7, "F7";
    F8 => Key::F8, "F8";
    F9 => Key::F9, "F9";
    F10 => Key::F10, "F10";
    F11 => Key::F11, "F11";
    F12 => Key::F12, "F12";
}

/// One key plus its modifiers. `ctrl` means the platform command key (Ctrl, or Cmd on macOS).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ShortcutBinding {
    pub key: ShortcutKey,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl ShortcutBinding {
    pub const fn command(key: ShortcutKey) -> Self {
        Self {
            key,
            ctrl: true,
            shift: false,
            alt: false,
        }
    }

    pub const fn with_shift(key: ShortcutKey) -> Self {
        Self {
            key,
            ctrl: true,
            shift: true,
            alt: false,
        }
    }

    pub const fn with_alt_shift(key: ShortcutKey) -> Self {
        Self {
            key,
            ctrl: true,
            shift: true,
            alt: true,
        }
    }

    pub fn matches(self, input: &InputState) -> bool {
        input.key_pressed(self.key.key())
            && input.modifiers.command == self.ctrl
            && input.modifiers.shift == self.shift
            && input.modifiers.alt == self.alt
    }
}

impl fmt::Display for ShortcutBinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ctrl {
            f.write_str("Ctrl+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        if self.shift {
            f.write_str("Shift+")?;
        }
        f.write_str(self.key.label())
    }
}

/// A command whose key combination can be changed in Preferences.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ShortcutAction {
    NewDocument,
    OpenImage,
    Save,
    SaveAs,
    SaveForWeb,
    CloseTab,
    Undo,
    Redo,
    FreeTransform,
    Copy,
    Cut,
    Paste,
    Deselect,
    SelectAll,
    NewLayer,
    DuplicateLayer,
    Group,
    Ungroup,
    MergeDown,
    MergeVisible,
    FitOnScreen,
    Zoom100,
    Preferences,
}

impl ShortcutAction {
    pub const ALL: &'static [Self] = &[
        Self::NewDocument,
        Self::OpenImage,
        Self::Save,
        Self::SaveAs,
        Self::SaveForWeb,
        Self::CloseTab,
        Self::Undo,
        Self::Redo,
        Self::FreeTransform,
        Self::Copy,
        Self::Cut,
        Self::Paste,
        Self::Deselect,
        Self::SelectAll,
        Self::NewLayer,
        Self::DuplicateLayer,
        Self::Group,
        Self::Ungroup,
        Self::MergeDown,
        Self::MergeVisible,
        Self::FitOnScreen,
        Self::Zoom100,
        Self::Preferences,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::NewDocument => "New document",
            Self::OpenImage => "Open image",
            Self::Save => "Save",
            Self::SaveAs => "Save As",
            Self::SaveForWeb => "Save for Web",
            Self::CloseTab => "Close tab",
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::FreeTransform => "Free Transform",
            Self::Copy => "Copy",
            Self::Cut => "Cut",
            Self::Paste => "Paste",
            Self::Deselect => "Deselect",
            Self::SelectAll => "Select All",
            Self::NewLayer => "New layer",
            Self::DuplicateLayer => "Duplicate layer",
            Self::Group => "Group",
            Self::Ungroup => "Ungroup",
            Self::MergeDown => "Merge Down",
            Self::MergeVisible => "Merge Visible",
            Self::FitOnScreen => "Fit on screen",
            Self::Zoom100 => "100% zoom",
            Self::Preferences => "Preferences",
        }
    }

    pub fn default_binding(self) -> ShortcutBinding {
        match self {
            Self::NewDocument => ShortcutBinding::command(ShortcutKey::N),
            Self::OpenImage => ShortcutBinding::command(ShortcutKey::O),
            Self::Save => ShortcutBinding::command(ShortcutKey::S),
            Self::SaveAs => ShortcutBinding::with_shift(ShortcutKey::S),
            Self::SaveForWeb => ShortcutBinding::with_alt_shift(ShortcutKey::S),
            Self::CloseTab => ShortcutBinding::command(ShortcutKey::W),
            Self::Undo => ShortcutBinding::command(ShortcutKey::Z),
            Self::Redo => ShortcutBinding::with_shift(ShortcutKey::Z),
            Self::FreeTransform => ShortcutBinding::command(ShortcutKey::T),
            Self::Copy => ShortcutBinding::command(ShortcutKey::C),
            Self::Cut => ShortcutBinding::command(ShortcutKey::X),
            Self::Paste => ShortcutBinding::command(ShortcutKey::V),
            Self::Deselect => ShortcutBinding::command(ShortcutKey::D),
            Self::SelectAll => ShortcutBinding::command(ShortcutKey::A),
            Self::NewLayer => ShortcutBinding::with_shift(ShortcutKey::N),
            Self::DuplicateLayer => ShortcutBinding::command(ShortcutKey::J),
            Self::Group => ShortcutBinding::command(ShortcutKey::G),
            Self::Ungroup => ShortcutBinding::with_shift(ShortcutKey::G),
            Self::MergeDown => ShortcutBinding::command(ShortcutKey::E),
            Self::MergeVisible => ShortcutBinding::with_shift(ShortcutKey::E),
            Self::FitOnScreen => ShortcutBinding::command(ShortcutKey::Num0),
            Self::Zoom100 => ShortcutBinding::command(ShortcutKey::Num1),
            Self::Preferences => ShortcutBinding::command(ShortcutKey::K),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ShortcutOverride {
    action: ShortcutAction,
    binding: ShortcutBinding,
}

/// The user's differences from the default key map.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShortcutSettings {
    #[serde(default)]
    overrides: Vec<ShortcutOverride>,
}

impl ShortcutSettings {
    /// The effective binding, falling back to the action's default.
    pub fn binding(&self, action: ShortcutAction) -> ShortcutBinding {
        self.overrides
            .iter()
            .rev()
            .find(|entry| entry.action == action)
            .map_or_else(|| action.default_binding(), |entry| entry.binding)
    }

    pub fn is_custom(&self, action: ShortcutAction) -> bool {
        self.binding(action) != action.default_binding()
    }

    /// The other action currently using `binding`, if any.
    pub fn conflict(
        &self,
        action: ShortcutAction,
        binding: ShortcutBinding,
    ) -> Option<ShortcutAction> {
        ShortcutAction::ALL
            .iter()
            .copied()
            .find(|&other| other != action && self.binding(other) == binding)
    }

    /// Rebinds an action, refusing a combination already used by another action.
    pub fn set(
        &mut self,
        action: ShortcutAction,
        binding: ShortcutBinding,
    ) -> Result<(), ShortcutAction> {
        if let Some(other) = self.conflict(action, binding) {
            return Err(other);
        }
        if self.binding(action) == binding {
            return Ok(());
        }
        if binding == action.default_binding() {
            self.overrides.retain(|entry| entry.action != action);
        } else if let Some(entry) = self
            .overrides
            .iter_mut()
            .find(|entry| entry.action == action)
        {
            entry.binding = binding;
        } else {
            self.overrides.push(ShortcutOverride { action, binding });
        }
        Ok(())
    }

    /// Removes a custom binding, unless its default has since been taken by another action.
    pub fn reset(&mut self, action: ShortcutAction) -> Result<bool, ShortcutAction> {
        if !self.is_custom(action) {
            return Ok(false);
        }
        if let Some(other) = self.conflict(action, action.default_binding()) {
            return Err(other);
        }
        self.overrides.retain(|entry| entry.action != action);
        Ok(true)
    }

    pub fn reset_all(&mut self) -> bool {
        let changed = !self.overrides.is_empty();
        self.overrides.clear();
        changed
    }

    pub fn is_empty(&self) -> bool {
        self.overrides.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_bindings_are_unique_and_need_the_command_key() {
        let settings = ShortcutSettings::default();
        for (index, action) in ShortcutAction::ALL.iter().enumerate() {
            let binding = settings.binding(*action);
            assert!(binding.ctrl, "{action:?}");
            assert_eq!(binding, action.default_binding());
            for other in &ShortcutAction::ALL[index + 1..] {
                assert_ne!(
                    binding,
                    settings.binding(*other),
                    "{action:?} and {other:?} share {binding}"
                );
            }
        }
    }

    #[test]
    fn rebinding_refuses_conflicts_and_resets_cleanly() {
        let mut settings = ShortcutSettings::default();
        let save = ShortcutAction::Save;
        let open = ShortcutAction::OpenImage;
        let custom = ShortcutBinding::command(ShortcutKey::U);

        settings.set(save, custom).unwrap();
        assert_eq!(settings.binding(save), custom);
        assert!(settings.is_custom(save));
        assert_eq!(settings.conflict(open, custom), Some(save));

        // A conflicting binding leaves the map untouched.
        assert_eq!(settings.set(open, custom), Err(save));
        assert_eq!(settings.binding(open), open.default_binding());

        assert!(settings.reset(save).unwrap());
        assert_eq!(settings.binding(save), save.default_binding());
        assert!(!settings.reset(save).unwrap());
    }

    #[test]
    fn setting_the_default_removes_the_override() {
        let mut settings = ShortcutSettings::default();
        let save = ShortcutAction::Save;
        settings
            .set(save, ShortcutBinding::command(ShortcutKey::U))
            .unwrap();
        assert_eq!(settings.overrides.len(), 1);
        settings.set(save, save.default_binding()).unwrap();
        assert!(settings.is_empty());
        assert_eq!(settings.binding(save), save.default_binding());
    }

    #[test]
    fn reset_is_refused_when_another_action_took_the_default() {
        let mut settings = ShortcutSettings::default();
        let save = ShortcutAction::Save;
        let open = ShortcutAction::OpenImage;
        settings
            .set(save, ShortcutBinding::command(ShortcutKey::U))
            .unwrap();
        settings.set(open, save.default_binding()).unwrap();
        assert_eq!(settings.reset(save), Err(open));
        assert!(settings.reset_all());
        assert_eq!(settings.binding(open), open.default_binding());
    }

    #[test]
    fn settings_round_trip_through_json() {
        let mut settings = ShortcutSettings::default();
        settings
            .set(
                ShortcutAction::FreeTransform,
                ShortcutBinding::with_alt_shift(ShortcutKey::F12),
            )
            .unwrap();
        let json = serde_json::to_string(&settings).unwrap();
        let loaded: ShortcutSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded, settings);
        assert_eq!(
            loaded.binding(ShortcutAction::FreeTransform).key,
            ShortcutKey::F12
        );
    }

    #[test]
    fn binding_matches_only_the_exact_key_and_modifiers() {
        use egui::{Event, InputState, Key, Modifiers};

        // Backends set `command` alongside Ctrl on Windows/Linux (Cmd on macOS); the test
        // supplies it explicitly because `Modifiers::CTRL` alone leaves it unset.
        let ctrl = Modifiers {
            ctrl: true,
            command: true,
            ..Modifiers::NONE
        };
        let ctrl_shift = Modifiers {
            ctrl: true,
            command: true,
            shift: true,
            ..Modifiers::NONE
        };

        let mut input = InputState::default();
        input.modifiers = ctrl;
        input.events.push(Event::Key {
            key: Key::S,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: ctrl,
        });
        assert!(ShortcutBinding::command(ShortcutKey::S).matches(&input));
        assert!(!ShortcutBinding::with_shift(ShortcutKey::S).matches(&input));
        assert!(!ShortcutBinding::command(ShortcutKey::O).matches(&input));

        input.modifiers = ctrl_shift;
        input.events[0] = Event::Key {
            key: Key::S,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: ctrl_shift,
        };
        assert!(ShortcutBinding::with_shift(ShortcutKey::S).matches(&input));
        assert!(!ShortcutBinding::command(ShortcutKey::S).matches(&input));
    }

    #[test]
    fn labels_include_every_modifier() {
        assert_eq!(
            ShortcutBinding::with_alt_shift(ShortcutKey::S).to_string(),
            "Ctrl+Alt+Shift+S"
        );
        assert_eq!(
            ShortcutBinding::command(ShortcutKey::Num0).to_string(),
            "Ctrl+0"
        );
    }
}
