//! A GTA V interior as GTA VI's: the definition for the `.ztyp`, the room file (`.zmt`) and the entry for the `.zmap`
//! that places it, each as the XML `pso::build` makes a file from. What the fields hold is in docs/FORMAT.md,
//! Interiors. A room is the box GTA V gives it.

use crate::place::{hex32, hex64, join, list, sane, unit, Box3, NOTHING, SEEN};
use crate::ymap::{Archetype, Entity, Interior};
use vicerpf_core::hash;

/// The room number of a triangle of collision has five bits.
const ROOMS: usize = 32;
/// How a room is lit: one of the game's own settings, since GTA V's names mean nothing here.
const LIGHT: &str = "Modular_Warm_Yellow_Mid";
/// The flags of a portal that the game's own files have too.
const PORTAL_FLAGS: u32 = 64 | 8 | 2;
/// A thing of a set that is in a portal has this and the portal's number as its place.
const IN_PORTAL: u32 = 0x8000_0000;
/// The most triangles of a leaf of a room's tree.
const LEAF: usize = 4;

pub const ROOT_BOX: &str = "_0xDE231D21";
pub const ROOM_LIST: &str = "_0xCD20D7A8";
const LOW: &str = "_0xD9EF8236";
const HIGH: &str = "_0xE78AA618";
const NAME: &str = "_0xE6E17F14";
const FLAGS: &str = "_0x67D26872";
const ID: &str = "_0x1B60404D";
const ATTACHED: &str = "_0x8E05312C";
const NO_HASH: &str = "0x00000000";
const NO_ID: &str = "0000000000000000";

fn field(tag: &str, v: impl std::fmt::Display) -> String {
    format!("<{tag}>{v}</{tag}>\n")
}

fn hexed(tag: &str, v: impl std::fmt::Display) -> String {
    format!("<{tag} hex=\"1\">{v}</{tag}>\n")
}

fn record(tag: &str, ty: &str, inner: &str) -> String {
    format!("<{tag} type=\"{ty}\">\n{inner}</{tag}>\n")
}

pub fn array(tag: &str, items: &[String]) -> String {
    if items.is_empty() { format!("<{tag} n=\"0\" />\n") } else { format!("<{tag} n=\"{}\">\n{}</{tag}>\n", items.len(), items.concat()) }
}

fn four(v: [f32; 3], w: f32) -> String {
    list(&[v[0], v[1], v[2], w])
}

/// Two corners, whose fourth number the game's files give the value of x.
fn corners([low, high]: [&str; 2], b: Box3) -> String {
    field(low, four(b.0, b.0[0])) + &field(high, four(b.1, b.1[0]))
}

/// What becomes of an interior, and what was changed on the way.
pub struct Inside {
    /// the item for the `.ztyp`
    pub definition: String,
    /// the root of the `.zmt`, without its own tag
    pub volumes: String,
    /// the portals that lead outside
    pub exits: usize,
    pub bounds: Box3,
    pub entities: usize,
    /// rooms without a box of their own: they have the interior's
    pub no_box: usize,
    /// things that were in no room and no portal: they are in the first room, the outside
    pub loose: usize,
    /// what GTA V's has and this one does not, and how many of each
    pub dropped: Vec<(&'static str, usize)>,
}

/// How many things, rooms, portals and sets it has, which is what the size of its definition goes by.
pub fn size(i: &Interior) -> usize {
    i.entities.len() + i.rooms.len() + i.portals.len() + i.sets.iter().map(|s| 1 + s.1.len()).sum::<usize>()
}

/// The most of those in one interior, so that a file made to be large does not take all the memory.
const LARGEST: usize = 10_000;
/// The most in one list of an interior: an array of the game's files holds 1 MiB, and a thing takes some 160 bytes.
const LIST: usize = 4000;

/// Why an interior can't be written, if it can't.
pub fn why_not(a: &Archetype, i: &Interior) -> Option<&'static str> {
    let numbers = i.rooms.iter().flat_map(|r| r.low.iter().chain(&r.high)).chain(i.portals.iter().flat_map(|p| p.corners.iter().flatten()));
    if i.rooms.len() < 2 {
        Some("interiors without a room")
    } else if i.rooms.len() > ROOMS {
        Some("interiors with more than 31 rooms")
    } else if size(i) > LARGEST {
        Some("interiors with more than 10000 things, rooms, portals and sets")
    } else if [i.entities.len(), i.portals.len(), i.sets.len()].into_iter().chain(i.sets.iter().map(|s| s.1.len())).any(|n| n > LIST) {
        Some("interiors with more than 4000 things in one list")
    } else if i.portals.iter().any(|p| p.corners.len() != 4) {
        Some("interiors with a portal that does not have four corners")
    } else if i.portals.iter().flat_map(|p| p.rooms).any(|r| r as usize >= i.rooms.len()) {
        Some("interiors with a portal to a room that is not there")
    } else if !sane(numbers.chain(&a.low).chain(&a.high).chain([&a.lod])) {
        Some("interiors with a room, a portal or a distance that is not a number or too large")
    } else if boxes(a, i).0.iter().any(|b| !solid(*b)) {
        Some("interiors with a room that has no box")
    } else {
        None
    }
}

