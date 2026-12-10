//! The engine's own key codes: the fixed keys the game reads (see `controls`), and the tool
//! keys of the desktop front end.
//!
//! Each front end translates its input into these: the desktop one its window system's
//! keyboard keys (same names), and the controller's buttons through `pad`. A front end with
//! no keyboard (a console) sends only what its buttons map to.
//!
//! The names are the window system's (winit's `KeyCode`), so files that store keys by name
//! (the controls, input recordings) read the same as before.

macro_rules! keys {
    ($($name:ident),* $(,)?) => {
        /// A key, by its position on a US keyboard.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Key {
            $($name),*
        }

        impl Key {
            /// Every key, in declaration order.
            pub const ALL: &[Key] = &[$(Key::$name),*];

            /// The key's name (`KeyW`, `Space`, `ArrowUp`…).
            pub fn name(self) -> &'static str {
                match self {
                    $(Key::$name => stringify!($name)),*
                }
            }
        }
    };
}

keys! {
    KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM,
    KeyN, KeyO, KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
    Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
    Space, Enter, NumpadEnter, Escape, Tab, Backspace, Delete, Insert, Home, End, PageUp, PageDown,
    ArrowUp, ArrowDown, ArrowLeft, ArrowRight, ShiftLeft, ShiftRight, ControlLeft, ControlRight, AltLeft, AltRight,
    BracketLeft, BracketRight, Comma, Period, Slash, Semicolon, Quote, Minus, Equal, Backslash, Backquote,
    F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,
    Numpad0, Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7, Numpad8, Numpad9,
}

impl Key {
    /// The key called `name`, as [`Key::name`] gives it.
    pub fn from_name(name: &str) -> Option<Key> {
        Key::ALL.iter().copied().find(|k| k.name() == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_match_debug() {
        for &k in Key::ALL {
            assert_eq!(Key::from_name(k.name()), Some(k));
            // Files store keys with `{:?}`; the name must be the same text.
            assert_eq!(format!("{k:?}"), k.name());
        }
        assert_eq!(Key::from_name("KeyW"), Some(Key::KeyW));
        assert_eq!(Key::from_name("Nope"), None);
    }
}
