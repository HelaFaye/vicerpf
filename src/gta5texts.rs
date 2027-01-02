//! What the window says about a GTA V mod, as the server sends it. A sentence with something in {braces} is filled in before it is sent.
//! The native app (app/) builds this file too: it finds the sentence again, so it can say it in another language.

// each of the two programs leaves some of it unused
#![allow(dead_code)]

pub const GENERIC: &str = "Something went wrong, and nothing was changed.";
pub const LOADER: &str = "The mod loader couldn't be downloaded. Check your internet, then press Try again.";
pub const CLOSE: &str = "Close the game, then press Try again.";
pub const NAMES: &str = "The names of the game's files aren't ready yet. They are made once, in the background.";
/// `NAMES` with the line the making of them says now.
pub const NAMES_AT: &str = "The names of the game's files aren't ready yet. They are made once, in the background. {line}";
pub const LEFT_IN: &str = "Something went wrong. Look at Changes to see what is installed.";
pub const NOT_OUT: &str = "It was not taken out.";
pub const OLD_MAP: &str = "Your old map isn't back yet.";
pub const COPY_IN: &str = "Press Try again to put it back. There's a copy in {folder}.";
pub const LAUNCHER_CHANGED: &str = "The launcher was changed. Press Try again.";
// these three are refusals of the whole window (gui.rs)
pub const CLOSING: &str = "vicerpf is closing, so it takes no new change.";
pub const LIST_CHANGED: &str = "The launcher was changed, so nothing was done. Look at the list again.";
pub const NO_LAUNCHER: &str = "no launcher is picked yet: open Changes and pick the one you play with, so the mod goes into its mods folder";
pub const SPOT: &str = "The spot needs three numbers: x y z.";
pub const ONE_MAP: &str = "Only one map fits. Untick the others.";
pub const MAP_IN: &str = "You have a converted map in already: {name}. Only one fits.";
pub const TOO_LARGE: &str = "This map is too large, so it can't be added.";
pub const ROOM: &str = "Drive {drive} needs {need} GB free, it has {have} GB.";
pub const LITTLE_ROOM: &str = "Drive {drive} needs {need} GB free, it has less than 1 GB.";
pub const GROUND_FAR: &str = "This map's ground or walls reach far past its models, so it can't be added.";
pub const FALL_THROUGH: &str = "You could fall through this map, so it can't be added.";
pub const BUSY: &str = "The installed mods are being changed right now. Wait until that has finished, then try again.";

// why something can't be added (gta5mod.rs)
pub const PLACE: &str = "an open lawn";
pub const MAN: &str = "a man";
pub const WOMAN: &str = "a woman";
/// The title of a file with the handling of many cars. It has a translation, but isn't in `all`: a mod can be called "Old cars".
pub const MANY_CARS: &str = "{n} cars";
pub const TRUCK: &str = "Only cars, vans and motorbikes can be converted so far.";
pub const REPLACES_CAR: &str = "It only has parts of a GTA V car, not a whole car.";
pub const REPLACES_MODEL: &str = "It changes a building or object that's already in GTA V. Only mods that add a new one work.";
pub const WEAPON: &str = "Weapons can't be converted yet.";
pub const MOVES: &str = "It only moves GTA V's own objects around and has no models of its own.";
pub const CLOTHES: &str = "It only has clothes or hair, not a whole ped.";
pub const ENHANCED: &str = "It's made for GTA V Enhanced. Get the version for Legacy.";
pub const ENCRYPTED: &str = "This file is encrypted. Get the mod from its author's page.";
pub const PASSWORD: &str = "This zip has a password. Unpack it first, then drop the folder.";
pub const DAMAGED: &str = "This file is damaged. Download it again.";
/// For a file that unpacks, so a new download wouldn't help.
pub const UNREADABLE: &str = "vicerpf can't read this car yet.";
pub const PACKED: &str = "Unpack this .rar or .7z first, then drop the folder.";
pub const XML_MAP: &str = "The map in it is an .xml file. Get the version with .ymap files.";
pub const SCRIPT: &str = "It's a script, and scripts for GTA V don't run in GTA VI.";
pub const NOTHING: &str = "No car, ped, map or handling file was found in it.";

// what is not as in GTA V, for the last screen
pub const PED: [&str; 5] = [
    "No hats or glasses.",
    "One set of clothes, and it can't be changed.",
    "The voice and behavior are those of the GTA VI ped.",
    "Hair can look rough or have small gaps.",
    "After a game update you have to add it again.",
];
pub const MAP: [&str; 3] = [
    "Glass, leaves, railings and other see-through parts are left out, so windows are open holes.",
    "Doors don't open, and there is no sound or water.",
    "Things from GTA V itself that the mod only points to are missing.",
];
pub const MAP_UNSEEN: &str = "You can walk on about {n} square meters of this map where nothing is drawn, so buildings can seem to float above GTA VI's ground there. It's most likely with a mod that only changes the buildings.";
pub const MAP_PLAIN: &str = "About {n} square meters of this map's ground are plain gray, because the mod doesn't bring how it looks. It's most likely with a mod that only changes the buildings.";
pub const MAP_LOST: &str = "This map has collision that vicerpf couldn't place, so you may fall through a floor or walk through a wall.";
pub const GRIP: &str = "Grip isn't carried over in full.";
pub const PLAIN_COLOR: &str = "The mod's own textures, badges and liveries don't come along. It gets one plain color.";
pub const PARTS_OF: &str = "The wheels, sound and tuning parts are those of the {car}.";
pub const DRIVES_LIKE: &str = "It drives like the {car}. A handling file in the mod isn't used.";
pub const SIZE: &str = "Its body is {n}% of its own size, so that its wheels fit the {car}'s.";
pub const HOLES: &str = "Its body has more triangles than fit. {n}% of them are left out, so it can have holes.";
pub const LAMPS: &str = "The tail lamps stay dark or glow weakly at night.";
pub const REAR_DOORS: &str = "The rear doors of a 4-door car don't open.";