fn solid(b: Box3) -> bool {
    (0..3).all(|k| b.0[k] < b.1[k])
}

/// The box of each room but the first, and how many of them had none and got the interior's.
fn boxes(a: &Archetype, i: &Interior) -> (Vec<Box3>, usize) {
    let own: Vec<Box3> = i.rooms.iter().skip(1).map(|r| (r.low, r.high)).collect();
    let bad = own.iter().filter(|b| !solid(**b)).count();
    (own.into_iter().map(|b| if solid(b) { b } else { (a.low, a.high) }).collect(), bad)
}

/// The interior `name`. `id` makes a text into one no other thing has; `fit` gives the model and the distance to write
/// for an entity, or nothing when it is left out.
pub fn convert(name: &str, a: &Archetype, i: &Interior, id: &dyn Fn(&str) -> String, fit: &mut dyn FnMut(&Entity) -> Option<(String, f32)>) -> Inside {
    let (rooms, no_box) = boxes(a, i);
    let whole = rooms.iter().fold(NOTHING, |b, r| join(b, *r));
    let bounds = if solid((a.low, a.high)) { join(whole, (a.low, a.high)) } else { whole };

    let mut things = Vec::new();
    // the new number of each entity, once: the game wants each in one room or one portal
    let mut free: Vec<Option<usize>> = i.entities.iter().enumerate().map(|(k, e)| {
        let (model, lod) = fit(e)?;
        things.push(thing(&id(&k.to_string()), e, &model, lod));
        Some(things.len() - 1)
    }).collect();
    let mut take = |l: &[u32]| -> Vec<usize> { l.iter().filter_map(|&k| free.get_mut(k as usize)?.take()).collect() };
    let in_portals: Vec<_> = i.portals.iter().map(|p| take(&p.entities)).collect();
    let mut in_rooms: Vec<_> = i.rooms.iter().map(|r| take(&r.entities)).collect();
    let left: Vec<usize> = free.into_iter().flatten().collect();
    let mut loose = left.len();
    in_rooms[0].extend(left);

    let numbers = |l: &[usize]| array(ATTACHED, &l.iter().map(|n| field("Item", n)).collect::<Vec<_>>());
    let touching = |n: usize| i.portals.iter().filter(|p| p.rooms.contains(&(n as u32))).count();
    let room = |(n, r): (usize, &crate::ymap::Room)| {
        let limbo = n == 0;
        let b = if limbo { whole } else { rooms[n - 1] };
        item("_0x0B1811F1", &[
            field(NAME, hex32(if limbo { "limbo" } else { &r.name })),
            corners([LOW, HIGH], b),
            field("_0xEA73A60B", u8::from(!limbo)),
            field("_0xA261E0A9", if limbo { NO_HASH.to_string() } else { hex32(LIGHT) }),
            field("_0xC208509C", NO_HASH),
            field(FLAGS, if limbo { 256 } else { 32 }),
            field("_0x41E225B3", touching(n)),
            field("_0x8264E631", r.floor as i32),
            field("_0x20F3D23E", -1),
            numbers(&in_rooms[n]),
            array("_0x4B496F93", &[]),
        ])
    };
    let portal = |(n, p): (usize, &crate::ymap::Portal)| {
        item("_0x995072CA", &[
            hexed(ID, hex64(&id(&format!("portal/{n}")))),
            field("_0xF470D2FD", p.rooms[0]),
            field("_0x9B649621", p.rooms[1]),
            field(FLAGS, p.flags & PORTAL_FLAGS),
            field("_0x46A92719", 0),
            field("_0xD9394F28", 0),
            field("_0x7C096C2E", 1),
            field("_0x91171666", 1),
            field("_0x96816DDF", 1),
            field("_0x0854FDEE", 1),
            field("_0xEFA8EF56", 0.75),
            field("_0x4131E934", 0),
            array("_0x4F42AEB3", &p.corners.iter().map(|c| field("Item", four(*c, 0.0))).collect::<Vec<_>>()),
            numbers(&in_portals[n]),
        ])
    };
    let mut entities = things.len();
    let sets: Vec<String> = i.sets.iter().enumerate().map(|(s, (set, l))| {
        let (mut places, mut inside) = (Vec::new(), Vec::new());
        for (k, (place, e)) in l.iter().enumerate() {
            let there = if place & IN_PORTAL != 0 { ((place ^ IN_PORTAL) as usize) < i.portals.len() } else { (*place as usize) < i.rooms.len() };
            if let Some((model, lod)) = fit(e) {
                loose += usize::from(!there);
                places.push(field("Item", if there { *place } else { 0 }));
                inside.push(thing(&id(&format!("set/{s}/{k}")), e, &model, lod));
            }
        }
        entities += inside.len();
        item("_0xD6A799F9", &[field(NAME, format!("0x{set:08X}")), array("_0xDDFC2211", &places), array("_0xCCAB9307", &inside)])
    }).collect();

    let own = id("definition");
    let definition = item("_0x10506455", &[
        hexed("_0x8BFB6095", hex64(name)),
        hexed("_0x3594390A", NO_ID),
        hexed("_0x4101BA4D", NO_ID),
        hexed("_0x99D56B7B", NO_ID),
        hexed("_0xD76AC020", NO_ID),
        field("_0xC067A638", 0),
        field("_0xBF74DFA7", if a.lod > 0.0 { a.lod } else { SEEN }),
        field("_0x6C1523E4", 0),
        field(LOW, list(&bounds.0)),
        field(HIGH, list(&bounds.1)),
        field("_0xD61872FF", list(&[0.0; 3])),
        field("_0x82E8C5DE", 0),
        field(FLAGS, 0),
        field("_0x8F215E15", 0),
        field("_0xAD5D5B4C", 5),
        field("_0x66D9CB52", hex32(name)),
        field(NAME, hex32(name)),
        field("_0x19471791", NO_HASH),
        field("_0xD3C717FC", hex32(name)),
        field("_0x069004B2", 0),
        field("_0x9A77C7C5", NO_HASH),
        field("_0x96B4753E", NO_HASH),
        array("_0xF17E7F28", &[]),
        field("_0x9A7B6E6D", hash::name64(&own)),
        hexed(ID, hex64(&own)),
        field("_0x07D164A8", 5),
        field("_0xD607DE68", 0),
        array("_0xCCAB9307", &things),
        array(ROOM_LIST, &i.rooms.iter().enumerate().map(room).collect::<Vec<_>>()),
        array("_0x89F7E992", &i.portals.iter().enumerate().map(portal).collect::<Vec<_>>()),
        array("_0x45BCB930", &sets),
        rest(),
    ]);

    let dropped = [
        ("rooms' flags", i.rooms.iter().filter(|r| r.flags != 0).count()),
        ("portals' other flags, mirrors or sound settings", i.portals.iter().filter(|p| p.flags & !PORTAL_FLAGS != 0 || p.mirror != 0 || p.sound != 0).count()),
        ("portals' opacity", i.portals.iter().filter(|p| p.opacity != 0).count()),
        ("rooms' exterior visibility depth", i.rooms.iter().filter(|r| r.outside_depth != -1).count()),
        ("places with their own light and colour", i.zones),
    ];
    Inside { definition, volumes: volumes(&rooms), exits: touching(0), bounds, entities, no_box, loose, dropped: dropped.into_iter().filter(|d| d.1 > 0).collect() }
}

