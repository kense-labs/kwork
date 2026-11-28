//! Platform shortcuts: bindings and labels are written once with `ctrl-`
//! / "Ctrl", and become Cmd (⌘) on macOS.
//!
//! GPUI's own `secondary-` alias can't be used: `KeyBinding::new` parses
//! without an OS and rejects it.

/// A binding written with `ctrl-` for this platform: `cmd-` on macOS.
/// Ctrl+Tab / Ctrl+Shift+Tab stay Ctrl (Cmd+Tab is the macOS app switcher).
pub fn primary(keys: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        to_mac(keys).map_or(keys, |s| Box::leak(s.into_boxed_str()))
    } else {
        keys
    }
}

fn to_mac(keys: &str) -> Option<String> {
    if !keys.contains("ctrl-") || keys.contains("tab") {
        return None;
    }
    Some(keys.replace("ctrl-", "cmd-"))
}

/// The two bindings of a primary shortcut written with `ctrl-` ("ctrl-x"):
/// [`primary`] and `super-` (Super as Mac-style Cmd on Linux and Windows).
///
/// The primary one comes last so it takes precedence: menus and tooltips
/// label an action with its highest-precedence binding, and GPUI-component
/// shows `super-` as "Win" off macOS ("Win+X" instead of "Ctrl+X").
pub fn primary_pair<A: gpui_kit::Action + Clone>(
    keys: &'static str,
    action: A,
    context: Option<&str>,
) -> [gpui_kit::KeyBinding; 2] {
    let rest = keys.strip_prefix("ctrl-").unwrap_or(keys);
    // Leaked like `primary` on macOS: bindings are made once, at start-up.
    let sup: &'static str = Box::leak(format!("super-{rest}").into_boxed_str());
    [
        gpui_kit::KeyBinding::new(sup, action.clone(), context),
        gpui_kit::KeyBinding::new(primary(keys), action, context),
    ]
}

/// A shortcut label written for Linux ("Ctrl+Shift+B", "Ctrl K", "ctrl-z", "ctrl--")
/// as shown on this platform: "⇧⌘B", "⌘K", "⌘Z", "⌘-" on macOS.
pub fn label(keys: &str) -> String {
    if cfg!(target_os = "macos") {
        mac_label(keys)
    } else {
        keys.to_owned()
    }
}

/// Convert embedded `" · Ctrl+..."` shortcut suffixes inside already-translated
/// tooltip/menu strings (`"加粗 · Ctrl+B"` -> `"加粗 · ⌘B"`) on macOS.
pub fn localize_embedded_shortcut(text: &str) -> String {
    if !cfg!(target_os = "macos") {
        return text.to_owned();
    }
    if let Some((head, tail)) = text.rsplit_once(" · ")
        && (tail.contains("Ctrl") || tail.contains("Alt") || tail.contains("Shift"))
    {
        // Keep trailing parenthetical notes untouched when present, e.g. "Tab / Shift+Tab..."
        if !tail.contains(' ') || tail.contains(" / ") {
            return format!("{head} · {}", mac_label(tail));
        }
    }
    text.to_owned()
}