/// Every sentence that is translated.
pub fn all() -> impl Iterator<Item = &'static str> {
    [
        GENERIC,
        LOADER,
        CLOSE,
        NAMES,
        NAMES_AT,
        LEFT_IN,
        NOT_OUT,
        OLD_MAP,
        COPY_IN,
        LAUNCHER_CHANGED,
        CLOSING,
        LIST_CHANGED,
        NO_LAUNCHER,
        SPOT,
        ONE_MAP,
        MAP_IN,
        TOO_LARGE,
        // before `ROOM`, which fits it too
        LITTLE_ROOM,
        ROOM,
        GROUND_FAR,
        FALL_THROUGH,
        BUSY,
        PLACE,
        MAN,
        WOMAN,
        TRUCK,
        REPLACES_CAR,
        REPLACES_MODEL,
        WEAPON,
        MOVES,
        CLOTHES,
        ENHANCED,
        ENCRYPTED,
        PASSWORD,
        DAMAGED,
        UNREADABLE,
        PACKED,
        XML_MAP,
        SCRIPT,
        NOTHING,
        MAP_UNSEEN,
        MAP_PLAIN,
        MAP_LOST,
        GRIP,
        PLAIN_COLOR,
        PARTS_OF,
        DRIVES_LIKE,
        SIZE,
        HOLES,
        LAMPS,
        REAR_DOORS,
    ]
    .into_iter()
    .chain(PED)
    .chain(MAP)
}

/// `s` as a name for the game: lower case, only a to z, 0 to 9 and _, at most `max` long. It can be empty.
pub fn plain(s: &str, max: usize) -> String {
    let low = s.to_ascii_lowercase();
    let low = [".zip", ".oiv", ".rpf"].iter().find_map(|e| low.strip_suffix(e)).unwrap_or(&low);
    let mut out = String::new();
    for c in low.chars() {
        match c {
            'a'..='z' | '0'..='9' => out.push(c),
            '_' | ' ' | '-' | '.' if !out.is_empty() && !out.ends_with('_') => out.push('_'),
            _ => {}
        }
    }
    out.truncate(max);
    out.trim_end_matches('_').to_string()
}

/// The sentence `text` with its values: what is in {braces} is taken from `with`.
pub fn fill(text: &str, with: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        let (name, after) = after.split_once('}').unwrap_or((after, ""));
        out += before;
        out += with.iter().find(|w| w.0 == name).map_or("", |w| w.1);
        rest = after;
    }
    out + rest
}

/// The values in `said`, when it is the sentence `text` filled in.
pub fn values<'s>(text: &'s str, said: &'s str) -> Option<Vec<(&'s str, &'s str)>> {
    let (first, mut rest) = text.split_once('{').map_or((text, None), |(f, r)| (f, Some(r)));
    let mut said = said.strip_prefix(first)?;
    let mut out = Vec::new();
    while let Some(r) = rest {
        let (name, after) = r.split_once('}')?;
        let (until, next) = after.split_once('{').map_or((after, None), |(u, n)| (u, Some(n)));
        // the last one goes to the end of what is said, so a value may have the words after it in it
        let end = if next.is_none() { said.strip_suffix(until)?.len() } else { said.find(until)? };
        out.push((name, &said[..end]));
        said = &said[end + until.len()..];
        rest = next;
    }
    said.is_empty().then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every sentence, filled in, is found again with its values, and no other sentence before it takes it.
    #[test]
    fn what_was_sent_is_found_again() {
        for text in all() {
            let names: Vec<&str> = text.split('{').skip(1).map(|p| p.split_once('}').unwrap().0).collect();
            let with: Vec<(&str, &str)> = names.iter().zip(["C:/a b. c", "12", "7"]).map(|(n, v)| (*n, v)).collect();
            let said = fill(text, &with);
            assert!(!said.contains(['{', '}']), "{said}");
            let first = all().find_map(|t| Some((t, values(t, &said)?)));
            assert_eq!(first, Some((text, with)));
        }
        // every sentence of this file is one of them
        let own = include_str!("gta5texts.rs").lines().filter_map(|l| l.strip_prefix("pub const ")?.split_once(": &str = \"")?.1.strip_suffix("\";"));
        let left: Vec<&str> = own.filter(|t| !all().any(|a| a == *t)).collect();
        assert_eq!(left, [MANY_CARS]);
        assert_eq!(all().find(|t| values(t, "Something else.").is_some()), None);
        assert_eq!(values(MAP_IN, "You have a converted map in already: a. Only one fits. b. Only one fits."), Some(vec![("name", "a. Only one fits. b")]));
    }
}