fn item(ty: &str, l: &[String]) -> String {
    record("Item", ty, &l.concat())
}

/// The end of a definition, which is the same in every one of the game's.
fn rest() -> String {
    let none = |l: &[&str]| l.iter().map(|t| array(t, &[])).collect::<String>();
    let wide = "0".repeat(32);
    [
        none(&["_0xAF9C3BD9", "_0x8471928B", "_0xEC8E962B"]),
        record("_0x2AF2E200", "_0xFB36133A", &(record("_0x8AA47699", "_0x3F4F4469", &field("_0xF3C49301", list(&[0.0; 4]))) + &hexed(FLAGS, &wide))),
        field("_0xA916F55B", false),
        record("_0x62C583E1", "_0x2E08E196", &[
            field("_0xACEC22BE", ""),
            field("_0x9890F84D", ""),
            record("_0xC0DCE705", "_0x75F165DF", &none(&["_0xCCAB9307", ROOM_LIST, "_0x89F7E992"])),
            none(&["_0xE5D6D4D4", "_0x425EF9AD", "_0xD5DBD10A", "_0xAE97C3BE"]),
            record("_0xDB325E24", "_0xB9A1C59E", &none(&["_0xE3820EE1"])),
        ].concat()),
        record("_0x7331FDFA", "_0x25771B45", &none(&["_0xF45AAD24", "_0x0CCE126B"])),
    ].concat()
}

