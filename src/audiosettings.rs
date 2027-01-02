//! Audio settings (`.dat166.rel` and its kind): what the game's sounds, music, mixers and sound tables are made of. A
//! file is a run of items, an index of their names and lists of the places in them that name something else. The layout
//! is in docs/FORMAT.md ("Audio settings"). `edits` and `apply` write an edited JSON back.

use crate::clip::{f32_at, u32_at};
use crate::psin::Dict;
use anyhow::{bail, ensure, Context, Result};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use vicerpf_core::hash::joaat;

/// The first word of the items of every file.
const ITEMS: u32 = 0x045A_88EA;
/// A place in a list is the offset in the items and this.
const PLACE: usize = 8;

/// The types: number, name and version. The version says which lists a file has; the file itself does not hold it.
const TYPES: [(u32, &str, u32); 9] = [
    (18, "Speech", 3),
    (20, "ModularSynth", 7),
    (25, "Curves", 4),
    (26, "AudioConfig", 7),
    (41, "Categories", 7),
    (61, "DynamicMixer", 8),
    (86, "Music", 7),
    (166, "Sounds", 7),
    (581, "GameObjects", 8),
];
const AUDIO_CONFIG: u32 = 26;
const SOUNDS: u32 = 166;
/// The bits of a sound's id in its bank.
const SOUND_ID: u32 = 0x1FFF_FFFF;

/// What a name's flags say: the types that can hold the item it names.
const WHERE: [(u32, &str); 7] = [
    (0x1, "GameObjects"),
    (0x2, "Sounds"),
    (0x4, "Music"),
    (0x10, "ModularSynth"),
    (0x20, "AudioConfig"),
    (0x40, "DynamicMixer"),
    (0x100, "Curves"),
];

pub struct Item<'a> {
    pub hash: u32,
    /// Where it starts in the file.
    at: usize,
    pub data: &'a [u8],
    /// The names in it: offset in the item, name and flags.
    pub uses: Vec<(usize, u32, u32)>,
    /// The groups in it: offset in the item and number.
    pub groups: Vec<(usize, u32)>,
    /// The sound banks in it: offset in the item, the bank's hash (`awc::bank_hash`) and, in Sounds, the word after it, whose
    /// low 29 bits are the sound in that bank.
    pub banks: Vec<(usize, u32, Option<u32>)>,
}

pub struct Settings<'a> {
    pub number: u32,
    pub kind: &'static str,
    /// In the order they lie in the file.
    pub items: Vec<Item<'a>>,
    pub groups: Vec<Vec<u32>>,
    /// The parts that hold the groups and the names from other files, each from its count or size on.
    groups_at: Range<usize>,
    names_at: Range<usize>,
    names: Vec<(u32, u32)>,
    /// The offsets in the file of the hashes of sound banks (list B), and of the empty group places.
    kept: BTreeSet<usize>,
}

/// Whether `d` starts as audio settings do. Their entries often have no known name, so the bytes have to say it.
pub fn is(d: &[u8]) -> bool {
    let word = |o| u32_at(d, o).unwrap_or(0);
    TYPES.iter().any(|t| t.0 == word(0)) && word(8) == ITEMS && (word(4) as usize) < d.len()
}

/// The next `n` bytes.
fn take<'a>(left: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (part, rest) = left.split_at_checked(n).context("the file is cut short")?;
    *left = rest;
    Ok(part)
}

fn word(left: &mut &[u8]) -> Result<u32> {
    u32_at(take(left, 4)?, 0)
}

/// A part with its size in front.
fn part<'a>(left: &mut &'a [u8]) -> Result<&'a [u8]> {
    let n = word(left)? as usize;
    take(left, n)
}

/// A list of records of `size` bytes with its count in front.
fn records<'a>(left: &mut &'a [u8], size: usize) -> Result<&'a [u8]> {
    let n = word(left)? as usize;
    take(left, n.checked_mul(size).context("a list is too long")?)
}

fn words(d: &[u8]) -> Vec<u32> {
    d.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect()
}

fn read_groups(d: &[u8]) -> Result<Vec<Vec<u32>>> {
    let mut left = d;
    let ranges = words(records(&mut left, 8)?);
    ensure!(left.len() % 4 == 0, "the groups end inside a name");
    let hashes = words(left);
    let mut next = 0usize;
    let mut groups = Vec::with_capacity(ranges.len() / 2);
    for r in ranges.chunks_exact(2) {
        ensure!(r[0] as usize == next, "group {} starts at {} and not {next}", groups.len(), r[0]);
        let end = next.checked_add(r[1] as usize).context("a group is too long")?;
        groups.push(hashes.get(next..end).with_context(|| format!("group {} runs past the names", groups.len()))?.to_vec());
        next = end;
    }
    ensure!(next == hashes.len(), "{} names are in no group", hashes.len() - next);
    Ok(groups)
}

pub fn read(d: &[u8]) -> Result<Settings<'_>> {
    let mut left = d;
    let number = word(&mut left)?;
    let &(_, kind, version) = TYPES.iter().find(|t| t.0 == number).with_context(|| format!("audio settings of type {number} are not known"))?;
    let data = part(&mut left)?;
    ensure!(u32_at(data, 0)? == ITEMS, "the items start with {:08X}", u32_at(data, 0)?);
    let start = d.len() - left.len();
    let groups = read_groups(part(&mut left)?)?;
    let groups_at = start..d.len() - left.len();
    part(&mut left)?;

    // The index is in the order of the names' low bytes; the items lie one after another.
    let mut index: Vec<(usize, u32)> = words(records(&mut left, 8)?).chunks_exact(2).map(|r| (r[1] as usize, r[0])).collect();
    index.sort_unstable();
    ensure!(index.first().map_or(data.len(), |i| i.0) == 4, "the first item is not at the start");
    ensure!(index.windows(2).all(|w| w[0].0 < w[1].0), "two items at one place");
    ensure!(index.last().is_none_or(|i| i.0 < data.len()), "an item lies past the end");
    if version >= 8 {
        ensure!(records(&mut left, 12)?.len() / 12 == index.len(), "the two indexes differ in size");
    }
    let mut items: Vec<Item> = index
        .iter()
        .enumerate()
        .map(|(i, &(at, hash))| Item { hash, at: at + PLACE, data: &data[at..index.get(i + 1).map_or(data.len(), |n| n.0)], uses: vec![], groups: vec![], banks: vec![] })
        .collect();

    // Each place of a list: the item it is in, the offset there and the word it holds.
    let held = |place: u32| -> Result<(usize, usize, u32)> {
        let at = (place as usize).checked_sub(PLACE).with_context(|| format!("place {place} lies before the items"))?;
        let i = index.partition_point(|x| x.0 <= at).checked_sub(1).with_context(|| format!("place {place} is in no item"))?;
        ensure!(at + 4 <= index.get(i + 1).map_or(data.len(), |n| n.0), "place {place} runs past its item");
        Ok((i, at - index[i].0, u32_at(data, at)?))
    };
    let mut kept = BTreeSet::new();
    for list in 0..2 {
        for p in words(records(&mut left, 4)?) {
            let (i, at, bank) = held(p)?;
            if list == 1 {
                kept.insert(p as usize);
                items[i].banks.push((at, bank, None));
            }
        }
    }
    if version >= 4 {
        for p in words(records(&mut left, 4)?) {
            let (i, at, group) = held(p)?;
            if group != u32::MAX {
                ensure!((group as usize) < groups.len(), "item {i} uses group {group} of {}", groups.len());
                items[i].groups.push((at, group));
            } else {
                kept.insert(p as usize);
            }
        }
    }
    let (mut names, start) = (vec![], d.len() - left.len());
    let mut names_at = start..start;
    if version >= 7 {
        names = words(records(&mut left, 8)?).chunks_exact(2).map(|p| (p[0], p[1])).collect();
        names_at.end = d.len() - left.len();
        for p in words(records(&mut left, 4)?) {
            let (i, at, n) = held(p)?;
            let name = names.get(n as usize).with_context(|| format!("item {i} uses name {n} of {}", names.len()))?;
            items[i].uses.push((at, name.0, name.1));
        }
    }
    ensure!(left.is_empty(), "{} bytes after the end", left.len());
    for i in items.iter_mut().filter(|_| number == SOUNDS) {
        let mut taken: Vec<usize> = i.uses.iter().map(|u| u.0).chain(i.groups.iter().map(|g| g.0)).chain(i.banks.iter().map(|b| b.0)).collect();
        taken.extend(kept.range(i.at..i.at + i.data.len()).map(|p| p - i.at));
        for b in &mut i.banks {
            let at = b.0 + 4;
            b.2 = u32_at(i.data, at).ok().filter(|_| taken.iter().all(|t| t.abs_diff(at) >= 4));
        }
    }
    Ok(Settings { number, kind, items, groups, groups_at, names_at, names, kept })
}

