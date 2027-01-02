//! Menus (`.gfx`, type 66): Flash movies with `GFX` as their first three bytes where a `.swf` has `FWS`,
//! and two kinds of tag of their own. `convert` writes one as a `.swf` for Flash tools, and an
//! edited `.swf` goes back. The layout is in docs/FORMAT.md, "Menus".

use anyhow::{bail, ensure, Context, Result};
use std::io::Read;

const GFX: &[u8] = b"GFX";
/// The first tag of every menu: how it was made.
const MADE: u16 = 1000;
/// A picture that is a texture of the dictionary beside the menu.
const PICTURE: u16 = 1009;
const SPRITE: u16 = 39;
/// The most a compressed movie may unpack to (the largest menu of the game is 9 MB).
const MOST: u64 = 64 << 20;

pub fn is_menu(d: &[u8]) -> bool {
    d.starts_with(GFX)
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().unwrap()))
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().unwrap()))
}

/// The tags in `d`, which has to end with its end tag: each one's kind and body.
fn tags(d: &[u8]) -> Result<Vec<(u16, &[u8])>> {
    let (mut o, mut out) = (0, Vec::new());
    loop {
        let h = u16_at(d, o).context("it ends before its end tag")?;
        o += 2;
        let (kind, mut len) = (h >> 6, h as usize & 0x3F);
        if len == 0x3F {
            len = u32_at(d, o).with_context(|| format!("tag {kind} is cut off"))? as usize;
            o += 4;
        }
        let body = o.checked_add(len).and_then(|e| d.get(o..e)).with_context(|| format!("tag {kind} runs past the end"))?;
        o += len;
        out.push((kind, body));
        if kind == 0 {
            ensure!(o == d.len(), "{} bytes follow its end tag", d.len() - o);
            return Ok(out);
        }
    }
}

/// The tags of a whole movie (menu or uncompressed `.swf`), its size and the tags of its sprites checked.
fn movie(d: &[u8]) -> Result<Vec<(u16, &[u8])>> {
    let len = u32_at(d, 4).context("it is shorter than a movie's header")?;
    ensure!(len as usize == d.len(), "its header says {len} bytes, it has {}", d.len());
    // the stage: four numbers of as many bits as the first five say, then the frame rate and count
    let bits = *d.get(8).context("it has no stage")? as usize >> 3;
    let start = 8 + (5 + 4 * bits).div_ceil(8) + 4;
    let all = tags(d.get(start..).context("its stage is cut off")?)?;
    for (_, b) in all.iter().filter(|t| t.0 == SPRITE) {
        let id = u16_at(b, 0).context("a sprite is cut off")?;
        tags(b.get(4..).with_context(|| format!("sprite {id} is cut off"))?).with_context(|| format!("sprite {id}"))?;
    }
    Ok(all)
}

/// The menu `d` as a `.swf`.
pub fn to_swf(d: &[u8]) -> Result<Vec<u8>> {
    ensure!(is_menu(d), "it does not begin with GFX");
    movie(d)?;
    let mut out = d.to_vec();
    out[..3].copy_from_slice(b"FWS");
    Ok(out)
}

/// The `.swf` `file` as a menu, to stand in for the menu `old`.
pub fn from_swf(old: &[u8], file: &[u8]) -> Result<Vec<u8>> {
    let mut out = match file.get(..3) {
        Some(b"FWS") => file.to_vec(),
        Some(b"CWS") => {
            let mut d = file.get(..8).context("it is shorter than a movie's header")?.to_vec();
            flate2::read::ZlibDecoder::new(&file[8..]).take(MOST).read_to_end(&mut d).context("its compressed part does not unpack")?;
            d
        }
        Some(b"ZWS") => bail!("it is compressed with LZMA: save it uncompressed"),
        _ => bail!("it is not a .swf file"),
    };
    out[..3].copy_from_slice(GFX);
    let (was, now) = (movie(old).context("the game's own menu")?, movie(&out)?);
    let has = |l: &[(u16, &[u8])], k| l.iter().any(|t| t.0 == k);
    for (k, what) in [(MADE, "the tag every menu begins with"), (PICTURE, "the tags that name the menu's pictures")] {
        ensure!(!has(&was, k) || has(&now, k), "the program that saved it left out {what} ({k}): use one that keeps tags it does not know");
    }
    for c in moved(&was, &now) {
        eprintln!("warning: the .swf {c}. The game may not find those pictures: use a program that keeps tags it does not know where they are");
    }
    Ok(out)
}