/// An entity inside: its place and its rotation are by the interior's own axes, as in GTA V.
fn thing(id: &str, e: &Entity, model: &str, lod: f32) -> String {
    item("_0xCE501483", &[
        hexed(ID, hex64(id)),
        field("_0x77DD4010", list(&unit(e.rotation.map(f64::from)))),
        hexed("_0xC8A7B90A", hex64(model)),
        array("_0xF17E7F28", &[]),
        field("_0x01166164", list(&e.position)),
        field("_0xA023A02C", hex32(model)),
        field(FLAGS, 1573008),
        field("_0x11867B6F", NO_HASH),
        field("_0xD66FE9A8", 0),
        field("_0xB8930B1E", 0),
        field("_0x9CA32637", e.scale[0]),
        field("_0x10FB7C42", e.scale[1]),
        field("_0xD89231BD", -1),
        field("_0xE74C3C23", -1),
        field("_0xBF74DFA7", lod),
        field("_0xCA974BCD", 0),
        field("_0xA687AC89", 0),
        field("_0x9A284985", NO_HASH),
        field("_0x3C852527", 0),
        field("_0xFFEC781A", 0),
        field("_0x7850BF1A", u32::MAX),
        field("_0x2691F019", 0),
        field("_0x78BDB785", 0),
        field("_0x6C8F1715", 5),
        field("_0x84799847", -1),
        field("_0x0DC5F270", 255),
        field("_0x540CA436", 255),
        field("_0x7D9F2064", 0),
    ])
}

type V = [f64; 3];

fn sub(a: V, b: V) -> V {
    std::array::from_fn(|k| a[k] - b[k])
}

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// One triangle of a room's mesh: its corners, its middle, and its normal as long as its area.
#[derive(Clone, Copy)]
struct Tri {
    corners: [usize; 3],
    middle: V,
    normal: V,
}

/// The six sides of a box as twelve triangles that face in, and its eight corners.
fn walls(b: Box3) -> (Vec<V>, Vec<Tri>) {
    let v: Vec<V> = (0..8).map(|i| std::array::from_fn(|k| if i >> k & 1 == 0 { b.0[k] } else { b.1[k] } as f64)).collect();
    let mut tris = Vec::new();
    for k in 0..3 {
        let (p, q) = (1 << ((k + 1) % 3), 1 << ((k + 2) % 3));
        // p, q and k are x, y and z in turn: going round by p then q faces up along k
        for (o, up) in [(0, true), (1 << k, false)] {
            for [a, b, c] in [[o, o | p, o | p | q], [o, o | p | q, o | q]] {
                let c = if up { [a, b, c] } else { [a, c, b] };
                let (d, e) = (sub(v[c[1]], v[c[0]]), sub(v[c[2]], v[c[0]]));
                let normal = [d[1] * e[2] - d[2] * e[1], d[2] * e[0] - d[0] * e[2], d[0] * e[1] - d[1] * e[0]].map(|n| n / 2.0);
                tris.push(Tri { corners: c, middle: std::array::from_fn(|k| c.iter().map(|&i| v[i][k]).sum::<f64>() / 3.0), normal });
            }
        }
    }
    (v, tris)
}