/// Whether `d` is a name table: names of letters, digits and `_.-`, each with a 0 after it. An entry seldom has a known
/// name, so the bytes have to say it. A list of texts of another kind has other characters.
pub fn is_name_table(d: &[u8]) -> bool {
    d.len() > 64 && d.ends_with(b"\0") && d[0] != 0 && d.iter().all(|&b| b == 0 || b"_.-".contains(&b) || b.is_ascii_alphanumeric()) && !d.windows(2).any(|w| w == [0, 0])
}

/// The names of a name table (`.nametable`), which are in the order of its settings' items.
pub fn name_table(d: &[u8]) -> Result<Vec<&str>> {
    let text = std::str::from_utf8(d.strip_suffix(b"\0").context("the names do not end in a 0")?)?;
    Ok(text.split('\0').collect())
}

fn quoted(s: &str) -> String {
    Value::from(s).to_string()
}

fn named(names: &Dict, hash: u32) -> String {
    quoted(&(names.0)(hash).unwrap_or_else(|| format!("0x{hash:08X}")))
}

/// What a name's flags say, as texts.
fn holders(flags: u32) -> Vec<String> {
    let mut kinds: Vec<String> = WHERE.iter().filter(|w| flags & w.0 != 0).map(|w| w.1.to_string()).collect();
    let rest = WHERE.iter().fold(flags, |f, w| f & !w.0);
    if rest != 0 {
        kinds.push(format!("0x{rest:X}"));
    }
    kinds
}

/// The value of an AudioConfig item, for the kinds that are known: 0 and 1 a whole number, 2 a float, 3 a text.
fn value(d: &[u8]) -> Option<String> {
    Some(match (d.first()?, d.len()) {
        (0, 12) => (u32_at(d, 8).ok()? as i32).to_string(),
        (1, 12) => u32_at(d, 8).ok()?.to_string(),
        (2, 12) => Value::from(f32_at(d, 8).ok().filter(|v| v.is_finite())?).to_string(),
        (3, 72) => {
            let text = &d[8..];
            let end = text.iter().position(|&b| b == 0)?;
            quoted(std::str::from_utf8(&text[..end]).ok()?)
        }
        _ => return None,
    })
}

/// The sound banks of a game folder.
#[derive(Default)]
pub struct Banks {
    /// The names that are known, `<pack>/<bank>`, by their hash (`awc::bank_hash`).
    pub names: HashMap<u32, String>,
    /// The sounds of every bank, and where its file is if its name is not known.
    pub sounds: Vec<(Option<String>, Vec<u32>)>,
}

impl Banks {
    /// The files of the banks `s` names whose name is not known: the one bank of the game that has every sound `s` plays
    /// from it. None where several have them, and one sound alone has to be all the file holds: the settings also name banks
    /// that are not in the game, and among the 2,000 sounds of a large bank one can have the same number by chance.
    fn files(&self, s: &Settings) -> BTreeMap<u32, &str> {
        let mut plays: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for &(_, bank, sound) in s.items.iter().flat_map(|i| &i.banks).filter(|b| !self.names.contains_key(&b.1)) {
            // 0 is what the channels of a music file share, not a sound
            if let Some(sound) = sound.map(|x| x & SOUND_ID).filter(|x| *x != 0) {
                plays.entry(bank).or_default().insert(sound);
            }
        }
        let mut has: HashMap<u32, BTreeSet<usize>> = plays.values().flatten().map(|&sound| (sound, BTreeSet::new())).collect();
        for (n, (_, sounds)) in self.sounds.iter().enumerate() {
            for sound in sounds {
                if let Some(files) = has.get_mut(sound) {
                    files.insert(n);
                }
            }
        }
        let one = |sounds: &BTreeSet<u32>| {
            let all = sounds.iter().map(|x| has[x].clone()).reduce(|a, b| &a & &b)?;
            let first = all.first().filter(|_| all.len() == 1)?;
            let (file, has) = &self.sounds[*first];
            (sounds.len() > 1 || has.iter().filter(|x| **x != 0).count() == 1).then_some(file.as_deref())?
        };
        plays.iter().filter_map(|(&bank, sounds)| Some((bank, one(sounds)?))).collect()
    }
}

pub fn to_json(d: &[u8], names: &Dict, banks: &Banks) -> Result<String> {
    let s = read(d)?;
    let find = |h: u32| banks.names.get(&h).cloned();
    let known = Dict(&find);
    let mut out = format!("{{\n\"type\": {},\n\"number\": {},\n\"items\": [", quoted(s.kind), s.number);
    for (n, i) in s.items.iter().enumerate() {
        out += if n == 0 { "\n  " } else { ",\n  " };
        out += &format!("{{\"name\": {}, \"kind\": {}", named(names, i.hash), i.data[0]);
        if let Some(v) = value(i.data).filter(|_| s.number == AUDIO_CONFIG) {
            out += &format!(", \"value\": {v}");
        }
        if !i.uses.is_empty() {
            let uses: Vec<String> = i
                .uses
                .iter()
                .map(|&(at, hash, flags)| {
                    let kinds: Vec<String> = holders(flags).iter().map(|k| quoted(k)).collect();
                    format!("{{\"at\": {at}, \"name\": {}, \"in\": [{}]}}", named(names, hash), kinds.join(", "))
                })
                .collect();
            out += &format!(", \"uses\": [{}]", uses.join(", "));
        }
        if !i.groups.is_empty() {
            let groups: Vec<String> = i.groups.iter().map(|&(at, g)| format!("{{\"at\": {at}, \"group\": {g}}}")).collect();
            out += &format!(", \"groups\": [{}]", groups.join(", "));
        }
        if !i.banks.is_empty() {
            let banks: Vec<String> = i
                .banks
                .iter()
                .map(|&(at, bank, sound)| {
                    let sound = sound.map(|s| format!(", \"sound\": \"{:08x}\"", s & SOUND_ID)).unwrap_or_default();
                    format!("{{\"at\": {at}, \"bank\": {}{sound}}}", named(&known, bank))
                })
                .collect();
            out += &format!(", \"banks\": [{}]", banks.join(", "));
        }
        out += ", \"data\": \"";
        for b in i.data {
            for d in [b >> 4, b & 15] {
                out.push(char::from_digit(d as u32, 16).unwrap());
            }
        }
        out += "\"}";
    }
    out += "\n],\n\"groups\": [";
    for (n, g) in s.groups.iter().enumerate() {
        out += if n == 0 { "\n  " } else { ",\n  " };
        out += &format!("[{}]", g.iter().map(|&h| named(names, h)).collect::<Vec<_>>().join(", "));
    }
    out += "\n]";
    let files: Vec<String> = banks.files(&s).iter().map(|(bank, file)| format!("\n  {{\"bank\": \"0x{bank:08X}\", \"file\": {}}}", quoted(file))).collect();
    if !files.is_empty() {
        out += &format!(",\n\"unnamed\": [{}\n]", files.join(","));
    }
    out += "\n}\n";
    if s.items.is_empty() && s.groups.is_empty() {
        out = out.replace("[\n]", "[]");
    }
    Ok(out)
}