fn split_shortcut_tokens(part: &str) -> Vec<String> {
    let trimmed = part.trim();
    if let Some(prefix) = trimmed.strip_suffix("--") {
        let mut out = split_shortcut_tokens(prefix.trim_end_matches(['+', '-']));
        out.push("-".to_owned());
        return out;
    }
    if let Some(prefix) = trimmed.strip_suffix("+-") {
        let mut out = split_shortcut_tokens(prefix);
        out.push("-".to_owned());
        return out;
    }
    let sep: &[char] = if trimmed.contains('-') && trimmed != "-" {
        &['+', '-', ' ']
    } else {
        &['+', ' ']
    };
    trimmed
        .split(sep)
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

fn mac_label(keys: &str) -> String {
    if keys.contains("Tab") || keys.contains("tab") {
        return keys.replace("Ctrl", "⌃").replace("ctrl-", "⌃+");
    }
    let mut out = String::new();
    // Labels list several shortcuts as "Ctrl+Z / Ctrl+Y"; keep separators.
    for (i, part) in keys.split(" / ").enumerate() {
        if i > 0 {
            out.push_str(" / ");
        }
        let words = split_shortcut_tokens(part);
        let mut mods = String::new();
        let mut rest = Vec::new();
        for w in words {
            match w.to_ascii_lowercase().as_str() {
                "ctrl" | "super" | "cmd" => mods.push('⌘'),
                "shift" => mods.push('⇧'),
                "alt" | "opt" | "option" => mods.push('⌥'),
                _ => {
                    let key_disp = if w.len() == 1 {
                        w.to_ascii_uppercase()
                    } else if w.starts_with('f')
                        && w[1..].chars().all(|c| c.is_ascii_digit())
                    {
                        w.to_ascii_uppercase()
                    } else {
                        w
                    };
                    rest.push(key_disp);
                }
            }
        }
        // Order modifiers as macOS does: ⌃⌥⇧⌘.
        let order = ['⌃', '⌥', '⇧', '⌘'];
        let mut sorted: Vec<char> = mods.chars().collect();
        sorted.sort_by_key(|c| order.iter().position(|o| o == c));
        sorted.dedup();
        out.extend(sorted);
        out.push_str(&rest.join(" "));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[std::prelude::v1::test]
    fn bindings_become_cmd_on_mac_except_tab() {
        assert_eq!(to_mac("ctrl-shift-b").as_deref(), Some("cmd-shift-b"));
        assert_eq!(to_mac("ctrl-tab"), None);
        assert_eq!(to_mac("super-q"), None);
    }

    gpui_kit::actions!(keys_test, [Cut]);

    #[std::prelude::v1::test]
    fn primary_binding_takes_precedence_over_super() {
        let keymap = gpui_kit::Keymap::new(primary_pair("ctrl-x", Cut, Some("Docs")).into());
        let strokes: Vec<_> = keymap
            .bindings_for_action(&Cut)
            .map(|b| b.keystrokes()[0].inner().clone())
            .collect();
        assert_eq!(strokes.len(), 2);
        // Later bindings take precedence, so labels show the last one:
        // Ctrl+X off macOS (not "Win+X"), ⌘X on macOS.
        let top = strokes.last().unwrap();
        assert_eq!(top.key, "x");
        assert_eq!(top.modifiers.control, !cfg!(target_os = "macos"));
        assert_eq!(top.modifiers.platform, cfg!(target_os = "macos"));
    }

    #[std::prelude::v1::test]
    fn labels_use_mac_symbols() {
        assert_eq!(mac_label("Ctrl K"), "⌘K");
        assert_eq!(mac_label("Ctrl+Shift+B"), "⇧⌘B");
        assert_eq!(mac_label("Ctrl+Alt+N"), "⌥⌘N");
        assert_eq!(mac_label("Ctrl+Z / Ctrl+Y"), "⌘Z / ⌘Y");
        assert_eq!(mac_label("F4"), "F4");
        assert_eq!(mac_label("f4"), "F4");
        assert_eq!(mac_label("ctrl-z"), "⌘Z");
        assert_eq!(mac_label("ctrl-="), "⌘=");
        assert_eq!(mac_label("ctrl--"), "⌘-");
        assert_eq!(mac_label("Ctrl+-"), "⌘-");
        assert_eq!(mac_label("ctrl-shift-o"), "⇧⌘O");
        assert_eq!(mac_label("Ctrl+Tab"), "⌃+Tab");
        if cfg!(target_os = "macos") {
            assert_eq!(localize_embedded_shortcut("加粗 · Ctrl+B"), "加粗 · ⌘B");
            assert_eq!(
                localize_embedded_shortcut("标题 1 · Ctrl+Alt+1"),
                "标题 1 · ⌥⌘1"
            );
        }
    }
}