/// A node of a room's tree. A point is inside when the triangles around it add up to a whole turn; far from a node, its
/// sums stand for all of its triangles.
struct Node {
    middle: V,
    /// the distance from the middle to the farthest corner
    reach: f64,
    normal: V,
    spread: [V; 3],
    /// a leaf's first triangle and how many it has, or how many nodes there are from here down, and 0
    run: [usize; 2],
}

/// Adds the node of `tris`, whose first is number `first`, and those below it; puts the triangles in the leaves' order.
fn grow(v: &[V], tris: &mut [Tri], first: usize, out: &mut Vec<Node>) {
    let area = |t: &Tri| dot(t.normal, t.normal).sqrt();
    let all: f64 = tris.iter().map(area).sum();
    let middle: V = std::array::from_fn(|k| tris.iter().map(|t| t.middle[k] * area(t)).sum::<f64>() / all);
    let far = tris.iter().flat_map(|t| t.corners).map(|c| sub(v[c], middle)).map(|d| dot(d, d)).fold(0.0, f64::max);
    let spread = std::array::from_fn(|r| std::array::from_fn(|c| tris.iter().map(|t| (t.middle[r] - middle[r]) * t.normal[c]).sum()));
    let at = out.len();
    out.push(Node { middle, reach: far.sqrt(), normal: std::array::from_fn(|k| tris.iter().map(|t| t.normal[k]).sum()), spread, run: [first, tris.len()] });
    if tris.len() <= LEAF {
        return;
    }
    let wide = |k: usize| tris.iter().map(|t| t.middle[k]).fold(f64::MIN, f64::max) - tris.iter().map(|t| t.middle[k]).fold(f64::MAX, f64::min);
    let k = (0..3).max_by(|a, b| wide(*a).total_cmp(&wide(*b))).unwrap_or(0);
    tris.sort_by(|a, b| a.middle[k].total_cmp(&b.middle[k]));
    let half = tris.len() / 2;
    let (a, b) = tris.split_at_mut(half);
    grow(v, a, first, out);
    grow(v, b, first + half, out);
    out[at].run = [out.len() - at, 0];
}

