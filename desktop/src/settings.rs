// SPDX-License-Identifier: GPL-3.0-or-later

//! What the listener can set of this source from Alpaca: the quality tracks are played
//! in. Alpaca asks what there is to set (`settings`), shows it under the source in its
//! Preferences, and says what the listener picked (`set <id> <value>`). What was set is
//! kept in the store, a line for each setting: its id, a tab, its value.

use crate::store::Store;

/// Where what was set is kept.
const KEPT: &str = "settings.txt";
/// The setting for the quality, and what it is called.
const QUALITY: &str = "quality";
const QUALITY_NAME: &str = "Quality";
/// The qualities the service plays in, in thousands of bits a second.
pub const QUALITIES: [u32; 3] = [96, 160, 320];
/// The quality until one is set: the best.
const BEST: u32 = 320;

/// The value kept for the setting `id`.
fn kept(store: &Store, id: &str) -> Option<String> {
    let text = store.read(KEPT)?;
    let lines = text.lines().filter_map(|line| line.split_once('\t'));
    let mut values = lines.filter(|(known, _)| *known == id);
    values.next().map(|(_, value)| value.to_string())
}

/// The quality tracks are played in, in thousands of bits a second: the one that was
/// set, or the best when none was or what is kept is none the service has.
pub fn quality(store: &Store) -> u32 {
    let set = kept(store, QUALITY).and_then(|value| value.parse().ok());
    set.filter(|set| QUALITIES.contains(set)).unwrap_or(BEST)
}

/// What there is to set, as Alpaca reads it: a line for each setting.
pub fn lines(store: &Store) -> String {
    let options = QUALITIES.map(|rate| format!("{rate}={rate} kbit/s"));
    let now = quality(store).to_string();
    let mut parts = vec!["setting", QUALITY, QUALITY_NAME, "choice", now.as_str()];
    parts.extend(options.iter().map(String::as_str));
    parts.join("\t") + "\n"
}

/// Sets the setting `id` to `value` and keeps it.
///
/// # Errors
/// Says what is no setting of this source, what a setting does not take, and why it
/// could not be kept.
pub fn set(store: &Store, id: &str, value: &str) -> Result<(), String> {
    if id != QUALITY {
        return Err(format!("there is no setting {id}"));
    }
    let rate = value.parse().ok().filter(|rate| QUALITIES.contains(rate));
    let rate: u32 = rate.ok_or_else(|| format!("the quality cannot be {value}"))?;
    store.keep(KEPT, format!("{QUALITY}\t{rate}\n").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> Store {
        let folder =
            std::env::temp_dir().join(format!("source-settings-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        Store::at(&folder)
    }

    #[test]
    fn the_quality_is_the_best_until_another_is_set_and_kept() {
        let store = scratch("quality");
        assert_eq!(quality(&store), 320);
        assert_eq!(
            lines(&store),
            "setting\tquality\tQuality\tchoice\t320\t96=96 kbit/s\t160=160 kbit/s\t320=320 kbit/s\n"
        );
        set(&store, "quality", "160").unwrap();
        assert_eq!(quality(&store), 160);
        assert!(lines(&store).starts_with("setting\tquality\tQuality\tchoice\t160\t"));
        // what it does not take it says, and what was set stays
        assert_eq!(
            set(&store, "quality", "128"),
            Err("the quality cannot be 128".into())
        );
        assert_eq!(
            set(&store, "volume", "11"),
            Err("there is no setting volume".into())
        );
        assert_eq!(quality(&store), 160);
        // a file somebody wrote something else into counts as nothing set
        store.keep("settings.txt", b"quality\tloud\n").unwrap();
        assert_eq!(quality(&store), 320);
    }
}
