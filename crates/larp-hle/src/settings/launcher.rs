//! What the launcher set from its options file, and the menu may still change.
//!
//! `launch.ps1` turns each option of `options.ini` into a switch of the environment, and a switch of the
//! environment fixes its setting: the menu shows it and cannot change it. That is right for a switch a user
//! wrote by hand (`env.ini`), and wrong for the launcher's own options, which are only where the game starts.
//! So the script names the switches it set from the options file (`LARP_LAUNCHER_SET`) and the file itself
//! (`LARP_OPTIONS_INI`). A setting whose switch is named starts at the switch's value and is the menu's from
//! then on; a change in the menu is written back to the options file, so the launcher shows it and the next
//! start begins from it.
//!
//! `LARP_LAUNCHER_SET` is a list, `;` between entries: `SWITCH=key=words`. `key` is the option's key in the
//! options file. `words` is `*` (the option's word is the setting's own text, `default` for none) or pairs
//! `option word>switch word` with `|` between them (an empty switch word: the option word that sets nothing).
//! A switch `env.ini` sets is not in the list: the script takes it out.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

struct Soft {
    var: String,
    key: String,
    /// The option's words and the switch's (`None`: any, the setting's own text).
    words: Option<Vec<(String, String)>>,
}

fn parse(list: &str) -> Vec<Soft> {
    list.split(';')
        .filter_map(|entry| {
            let mut parts = entry.trim().splitn(3, '=');
            let (var, key, words) = (parts.next()?.trim(), parts.next()?.trim(), parts.next()?.trim());
            if var.is_empty() || key.is_empty() {
                return None;
            }
            let words = if words == "*" {
                None
            } else {
                Some(
                    words
                        .split('|')
                        .filter_map(|pair| pair.split_once('>'))
                        .map(|(option, switch)| (option.trim().to_owned(), switch.trim().to_owned()))
                        .collect(),
                )
            };
            Some(Soft { var: var.to_owned(), key: key.to_owned(), words })
        })
        .collect()
}

fn all() -> &'static [Soft] {
    static ALL: OnceLock<Vec<Soft>> = OnceLock::new();
    ALL.get_or_init(|| std::env::var("LARP_LAUNCHER_SET").map(|list| parse(&list)).unwrap_or_default())
}

/// The settings that started at the launcher's value in this run (by their switch).
static TAKEN: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// Whether the launcher set `var` from its options file (and no hand-written line did).
pub(super) fn set(var: &str) -> bool {
    all().iter().any(|s| s.var == var)
}

/// The setting of `var` starts at the launcher's value and is the menu's from now on.
pub(super) fn took(var: &'static str) {
    let mut taken = TAKEN.lock().unwrap_or_else(|e| e.into_inner());
    if !taken.contains(&var) {
        taken.push(var);
    }
}

/// The option's word for the setting's new value: `text` and `value` are the choice's (`None`: the setting's
/// default).
fn word(soft: &Soft, choice: Option<(&str, f64)>) -> Option<String> {
    let Some(words) = &soft.words else {
        return Some(choice.map_or("default", |c| c.0).to_owned());
    };
    words
        .iter()
        .find(|(_, switch)| match choice {
            None => switch.is_empty(),
            Some((text, value)) => {
                !switch.is_empty()
                    && (switch.eq_ignore_ascii_case(text) || switch.parse::<f64>().is_ok_and(|n| (n - value).abs() < 1e-4))
            }
        })
        .map(|(option, _)| option.clone())
}

