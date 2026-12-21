//! Physical PC key -> macOS virtual keycode (kVK_*).
//! Keys are sent by *position*, so the Mac's own keyboard layout decides the
//! character (an AZERTY PC + an AZERTY Mac type the same thing).

use winit::keyboard::KeyCode as K;

pub fn mac_keycode(k: K) -> Option<u16> {
    Some(match k {
        K::KeyA => 0x00, K::KeyS => 0x01, K::KeyD => 0x02, K::KeyF => 0x03,
        K::KeyH => 0x04, K::KeyG => 0x05, K::KeyZ => 0x06, K::KeyX => 0x07,
        K::KeyC => 0x08, K::KeyV => 0x09, K::KeyB => 0x0B, K::KeyQ => 0x0C,
        K::KeyW => 0x0D, K::KeyE => 0x0E, K::KeyR => 0x0F, K::KeyY => 0x10,
        K::KeyT => 0x11, K::KeyO => 0x1F, K::KeyU => 0x20, K::KeyI => 0x22,
        K::KeyP => 0x23, K::KeyL => 0x25, K::KeyJ => 0x26, K::KeyK => 0x28,
        K::KeyN => 0x2D, K::KeyM => 0x2E,
        K::Digit1 => 0x12, K::Digit2 => 0x13, K::Digit3 => 0x14, K::Digit4 => 0x15,
        K::Digit5 => 0x17, K::Digit6 => 0x16, K::Digit7 => 0x1A, K::Digit8 => 0x1C,
        K::Digit9 => 0x19, K::Digit0 => 0x1D,
        K::Equal => 0x18, K::Minus => 0x1B, K::BracketRight => 0x1E, K::BracketLeft => 0x21,
        K::Quote => 0x27, K::Semicolon => 0x29, K::Backslash => 0x2A, K::Comma => 0x2B,
        K::Slash => 0x2C, K::Period => 0x2F,
        // ISO keyboards: on a Mac the key under Esc and the key left of Z are swapped.
        K::Backquote => 0x0A, K::IntlBackslash => 0x32,
        K::Enter => 0x24, K::Tab => 0x30, K::Space => 0x31, K::Backspace => 0x33,
        K::Escape => 0x35, K::CapsLock => 0x39,
        // Windows habits: Ctrl -> Command (Ctrl+C = Cmd+C), Win -> Control, Alt -> Option.
        K::ControlLeft => 0x37, K::ControlRight => 0x36,
        K::SuperLeft => 0x3B, K::SuperRight => 0x3E,
        K::AltLeft => 0x3A, K::AltRight => 0x3D,
        K::ShiftLeft => 0x38, K::ShiftRight => 0x3C,
        K::F1 => 0x7A, K::F2 => 0x78, K::F3 => 0x63, K::F4 => 0x76, K::F5 => 0x60,
        K::F6 => 0x61, K::F7 => 0x62, K::F8 => 0x64, K::F9 => 0x65, K::F10 => 0x6D,
        K::F11 => 0x67, K::F12 => 0x6F,
        K::Insert => 0x72, K::Home => 0x73, K::PageUp => 0x74, K::Delete => 0x75,
        K::End => 0x77, K::PageDown => 0x79,
        K::ArrowLeft => 0x7B, K::ArrowRight => 0x7C, K::ArrowDown => 0x7D, K::ArrowUp => 0x7E,
        K::Numpad0 => 0x52, K::Numpad1 => 0x53, K::Numpad2 => 0x54, K::Numpad3 => 0x55,
        K::Numpad4 => 0x56, K::Numpad5 => 0x57, K::Numpad6 => 0x58, K::Numpad7 => 0x59,
        K::Numpad8 => 0x5B, K::Numpad9 => 0x5C,
        K::NumpadDecimal => 0x41, K::NumpadMultiply => 0x43, K::NumpadAdd => 0x45,
        K::NumLock => 0x47, K::NumpadDivide => 0x4B, K::NumpadEnter => 0x4C,
        K::NumpadSubtract => 0x4E, K::NumpadEqual => 0x51,
        _ => return None,
    })
}