/// What a `.zmt` holds for these rooms, which are number 1 and up.
fn volumes(rooms: &[Box3]) -> String {
    let small = |v: V| v.map(|v| v as f32);
    let one = |(n, b): (usize, &Box3)| {
        let (v, mut tris) = walls(*b);
        let mut nodes = Vec::new();
        grow(&v, &mut tris, 0, &mut nodes);
        let each = |f: &dyn Fn(&Node) -> String| nodes.iter().map(f).collect::<Vec<_>>();
        let mesh = [
            array("_0x3494302F", &each(&|n| item("_0x960FA692", &[field("_0x8BBDC98F", four(small(n.middle), (4.0 * n.reach * n.reach) as f32))]))),
            array("_0xC618B2B7", &each(&|n| item("_0x7A8062AC", &[field("_0xE492EE45", n.run[0]), field("_0xDF8F5D27", n.run[1])]))),
            array("_0x4F3FA9F0", &each(&|n| {
                let normal = small(n.normal);
                let spread: Vec<f32> = n.spread.iter().flat_map(|r| { let r = small(*r); [r[0], r[1], r[2], 0.0] }).collect();
                item("_0x789C82FA", &[field("_0x64F4A49F", four(normal, normal[0])), field("_0xBA944FDD", list(&spread))])
            })),
            array("_0xC2515038", &v.iter().map(|v| field("Item", four(small(*v), 0.0))).collect::<Vec<_>>()),
            array("_0xE4C293EF", &tris.iter().map(|t| item("_0xD4D0A753", &[array("_0x8B726E20", &t.corners.map(|c| field("Item", c)))])).collect::<Vec<_>>()),
            record("_0x1180F0B8", "_0xF377E8C8", &corners(["_0xFE30E6F3", "_0x606068C4"], *b)),
        ];
        item("_0x2A27943C", &[field("_0x138E7D5A", n + 1), record("_0x415DD96E", "_0x08C010E1", &mesh.concat())])
    };
    let all = rooms.iter().fold(NOTHING, |b, r| join(b, *r));
    record(ROOT_BOX, "_0xF377E8C8", &corners(["_0xFE30E6F3", "_0x606068C4"], all)) + &array(ROOM_LIST, &rooms.iter().enumerate().map(one).collect::<Vec<_>>())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::ymap::{Portal, Room};

    fn model(n: u32) -> Entity {
        Entity { archetype: n, position: [n as f32, 0.0, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], scale: [1.0, 1.0], flags: 0, parent: None, lod: 30.0, child_lod: 0.0, level: 5, children: 0, extensions: 0, interior: None }
    }

    fn room(name: &str, low: [f32; 3], high: [f32; 3], entities: Vec<u32>) -> Room {
        Room { name: name.into(), low, high, flags: 0, timecycle: 0, floor: 0, outside_depth: -1, entities }
    }

    fn portal(rooms: [u32; 2], flags: u32, entities: Vec<u32>) -> Portal {
        Portal { rooms, flags, mirror: 0, sound: 0, opacity: 0, corners: vec![[0.0, -1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 1.0, 2.0], [0.0, -1.0, 2.0]], entities }
    }

    /// Two rooms side by side with a door outside and one between them, five things and a set of three.
    pub fn flat() -> Interior {
        Interior {
            entities: (0..5).map(model).collect(),
            // 1 is in the door too, and 4 in nothing
            rooms: vec![room("limbo", [0.0; 3], [0.0; 3], vec![]), room("hall", [-1.0, -2.0, 0.0], [1.0, 2.0, 5.0], vec![0, 1, 2]), room("den", [1.0, -2.0, 0.0], [3.0, 2.0, 5.0], vec![3, 99])],
            portals: vec![portal([1, 0], 64, vec![1]), portal([1, 2], 1 | 8, vec![])],
            sets: vec![(0x1234, vec![(2, model(5)), (IN_PORTAL | 1, model(6)), (IN_PORTAL | 2, model(7))])],
            flags: 0,
            zones: 0,
        }
    }

    fn house() -> Archetype {
        Archetype { name: 1, asset: 1, asset_kind: 4, textures: 0, drawables: 0, physics: 0, clips: 0, low: [-1.0, -2.0, 0.0], high: [3.0, 2.0, 5.0], centre: [0.0; 3], radius: 4.0, lod: 60.0, flags: 0, hours: None, extensions: 0, interior: None }
    }

    /// The items of every array `tag`, each as its lines without spaces.
    fn arrays(x: &str, tag: &str) -> Vec<Vec<String>> {
        x.split(&format!("<{tag} n=\"")).skip(1).map(|s| match s.split_once(&format!("</{tag}>")) {
            Some((s, _)) if !s.starts_with("0\"") => s.split("<Item>").skip(1).map(|i| i.split_once('<').unwrap().0.to_string()).collect(),
            _ => vec![],
        }).collect()
    }

    #[test]
    fn each_thing_is_in_one_room_or_one_portal() {
        // 2 is left out, so 3 and 4 move up
        let mut fit = |e: &Entity| (e.archetype != 2).then(|| (format!("m{}", e.archetype), 30.0));
        let made = convert("flat", &house(), &flat(), &|t| t.to_string(), &mut fit);
        let s = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // limbo, the hall, the den, then the two portals
        assert_eq!(arrays(&made.definition, ATTACHED), [s(&["3"]), s(&["0"]), s(&["2"]), s(&["1"]), s(&[])]);
        // the second portal is there, a third is not
        assert_eq!(arrays(&made.definition, "_0xDDFC2211"), [s(&["2", "2147483649", "0"])]);
        assert_eq!((made.exits, made.entities, made.no_box, made.loose, made.bounds), (1, 7, 0, 2, ([-1.0, -2.0, 0.0], [3.0, 2.0, 5.0])));
        for n in [0, 1, 3, 4] {
            assert_eq!(made.definition.matches(&hex32(&format!("m{n}"))).count(), 1);
        }
        let touching: Vec<&str> = made.definition.split("<_0x41E225B3>").skip(1).map(|s| &s[..1]).collect();
        assert_eq!(touching, ["1", "2", "1"]);
        assert_eq!(made.volumes.matches("<_0x138E7D5A>").count(), 2);
        assert!(made.volumes.contains("<_0x138E7D5A>1<") && made.volumes.contains("<_0x138E7D5A>2<"));
    }

    /// What every field `tag` holds, in order.
    fn all<'a>(x: &'a str, tag: &str) -> Vec<&'a str> {
        x.split(&format!("<{tag}")).skip(1).filter_map(|s| s.split_once('>')).filter(|s| matches!(s.0, "" | " hex=\"1\"")).map(|s| s.1.split_once('<').unwrap().0).collect()
    }

    #[test]
    fn rooms_portals_and_things_keep_their_places() {
        let mut i = flat();
        i.rooms[2].floor = u32::MAX;
        i.portals[1].corners[2] = [1.5, -0.25, 2.0];
        i.entities[3].position = [2.0, -1.0, 0.5];
        // twice as long as a rotation is, and one that is none
        i.entities[3].rotation = [0.0, 0.0, -1.2, 1.6];
        i.entities[4].rotation = [0.0; 4];
        let d = convert("flat", &house(), &i, &|t| t.to_string(), &mut |e| Some((format!("m{}", e.archetype), 30.0))).definition;
        let (rooms, rest) = d.split_once(&format!("<{ROOM_LIST} n=")).unwrap().1.split_once(&format!("</{ROOM_LIST}>")).unwrap();
        assert_eq!(all(rooms, NAME), ["limbo", "hall", "den"].map(hex32));
        assert_eq!(all(rooms, LOW), ["-1, -2, 0, -1", "-1, -2, 0, -1", "1, -2, 0, 1"]);
        assert_eq!(all(rooms, HIGH), ["3, 2, 5, 3", "1, 2, 5, 1", "3, 2, 5, 3"]);
        assert_eq!(all(rooms, "_0x8264E631"), ["0", "0", "-1"]);

        assert_eq!((all(rest, "_0xF470D2FD"), all(rest, "_0x9B649621")), (vec!["1", "1"], vec!["0", "2"]));
        let corners = arrays(rest, "_0x4F42AEB3");
        assert_eq!(corners.len(), 2);
        let texts = |n: usize| rest.split("<_0x4F42AEB3 n=\"4\">").nth(n + 1).unwrap().split_once("</_0x4F42AEB3>").unwrap().0.split("<Item>").skip(1).map(|s| s.split_once('<').unwrap().0).collect::<Vec<_>>();
        assert_eq!(texts(0), ["0, -1, 0, 0", "0, 1, 0, 0", "0, 1, 2, 0", "0, -1, 2, 0"]);
        assert_eq!(texts(1)[2], "1.5, -0.25, 2, 0");

        // the five things, then the set's three
        assert_eq!(all(&d, "_0x01166164"), ["0, 0, 0", "1, 0, 0", "2, 0, 0", "2, -1, 0.5", "4, 0, 0", "5, 0, 0", "6, 0, 0", "7, 0, 0"]);
        let turns = all(&d, "_0x77DD4010");
        assert_eq!((turns[0], turns[3], turns[4]), ("0, 0, 0, 1", "0, 0, -0.6, 0.8", "0, 0, 0, 1"));
    }

    #[test]
    fn what_is_dropped_is_counted() {
        let made = |i: &Interior| convert("flat", &house(), i, &|t| t.to_string(), &mut |_| None).dropped;
        let mut i = flat();
        // 1 of a portal is not carried over; 64 and 8 are
        assert_eq!(made(&i), [("portals' other flags, mirrors or sound settings", 1)]);
        i.portals[1].flags = 8;
        assert_eq!(made(&i), []);
        (i.rooms[1].flags, i.rooms[2].flags, i.zones) = (96, 1, 4);
        (i.portals[0].mirror, i.portals[1].sound) = (1, 1);
        assert_eq!(made(&i).iter().map(|d| d.1).collect::<Vec<_>>(), [2, 2, 4]);
        let mut i = flat();
        i.portals[1].flags = 8;
        (i.portals[0].opacity, i.rooms[0].outside_depth, i.rooms[1].outside_depth, i.rooms[2].outside_depth) = (100, -1, 0, 2);
        assert_eq!(made(&i), [("portals' opacity", 1), ("rooms' exterior visibility depth", 2)]);
    }

    #[test]
    fn a_room_without_a_box_gets_the_interiors() {
        let mut i = flat();
        i.rooms[2].high = i.rooms[2].low;
        assert_eq!(why_not(&house(), &i), None);
        let made = convert("flat", &house(), &i, &|t| t.to_string(), &mut |_| None);
        assert_eq!((made.no_box, made.entities, made.bounds), (1, 0, ([-1.0, -2.0, 0.0], [3.0, 2.0, 5.0])));
        let flat_house = Archetype { high: [-1.0; 3], ..house() };
        assert_eq!(why_not(&flat_house, &i), Some("interiors with a room that has no box"));
    }

    #[test]
    fn what_cannot_be_written_says_why() {
        let why = |f: &dyn Fn(&mut Interior)| { let mut i = flat(); f(&mut i); why_not(&house(), &i).unwrap_or("") };
        assert_eq!(why(&|_| ()), "");
        assert!(why(&|i| i.rooms.truncate(1)).ends_with("without a room"));
        assert!(why(&|i| i.rooms.extend((0..30).map(|_| room("x", [0.0; 3], [1.0; 3], vec![])))).ends_with("more than 31 rooms"));
        assert!(why(&|i| { i.portals[0].corners.pop(); }).ends_with("four corners"));
        assert!(why(&|i| i.portals[0].rooms[1] = 3).ends_with("not there"));
        assert!(why(&|i| i.portals[0].corners[0][0] = f32::NAN).contains("not a number"));
    }

    /// The part of a whole turn that triangle `t` takes up seen from `q`, less than 0 when it faces `q`.
    fn turn(v: &[V], t: &Tri, q: V) -> f64 {
        let [a, b, c] = t.corners.map(|i| sub(v[i], q));
        let cross = [b[1] * c[2] - b[2] * c[1], b[2] * c[0] - b[0] * c[2], b[0] * c[1] - b[1] * c[0]];
        let [x, y, z] = [a, b, c].map(|v| dot(v, v).sqrt());
        2.0 * dot(a, cross).atan2(x * y * z + dot(a, b) * z + dot(b, c) * x + dot(c, a) * y) / (4.0 * std::f64::consts::PI)
    }

    #[test]
    fn a_rooms_tree_tells_inside_from_outside() {
        let (v, mut tris) = walls(([-1.0, -2.0, 0.0], [3.0, 2.0, 5.0]));
        let mut nodes = Vec::new();
        grow(&v, &mut tris, 0, &mut nodes);
        let sum = |q: V| tris.iter().map(|t| turn(&v, t, q)).sum::<f64>();
        // the walls face in
        assert!((sum([1.0, 0.5, 1.0]) + 1.0).abs() < 1e-9 && (sum([-0.9, -1.9, 4.9]) + 1.0).abs() < 1e-9);
        assert!(sum([4.0, 0.0, 1.0]).abs() < 1e-9 && sum([1.0, 0.0, -0.1]).abs() < 1e-9);

        assert_eq!(nodes[0].run[0], nodes.len());
        let mut covered = [0; 12];
        for (i, n) in nodes.iter().enumerate() {
            let below = if n.run[1] > 0 { i..i + 1 } else { i..i + n.run[0] };
            let l: Vec<usize> = nodes[below].iter().filter(|n| n.run[1] > 0).flat_map(|n| n.run[0]..n.run[0] + n.run[1]).collect();
            if n.run[1] > 0 {
                assert!(n.run[1] <= LEAF);
                l.iter().for_each(|&t| covered[t] += 1);
            }
            // far from the node its sums stand for its triangles
            let q = [n.middle[0] + 60.0, n.middle[1] - 40.0, n.middle[2] + 30.0];
            let d = sub(n.middle, q);
            let r = dot(d, d).sqrt();
            let trace: f64 = (0..3).map(|k| n.spread[k][k]).sum();
            let twice: f64 = (0..3).flat_map(|a| (0..3).map(move |b| (a, b))).map(|(a, b)| n.spread[a][b] * d[a] * d[b]).sum();
            let near = (dot(n.normal, d) / r.powi(3) + trace / r.powi(3) - 3.0 * twice / r.powi(5)) / (4.0 * std::f64::consts::PI);
            let real: f64 = l.iter().map(|&t| turn(&v, &tris[t], q)).sum();
            assert!((near - real).abs() < 2e-5, "node {i}: {near}, not {real}");
            assert!(l.iter().flat_map(|&t| tris[t].corners).all(|c| { let d = sub(v[c], n.middle); dot(d, d).sqrt() <= n.reach + 1e-9 }));
        }
        assert_eq!(covered, [1; 12]);
    }
}