/// `text` (an options file) with `key`'s value made `word`: the key's line keeps its place and its comment; a
/// key the file does not have is added at the end.
fn rewritten(text: &str, key: &str, word: &str) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut found = false;
    let mut lines: Vec<String> = text
        .lines()
        .map(|line| {
            let (bom, body) = match line.strip_prefix('\u{feff}') {
                Some(rest) => ("\u{feff}", rest),
                None => ("", line),
            };
            let at = body.find([';', '#']).unwrap_or(body.len());
            let (setting, comment) = body.split_at(at);
            match setting.split_once('=') {
                Some((k, _)) if !found && k.trim().eq_ignore_ascii_case(key) => {
                    found = true;
                    let space = if comment.is_empty() { "" } else { "   " };
                    format!("{bom}{} = {word}{space}{comment}", k.trim())
                }
                _ => line.to_owned(),
            }
        })
        .collect();
    if !found {
        lines.push(format!("{key} = {word}"));
    }
    let mut out = lines.join(newline);
    out.push_str(newline);
    out
}

fn options_file() -> Option<PathBuf> {
    std::env::var_os("LARP_OPTIONS_INI").filter(|p| !p.is_empty()).map(PathBuf::from)
}

fn write(path: &Path, key: &str, word: &str) -> std::io::Result<()> {
    let text = std::fs::read_to_string(path)?;
    let new = rewritten(&text, key, word);
    if new == text {
        return Ok(());
    }
    let beside = path.with_extension("ini.new");
    std::fs::write(&beside, new)?;
    std::fs::rename(&beside, path)
}

/// The menu changed the setting of `var` to `choice` (its text and number; `None`: its default): written back
/// to the launcher's options file where the setting started from it. Says what it did, for the menu's line.
pub(super) fn changed(var: &str, choice: Option<(&str, f64)>) -> Option<String> {
    if !TAKEN.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|v| *v == var) {
        return None;
    }
    let soft = all().iter().find(|s| s.var == var)?;
    let path = options_file()?;
    let Some(word) = word(soft, choice) else {
        return Some(format!("not written to {} (the launcher has no word for it: it lasts until the game closes)", path.display()));
    };
    Some(match write(&path, &soft.key, &word) {
        Ok(()) => format!("{} = {word} written to {}", soft.key, path.display()),
        Err(e) => format!("{} = {word} not written to {} ({e})", soft.key, path.display()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_names_switches_keys_and_words() {
        let all = parse("LARP_FRAME_RATE=frame_rate=30>30|unlimited>unlimited;LARP_RESOLUTION=resolution=*; ;LARP_VSYNC=vsync=default>|on>1|off>0");
        assert_eq!(all.len(), 3);
        assert_eq!((all[0].var.as_str(), all[0].key.as_str()), ("LARP_FRAME_RATE", "frame_rate"));
        assert!(all[1].words.is_none());
        assert_eq!(word(&all[0], Some(("30", 30.0))).as_deref(), Some("30"));
        assert_eq!(word(&all[0], Some(("165", 165.0))), None);
        assert_eq!(word(&all[0], None), None);
        assert_eq!(word(&all[1], Some(("2560x1440", 0.0))).as_deref(), Some("2560x1440"));
        assert_eq!(word(&all[1], None).as_deref(), Some("default"));
        assert_eq!(word(&all[2], Some(("on", 1.0))).as_deref(), Some("on"));
        assert_eq!(word(&all[2], Some(("off", 0.0))).as_deref(), Some("off"));
        assert_eq!(word(&all[2], None).as_deref(), Some("default"));
    }

    #[test]
    fn a_key_line_keeps_its_place_and_comment() {
        let text = "\u{feff}; head\r\nframe_rate = 60   ; the cap\r\nresolution = default\r\n";
        assert_eq!(rewritten(text, "frame_rate", "90"), "\u{feff}; head\r\nframe_rate = 90   ; the cap\r\nresolution = default\r\n");
        assert_eq!(rewritten(text, "Resolution", "1920x1080"), "\u{feff}; head\r\nframe_rate = 60   ; the cap\r\nresolution = 1920x1080\r\n");
        assert_eq!(rewritten("a = 1\n", "b", "2"), "a = 1\nb = 2\n");
        assert_eq!(rewritten("; frame_rate = 30\nframe_rate=60\n", "frame_rate", "40"), "; frame_rate = 30\nframe_rate = 40\n");
    }
}