/// A change to audio settings. Offsets are in the file.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// The bytes of an item, but for the names and groups in it.
    Data { item: usize, to: Vec<u8> },
    /// The name at an offset. Its flags stay.
    Name { at: usize, to: u32 },
    /// The number of the group at an offset, one of the file's own.
    Group { at: usize, to: u32 },
    /// The same with a group the file does not have yet.
    NewGroup { at: usize, to: Vec<u32> },
    /// The sound bank at an offset, or the word after it that says which of its sounds.
    Sound { at: usize, to: u32 },
    /// The names a group is made of.
    Members { group: usize, to: Vec<u32> },
}

/// The members of a JSON object that has to have these and no others.
pub fn members<'a>(v: &'a Value, keys: &[&str]) -> Result<&'a Map<String, Value>> {
    let o = v.as_object().context("this is not an object")?;
    if let Some(k) = o.keys().find(|k| !keys.contains(&k.as_str())) {
        bail!("{k:?} is not in the game's file");
    }
    if let Some(k) = keys.iter().find(|k| !o.contains_key(**k)) {
        bail!("{k:?} is missing");
    }
    Ok(o)
}

pub fn list<'a>(v: &'a Value, what: &str) -> Result<&'a Vec<Value>> {
    v.as_array().with_context(|| format!("{what} is not a list"))
}

/// The hash a name of the JSON stands for: `0x` and 8 digits is the hash itself.
pub fn hash(v: &Value) -> Result<u32> {
    let s = v.as_str().filter(|s| !s.is_empty()).with_context(|| format!("{v} is not a name"))?;
    match s.strip_prefix("0x") {
        Some(h) => u32::from_str_radix(h, 16).ok().filter(|_| h.len() == 8).with_context(|| format!("{v} is not a hash of 8 digits")),
        None => Ok(joaat(s)),
    }
}

/// The hash of a sound bank, which the JSON gives as `<pack>/<bank>` or by the hash itself.
fn bank_hash(v: &Value) -> Result<u32> {
    match v.as_str().and_then(|s| s.split_once('/')) {
        Some((_, bank)) if bank.len() == 16 && bank.bytes().all(|b| b.is_ascii_hexdigit()) => bail!("{v} is a bank whose name is not known: write its hash, the one that \"unnamed\" has for this file"),
        Some((pack, bank)) if !pack.is_empty() && !bank.is_empty() && !bank.contains('/') => Ok(crate::awc::bank_hash(pack, bank)),
        _ if v.as_str().is_some_and(|s| s.starts_with("0x")) => hash(v),
        _ => bail!("{v} is not a sound bank: write it as `pack/bank`, like `core.resident/hud`"),
    }
}

pub fn bytes(v: &Value) -> Result<Vec<u8>> {
    let digits: Option<Vec<u8>> = v.as_str().and_then(|s| s.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect());
    let digits = digits.filter(|d| d.len() % 2 == 0).context("the data is not pairs of hex digits")?;
    Ok(digits.chunks_exact(2).map(|d| d[0] << 4 | d[1]).collect())
}

/// An AudioConfig item with this value.
fn with_value(d: &[u8], v: &Value) -> Result<Vec<u8>> {
    let mut out = d.to_vec();
    let to = match d[0] {
        0 => v.as_i64().and_then(|n| i32::try_from(n).ok()).map(i32::to_le_bytes).with_context(|| format!("{v} is not a whole number from {} to {}", i32::MIN, i32::MAX))?,
        1 => v.as_u64().and_then(|n| u32::try_from(n).ok()).map(u32::to_le_bytes).with_context(|| format!("{v} is not a whole number from 0 to {}", u32::MAX))?,
        2 => v.as_f64().map(|n| n as f32).filter(|n| n.is_finite()).map(f32::to_le_bytes).with_context(|| format!("{v} is not a number the file can hold"))?,
        _ => {
            let room = d.len() - 8;
            let s = v.as_str().filter(|s| s.len() < room && !s.contains('\0')).with_context(|| format!("{v} is not a text of up to {} bytes", room - 1))?;
            // what lies after the end of an unchanged text stays
            if value(d) != Some(quoted(s)) {
                out[8..].fill(0);
                out[8..8 + s.len()].copy_from_slice(s.as_bytes());
            }
            return Ok(out);
        }
    };
    out[8..12].copy_from_slice(&to);
    Ok(out)
}

/// What the JSON of audio settings changes in the file `d`.
pub fn edits(d: &[u8], text: &str) -> Result<Vec<Edit>> {
    let s = read(d)?;
    let new: Value = serde_json::from_str(text).context("not JSON")?;
    // where the banks with no known name are: for reading only
    let unnamed = new.get("unnamed").map(|_| "unnamed");
    let top = members(&new, &["type", "number", "items", "groups"].into_iter().chain(unnamed).collect::<Vec<_>>())?;
    ensure!(top["type"] == s.kind && top["number"] == s.number, "these are not {} settings, which are type {}", s.kind, s.number);
    let mut out = Vec::new();

    let same = |a: &[u32], b: &[u32]| a.len() == b.len() && { let (mut a, mut b) = (a.to_vec(), b.to_vec()); a.sort_unstable(); b.sort_unstable(); a == b };
    let longest = s.groups.iter().map(Vec::len).max().unwrap_or(0);
    let group = |g: &Value| -> Result<Vec<u32>> {
        let g: Vec<u32> = list(g, "a group")?.iter().map(hash).collect::<Result<_>>()?;
        ensure!((1..=longest).contains(&g.len()), "{} names, where the groups of this file have 1 to {longest}", g.len());
        Ok(g)
    };
    let groups = list(&top["groups"], "\"groups\"")?.iter().enumerate().map(|(n, g)| group(g).with_context(|| format!("groups/{n}"))).collect::<Result<Vec<_>>>()?;
    ensure!(groups.len() >= s.groups.len(), "groups: {} of them where the game's file has {}: none can be taken out", groups.len(), s.groups.len());
    for (n, (old, new)) in s.groups.iter().zip(&groups).enumerate() {
        if !same(old, new) {
            out.push(Edit::Members { group: n, to: new.clone() });
        }
    }

    let items = list(&top["items"], "\"items\"")?;
    ensure!(items.len() == s.items.len(), "items: {} of them where the game's file has {}: none can be added or taken out", items.len(), s.items.len());
    let mut used = BTreeSet::new();
    for (n, (old, new)) in s.items.iter().zip(items).enumerate() {
        item_edits(&s, n, new, &groups, &mut used, &mut out).with_context(|| format!("items/{n} ({})", new["name"].as_str().map_or(format!("0x{:08X}", old.hash), str::to_string)))?;
    }
    if let Some(n) = (s.groups.len()..groups.len()).find(|n| !used.contains(n)) {
        bail!("groups/{n}: no item uses this new group");
    }
    Ok(out)
}