/// What an edited movie did to the tags only the game knows: a first tag that is no longer the first, picture tags that are
/// gone, and ones that are now in another frame (each tag 1 shows one).
fn moved(was: &[(u16, &[u8])], now: &[(u16, &[u8])]) -> Vec<String> {
    let pictures = |l: &[(u16, &[u8])]| {
        let (mut frame, mut at) = (0, std::collections::BTreeMap::<Vec<u8>, Vec<usize>>::new());
        for (k, b) in l {
            match *k {
                1 => frame += 1,
                PICTURE => at.entry(b.to_vec()).or_default().push(frame),
                _ => {}
            }
        }
        at
    };
    let (old, new) = (pictures(was), pictures(now));
    let mut out = Vec::new();
    if was.first().is_some_and(|t| t.0 == MADE) && now.first().is_none_or(|t| t.0 != MADE) {
        out.push(format!("does not begin with the tag every menu begins with ({MADE})"));
    }
    let count: usize = old.values().map(Vec::len).sum();
    let gone: usize = old.iter().map(|(b, f)| f.len().saturating_sub(new.get(b).map_or(0, Vec::len))).sum();
    if gone > 0 {
        out.push(format!("has {gone} of the menu's {count} picture tags ({PICTURE}) no more, or changed"));
    }
    let other = old.iter().filter(|(b, f)| new.get(*b).is_some_and(|n| n.len() == f.len() && n != *f)).count();
    if other > 0 {
        out.push(format!("has {other} of the menu's {count} picture tags ({PICTURE}) in another frame"));
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn tag(kind: u16, body: &[u8]) -> Vec<u8> {
        let mut o = (kind << 6 | body.len().min(0x3F) as u16).to_le_bytes().to_vec();
        if body.len() >= 0x3F {
            o.extend((body.len() as u32).to_le_bytes());
        }
        o.extend(body);
        o
    }

    /// A menu of these tags on a stage of 16 bits a number, 1 frame at 30 a second.
    fn menu(list: &[Vec<u8>]) -> Vec<u8> {
        let mut d = b"GFX\x2A\0\0\0\0".to_vec();
        d.push(16 << 3);
        d.extend([0; 8]);
        d.extend([0, 30, 1, 0]);
        d.extend(list.concat());
        let n = d.len() as u32;
        d[4..8].copy_from_slice(&n.to_le_bytes());
        d
    }

    fn sprite(end: bool) -> Vec<u8> {
        let mut b = vec![7, 0, 1, 0];
        b.extend(tag(1, &[]));
        if end {
            b.extend(tag(0, &[]));
        }
        tag(SPRITE, &b)
    }

    pub(crate) fn sample() -> Vec<u8> {
        menu(&[tag(MADE, &[1, 4]), tag(PICTURE, &[0; 70]), sprite(true), tag(1, &[]), tag(0, &[])])
    }

    #[test]
    fn a_menu_goes_to_swf_and_back() {
        let d = sample();
        let s = to_swf(&d).unwrap();
        assert_eq!((&s[..3], &s[3..]), (&b"FWS"[..], &d[3..]));
        assert_eq!(from_swf(&d, &s).unwrap(), d);
    }

    #[test]
    fn a_compressed_swf_goes_back_too() {
        use std::io::Write;
        let d = sample();
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&d[8..]).unwrap();
        let s = [b"CWS", &d[3..8], &z.finish().unwrap()].concat();
        assert_eq!(from_swf(&d, &s).unwrap(), d);
        let e = from_swf(&d, &[b"ZWS", &d[3..]].concat()).unwrap_err().to_string();
        assert!(e.contains("save it uncompressed"), "{e}");
    }

    #[test]
    fn a_swf_without_the_games_tags_is_refused() {
        let d = sample();
        for (list, k) in [(vec![tag(PICTURE, &[]), tag(0, &[])], "1000"), (vec![tag(MADE, &[]), tag(0, &[])], "1009")] {
            let mut s = menu(&list);
            s[..3].copy_from_slice(b"FWS");
            let e = from_swf(&d, &s).unwrap_err().to_string();
            assert!(e.contains(k), "{e}");
        }
    }

    #[test]
    fn tags_that_moved_are_told() {
        let (made, a, b, show, end) = (tag(MADE, &[1, 4]), tag(PICTURE, &[1; 70]), tag(PICTURE, &[2; 70]), tag(1, &[]), tag(0, &[]));
        let old = menu(&[made.clone(), a.clone(), b.clone(), show.clone(), end.clone()]);
        let of = |l: &[&Vec<u8>]| {
            let new = menu(&l.iter().map(|t| t.to_vec()).collect::<Vec<_>>());
            moved(&movie(&old).unwrap(), &movie(&new).unwrap())
        };
        assert!(of(&[&made, &a, &b, &show, &end]).is_empty());
        // a tag of the editor's own in between, and one more picture, are fine
        assert!(of(&[&made, &tag(9, &[1, 2, 3]), &b, &a, &tag(PICTURE, &[3; 70]), &show, &end]).is_empty());
        assert_eq!(of(&[&a, &made, &b, &show, &end]), ["does not begin with the tag every menu begins with (1000)"]);
        assert_eq!(of(&[&made, &a, &show, &end]), ["has 1 of the menu's 2 picture tags (1009) no more, or changed"]);
        assert_eq!(of(&[&made, &a, &show, &b, &end]), ["has 1 of the menu's 2 picture tags (1009) in another frame"]);
    }

    #[test]
    fn a_broken_menu_is_an_error() {
        let d = sample();
        for n in 0..d.len() {
            assert!(to_swf(&d[..n]).is_err());
            // cut short with a header that agrees
            let mut c = d[..n].to_vec();
            if n >= 8 {
                c[4..8].copy_from_slice(&(n as u32).to_le_bytes());
                assert!(to_swf(&c).is_err(), "{n}");
            }
        }
        let e = to_swf(&menu(&[sprite(false), tag(0, &[])])).unwrap_err();
        assert!(format!("{e:#}").contains("sprite 7"), "{e:#}");
    }

    /// Every menu of the game to a `.swf` and back, byte for byte.
    #[test]
    #[ignore = "reads the game (VICERPF_GAME_DIR)"]
    fn every_menu() {
        let n = std::sync::Mutex::new((0, 0));
        crate::tests::every(&[".gfx"], |_, d, _| {
            let s = to_swf(d)?;
            ensure!(from_swf(d, &s)? == d, "it does not come back the same");
            let t = movie(d)?;
            let mut n = n.lock().unwrap();
            n.0 += t.len();
            n.1 += t.iter().filter(|t| t.0 == PICTURE).count();
            Ok(())
        });
        println!("{:?} tags and pictures", n.into_inner().unwrap());
    }
}