fn item_edits(s: &Settings, n: usize, new: &Value, groups: &[Vec<u32>], used: &mut BTreeSet<usize>, out: &mut Vec<Edit>) -> Result<()> {
    let old = &s.items[n];
    let known = value(old.data).filter(|_| s.number == AUDIO_CONFIG);
    let mut keys = vec!["name", "kind", "data"];
    keys.extend(known.is_some().then_some("value"));
    keys.extend((!old.uses.is_empty()).then_some("uses"));
    keys.extend((!old.groups.is_empty()).then_some("groups"));
    // the JSON of vicerpf up to 0.17.0 does not have them
    let banks = new.get("banks").filter(|_| !old.banks.is_empty());
    keys.extend(banks.is_some().then_some("banks"));
    let new = members(new, &keys)?;
    ensure!(hash(&new["name"])? == old.hash, "the name cannot be changed, and the items stay in their order");
    ensure!(new["kind"] == old.data[0], "the kind cannot be changed");

    let mut to = bytes(&new["data"])?;
    ensure!(to.len() == old.data.len(), "the data has {} bytes where the game's has {}", to.len(), old.data.len());
    if known.is_some() {
        let with = with_value(old.data, &new["value"])?;
        if to == old.data {
            to = with;
        } else if with != old.data {
            ensure!(value(&to) == value(&with), "the value and the data say two different things: change one of them");
        }
    }
    if to != old.data {
        let differ = |r: Range<usize>| to[r.clone()] != old.data[r];
        // the place of the name in the name table is a part of the head of an AudioConfig item
        ensure!(!differ(0..if s.number == AUDIO_CONFIG { 4.min(to.len()) } else { 1 }), "the first bytes of the data say what the item is and cannot be changed");
        ensure!(!(s.number == AUDIO_CONFIG && to[0] == 7 && to.len() >= 12 && differ(8..12)), "the length of a list cannot be changed");
        for (at, what) in old.uses.iter().map(|u| (u.0, "\"uses\"")).chain(old.groups.iter().map(|g| (g.0, "\"groups\""))) {
            ensure!(!differ(at..at + 4), "the data differs at byte {at}, where the item uses another: change it in {what}");
        }
        if let Some(at) = s.kept.range(old.at..old.at + to.len()).map(|p| p - old.at).find(|&at| differ(at..at + 4)) {
            ensure!(!old.banks.iter().any(|b| b.0 == at), "the data differs at byte {at}, where the item names a sound bank: change it in \"banks\"");
            bail!("the 4 bytes of the data from byte {at} on cannot be changed: they say that there is no group");
        }
        out.push(Edit::Data { item: n, to: to.clone() });
    }
    if let Some(banks) = banks {
        let banks = list(banks, "\"banks\"")?;
        ensure!(banks.len() == old.banks.len(), "it names {} sound banks where the game's item names {}", banks.len(), old.banks.len());
        for (b, (&(at, bank, sound), new)) in old.banks.iter().zip(banks).enumerate() {
            let mut change = || -> Result<()> {
                let new = members(new, if sound.is_some() { &["at", "bank", "sound"] } else { &["at", "bank"] })?;
                ensure!(new["at"] == at, "\"at\" cannot be changed");
                let to_bank = bank_hash(&new["bank"])?;
                if to_bank != bank {
                    out.push(Edit::Sound { at: old.at + at, to: to_bank });
                }
                let Some(sound) = sound else { return Ok(()) };
                let name = new["sound"].as_str().filter(|s| !s.is_empty()).with_context(|| format!("{} is not a sound", new["sound"]))?;
                let id = crate::awc::stream_hash(name);
                if id != sound & SOUND_ID {
                    let (id, data) = (sound & !SOUND_ID | id, u32_at(&to, at + 4)?);
                    ensure!(data == sound || data == id, "\"sound\" and the data say two different things: change one of them");
                    out.push(Edit::Sound { at: old.at + at + 4, to: id });
                }
                Ok(())
            };
            change().with_context(|| format!("banks/{b}"))?;
        }
    }

    if !old.uses.is_empty() {
        let uses = list(&new["uses"], "\"uses\"")?;
        ensure!(uses.len() == old.uses.len(), "it uses {} names where the game's item uses {}", uses.len(), old.uses.len());
        for (u, (&(at, name, flags), new)) in old.uses.iter().zip(uses).enumerate() {
            let change = || -> Result<u32> {
                let new = members(new, &["at", "name", "in"])?;
                ensure!(new["at"] == at, "\"at\" cannot be changed");
                ensure!(new["in"] == Value::from(holders(flags)), "\"in\" cannot be changed");
                hash(&new["name"])
            };
            let to = change().with_context(|| format!("uses/{u}"))?;
            if to != name {
                out.push(Edit::Name { at: old.at + at, to });
            }
        }
    }
    if !old.groups.is_empty() {
        let uses = list(&new["groups"], "\"groups\"")?;
        ensure!(uses.len() == old.groups.len(), "it uses {} groups where the game's item uses {}", uses.len(), old.groups.len());
        for (u, (&(at, group), new)) in old.groups.iter().zip(uses).enumerate() {
            let change = || -> Result<usize> {
                let new = members(new, &["at", "group"])?;
                ensure!(new["at"] == at, "\"at\" cannot be changed");
                let to = &new["group"];
                to.as_u64().map(|g| g as usize).filter(|g| *g < groups.len()).with_context(|| format!("{to} is not one of the {} groups", groups.len()))
            };
            let to = change().with_context(|| format!("groups/{u}"))?;
            used.insert(to);
            if to >= s.groups.len() {
                out.push(Edit::NewGroup { at: old.at + at, to: groups[to].clone() });
            } else if to != group as usize {
                out.push(Edit::Group { at: old.at + at, to: to as u32 });
            }
        }
    }
    Ok(())
}

/// The file `d` with these edits. A name or a group that is not in the file yet goes after the ones that are, so the numbers of
/// those stay. The names of a changed group are sorted, as they are in all of the game's files.
pub fn apply(d: &[u8], edits: &[Edit]) -> Result<Vec<u8>> {
    let s = read(d)?;
    let (mut head, mut names, mut groups) = (d[..s.groups_at.start].to_vec(), s.names.clone(), s.groups.clone());
    let mut numbers = HashMap::new();
    for (n, p) in names.iter().enumerate() {
        numbers.entry(*p).or_insert(n as u32);
    }
    let put = |d: &mut [u8], at: usize, n: u32| d[at..at + 4].copy_from_slice(&n.to_le_bytes());
    for e in edits {
        if let Edit::Members { group, to } = e {
            groups[*group] = to.clone();
            groups[*group].sort_unstable();
        }
    }
    for e in edits {
        match e {
            // the sounds go in last: the bytes of another mod's change to the item have the game's own there
            Edit::Members { .. } | Edit::Sound { .. } => {}
            Edit::Data { item, to } => {
                let i = &s.items[*item];
                let others: Vec<usize> = i.uses.iter().map(|u| u.0).chain(i.groups.iter().map(|g| g.0)).collect();
                for (o, b) in to.iter().enumerate().filter(|(o, _)| !others.iter().any(|a| (*a..a + 4).contains(o))) {
                    head[i.at + o] = *b;
                }
            }
            Edit::Name { at, to } => {
                let flags = s.names[u32_at(d, *at)? as usize].1;
                let n = *numbers.entry((*to, flags)).or_insert_with(|| { names.push((*to, flags)); names.len() as u32 - 1 });
                put(&mut head, *at, n);
            }
            Edit::Group { at, to } => put(&mut head, *at, *to),
            Edit::NewGroup { at, to } => {
                let mut to = to.clone();
                to.sort_unstable();
                let own = s.groups.len();
                let n = groups[own..].iter().position(|g| *g == to).map_or_else(|| { groups.push(to); groups.len() - 1 }, |n| own + n);
                put(&mut head, *at, n as u32);
            }
        }
    }
    for e in edits {
        if let Edit::Sound { at, to } = e {
            put(&mut head, *at, *to);
        }
    }
    // the game takes 20 bits of a name's number
    ensure!(names.len() <= 1 << 20, "{} names from other files are more than the game takes", names.len());
    let mut out = head;
    let mut lists = vec![groups.len() as u32];
    let mut next = 0;
    for g in &groups {
        lists.extend([next, g.len() as u32]);
        next += g.len() as u32;
    }
    lists.extend(groups.iter().flatten());
    lists.insert(0, 4 * lists.len() as u32);
    out.extend(lists.iter().flat_map(|w| w.to_le_bytes()));
    out.extend_from_slice(&d[s.groups_at.end..s.names_at.start]);
    if !s.names_at.is_empty() {
        out.extend((names.len() as u32).to_le_bytes());
        out.extend(names.iter().flat_map(|p| [p.0, p.1]).flat_map(u32::to_le_bytes));
    }
    out.extend_from_slice(&d[s.names_at.end..]);
    read(&out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(out: &mut Vec<u8>, size: usize, w: &[u32]) {
        out.extend(((w.len() * 4 / size) as u32).to_le_bytes());
        w.iter().for_each(|v| out.extend(v.to_le_bytes()));
    }

    fn sized(out: &mut Vec<u8>, w: &[u32]) {
        out.extend(((w.len() * 4) as u32).to_le_bytes());
        w.iter().for_each(|v| out.extend(v.to_le_bytes()));
    }

    /// A made-up AudioConfig: a whole number, a float, and an item of kind 8 that names a sound and a group.
    fn made() -> Vec<u8> {
        let mut d = AUDIO_CONFIG.to_le_bytes().to_vec();
        sized(&mut d, &[ITEMS, 0, 7, (-5i32) as u32, 2, 0, 1.5f32.to_bits(), 8, 1, 0, u32::MAX]);
        sized(&mut d, &[2, 0, 1, 1, 2, joaat("one"), joaat("two"), 0x1234]);
        sized(&mut d, &[0]);
        // The index is not in the items' order.
        list(&mut d, 8, &[joaat("a_float"), 16, joaat("a_slot"), 28, joaat("a_number"), 4]);
        list(&mut d, 4, &[]);
        list(&mut d, 4, &[]);
        list(&mut d, 4, &[32 + 8, 40 + 8]);
        list(&mut d, 8, &[joaat("a_sound"), 0x82]);
        list(&mut d, 4, &[36 + 8]);
        d
    }

    #[test]
    fn audio_settings_read() {
        let d = made();
        assert!(is(&d));
        let s = read(&d).unwrap();
        assert_eq!((s.kind, s.items.len(), s.groups.len()), ("AudioConfig", 3, 2));
        assert_eq!(s.groups[1], [joaat("two"), 0x1234]);
        assert_eq!((s.items[2].uses.clone(), s.items[2].groups.clone()), (vec![(8, joaat("a_sound"), 0x82)], vec![(4, 1)]));
        let known = ["one", "two", "a_float", "a_slot", "a_number", "a_sound"];
        let find = |h: u32| known.iter().find(|n| joaat(n) == h).map(|n| n.to_string());
        let v: Value = serde_json::from_str(&to_json(&d, &Dict(&find), &Banks::default()).unwrap()).unwrap();
        assert_eq!(v["items"][0]["name"], "a_number");
        assert_eq!(v["items"][0]["value"], -5);
        assert_eq!(v["items"][1]["value"], 1.5);
        assert_eq!(v["items"][2]["uses"][0], serde_json::json!({"at": 8, "name": "a_sound", "in": ["Sounds", "0x80"]}));
        assert_eq!(v["groups"][1][1], "0x00001234");
        assert_eq!(name_table(b"one\0two\0").unwrap(), ["one", "two"]);
        assert!(name_table(b"one").is_err());
    }

    /// The made-up file with one change to its JSON.
    fn edited(change: impl Fn(&mut Value)) -> Result<(Vec<Edit>, Vec<u8>)> {
        let d = made();
        let mut v: Value = serde_json::from_str(&to_json(&d, &Dict(&|_| None), &Banks::default())?)?;
        change(&mut v);
        let e = edits(&d, &v.to_string())?;
        let out = apply(&d, &e)?;
        Ok((e, out))
    }

    #[test]
    fn audio_settings_write_back() {
        let d = made();
        let known = ["one", "two", "a_float", "a_slot", "a_number", "a_sound"];
        let find = |h: u32| known.iter().find(|n| joaat(n) == h).map(|n| n.to_string());
        // with names or without, an unedited one is the same file
        for names in [Dict(&|_| None), Dict(&find)] {
            let e = edits(&d, &to_json(&d, &names, &Banks::default()).unwrap()).unwrap();
            assert_eq!((e.len(), apply(&d, &e).unwrap()), (0, d.clone()));
        }

        // values and bytes: the same size, and nothing else differs
        let (e, out) = edited(|v| { v["items"][0]["value"] = 9.into(); v["items"][1]["value"] = 0.25.into(); }).unwrap();
        assert_eq!((e.len(), out.len()), (2, d.len()));
        let s = read(&out).unwrap();
        assert_eq!((value(s.items[0].data).unwrap(), value(s.items[1].data).unwrap()), ("9".into(), "0.25".into()));
        assert_eq!((0..d.len()).filter(|&i| d[i] != out[i]).all(|i| (20..24).contains(&i) || (32..36).contains(&i)), true);
        let (_, by_data) = edited(|v| v["items"][0]["data"] = "000000000700000009000000".into()).unwrap();
        assert_eq!(value(read(&by_data).unwrap().items[0].data).unwrap(), "9");

        // another name goes after the ones the file has, with the same flags
        let (e, out) = edited(|v| v["items"][2]["uses"][0]["name"] = "b_sound".into()).unwrap();
        assert_eq!(e, [Edit::Name { at: 44, to: joaat("b_sound") }]);
        let s = read(&out).unwrap();
        assert_eq!((out.len(), s.names.clone()), (d.len() + 8, vec![(joaat("a_sound"), 0x82), (joaat("b_sound"), 0x82)]));
        assert_eq!((s.items[2].uses.clone(), s.items[2].groups.clone()), (vec![(8, joaat("b_sound"), 0x82)], vec![(4, 1)]));

        // groups: the names of one, another one, and a new one that is there once for two mods
        let (_, out) = edited(|v| v["groups"][1] = serde_json::json!(["two", "one"])).unwrap();
        let mut both = [joaat("one"), joaat("two")];
        both.sort_unstable();
        assert_eq!(read(&out).unwrap().groups, [vec![joaat("one")], both.to_vec()]);
        assert_eq!(edited(|v| v["groups"][1] = serde_json::json!(["0x00001234", "two"])).unwrap().0, [], "the order says nothing");
        let (_, out) = edited(|v| v["items"][2]["groups"][0]["group"] = 0.into()).unwrap();
        assert_eq!(read(&out).unwrap().items[2].groups, [(4, 0)]);
        let new = |v: &mut Value| { v["groups"].as_array_mut().unwrap().push(serde_json::json!(["three"])); v["items"][2]["groups"][0]["group"] = 2.into(); };
        let (e, out) = edited(new).unwrap();
        let s = read(&out).unwrap();
        assert_eq!((s.groups.len(), s.groups[2].clone(), s.items[2].groups.clone()), (3, vec![joaat("three")], vec![(4, 2)]));
        assert_eq!(apply(&d, &[e.clone(), e].concat()).unwrap(), out);
    }

    /// Two mods that change one item: the bytes of one and the name of the other are both there.
    #[test]
    fn audio_settings_of_two_mods() {
        let d = made();
        let (name, _) = edited(|v| v["items"][2]["uses"][0]["name"] = "b_sound".into()).unwrap();
        let data = Edit::Data { item: 2, to: [8u32, 1, 0, u32::MAX].iter().enumerate().flat_map(|(i, w)| if i == 0 { 0x0508u32 } else { *w }.to_le_bytes()).collect() };
        for both in [[name[0].clone(), data.clone()], [data, name[0].clone()]] {
            let out = apply(&d, &both).unwrap();
            let s = read(&out).unwrap();
            assert_eq!((s.items[2].data[1], s.items[2].uses[0].1, s.items[2].groups[0]), (5, joaat("b_sound"), (4, 1)));
        }
    }

    /// A made-up Sounds file with one sound of a bank (kind 12), which uses a name.
    fn one_sound() -> Vec<u8> {
        let mut items = ITEMS.to_le_bytes().to_vec();
        items.extend([12, 0]);
        items.extend(crate::awc::bank_hash("core.test", "hud").to_le_bytes());
        items.extend(0x6123_4567u32.to_le_bytes());
        items.extend([0, 0, 1, 0, 0, 0, 0]);
        let mut d = SOUNDS.to_le_bytes().to_vec();
        d.extend((items.len() as u32).to_le_bytes());
        d.extend(&items);
        sized(&mut d, &[0]);
        sized(&mut d, &[0]);
        list(&mut d, 8, &[joaat("a_beep"), 4]);
        list(&mut d, 4, &[]);
        list(&mut d, 4, &[6 + 8]);
        list(&mut d, 4, &[]);
        list(&mut d, 8, &[joaat("a_curve"), 0x100]);
        list(&mut d, 4, &[17 + 8]);
        d
    }

    /// The bank and the sound an item plays are in the JSON, and can be others.
    #[test]
    fn a_sound_names_its_bank() {
        let d = one_sound();
        let hud = crate::awc::bank_hash("core.test.rpf", "hud.awc");
        let named = Banks { names: HashMap::from([(hud, "core.test/hud".to_string())]), ..Banks::default() };
        let json = |banks: &Banks| -> Value { serde_json::from_str(&to_json(&d, &Dict(&|_| None), banks).unwrap()).unwrap() };
        let v = json(&named);
        assert_eq!(v["items"][0]["banks"], serde_json::json!([{"at": 2, "bank": "core.test/hud", "sound": "01234567"}]));
        assert_eq!(json(&Banks::default())["items"][0]["banks"][0]["bank"], format!("0x{hud:08X}"));
        let change = |f: &dyn Fn(&mut Value)| { let mut v = v.clone(); f(&mut v["items"][0]); edits(&d, &v.to_string()) };

        // unedited, with the bank's hash, and as vicerpf up to 0.17.0 wrote it: the same file
        assert_eq!(change(&|_| ()).unwrap(), []);
        assert_eq!(edits(&d, &json(&Banks::default()).to_string()).unwrap(), []);
        assert_eq!(change(&|i| { i.as_object_mut().unwrap().remove("banks"); }).unwrap(), []);

        // another bank and sound: the upper bits stay, and only those 8 bytes differ
        let e = change(&|i| { i["banks"][0]["bank"] = "core.other/beeps".into(); i["banks"][0]["sound"] = "my_beep".into(); }).unwrap();
        let out = apply(&d, &e).unwrap();
        let to = (crate::awc::bank_hash("core.other", "beeps"), crate::awc::stream_hash("my_beep") | 0x6000_0000);
        assert_eq!(read(&out).unwrap().items[0].banks, [(2, to.0, Some(to.1))]);
        assert_eq!((out.len(), (0..d.len()).filter(|&i| d[i] != out[i]).all(|i| (14..22).contains(&i))), (d.len(), true));

        // with another mod's bytes of the same item, in either order
        let mut data = d[12..29].to_vec();
        data[1] = 7;
        let data = Edit::Data { item: 0, to: data };
        for both in [[vec![data.clone()], e.clone()].concat(), [e.clone(), vec![data]].concat()] {
            let out = apply(&d, &both).unwrap();
            let s = read(&out).unwrap();
            assert_eq!((s.items[0].data[1], s.items[0].banks.clone()), (7, vec![(2, to.0, Some(to.1))]));
        }

        // the sound by the bytes, as before
        let bytes = |at: usize| v["items"][0]["data"].as_str().unwrap().char_indices().map(|(i, c)| if i == 2 * at + 1 { if c == '1' { '2' } else { '1' } } else { c }).collect::<String>();
        let out = apply(&d, &change(&|i| i["data"] = bytes(6).into()).unwrap()).unwrap();
        assert_ne!(read(&out).unwrap().items[0].banks[0].2, Some(0x6123_4567));
        type Change<'a> = &'a dyn Fn(&mut Value);
        let cases: [(Change, &str); 8] = [
            (&|i| i["banks"][0]["bank"] = "core.test.rpf/00112233445566ff".into(), "write its hash"),
            (&|i| i["data"] = bytes(2).into(), "change it in \"banks\""),
            (&|i| { i["data"] = bytes(6).into(); i["banks"][0]["sound"] = "my_beep".into(); }, "two different things"),
            (&|i| i["banks"][0]["bank"] = "hud".into(), "write it as `pack/bank`"),
            (&|i| i["banks"][0]["sound"] = "".into(), "is not a sound"),
            (&|i| i["banks"][0]["at"] = 3.into(), "\"at\" cannot be changed"),
            (&|i| { i["banks"][0].as_object_mut().unwrap().remove("sound"); }, "\"sound\" is missing"),
            (&|i| i["banks"] = serde_json::json!([]), "names 0 sound banks"),
        ];
        for (n, (f, says)) in cases.iter().enumerate() {
            let e = format!("{:#}", change(f).expect_err(&format!("case {n}")));
            assert!(e.contains(says), "case {n}: {e}");
        }
    }

    /// A bank whose name is not known is found by its sounds, if only one file has them.
    #[test]
    fn a_bank_without_a_name_is_found_by_its_sounds() {
        let d = one_sound();
        let hud = crate::awc::bank_hash("core.test", "hud");
        let json = |names: &[(u32, &str)], files: &[(Option<&str>, &[u32])]| -> Value {
            let banks = Banks {
                names: names.iter().map(|n| (n.0, n.1.to_string())).collect(),
                sounds: files.iter().map(|f| (f.0.map(str::to_string), f.1.to_vec())).collect(),
            };
            let text = to_json(&d, &Dict(&|_| None), &banks).unwrap();
            assert_eq!(edits(&d, &text).unwrap(), []);
            serde_json::from_str(&text).unwrap()
        };
        let (ours, other) = ((Some("core.test.rpf/00112233445566ff"), &[0, 0x0123_4567][..]), (Some("core.test.rpf/aa"), &[5, 6][..]));
        let large = (ours.0, &[0, 0x0123_4567, 6][..]);
        let v = json(&[], &[other, ours]);
        assert_eq!(v["unnamed"], serde_json::json!([{"bank": format!("0x{hud:08X}"), "file": "core.test.rpf/00112233445566ff"}]));
        // no file has it, it is one sound of a larger file, two have it, one of them with a name, only one with a name, and
        // the bank's own name is known
        for (n, v) in [json(&[], &[other]), json(&[], &[large]), json(&[], &[ours, ours]), json(&[], &[(None, ours.1), ours]), json(&[], &[(None, ours.1)]), json(&[(hud, "core.test/hud")], &[ours])].iter().enumerate() {
            assert!(v.get("unnamed").is_none(), "case {n}");
        }
        // two sounds of the larger file are enough, but 0 is not one, and both have to be in it
        let mut s = read(&d).unwrap();
        let banks = Banks { names: HashMap::new(), sounds: vec![(large.0.map(str::to_string), large.1.to_vec())] };
        s.items[0].banks.push((0, hud, Some(0x6000_0000)));
        assert_eq!(banks.files(&s), BTreeMap::new());
        s.items[0].banks.push((0, hud, Some(6)));
        assert_eq!(banks.files(&s), BTreeMap::from([(hud, "core.test.rpf/00112233445566ff")]));
        s.items[0].banks.push((0, hud, Some(7)));
        assert_eq!(banks.files(&s), BTreeMap::new());
    }

    /// A text keeps what lies after it when it stays, and has only zeros after it when it does not.
    #[test]
    fn audio_settings_text() {
        let mut item = vec![3, 0, 0, 0, 0, 0, 0, 0];
        item.extend(b"old\0left");
        item.resize(72, 0);
        assert_eq!(with_value(&item, &"old".into()).unwrap(), item);
        let out = with_value(&item, &"new text".into()).unwrap();
        assert_eq!((out.len(), &out[8..17], out[17..].iter().all(|b| *b == 0)), (72, &b"new text\0"[..], true));
        assert!(with_value(&item, &"x".repeat(63).into()).is_ok());
        assert!(with_value(&item, &"x".repeat(64).into()).is_err());
        assert!(with_value(&item, &"a\0b".into()).is_err());
    }

    #[test]
    fn audio_settings_refused() {
        type Change = fn(&mut Value);
        let cases: [(Change, &str); 20] = [
            (|v| v["type"] = "Sounds".into(), "not AudioConfig settings"),
            (|v| v["extra"] = 1.into(), "\"extra\" is not in the game's file"),
            (|v| { v["items"].as_array_mut().unwrap().pop(); }, "none can be added or taken out"),
            (|v| { v["groups"].as_array_mut().unwrap().pop(); }, "none can be taken out"),
            (|v| v["groups"].as_array_mut().unwrap().push(serde_json::json!(["three"])), "groups/2: no item uses this new group"),
            (|v| v["groups"][0] = serde_json::json!([]), "groups/0: 0 names"),
            (|v| v["groups"][0] = serde_json::json!(["a", "b", "c"]), "groups/0: 3 names"),
            (|v| v["groups"][0] = serde_json::json!(["0x12"]), "not a hash of 8 digits"),
            (|v| v["items"][0]["name"] = "other".into(), "items/0 (other): the name cannot be changed"),
            (|v| v["items"][0]["kind"] = 1.into(), "the kind cannot be changed"),
            (|v| v["items"][0]["value"] = 1.5.into(), "not a whole number"),
            (|v| v["items"][1]["value"] = 1e39.into(), "not a number the file can hold"),
            (|v| { v["items"][0].as_object_mut().unwrap().remove("value"); }, "\"value\" is missing"),
            (|v| { v["items"][0]["value"] = 1.into(); v["items"][0]["data"] = "000000000700000009000000".into(); }, "two different things"),
            (|v| v["items"][0]["data"] = "00000000".into(), "the data has 4 bytes where the game's has 12"),
            (|v| v["items"][0]["data"] = "010000000700000009000000".into(), "cannot be changed"),
            (|v| v["items"][2]["data"] = "08000000000000000000000000000000".into(), "change it in \"groups\""),
            (|v| v["items"][2]["data"] = "080000000100000000000000fffffff0".into(), "the 4 bytes of the data from byte 12 on cannot be changed: they say that there is no group"),
            (|v| v["items"][2]["uses"][0]["in"] = serde_json::json!(["Music"]), "uses/0: \"in\" cannot be changed"),
            (|v| v["items"][2]["groups"][0]["group"] = 2.into(), "groups/0: 2 is not one of the 2 groups"),
        ];
        for (n, (change, says)) in cases.iter().enumerate() {
            let e = format!("{:#}", edited(change).expect_err(&format!("case {n}")));
            assert!(e.contains(says), "case {n}: {e}");
        }
    }

    #[test]
    fn audio_settings_cut_short() {
        let d = made();
        for n in 0..d.len() {
            assert!(read(&d[..n]).is_err(), "cut at {n}");
        }
        for at in 0..d.len() {
            for v in [0, 1, 0x7F, 0xFF] {
                let mut b = d.clone();
                b[at] = v;
                if read(&b).is_ok() {
                    to_json(&b, &Dict(&|_| None), &Banks::default()).unwrap();
                }
            }
        }
    }

    /// Changes a value, a name, a group's number, a group and a bank's sound of a game file and reads them back. How many of each were there.
    fn change_all(d: &[u8], s: &Settings) -> [usize; 5] {
        let mut v: Value = serde_json::from_str(&to_json(d, &Dict(&|_| None), &Banks::default()).unwrap()).unwrap();
        let config = s.number == AUDIO_CONFIG;
        let number = s.items.iter().position(|i| config && i.data[0] < 2 && value(i.data).is_some());
        let user = s.items.iter().rposition(|i| !i.uses.is_empty());
        let grouped = s.items.iter().position(|i| !i.groups.is_empty());
        if let Some(n) = number {
            v["items"][n]["value"] = 77.into();
        }
        if let Some(n) = user {
            v["items"][n]["uses"][0]["name"] = "a_name_of_ours".into();
        }
        if let Some(n) = grouped {
            v["groups"].as_array_mut().unwrap().push(serde_json::json!(["a_new_group"]));
            v["items"][n]["groups"][0]["group"] = s.groups.len().into();
        }
        let player = s.items.iter().rposition(|i| i.banks.iter().any(|b| b.2.is_some()));
        if let Some(n) = player {
            v["items"][n]["banks"][0]["bank"] = "a/b".into();
            v["items"][n]["banks"][0]["sound"] = "a_name_of_ours".into();
        }
        if !s.groups.is_empty() {
            v["groups"][0][0] = "a_name_of_ours".into();
        }
        let out = apply(d, &edits(d, &v.to_string()).unwrap()).unwrap();
        let new = read(&out).unwrap();
        let ours = joaat("a_name_of_ours");
        assert_eq!(new.items.len(), s.items.len());
        for (n, (a, b)) in s.items.iter().zip(&new.items).enumerate() {
            assert!(Some(n) == player || Some(n) == number || Some(n) == user || Some(n) == grouped || (a.data == b.data && a.uses == b.uses && a.groups == b.groups), "item {n}");
        }
        assert!(number.is_none_or(|n| value(new.items[n].data).unwrap() == "77"));
        assert!(user.is_none_or(|n| new.items[n].uses[0].1 == ours && new.items[n].uses[1..] == s.items[n].uses[1..]));
        assert!(grouped.is_none_or(|n| new.items[n].groups[0].1 as usize == s.groups.len() && new.groups[s.groups.len()] == [joaat("a_new_group")]));
        assert!(s.groups.is_empty() || new.groups[0].contains(&ours) && new.groups[1..s.groups.len()] == s.groups[1..]);
        assert!(player.is_none_or(|n| { let b = new.items[n].banks[0]; b.1 == crate::awc::bank_hash("a", "b") && b.2.unwrap() & SOUND_ID == ours & SOUND_ID }));
        [number.is_some(), user.is_some(), grouped.is_some(), !s.groups.is_empty(), player.is_some()].map(usize::from)
    }

    /// Every audio settings file of the game reads, and its JSON is JSON with every item. An unedited one gives the same bytes. The AudioConfig items that
    /// have a name table are in its order.
    #[test]
    #[ignore = "needs the game (VICERPF_GAME_DIR)"]
    fn game_audio_settings() {
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        // the archives are found by their names
        ctx.names = vicerpf_core::names::Names::load(vicerpf_core::names::Names::default_path()).unwrap();
        let (mut files, mut items, mut tables, mut written) = (0, 0, 0, [0; 5]);
        for a in ctx.archives(&dir).unwrap().iter().filter(|a| a.label.ends_with(".metadata.rpf")) {
            let mut configs: Vec<Vec<u32>> = Vec::new();
            let mut names: Vec<Vec<u8>> = Vec::new();
            for e0 in a.entries.iter().filter(|e| !a.is_archive(e)) {
                let d = a.read(&ctx.exe, e0).unwrap();
                if is(&d) {
                    let s = read(&d).unwrap_or_else(|err| panic!("{}/{}: {err:#}", a.label, ctx.name(e0)));
                    let v: Value = serde_json::from_str(&to_json(&d, &Dict(&|_| None), &Banks::default()).unwrap()).unwrap();
                    assert_eq!((v["items"].as_array().unwrap().len(), v["groups"].as_array().unwrap().len()), (s.items.len(), s.groups.len()));
                    println!("{}/{}: {} {}", a.label, ctx.name(e0), s.kind, s.items.len());
                    files += 1;
                    items += s.items.len();
                    let e = edits(&d, &to_json(&d, &Dict(&|_| None), &Banks::default()).unwrap()).unwrap();
                    assert!(e.is_empty() && apply(&d, &e).unwrap() == d, "{}/{}: not the same bytes", a.label, ctx.name(e0));
                    change_all(&d, &s).iter().zip(&mut written).for_each(|(n, all)| *all += n);
                    if s.number == AUDIO_CONFIG {
                        configs.push(s.items.iter().map(|i| i.hash).collect());
                    }
                } else if is_name_table(&d) {
                    names.push(d);
                }
            }
            for d in &names {
                let hashes: Vec<u32> = name_table(d).unwrap().iter().map(|n| joaat(n)).collect();
                assert!(configs.contains(&hashes), "a name table of {} names no settings", a.label);
                tables += 1;
            }
        }
        println!("audio settings: PASS {files} files, {items} items, {tables} name tables, written {written:?}");
        assert!(written.iter().all(|n| *n > 0), "{written:?}");
        assert_eq!((files, items, tables), (34, 724_619, 2));
    }

    /// List B holds the hashes of sound banks, kind 12 of Sounds is one sound of a bank and kind 49 a set of
    /// sounds by name, in every file of the game.
    #[test]
    #[ignore = "needs the game (VICERPF_GAME_DIR)"]
    fn sounds_name_their_banks() {
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        ctx.names = vicerpf_core::names::Names::load(vicerpf_core::names::Names::default_path()).unwrap();
        let all = ctx.archives(&dir).unwrap();
        let mut banks: HashMap<u32, BTreeSet<u32>> = HashMap::new();
        // the same banks with no names, to see that the sounds alone find the right one
        let mut nameless = Banks::default();
        for a in &all {
            let pack = a.label.rsplit('/').next().unwrap();
            for e in &a.entries {
                if let Some(sounds) = crate::awc::sounds_in(a, e) {
                    nameless.sounds.push((Some(format!("{pack}/{}", ctx.name(e))), sounds.clone()));
                    banks.entry(crate::awc::bank_hash(pack, &ctx.name(e))).or_default().extend(sounds);
                }
            }
        }
        println!("{} banks", banks.len());
        let (mut right, mut wrong, mut unnamed) = (0, 0, 0);
        let mut c: std::collections::BTreeMap<(u32, u8, &str), usize> = Default::default();
        for a in all.iter().filter(|a| a.label.ends_with(".metadata.rpf")) {
            for e in a.entries.iter().filter(|e| !a.is_archive(e)) {
                let d = a.read(&ctx.exe, e).unwrap();
                if !is(&d) {
                    continue;
                }
                let s = read(&d).unwrap();
                for (bank, file) in nameless.files(&s) {
                    let (pack, name) = file.split_once('/').unwrap();
                    if name.ends_with(".awc") {
                        *(if crate::awc::bank_hash(pack, name) == bank { &mut right } else { &mut wrong }) += 1;
                    } else {
                        unnamed += 1;
                    }
                }
                let mut n = |k: u8, what: &'static str| *c.entry((s.number, k, what)).or_default() += 1;
                for &p in s.kept.iter().filter(|&&p| u32_at(&d, p).unwrap() != u32::MAX) {
                    let i = &s.items[s.items.partition_point(|i| i.at <= p) - 1];
                    let (k, o, bank) = (i.data[0], p - i.at, u32_at(&d, p).unwrap());
                    n(k, "places");
                    match (banks.get(&bank), u32_at(i.data, o + 4)) {
                        (None, _) => n(k, "bank not in the names"),
                        (Some(b), Ok(id)) if b.contains(&(id & 0x1FFF_FFFF)) => n(k, "bank and sound"),
                        _ => n(k, if s.number == 166 { "bank without the sound" } else { "bank" }),
                    }
                    if (s.number, k) == (166, 12) {
                        // u32 bank, u32 sound, u16 0, u8 count, the pairs
                        let t = &i.data[o + 8..];
                        assert_eq!(t[..2], [0, 0]);
                        let end = 3 + 4 * t[2] as usize;
                        assert!(t[end..].iter().all(|b| *b == 0));
                        assert!(i.uses.iter().map(|u| u.0).filter(|u| *u > o).eq((3..end).step_by(4).map(|x| o + 8 + x)));
                        assert_eq!(i.data[1] == 0, o == 2);
                        n(k, if o == 2 { "short" } else { "with a header" });
                        if t.len() > end {
                            n(k, "zeros after it");
                        }
                    }
                }
                for i in s.items.iter().filter(|_| s.number == 166) {
                    n(i.data[0], "items");
                    if i.data[0] == 12 && s.kept.range(i.at..i.at + i.data.len()).next().is_none() {
                        // -1 for the bank and 0 for the sound
                        assert!(i.data.windows(8).any(|w| w == [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0]));
                        n(12, "no bank");
                    }
                    if i.data[0] == 49 {
                        // u32 flags, u16 count, then the sounds: u32 name, u32 pair, u32 group
                        let m = i.data[5] as usize | (i.data[6] as usize) << 8;
                        assert_eq!((i.data.len(), &i.data[1..5]), (7 + 12 * m, &[0xAA; 4][..]));
                        assert!(i.uses.iter().map(|u| (u.0, u.2)).eq((0..m).map(|x| (11 + 12 * x, 2))));
                        let names: Vec<u32> = (0..m).map(|x| u32_at(i.data, 7 + 12 * x).unwrap()).collect();
                        assert!(names.windows(2).all(|w| w[0] <= w[1]));
                        names.iter().for_each(|_| n(49, "sounds"));
                        i.groups.iter().for_each(|_| n(49, "groups"));
                        if names.windows(2).any(|w| w[0] == w[1]) {
                            n(49, "a name twice");
                        }
                    }
                }
            }
        }
        c.iter().for_each(|x| println!("{x:?}"));
        println!("banks found by their sounds: {right} with a name, {wrong} wrong, and {unnamed} without");
        // the one is a bank that is not in the game, with one sound that a file of one sound has too
        assert!(right > 3000 && wrong <= 1);
        let count = |what: &[(u32, u8, &'static str)]| what.iter().map(|k| c.get(k).copied().unwrap_or(0)).collect::<Vec<_>>();
        assert_eq!(count(&[(18, 2, "places"), (166, 12, "items"), (166, 12, "places"), (166, 12, "no bank"), (166, 12, "zeros after it")]), [64_624, 52_990, 52_979, 11, 3]);
        assert_eq!(count(&[(166, 49, "items"), (166, 49, "sounds"), (166, 49, "groups"), (166, 49, "a name twice")]), [12_718, 54_760, 22_418, 4]);
        // How many banks are found depends on the name list.
        let all = |what: &str| c.iter().filter(|(k, _)| k.0 == 166 && k.2 == what).map(|(_, n)| n).sum::<usize>();
        assert!(all("bank and sound") > 500 * all("bank without the sound") && all("bank and sound") > 10_000);
        assert!(count(&[(18, 2, "bank")])[0] > 50_000);
    }
}
