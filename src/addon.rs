//! A GTA V add-on car or motorbike as a mod that adds a car to GTA VI (`vicerpf gta5 addon`): the values of its vehicles.meta and
//! handling.meta and a converted body, on a copy of one of the game's cars, which lends everything else. A mod that
//! replaces a car of GTA V has only the body.

use crate::newcar::{self, Donor, Own};
use crate::modpack::resource_file;
use crate::carbody::Wheels;
use crate::{carbody, gta5, mods, Ctx};
use anyhow::{bail, ensure, Context, Result};
use roxmltree::{Document, Node};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use vicerpf_core::hash::joaat;
use vicerpf_core::write;

/// Numbers of a vehicles.meta that a GTA VI car record has too, with the same meaning.
const NUMBERS: &[(&str, &str)] = &[
    ("dirtLevelMin", "_0x7FA22D66"),
    ("dirtLevelMax", "_0x0BA84E74"),
    ("envEffScaleMin", "_0x1881E6B9"),
    ("envEffScaleMax", "_0xB5BA05F3"),
    ("envEffScaleMin2", "_0xA52C7E0B"),
    ("envEffScaleMax2", "_0xD3AA6454"),
    ("damageMapScale", "_0x4AD90E70"),
    ("damageOffsetScale", "_0xF99BB277"),
    ("steerWheelMult", "_0xDF187C80"),
    ("minSeatHeight", "_0x16CF59FE"),
    ("identicalModelSpawnDistance", "_0xE7E08469"),
    ("maxNumOfSameColor", "_0xEAC06498"),
    ("defaultBodyHealth", "_0xAEA543E8"),
    ("pretendOccupantsScale", "_0x6508A8A9"),
    ("visibleSpawnDistScale", "_0xA062A87D"),
    ("weaponForceMult", "_0xE335A353"),
    ("frequency", "_0x31FF1BC8"),
    ("buoyancySphereSizeScale", "_0xE1B419E9"),
];
/// The ones of `NUMBERS` that are whole numbers in GTA VI.
const WHOLE: [&str; 2] = ["identicalModelSpawnDistance", "maxNumOfSameColor"];
const SWITCHES: &[(&str, &str)] = &[
    ("AllowJoyriding", "_0x5B49FF24"),
    ("AllowSundayDriving", "_0xC73779D1"),
    ("AllowBodyColorMapping", "_0x8C134B98"),
    ("bumpersNeedToCollideWithMap", "_0x5950E9F1"),
    ("needsRopeTexture", "_0x8F8C80A7"),
];
const BUOYANCY: &str = "_0x1319DA04";
/// Fields that name one of a list: GTA V's field, its names' start, GTA VI's field and the number of each name.
type Kind = (&'static str, &'static str, &'static str, &'static [&'static str]);
const KINDS: &[Kind] = &[
    ("vehicleClass", "VC_", "_0x886C418D", &[
        "COMPACT", "SEDAN", "SUV", "COUPE", "MUSCLE", "SPORT_CLASSIC", "SPORT", "SUPER", "MOTORCYCLE", "OFF_ROAD", "INDUSTRIAL", "UTILITY", "VAN", "CYCLE", "BOAT", "HELICOPTER", "PLANE", "SERVICE", "EMERGENCY",
        "MILITARY", "COMMERCIAL", "RAIL",
    ]),
    ("plateType", "VPT_", "_0x35108DD1", &["FRONT_AND_BACK_PLATES", "FRONT_PLATES", "BACK_PLATES", "NONE"]),
    ("wheelType", "VWT_", "_0xA2E90C68", &["SPORT", "MUSCLE", "LOWRIDER", "SUV", "OFFROAD", "TUNER", "BIKE", "HIEND"]),
    ("swankness", "SWANKNESS_", "_0x8D95C69D", &["0", "1", "2", "3", "4", "5"]),
];
const MAKE: &str = "_0x3DB8DF3E";
/// The makes that GTA VI has a name to show for, by GTA V's word for each.
const MAKES: &[&str] = &[
    "ALBANY", "ANNIS", "BENEFAC", "BENEFACTOR", "BF", "BOLLOKAN", "BRAVADO", "BRUTE", "BUCKINGHAM", "CANIS", "CHARIOT", "CHEVAL",
    "CLASSIQUE", "COIL", "DECLASSE", "DEWBAUCH", "DINKA", "DUNDREAR", "ENUS", "FATHOM", "GALLIVAN", "GROTTI", "HIJAK", "HVY",
    "IMPONTE", "INVERTO", "JACKSHEEPE", "JOBUILT", "KARIN", "LAMPADA", "LCC", "MAIBATSU", "MAMMOTH", "MTL", "NAGASAKI", "OBEY",
    "OCELOT", "OVERFLOD", "PEGASSI", "PFISTER", "PRINCIPE", "PROGEN", "SCHYSTER", "SHITZU", "STANLEY", "TRUFFADE", "UBERMACH",
    "VAPID", "VULCAR", "VYSSER", "WEENY", "WESTERN", "WILLARD", "ZIRCONIU",
];
/// A folding roof's animation, the name "NULL" on a car without one.
const ROOF_ANIMATION: [&str; 2] = ["_0x73611F13", "_0x71050BD3"];
/// Fields the new car gets its own names in, or that are read on their own.
const NAMES: &[&str] = &["modelName", "txdName", "handlingId", "gameName", "type", "flags", "vehicleMakeName"];

/// The bits of a car's flags that have a known name, by what follows `FLAG_`.
const FLAGS: &[(u8, &str)] = &[
    (0, "SMALL_WORKER"), (1, "BIG"), (2, "ONLY_DURING_OFFICE_HOURS"), (3, "AVOID_TURNS"), (4, "HAS_LIVERY"),
    (5, "LIVERY_MATCH_EXTRA"), (6, "SPORTS"), (7, "DELIVERY"), (8, "TALL_SHIP"), (9, "SPAWN_ON_TRAILER"),
    (10, "SPAWN_BOAT_ON_TRAILER"), (11, "EXTRAS_GANG"), (12, "EXTRAS_CONVERTIBLE"), (13, "EXTRAS_TAXI"),
    (14, "EXTRAS_RARE"), (15, "EXTRAS_REQUIRE"), (16, "EXTRAS_STRONG"), (17, "EXTRAS_ONLY_BREAK_WHEN_DESTROYED"),
    (18, "EXTRAS_SCRIPT"), (19, "EXTRAS_ALL"), (20, "EXTRAS_MATCH_LIVERY"), (21, "DONT_ROTATE_TAIL_ROTOR"),
    (22, "PARKING_SENSORS"), (23, "PEDS_CAN_STAND_ON_TOP"), (25, "GEN_NAVMESH"), (26, "LAW_ENFORCEMENT"),
    (27, "EMERGENCY_SERVICE"), (28, "DRIVER_NO_DRIVE_BY"), (29, "NO_RESPRAY"), (30, "IGNORE_ON_SIDE_CHECK"),
    (31, "RICH_CAR"), (32, "AVERAGE_CAR"), (33, "POOR_CAR"), (34, "ALLOWS_RAPPEL"), (35, "DONT_CLOSE_DOOR_UPON_EXIT"),
    (36, "DISABLE_THROUGH_WINDSCREEN"), (37, "IS_ELECTRIC"), (38, "NO_BROKEN_DOWN_SCENARIO"), (39, "IS_JETSKI"),
    (41, "DONT_SPAWN_IN_CARGEN"), (42, "IS_OFFROAD_VEHICLE"), (43, "INCREASE_PED_COMMENTS"),
    (46, "HEADLIGHTS_USE_ACTUAL_BONE_POS"), (47, "FAKE_EXTRALIGHTS"), (48, "CANNOT_BE_MODDED"),
    (49, "DONT_SPAWN_AS_AMBIENT"), (50, "IS_BULKY"), (51, "BLOCK_FROM_ATTRACTOR_SCENARIO"), (52, "IS_BUS"),
    (53, "USE_STEERING_PARAM_FOR_LEAN"), (54, "CANNOT_BE_DRIVEN_BY_PLAYER"), (56, "ATTACH_TRAILER_ON_HIGHWAY"),
    (57, "ATTACH_TRAILER_IN_CITY"), (58, "HAS_NO_ROOF"), (60, "ALLOW_TARGETING_OF_OCCUPANTS"),
    (61, "RECESSED_HEADLIGHT_CORONAS"), (62, "RECESSED_TAILLIGHT_CORONAS"), (63, "HEADLIGHTS_ON_LANDINGGEAR"),
    (65, "GIVE_SCUBA_GEAR_ON_EXIT"), (66, "IS_TANK"), (70, "CAN_BE_DRIVEN_ON"), (71, "HAS_BULLETPROOF_GLASS"),
    (72, "CANNOT_TAKE_COVER_WHEN_STOOD_ON"), (73, "INTERIOR_BLOCKED_BY_BOOT"), (74, "DONT_TIMESLICE_WHEELS"),
    (75, "FLEE_FROM_COMBAT"), (76, "DRIVER_SHOULD_BE_FEMALE"), (77, "DRIVER_SHOULD_BE_MALE"),
    (78, "BIKE_CLAMP_PICKUP_LEAN_RATE"), (79, "PLANE_WEAR_ALTERNATIVE_HELMET"),
    (80, "USE_STRICTER_EXIT_COLLISION_TESTS"), (81, "TWO_DOORS_ONE_SEAT"), (82, "USE_LIGHTING_INTERIOR_OVERRIDE"),
    (83, "USE_RESTRICTED_DRIVEBY_HEIGHT"), (84, "CAN_HONK_WHEN_FLEEING"), (85, "PEDS_INSIDE_CAN_BE_SET_ON_FIRE_MP"),
    (87, "REPORT_CRIME_IF_STANDING_ON"), (88, "HELI_USES_FIXUPS_ON_OPEN_DOOR"), (89, "FORCE_ENABLE_CHASSIS_COLLISION"),
    (90, "CANNOT_BE_PICKUP_BY_CARGOBOB"), (91, "CAN_HAVE_NEONS"), (92, "HAS_INTERIOR_EXTRAS"),
    (93, "ALLOW_OBJECT_LOW_LOD_COLLISION"), (94, "DISABLE_AUTO_VAULT_ON_VEHICLE"),
    (95, "USE_FULL_ANIMS_FOR_MP_WARP_ENTRY_POINTS"), (96, "HAS_DIRECTIONAL_SHUFFLES"),
    (97, "DISABLE_WEAPON_WHEEL_IN_FIRST_PERSON"), (98, "USE_PILOT_HELMET"), (99, "USE_WEAPON_WHEEL_WITHOUT_HELMET"),
    (100, "USE_SMALLER_OPEN_DOOR_RATIO_TOLERANCE"), (101, "DONT_STOP_WHEN_GOING_TO_CLIMB_UP_POINT"),
    (102, "DISABLE_BUSTING"), (104, "HAS_GULL_WING_DOORS"), (105, "CARGOBOB_HOOK_UP_CHASSIS"),
    (108, "HAS_REAR_SEAT_ACTIVITIES"), (109, "IS_TRACKED_FOR_TRAILS"), (172, "BOOT_IN_FRONT"),
];

/// The donor's bits a new car keeps: they go with the parts, the liveries, the engine's place or the game, not with the body's
/// values.
fn stays(bit: u8) -> bool {
    matches!(bit, 4 | 5 | 11..=20 | 92 | 109 | 172) || !FLAGS.iter().any(|f| f.0 == bit)
}

/// The car flags of a vehicles.meta on the donor's, as GTA VI stores them (hex), and the ones without a GTA VI bit.
fn flags(donor: &str, names: &str) -> Result<(String, Vec<String>)> {
    let hex = donor.as_bytes();
    let byte = |c: &[u8]| std::str::from_utf8(c).ok().and_then(|c| u8::from_str_radix(c, 16).ok());
    let mut b: Vec<u8> = hex.chunks(2).map(byte).collect::<Option<_>>().filter(|b: &Vec<u8>| b.len() == 28).context("the donor's flags are not 28 bytes")?;
    for (bit, _) in FLAGS.iter().filter(|f| !stays(f.0)) {
        b[*bit as usize / 8] &= !(1 << (bit % 8));
    }
    let mut left = Vec::new();
    for name in names.split(|c: char| c.is_whitespace() || c == ',').filter(|n| !n.is_empty()) {
        match FLAGS.iter().find(|f| name.strip_prefix("FLAG_") == Some(f.1)) {
            Some((bit, _)) if !stays(*bit) => b[*bit as usize / 8] |= 1 << (bit % 8),
            _ => left.push(name.to_string()),
        }
    }
    Ok((b.iter().map(|b| format!("{b:02x}")).collect(), left))
}

/// One car of a vehicles.meta.
pub(crate) struct Vehicle<'a, 'i>(Node<'a, 'i>);

impl<'a, 'i> Vehicle<'a, 'i> {
    fn field(&self, name: &str) -> Option<Node<'a, 'i>> {
        self.0.children().find(|c| c.has_tag_name(name))
    }

    /// The field's text or its value, empty when it isn't there.
    pub(crate) fn text(&self, name: &str) -> &'a str {
        self.field(name).and_then(|f| f.attribute("value").or(f.text())).unwrap_or("").trim()
    }
}

/// The cars of a vehicles.meta, None when `doc` is something else.
pub(crate) fn vehicles<'a, 'i>(doc: &'a Document<'i>) -> Option<Vec<Vehicle<'a, 'i>>> {
    let list = doc.root_element().children().find(|c| c.has_tag_name("InitDatas")).filter(|_| doc.root_element().has_tag_name("CVehicleModelInfo__InitDataList"))?;
    Some(list.children().filter(|c| c.has_tag_name("Item")).map(Vehicle).collect())
}

fn number(field: &str, t: &str) -> Result<f32> {
    t.trim().parse::<f32>().ok().filter(|v| v.is_finite()).with_context(|| format!("{field}: {t:?} is not a number"))
}

/// What a vehicles.meta gives a new car.
#[derive(Debug, Default)]
struct Values {
    /// GTA VI's fields and their new text
    record: Vec<(String, String)>,
    /// GTA V's names of the fields that were carried over, with their value
    done: Vec<(String, String)>,
    left: Vec<(String, String)>,
    /// a motorbike, not a car
    bike: bool,
}

/// The `type` of a motorbike in GTA VI's records. A car's is 0.
const BIKE: &str = "7";

/// The places and parts of the game's other motorbikes don't fit a new body yet.
fn takes(donor: &str, bike: bool) -> Result<()> {
    ensure!(!bike || donor.eq_ignore_ascii_case("double"), "a motorbike can't go on {donor} yet, only on the double: give --to double");
    Ok(())
}

/// The flags of `donor`, whose car file is `info`, and the hash of its make. A car, or a motorbike when `bike` says so, can be built on it.
fn lends(info: &[u8], donor: &str, bike: bool) -> Result<(String, Option<u32>)> {
    let (ty, flag) = (format!("_0x{:08X}", joaat("type")), format!("_0x{:08X}", joaat("flags")));
    let mut own = newcar::record(info, donor, &[&ty, &flag, MAKE, ROOF_ANIMATION[0], ROOF_ANIMATION[1]])?;
    ensure!(!bike || own[0] == BIKE, "it is a motorbike and {donor} is not: give --to double");
    ensure!(bike || own[0] != BIKE, "{donor} is a motorbike and this is a car: give --to a car");
    ensure!(bike || own[0] == "0", "{donor} is not a car but another kind of vehicle: give --to a car");
    ensure!(own[3..].iter().all(|r| *r == format!("0x{:08X}", joaat("NULL"))), "{donor} has a folding roof: give --to a car without one");
    let make = u32::from_str_radix(own[2].trim_start_matches("0x"), 16).ok();
    Ok((own.swap_remove(1), make))
}

/// `car`'s values for a copy of `donor`, whose car file is `info`.
fn values(car: &Vehicle, info: &[u8], donor: &str) -> Result<Values> {
    let kind = car.text("type");
    let bike = kind == "VEHICLE_TYPE_BIKE";
    ensure!(!kind.is_empty(), "its vehicles.meta does not say what kind it is: its <type> is empty or missing");
    ensure!(bike || kind == "VEHICLE_TYPE_CAR", "it is a {kind}: only cars (VEHICLE_TYPE_CAR) and motorbikes (VEHICLE_TYPE_BIKE) can be converted yet");
    let (donors_flags, donors_make) = lends(info, donor, bike)?;
    let mut v = Values { bike, ..Values::default() };
    let set = |v: &mut Values, field: &str, to: &str, value: String| {
        v.done.push((field.into(), value.clone()));
        v.record.push((to.into(), value));
    };
    for (field, to) in NUMBERS {
        if car.field(field).is_some() {
            let n = number(field, car.text(field))?;
            ensure!(!WHOLE.contains(field) || n >= 0.0 && n.fract() == 0.0, "{field}: {n} is not a whole number");
            set(&mut v, field, to, n.to_string());
        }
    }
    for (field, to) in SWITCHES {
        match car.text(field) {
            "" => {}
            t @ ("true" | "false") => set(&mut v, field, to, t.into()),
            t => bail!("{field}: {t:?} is neither true nor false"),
        }
    }
    if let Some(f) = car.field("buoyancySphereOffset") {
        let of = |a: &str| number("buoyancySphereOffset", f.attribute(a).unwrap_or("0"));
        // GTA VI's fourth number is the first again, as in a car's handling
        set(&mut v, "buoyancySphereOffset", BUOYANCY, format!("{x}, {}, {}, {x}", of("y")?, of("z")?, x = of("x")?));
    }
    for (field, start, to, names) in KINDS {
        let t = car.text(field);
        match t.strip_prefix(start).and_then(|t| names.iter().position(|n| *n == t)) {
            Some(n) => set(&mut v, field, to, n.to_string()),
            None if t.is_empty() => {}
            None => v.left.push((field.to_string(), format!("GTA VI has no known {t}, so it stays {donor}'s"))),
        }
    }
    let make = car.text("vehicleMakeName");
    if MAKES.iter().any(|m| m.eq_ignore_ascii_case(make)) {
        v.done.push(("vehicleMakeName".into(), make.into()));
        v.record.push((MAKE.into(), format!("0x{:08X}", joaat(make))));
    } else if donors_make != Some(joaat(make)) {
        v.record.push((MAKE.into(), "0x00000000".into()));
        if !make.is_empty() {
            v.left.push(("vehicleMakeName".into(), format!("GTA VI has no make {make}, so the car has none")));
        }
    }
    let (hex, unknown) = flags(&donors_flags, car.text("flags"))?;
    v.record.push((format!("_0x{:08X}", joaat("flags")), hex));
    v.left.extend(unknown.into_iter().map(|f| (f, format!("not carried over, that flag stays as {donor} has it"))));
    let known = |n: &str| NAMES.contains(&n) || n == "buoyancySphereOffset" || NUMBERS.iter().chain(SWITCHES).any(|f| f.0 == n) || KINDS.iter().any(|k| k.0 == n);
    for f in car.0.children().filter(Node::is_element) {
        let n = f.tag_name().name();
        let empty = f.attributes().len() == 0 && f.text().unwrap_or("").trim().is_empty() && !f.children().any(|c| c.is_element());
        if !known(n) && !empty {
            v.left.push((n.into(), format!("stays {donor}'s")));
        }
    }
    Ok(v)
}

/// What a car that is only a body has of its own on a copy of `donor`: no make, because the donor's isn't its.
fn body_values(s: &Source, info: &[u8], donor: &str) -> Result<Values> {
    let (_, make) = lends(info, donor, s.bike)?;
    let mut v = Values { bike: s.bike, ..Values::default() };
    if make != Some(0) {
        v.record.push((MAKE.into(), "0x00000000".into()));
        v.left.push(("make".into(), format!("the mod does not say it, and it is not {donor}'s, so the car has none")));
    }
    v.left.extend(s.unused.iter().map(|p| (p.display().to_string(), format!("not used, because the mod has no vehicles.meta: it drives like {donor}"))));
    Ok(v)
}

/// The largest `.meta` that is read. A car's own are far smaller.
const LARGEST: u64 = 4 << 20;

/// Every file under `dir` with the ending `ext`, in the order of their paths, links left alone.
fn files(dir: &Path, ext: &str) -> Result<Vec<PathBuf>> {
    let (mut todo, mut out) = (vec![dir.to_path_buf()], Vec::new());
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).with_context(|| d.display().to_string())? {
            let e = e?;
            let (p, t) = (e.path(), e.file_type()?);
            if t.is_dir() {
                todo.push(p);
            } else if t.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)) {
                out.push(p);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Every `.meta` file under `dir`, and the ones that are too large to read, each with why.
fn metas(dir: &Path) -> Result<(Vec<(PathBuf, String)>, Vec<String>)> {
    let (mut out, mut unread) = (Vec::new(), Vec::new());
    for p in files(dir, "meta")? {
        if std::fs::metadata(&p).with_context(|| p.display().to_string())?.len() > LARGEST {
            unread.push(format!("{}: over {} MB", p.display(), LARGEST >> 20));
            continue;
        }
        let d = std::fs::read(&p).with_context(|| p.display().to_string())?;
        out.push((p, String::from_utf8_lossy(&d).trim_start_matches('\u{feff}').to_string()));
    }
    Ok((out, unread))
}

/// The car's model anywhere under `dir`: its `.yft`, and its `_hi.yft` when there is one.
fn yfts(dir: &Path, model: &str) -> Result<(PathBuf, Option<PathBuf>)> {
    let found = files(dir, "yft")?;
    let one = |stem: &str| -> Result<Option<PathBuf>> {
        let mut all = found.iter().filter(|p| p.file_stem().is_some_and(|s| s.eq_ignore_ascii_case(stem)));
        let first = all.next();
        if let (Some(a), Some(b)) = (first, all.next()) {
            bail!("{} and {} have the same name: move one of them out of the folder", a.display(), b.display());
        }
        Ok(first.cloned())
    };
    let Some(yft) = one(model)? else {
        bail!("{}: no {model}.yft in it, the car's model. If the car is a dlc.rpf, take its files out with OpenIV first and give that folder. Or give converted models with --body", dir.display());
    };
    Ok((yft, one(&format!("{model}_hi"))?))
}

/// `made`, the donor's files with a new body, in the order and with the header of `models`, the donor's own.
fn bodies(made: Vec<(&'static str, Vec<u8>)>, models: &[(String, Vec<u8>)]) -> Result<Vec<(String, Vec<u8>)>> {
    models
        .iter()
        .map(|(rest, was)| {
            let level = rest.split('.').next().unwrap_or("");
            let (_, d) = made.iter().find(|m| m.0 == level).with_context(|| format!("no body for {rest}"))?;
            let (Some(virt), d) = resource_file(d.clone()) else { bail!("the body for {rest} does not read back") };
            Ok((rest.clone(), write::loose_resource(&was[8..16], &d, Some(virt))?))
        })
        .collect()
}

/// What a folder with a GTA V car says about one car.
struct Source {
    /// its model name
    model: String,
    /// the vehicles.meta it is in, and its text. None for a mod that replaces a car: that one is only a body
    vehicles: Option<(PathBuf, String)>,
    /// a motorbike, by the wheels of a car that is only a body
    bike: bool,
    /// the files with a handling that such a car doesn't get
    unused: Vec<PathBuf>,
    handling: Option<(PathBuf, String)>,
    handling_id: String,
    /// the .meta files that could not be read, each with why
    unread: Vec<String>,
}

/// The one of `names` that `car` asks for, or the only one.
fn pick<'a>(names: &'a [String], car: Option<&str>, dir: &Path) -> Result<&'a String> {
    let model = match car {
        Some(c) => names.iter().find(|n| n.eq_ignore_ascii_case(c)).with_context(|| format!("no car {c} in {}; it has {}", dir.display(), names.join(", ")))?,
        None if names.len() == 1 => &names[0],
        None => bail!("{} has {} cars: name one with --car ({})", dir.display(), names.len(), names.join(", ")),
    };
    // the converted models are looked for by this name
    ensure!(!model.contains('/') && crate::safe(model) == *model, "{model:?} in {} can't be a model's name", dir.display());
    Ok(model)
}

/// The car of a mod that replaces one of GTA V's: a `.yft` with wheels and nothing that describes it. None when there is
/// no such file, or an archive that can have the car's own files in it. A file that does not read goes to `unread`.
fn only_body(dir: &Path, car: Option<&str>, unused: Vec<PathBuf>, unread: &mut Vec<String>) -> Result<Option<Source>> {
    // a whole car can be in a dlc.rpf. Any other archive beside a body mostly has its tuning parts
    let archives = files(dir, "rpf")?;
    if archives.iter().any(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("dlc.rpf"))) {
        return Ok(None);
    }
    let (mut bikes, mut other) = (BTreeMap::new(), BTreeSet::new());
    for p in files(dir, "yft")? {
        let Some(stem) = p.file_stem().and_then(|s| s.to_str()).map(str::to_ascii_lowercase) else { continue };
        if stem.ends_with("_hi") || bikes.contains_key(&stem) {
            continue;
        }
        match carbody::wheels_of(&p) {
            Ok(Some(Wheels::Other)) => {
                other.insert(stem);
            }
            Ok(Some(w)) => {
                bikes.insert(stem, w == Wheels::Bike);
            }
            Ok(None) => {}
            Err(e) => unread.push(format!("{e:#}")),
        }
    }
    if bikes.is_empty() {
        if !archives.is_empty() {
            return Ok(None);
        }
        let other: Vec<_> = other.into_iter().collect();
        ensure!(other.is_empty(), "{}: {} is no car with four wheels and no motorbike, and only these can be converted yet", dir.display(), other.join(", "));
        return Ok(None);
    }
    let names: Vec<String> = bikes.keys().cloned().collect();
    let model = pick(&names, car, dir)?;
    unread.extend(archives.iter().map(|p| format!("{}: an archive, and this command opens none", p.display())));
    Ok(Some(Source { model: model.clone(), vehicles: None, bike: bikes[model], unused, handling: None, handling_id: String::new(), unread: std::mem::take(unread) }))
}

fn source(dir: &Path, car: Option<&str>) -> Result<Source> {
    let (files, mut unread) = metas(dir)?;
    // each car as (file, model name, handling name, its own text)
    let (mut cars, mut handlings) = (Vec::new(), Vec::new());
    for (k, (p, text)) in files.iter().enumerate() {
        let doc = match Document::parse(text) {
            Ok(d) => d,
            Err(e) => {
                unread.push(format!("{}: {e}", p.display()));
                continue;
            }
        };
        for v in vehicles(&doc).into_iter().flatten() {
            cars.push((k, v.text("modelName").to_string(), v.text("handlingId").to_string(), &text[v.0.range()]));
        }
        for i in doc.descendants().filter(|n| n.has_tag_name("Item") && n.attribute("type") == Some("CHandlingData")) {
            handlings.push((k, Vehicle(i).text("handlingName").to_string(), &text[i.range()]));
        }
    }
    // one that can't be read can be the vehicles.meta
    if cars.is_empty() && unread.is_empty() {
        let mut unused: Vec<PathBuf> = handlings.iter().map(|h| files[h.0].0.clone()).collect();
        unused.dedup();
        if let Some(s) = only_body(dir, car, unused, &mut unread)? {
            return Ok(s);
        }
    }
    let why = if unread.is_empty() { String::new() } else { format!(" (not readable: {})", unread.join("; ")) };
    ensure!(!cars.is_empty(), "{}: no vehicles.meta in it{why}. If the car is a dlc.rpf, take its files out with OpenIV first and give that folder", dir.display());
    let mut names: Vec<_> = cars.iter().map(|c| c.1.to_ascii_lowercase()).collect();
    names.sort();
    names.dedup();
    let model = pick(&names, car, dir)?;
    // the same car can be there more than once (a folder for FiveM and one for single player), but not with other values
    let one = |what: &str, found: Vec<(usize, &str)>| -> Result<Option<(PathBuf, String)>> {
        let Some(first) = found.first() else { return Ok(None) };
        if let Some(other) = found.iter().find(|f| f.1.split_whitespace().ne(first.1.split_whitespace())) {
            bail!("{} and {} have different {what} for {model}: give the folder of one of them", files[first.0].0.display(), files[other.0].0.display());
        }
        Ok(Some(files[first.0].clone()))
    };
    let mine: Vec<_> = cars.iter().filter(|c| c.1.eq_ignore_ascii_case(model)).collect();
    let vehicles = one("values", mine.iter().map(|c| (c.0, c.3)).collect())?.unwrap();
    let handling_id = mine[0].2.clone();
    let handling = one("handling", handlings.iter().filter(|h| h.1.eq_ignore_ascii_case(&handling_id)).map(|h| (h.0, h.2)).collect())?;
    Ok(Source { model: model.clone(), vehicles: Some(vehicles), bike: false, unused: Vec::new(), handling, handling_id, unread })
}

/// The converted models in `dir` for each of the donor's models (`.zft`, `_mid.zft`, `_hi.zft`), and the files they are from: each a
/// loose resource with that extension or `.vres`. All are named after the first of `stems` that has a file there, so the levels of two
/// cars never mix.
fn body(dir: &Path, stems: &[&str], models: &[(String, Vec<u8>)]) -> Result<(Vec<(String, Vec<u8>)>, Vec<PathBuf>)> {
    let file = |stem: &str, rest: &str| {
        let level = rest.split('.').next().unwrap_or("");
        [format!("{stem}{rest}"), format!("{stem}{level}.vres")].map(|f| dir.join(f)).into_iter().find(|p| p.is_file())
    };
    let stem = stems.iter().find(|s| models.iter().any(|m| file(s, &m.0).is_some())).unwrap_or(&stems[0]);
    let (mut out, mut from) = (Vec::new(), Vec::new());
    for (rest, was) in models {
        let p = file(stem, rest).with_context(|| format!("{} has no {stem}{rest}: the car needs its model at all three levels", dir.display()))?;
        let (Some(virt), d) = resource_file(std::fs::read(&p).with_context(|| p.display().to_string())?) else {
            bail!("{} is not a loose GTA VI model (RSC8 or VRES), or its sizes do not fit its length", p.display())
        };
        out.push((rest.clone(), write::loose_resource(&was[8..16], &d, Some(virt))?));
        from.push(p);
    }
    Ok((out, from))
}

/// That the loose file `d` reads as a model with a mesh.
fn is_model(d: &[u8]) -> Result<()> {
    let (virt, d) = write::read_loose(d)?;
    ensure!(crate::model::drawables(d, virt as usize)?.iter().any(|d| !d.geometries.is_empty()), "it has no mesh");
    Ok(())
}

/// `RRGGBB` as the ARGB number a layout has.
pub fn colour(s: &str) -> Result<u32, String> {
    let hex = s.strip_prefix('#').unwrap_or(s);
    let fits = hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit());
    fits.then(|| u32::from_str_radix(hex, 16).unwrap() | 0xFF00_0000).ok_or_else(|| format!("{s:?} is not a colour: give six hex digits, red, green, blue (C81E1E)"))
}

/// What `gta5 addon` is asked for.
pub struct Ask<'a> {
    pub dir: &'a Path,
    /// `dir` is a folder of ours that goes, so the report names its files without it
    pub ours: bool,
    pub to: &'a str,
    /// the folder with converted models; without it the car's own `.yft` files are converted
    pub body: Option<&'a Path>,
    pub car: Option<&'a str>,
    pub name: Option<&'a str>,
    pub shown: Option<&'a str>,
    pub colour: Option<u32>,
    pub installed: Option<&'a Path>,
    pub out: &'a Path,
}

/// Keeps the values of `h` that have a place in the new car's handling record, a copy of the one `donor` uses with the
/// records it lacks from its parents. The others are left out, so the patch never has a path that finds nothing.
fn fit(h: &mut gta5::Handling, donor: &Donor, new: &str) -> Result<()> {
    let copy = newcar::handling_patch(&donor.handling, &donor.name, &newcar::handling_name(donor)?, &h.records, new)?;
    let items: String = copy["patches"].as_array().into_iter().flatten().filter_map(|p| p["add"].as_str()).collect();
    let items = format!("<all>{items}</all>");
    let ops = h.patch["patches"].as_array().cloned().unwrap_or_default();
    let (mut patches, mut done, mut records) = (Vec::new(), Vec::new(), Vec::new());
    for ((op, d), r) in ops.into_iter().zip(std::mem::take(&mut h.done)).zip(std::mem::take(&mut h.records)) {
        if crate::patch::finds(&items, op["xpath"].as_str().unwrap_or_default())? {
            patches.push(op);
            done.push(d);
            records.push(r);
        } else {
            h.left.push((d.0, "what the new car gets from the stock car's handling and its parents has no place for it"));
        }
    }
    (h.patch, h.done, h.records) = (json!({ "patches": patches }), done, records);
    Ok(())
}

/// The car's record and handling for `new`, a copy of `donor`.
fn own(s: &Source, donor: &Donor, new: &str, colour: Option<u32>) -> Result<(Own, Values, Option<gta5::Handling>)> {
    let v = match &s.vehicles {
        Some((file, text)) => {
            let doc = Document::parse(text).with_context(|| file.display().to_string())?;
            let car = vehicles(&doc).into_iter().flatten().find(|v| v.text("modelName").eq_ignore_ascii_case(&s.model)).context("the car is gone")?;
            values(&car, &donor.info, &donor.name).with_context(|| format!("{} in {}", s.model, file.display()))?
        }
        None => body_values(s, &donor.info, &donor.name).with_context(|| s.model.clone())?,
    };
    let mut h = s.handling.as_ref().map(|(p, t)| gta5::handling(t, Some(&s.handling_id), new).with_context(|| p.display().to_string())).transpose()?;
    if let Some(h) = &mut h {
        fit(h, donor, new)?;
    }
    let records = h.as_ref().map_or(Vec::new(), |h| h.records.clone());
    let ops = h.iter().flat_map(|h| h.patch["patches"].as_array().cloned().unwrap_or_default()).collect();
    // a body has its roof on it: the donor's would sit on top. A bike's shop has mudguards and exhausts for its own frame
    Ok((Own { record: v.record.clone(), colour, without: vec![joaat("roof")], bare: v.bike, wraps: false, records, handling: ops }, v, h))
}

/// What no field stands for: the parts the new car has from its donor, and the ones it has none of.
fn rest(donor: &str, bike: bool) -> Vec<String> {
    let (body, parts, gone) = if bike {
        ("collision", "tuning parts without a model", "liveries, wraps and tuning parts with a model: the new bike has none")
    } else {
        ("the body's collision", "tuning parts", "liveries and wraps: the new car has none")
    };
    let mut out = vec![format!("{body}, textures, {parts}, colours and sound: {donor}'s are used"), gone.into()];
    if bike {
        out.push(format!("how it leans, wheelies and stoppies (SubHandlingData): {donor}'s is used"));
    }
    out
}

/// Makes the package. Gives how the converted body came over, and None with a body from `ask.body`.
pub fn run(ctx: &Ctx, root: &Path, ask: &Ask) -> Result<Option<carbody::Came>> {
    let s = source(ask.dir, ask.car)?;
    let new = ask.name.unwrap_or(&s.model);
    if ask.name.is_none() {
        newcar::check_name(new).context("the car's own name does not fit: give another with --name")?;
    }
    let own_files = match ask.body {
        Some(_) => None,
        None => {
            carbody::check_donor(ask.to).context("--to, when the car's own .yft is converted")?;
            Some(yfts(ask.dir, &s.model)?)
        }
    };
    let game = newcar::start(ctx, root, new, ask.installed, ask.out)?;
    let mut donor = game.donor(ask.to)?;
    let (mut looks, mut unmade, mut from) = (Vec::new(), Vec::new(), Vec::new());
    let mut folded = (0, 0);
    if let Some(dir) = ask.body {
        (donor.models, from) = body(dir, &[new, &s.model, &donor.name], &donor.models)?;
        for ((_, d), p) in donor.models.iter().zip(&from) {
            is_model(d).with_context(|| format!("{} is not a car's model", p.display()))?;
        }
    }
    game.check_new(new)?;
    let (own, v, h) = own(&s, &donor, new, ask.colour)?;
    takes(&donor.name, v.bike)?;
    let mut came = None;
    // the slow part, so it comes after everything that can stop the command
    if let Some((yft, hi)) = own_files {
        let made = carbody::make(&ctx.exe, &yft, hi.as_deref(), &donor.name, root)
            .map_err(|e| anyhow::anyhow!("the car's body could not be converted: {e:#}. With --body you can give models you converted yourself"))?;
        donor.models = bodies(made.files, &donor.models)?;
        (looks, unmade, folded, came) = (made.looks, made.left, made.folded, Some(made.came));
        from = std::iter::once(yft).chain(hi).collect();
    }
    let p = newcar::package(&donor, new, ask.shown.unwrap_or(new), Some(&own))?;
    p.write(ask.out, &mods::game_build(root)?)?;
    let handled = h.as_ref().map_or(&[][..], |h| &h.done);
    let folder = format!("{}{}", ask.dir.display(), std::path::MAIN_SEPARATOR);
    let file = |t: &str| if ask.ours { t.replace(&folder, "") } else { t.into() };
    let named = |p: &Path| file(&p.display().to_string());
    let (from, unread): (Vec<_>, Vec<_>) = (from.iter().map(|p| named(p)).collect(), s.unread.iter().map(|u| file(u)).collect());
    let left = || v.left.iter().map(|(f, w)| (f.as_str(), w.as_str())).chain(h.iter().flat_map(|h| h.left.iter().map(|(f, w)| (f.as_str(), *w)))).chain(unmade.iter().map(|(f, w)| (f.as_str(), w.as_str())));
    if ctx.json {
        let set = |l: &[(String, String)]| l.iter().map(|(f, v)| json!({ "field": f, "value": v })).collect::<Vec<_>>();
        let mut j = p.json(ask.out, &donor.name);
        j["gta5"] = json!({ "car": s.model, "only_body": s.vehicles.is_none(), "set": set(&v.done), "handling": set(handled), "left_out": left().map(|(f, w)| json!({ "field": f, "why": w })).collect::<Vec<_>>(), "donor_or_none": rest(&donor.name, v.bike), "unread": unread, "body": from, "will_look_wrong": looks, "only_folded": { "parts": folded.0, "vertices": folded.1 } });
        println!("{j}");
        return Ok(came);
    }
    println!("{}: {new}, from {} on {}, shown as {}, {} files", ask.out.display(), s.model, donor.name, p.shown, p.files.len());
    match &s.vehicles {
        Some((p, _)) => println!("carried over: {} values of {}", v.done.len(), named(p)),
        None => println!("no vehicles.meta, so only the body is the mod's: it drives and seats people like {}", donor.name),
    }
    match &s.handling {
        Some((p, _)) => println!("carried over: {} values of {}", handled.len(), named(p)),
        None if s.vehicles.is_none() => {}
        None => println!("no handling of {} in a .meta file: it drives like {}", s.handling_id, donor.name),
    }
    println!("body: {}", from.join(", "));
    for l in &looks {
        println!("will look wrong: {l}");
    }
    if let Some(l) = carbody::kept(folded) {
        println!("{l}");
    }
    for f in &unread {
        println!("not readable, so skipped: {f}");
    }
    println!("left out:");
    for (f, w) in left() {
        println!("  {f}: {w}");
    }
    for l in rest(&donor.name, v.bike) {
        println!("  {l}");
    }
    p.next(root, ask.out);
    Ok(came)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::newcar::tests::{fields_of, handled, has, why, with_body, Handled, MASS, SPEED, STEERING};

    const FLAG_FIELD: &str = "flags";
    /// The donor's flags: every bit of the 28 bytes is set.
    const ALL: [u8; 28] = [0xFF; 28];

    fn num(tag: &str) -> u32 {
        u32::from_str_radix(&tag[3..], 16).unwrap()
    }

    /// The fields of the donor `fast` that an add-on car can change: a type, the make MAKER, no folding roof, and 7 in
    /// every number. `other` puts other bytes in some of them.
    fn lent(other: &[(u32, Vec<u8>)]) -> Donor {
        let mut f: Vec<(u32, u8, Vec<u8>)> = vec![(num(BUOYANCY), 51, [7f32; 4].iter().flat_map(|v| v.to_le_bytes()).collect())];
        let whole = |n: &str| WHOLE.contains(&n);
        f.extend(NUMBERS.iter().filter(|n| !whole(n.0)).map(|n| (num(n.1), 33, 7f32.to_le_bytes().to_vec())));
        f.extend(NUMBERS.iter().filter(|n| whole(n.0)).map(|n| (num(n.1), 21, 7u32.to_le_bytes().to_vec())));
        f.push((joaat("type"), 21, vec![0; 4]));
        f.push((num(MAKE), 74, joaat("MAKER").to_le_bytes().to_vec()));
        f.extend(ROOF_ANIMATION.iter().map(|r| (num(r), 74, joaat("NULL").to_le_bytes().to_vec())));
        f.extend(KINDS.iter().skip(1).map(|k| (num(k.2), 21, 7u32.to_le_bytes().to_vec())));
        f.push((joaat(FLAG_FIELD), 101, ALL.to_vec()));
        f.extend(SWITCHES.iter().map(|s| (num(s.1), 1, vec![1])));
        for (name, bytes) in other {
            f.iter_mut().find(|f| f.0 == *name).unwrap().2 = bytes.clone();
        }
        with_body(&f, false)
    }

    /// A vehicles.meta with `cars`, each the inside of its item.
    fn meta(cars: &[&str]) -> String {
        let items: String = cars.iter().map(|c| format!("    <Item>\r\n{c}\r\n    </Item>\r\n")).collect();
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<CVehicleModelInfo__InitDataList>\r\n  <residentTxd>x</residentTxd>\r\n  <InitDatas>\r\n{items}  </InitDatas>\r\n</CVehicleModelInfo__InitDataList>\r\n")
    }

    const START: &str = "<modelName>vrCar</modelName><handlingId>VRHAND</handlingId><type>VEHICLE_TYPE_CAR</type><vehicleMakeName>MAKER</vehicleMakeName>";

    /// The values of a car that has `more` after `START`.
    fn given(more: &str, donor: &Donor) -> Result<Values> {
        read(&format!("{START}{more}"), donor)
    }

    fn read(car: &str, donor: &Donor) -> Result<Values> {
        let m = meta(&[car]);
        let doc = Document::parse(&m).unwrap();
        values(&vehicles(&doc).unwrap()[0], &donor.info, &donor.name)
    }

    fn pairs(l: &[(&str, &str)]) -> Vec<(String, String)> {
        l.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    /// Every field that is carried over, each with a value no other has: it is in the new car's record under its own
    /// field, and the game's writer takes it.
    #[test]
    fn every_value_goes_to_its_own_field() {
        let donor = lent(&[]);
        let half = |n: &str| if WHOLE.contains(&n) { "" } else { ".5" };
        let numbers: String = NUMBERS.iter().enumerate().map(|(i, n)| format!("<{} value=\"{}{}00000\" />", n.0, i + 10, if half(n.0).is_empty() { ".0" } else { ".5" })).collect();
        let switches: String = SWITCHES.iter().enumerate().map(|(i, s)| format!("<{} value=\"{}\" />", s.0, i % 2 == 0)).collect();
        let kinds = "<vehicleClass>VC_SPORT</vehicleClass><plateType>VPT_BACK_PLATES</plateType><wheelType>VWT_HIEND</wheelType><swankness>SWANKNESS_4</swankness>";
        let v = given(&format!("{numbers}{switches}<buoyancySphereOffset x=\"0.100000\" y=\"-2\" z=\"0.000000\" />{kinds}<flags>FLAG_SPORTS</flags>"), &donor).unwrap();
        let mut want: Vec<(String, String)> = NUMBERS.iter().enumerate().map(|(i, n)| (n.1.to_string(), format!("{}{}", i + 10, half(n.0)))).collect();
        want.extend(SWITCHES.iter().enumerate().map(|(i, s)| (s.1.to_string(), (i % 2 == 0).to_string())));
        want.extend(pairs(&[(BUOYANCY, "0.1, -2, 0, 0.1"), ("_0x886C418D", "6"), ("_0x35108DD1", "2"), ("_0xA2E90C68", "7"), ("_0x8D95C69D", "4")]));
        assert_eq!(v.record[..want.len()], want);
        assert_eq!(v.record.len(), want.len() + 1, "the flags are last");
        assert_eq!(v.done.len(), want.len());
        assert!(v.done.contains(&("steerWheelMult".into(), "18.5".into())) && v.done.contains(&("vehicleClass".into(), "6".into())), "{:?}", v.done);
        assert!(v.left.is_empty(), "{:?}", v.left);
        // in the new car's file each field has its value, and the donor's record is still the donor's
        let own = Own { record: v.record.clone(), ..Own::default() };
        let new = newcar::info(&donor.info, "fast", "vrcar", Some(&own), &Default::default()).unwrap();
        assert_eq!(new.class, 6);
        let got = fields_of(&new.bytes, "vrcar");
        for (f, t) in &v.record {
            assert_eq!(&got[f], t, "{f}");
        }
        // a few of them by their number, so two swapped lines of the list are seen
        for (f, t) in [("_0xDF187C80", "18.5"), ("_0xE7E08469", "20"), ("_0xEAC06498", "21"), ("_0x31FF1BC8", "26.5"), ("_0x5B49FF24", "true"), ("_0xC73779D1", "false")] {
            assert_eq!(got[f], t, "{f}");
        }
        assert_eq!(got["_0x3DB8DF3E"], format!("0x{:08X}", joaat("MAKER")));
        assert_eq!(fields_of(&donor.info, "fast")["_0xDF187C80"], "7");
    }

    /// A field that isn't there stays the donor's, and one that can't be read stops the command.
    #[test]
    fn a_missing_field_stays_and_a_wrong_one_is_refused() {
        let donor = lent(&[]);
        let v = given("", &donor).unwrap();
        assert_eq!((v.record.len(), v.done.len(), v.left.len()), (1, 0, 0), "{v:?}");
        let v = given("<buoyancySphereOffset x=\"1.0\" />", &donor).unwrap();
        assert_eq!(v.done, pairs(&[("buoyancySphereOffset", "1, 0, 0, 1")]));
        let no = |more: &str| why(given(more, &donor));
        for t in ["fast", "", "1,5", "NaN", "inf", "1e99"] {
            has(no(&format!("<steerWheelMult value=\"{t}\" />")), &["steerWheelMult", &format!("{t:?} is not a number")]);
        }
        for n in ["1.5", "-1"] {
            has(no(&format!("<maxNumOfSameColor value=\"{n}\" />")), &["maxNumOfSameColor", "is not a whole number"]);
        }
        has(no("<buoyancySphereOffset x=\"0\" y=\"a\" z=\"0\" />"), &["buoyancySphereOffset", "\"a\" is not a number"]);
        has(no("<AllowJoyriding value=\"yes\" />"), &["AllowJoyriding", "\"yes\" is neither true nor false"]);
    }

    #[test]
    fn a_kind_the_game_has_no_name_for_stays_the_donors() {
        let donor = lent(&[]);
        let v = given("<vehicleClass>VC_OPEN_WHEEL</vehicleClass><plateType>FRONT_PLATES</plateType><wheelType>VWT_SPORT</wheelType>", &donor).unwrap();
        assert_eq!(v.done, pairs(&[("wheelType", "0")]));
        assert_eq!(v.left, pairs(&[("vehicleClass", "GTA VI has no known VC_OPEN_WHEEL, so it stays fast's"), ("plateType", "GTA VI has no known FRONT_PLATES, so it stays fast's")]));
        // each name of a list is there once
        for (field, _, _, names) in KINDS {
            assert!(names.iter().enumerate().all(|(i, n)| !names[..i].contains(n)), "{field}");
        }
    }

    /// What the new car keeps from the donor is listed, but not a field with nothing in it.
    #[test]
    fn fields_that_are_not_carried_over_are_listed() {
        let more = "<txdName>vrcar</txdName><gameName>VRCAR</gameName><maxNum value=\"2\" /><explosionInfo>BIG</explosionInfo><lodDistances content=\"float_array\">\r\n 1.0 2.0\r\n</lodDistances><rewards><Item>GUN</Item></rewards><animConvRoofName /><trailers>\r\n</trailers>";
        let v = given(more, &lent(&[])).unwrap();
        assert_eq!(v.left, pairs(&[("maxNum", "stays fast's"), ("explosionInfo", "stays fast's"), ("lodDistances", "stays fast's"), ("rewards", "stays fast's")]));
    }

    #[test]
    fn a_car_keeps_a_make_the_game_has_and_no_other() {
        let donor = lent(&[]);
        let none = (MAKE.to_string(), "0x00000000".to_string());
        let of = |make: &str| read(&START.replace("MAKER", make), &donor).unwrap();
        assert!(!of("maker").record.contains(&none), "a make is the same in any case");
        for make in ["OBEY", "Obey"] {
            let v = of(make);
            assert_eq!((v.done, v.left), (pairs(&[("vehicleMakeName", make)]), Vec::new()));
            assert_eq!(v.record.iter().filter(|r| r.0 == MAKE).collect::<Vec<_>>(), [&(MAKE.to_string(), "0xC1F2E09D".to_string())]);
            let own = Own { record: v.record, ..Own::default() };
            let p = newcar::package(&donor, "vrnew", "New", Some(&own)).unwrap();
            let info = p.files.iter().find(|f| f.0.ends_with("vrnew/vehicleinfo.zmt")).unwrap().1;
            assert_eq!(fields_of(info, "vrnew")[MAKE], "0xC1F2E09D");
        }
        // a car's name is no make, also when the game has a text for it
        for make in ["ELSE", "EMPEROR"] {
            let v = of(make);
            assert!(v.record.contains(&none) && v.done.is_empty());
            assert_eq!(v.left, pairs(&[("vehicleMakeName", &format!("GTA VI has no make {make}, so the car has none"))]));
        }
        let v = of("");
        assert!(v.record.contains(&none) && v.left.is_empty());
    }

    #[test]
    fn only_cars_on_a_car_without_a_folding_roof() {
        let donor = lent(&[]);
        has(why(read(&START.replace("TYPE_CAR", "TYPE_BOAT"), &donor)), &["VEHICLE_TYPE_BOAT", "only cars", "motorbikes"]);
        has(why(read(&START.replace("VEHICLE_TYPE_CAR", ""), &donor)), &["<type> is empty or missing"]);
        has(why(given("", &lent(&[(joaat("type"), vec![3, 0, 0, 0])]))), &["fast is not a car", "--to"]);
        // a bike goes on a bike, and a car does not
        let (bike, two) = (START.replace("TYPE_CAR", "TYPE_BIKE"), lent(&[(joaat("type"), vec![7, 0, 0, 0])]));
        assert!(read(&bike, &two).unwrap().bike && !given("", &donor).unwrap().bike);
        has(why(read(&bike, &donor)), &["it is a motorbike and fast is not", "--to double"]);
        has(why(given("", &two)), &["fast is a motorbike and this is a car", "--to a car"]);
        // and of the bikes only on the double
        has(why(takes("sanchez", true)), &["can't go on sanchez yet", "--to double"]);
        assert!(takes("Double", true).is_ok() && takes("banshee", false).is_ok());
        for r in ROOF_ANIMATION {
            has(why(given("", &lent(&[(num(r), joaat("roof_open").to_le_bytes().to_vec())]))), &["fast has a folding roof", "--to"]);
        }
        let nobody = Donor { name: "nobody".into(), ..lent(&[]) };
        has(why(given("", &nobody)), &["no car record of nobody"]);
    }

    fn bits(hex: &str) -> Vec<u8> {
        let b: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
        (0..=223).filter(|i| b[*i as usize / 8] >> (i % 8) & 1 == 1).collect()
    }

    /// The donor's bits that go with its parts, or have no known name, stay. Every other one is the new car's.
    #[test]
    fn flags_are_the_new_cars_but_for_the_ones_that_stay() {
        let full = "f".repeat(56);
        let (hex, left) = flags(&full, "").unwrap();
        assert!(left.is_empty());
        let kept = bits(&hex);
        assert!((0..=223).all(|b| kept.contains(&b) == stays(b)));
        for b in [4, 5, 11, 20, 24, 92, 109, 172, 223] {
            assert!(kept.contains(&b), "{b} stays");
        }
        for b in [0, 6, 31, 108] {
            assert!(!kept.contains(&b), "{b} is the car's own");
        }
        // names with spaces, commas and line ends between them
        let none = "0".repeat(56);
        let (hex, left) = flags(&none, " FLAG_SPORTS, FLAG_RICH_CAR\r\n\tFLAG_HAS_REAR_SEAT_ACTIVITIES FLAG_SPORTS").unwrap();
        assert_eq!((bits(&hex), left), (vec![6, 31, 108], vec![]));
        assert_eq!(&hex[..8], "40000080", "bit 0 is the lowest of the first byte");
        // a name nobody knows, one without its start and one that stays the donor's
        let (hex, left) = flags(&none, "FLAG_FLIES FLAG_EXTRAS_ALL SPORTS FLAG_BIG FLAG_HAS_LIVERY").unwrap();
        assert_eq!((bits(&hex), left), (vec![1], ["FLAG_FLIES", "FLAG_EXTRAS_ALL", "SPORTS", "FLAG_HAS_LIVERY"].map(String::from).to_vec()));
        for bad in ["", "ff", &"f".repeat(58), &"g".repeat(56), &"\u{e9}".repeat(28)] {
            has(why(flags(bad, "")), &["not 28 bytes"]);
        }
        let v = given("<flags>FLAG_BIG FLAG_FLIES</flags>", &lent(&[])).unwrap();
        assert_eq!(v.left, pairs(&[("FLAG_FLIES", "not carried over, that flag stays as fast has it")]));
        // each bit and each name is there once
        for (i, f) in FLAGS.iter().enumerate() {
            assert!(FLAGS[..i].iter().all(|o| o.0 != f.0 && o.1 != f.1), "{f:?}");
        }
    }

    /// An empty folder of the test's own.
    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vicerpf-addon-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(p: &Path, b: impl AsRef<[u8]>) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b).unwrap();
    }

    fn a_handling(name: &str, mass: &str) -> String {
        format!("<CHandlingDataMgr><HandlingData><Item type=\"CHandlingData\"><handlingName>{name}</handlingName><fMass value=\"{mass}\" /><fMystery value=\"1\" /></Item></HandlingData></CHandlingDataMgr>")
    }

    fn a_car(model: &str) -> String {
        START.replace("vrCar", model)
    }

    #[test]
    fn a_car_is_found_in_the_folder_as_people_download_it() {
        let d = folder("source");
        has(why(source(&d, None)), &["no vehicles.meta in it. ", "OpenIV"]);
        // the files are in different folders, in any case, with a byte order mark; a file of another kind is passed over
        put(&d.join("data/x/VEHICLES.META"), format!("\u{feff}{}", meta(&[&a_car("vrCar")])));
        put(&d.join("data/handling.meta"), a_handling("vrhand", "1500"));
        put(&d.join("data/carcols.meta"), "<CVehicleModelInfoVarGlobal><Kits /></CVehicleModelInfoVarGlobal>");
        put(&d.join("notes.txt"), meta(&[&a_car("notme")]));
        let s = source(&d, None).unwrap();
        assert_eq!((s.model.as_str(), s.handling_id.as_str(), s.unread.len()), ("vrcar", "VRHAND", 0));
        assert_eq!((s.vehicles.unwrap().0, s.handling.unwrap().0), (d.join("data/x/VEHICLES.META"), d.join("data/handling.meta")));
        assert_eq!(source(&d, Some("VRCAR")).unwrap().model, "vrcar");
        has(why(source(&d, Some("else"))), &["no car else in", "it has vrcar"]);
        // the same car a second time is fine with the same values, whatever the spaces, and refused with others
        put(&d.join("fivem/vehicles.meta"), meta(&[&a_car("vrCar").replace("><", ">\n\t<")]));
        put(&d.join("data/x/VEHICLES.META"), format!("\u{feff}{}", meta(&[&a_car("vrCar").replace("><", ">\r\n    <")])));
        put(&d.join("fivem/handling.meta"), a_handling("vrhand", "1500"));
        source(&d, None).unwrap();
        put(&d.join("fivem/handling.meta"), a_handling("VRHAND", "1600"));
        has(why(source(&d, None)), &["different handling for vrcar", "fivem", "data", "give the folder of one of them"]);
        put(&d.join("fivem/vehicles.meta"), meta(&[&(a_car("vrCar") + "<flags>FLAG_BIG</flags>")]));
        has(why(source(&d, None)), &["different values for vrcar", "fivem", "VEHICLES.META"]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn one_of_two_cars_is_picked_by_name() {
        let d = folder("two");
        put(&d.join("vehicles.meta"), meta(&[&a_car("vrTwo"), &a_car("vrOne").replace("VRHAND", "NONE")]));
        put(&d.join("handling.meta"), a_handling("VRHAND", "1500"));
        has(why(source(&d, None)), &["has 2 cars", "--car (vrone, vrtwo)"]);
        let s = source(&d, Some("vrTwo")).unwrap();
        assert!(s.model == "vrtwo" && s.handling.is_some());
        // a car whose handling is not in the folder
        let s = source(&d, Some("vrone")).unwrap();
        assert!(s.handling_id == "NONE" && s.handling.is_none());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_broken_or_huge_meta_ends_in_a_plain_error() {
        let d = folder("broken");
        let whole = meta(&[&a_car("vrCar")]);
        let huge = |n: &str| {
            let f = d.join(n);
            put(&f, &whole);
            std::fs::File::options().write(true).open(f).unwrap().set_len(LARGEST + 1).unwrap();
        };
        put(&d.join("vehicles.meta"), &whole[..whole.len() - 20]);
        has(why(source(&d, None)), &["no vehicles.meta in it (not readable: ", "vehicles.meta: "]);
        put(&d.join("vehicles.meta"), [0xFF, 0xFE, 0, 1, 2]);
        has(why(source(&d, None)), &["not readable: "]);
        put(&d.join("vehicles.meta"), "");
        has(why(source(&d, None)), &["not readable: "]);
        // entities that grow are not read
        put(&d.join("vehicles.meta"), "<!DOCTYPE a [<!ENTITY b \"bbbb\"><!ENTITY c \"&b;&b;&b;\">]><a>&c;</a>");
        has(why(source(&d, None)), &["not readable: "]);
        huge("vehicles.meta");
        has(why(source(&d, None)), &["not readable: ", "vehicles.meta: over 4 MB"]);
        // the car is in a good file: the others are named
        put(&d.join("a/vehicles.meta"), &whole);
        put(&d.join("a/carcols.meta"), "<a><b></a>");
        let s = source(&d, None).unwrap();
        assert!(s.unread.len() == 2 && s.unread.iter().any(|u| u.contains("over 4 MB")) && s.unread.iter().any(|u| u.contains("carcols.meta")), "{:?}", s.unread);
        // items in items: a walk of them ends
        let deep = 60_000;
        put(&d.join("a/handling.meta"), format!("{}{}", "<Item type=\"CHandlingData\">".repeat(deep), "</Item>".repeat(deep)));
        let s = source(&d, None).unwrap();
        assert!(s.handling.is_none() && s.unread.len() == 2, "it was read: {:?}", s.unread);
        let _ = std::fs::remove_dir_all(d);
    }

    /// A model's name is part of a file's path, so one that leads out of the folder is refused.
    #[test]
    fn a_model_name_that_is_a_path_is_refused() {
        let d = folder("path");
        for n in ["..\\up", "../up", "..", "a/b", "C:up", "\\\\pc\\up", "nul", ""] {
            put(&d.join("vehicles.meta"), meta(&[&a_car(n)]));
            has(why(source(&d, None)), &["can't be a model's name"]);
        }
        let _ = std::fs::remove_dir_all(d);
    }

    /// A loose model of 32 bytes, 16 of them virtual.
    fn a_model(b: u8) -> Vec<u8> {
        write::loose_resource(&[5, 0, 0, 0, 0, 0, 0, 0], &[b; 32], Some(16)).unwrap()
    }

    #[test]
    fn a_file_without_a_mesh_is_not_a_model() {
        assert!(is_model(&a_model(1)).is_err());
        assert!(is_model(&write::loose_resource(&[5, 0, 0, 0, 0, 0, 0, 0], &[0; 4096], Some(4096)).unwrap()).is_err());
    }

    #[test]
    fn the_three_models_are_found_under_one_name() {
        let d = folder("body");
        let donor = lent(&[]);
        let find = || body(&d, &["vrcar", "old"], &donor.models);
        has(why(find()), &["has no vrcar.zft", "all three levels"]);
        // the car's own name; RSC8 or VRES
        put(&d.join("old.zft"), a_model(1));
        let sized = [&b"VRES"[..], &1u32.to_le_bytes(), &16u32.to_le_bytes(), &16u32.to_le_bytes(), &[2; 32]].concat();
        put(&d.join("old_mid.vres"), &sized);
        has(why(find()), &["has no old_hi.zft", "all three levels"]);
        put(&d.join("old_hi.zft"), a_model(3));
        let (got, from) = find().unwrap();
        assert_eq!(from, ["old.zft", "old_mid.vres", "old_hi.zft"].map(|f| d.join(f)));
        assert_eq!(got.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), [".zft", "_mid.zft", "_hi.zft"]);
        for (k, (_, b)) in got.iter().enumerate() {
            assert_eq!(write::read_loose(b).unwrap(), (16, &[k as u8 + 1; 32][..]), "{k}");
        }
        // neither kind, and a file cut short
        for bad in [b"a drawable of another game".to_vec(), a_model(3)[..40].to_vec(), sized[..40].to_vec(), Vec::new()] {
            put(&d.join("old_hi.zft"), bad);
            has(why(find()), &["old_hi.zft is not a loose GTA VI model"]);
        }
        // the new name comes first, and nothing of the other car fills in for a file that is missing or broken
        put(&d.join("old_hi.zft"), a_model(3));
        put(&d.join("vrcar_hi.zft"), a_model(9));
        has(why(find()), &["has no vrcar.zft", "all three levels"]);
        put(&d.join("vrcar.zft"), "broken");
        has(why(find()), &["vrcar.zft is not a loose GTA VI model"]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_colour_is_six_hex_digits() {
        assert_eq!((colour("C81E1E"), colour("#000aff")), (Ok(0xFFC8_1E1E), Ok(0xFF00_0AFF)));
        for bad in ["", "red", "##C81E1E", "C81E1", "C81E1E00", "+81E1E", "C81E1\u{e9}"] {
            assert!(colour(bad).unwrap_err().contains("six hex digits"), "{bad}");
        }
    }

    #[test]
    fn a_new_car_is_not_said_to_have_the_donors_liveries() {
        let l = rest("double", true);
        assert!(l[0].contains("parts without a model") && l[1].contains("parts with a model: the new bike has none") && l[2].contains("SubHandlingData"), "{l:?}");
        let l = rest("banshee", false);
        assert!(l[0].ends_with("sound: banshee's are used") && !l[0].contains("liveries"), "{}", l[0]);
        assert_eq!(l[1], "liveries and wraps: the new car has none");
        assert_eq!(l.len(), 2);
    }

    /// A mod that replaces a car has no vehicles.meta: its body is the car, and everything else is the donor's.
    #[test]
    fn a_body_alone_is_a_car_too() {
        use crate::yft::tests::only_bones;
        let four = [("chassis", -1, [0.0; 3]), ("wheel_lf", 0, [-1.0, 1.5, 0.0]), ("wheel_rf", 0, [1.0, 1.5, 0.0]), ("wheel_lr", 0, [-1.0, -1.5, 0.0]), ("wheel_rr", 0, [1.0, -1.5, 0.0])];
        let two = [four[0], four[1], four[3]];
        let mut six = four.to_vec();
        six.push(("wheel_lm1", 0, [-1.0, 0.0, 0.0]));
        let d = folder("only-body");
        // a tuning part has no wheels, and the more detailed file alone is no car
        put(&d.join("x/oldcar_hi.yft"), only_bones(&four));
        put(&d.join("x/oldcar_bumper.yft"), only_bones(&four[..1]));
        has(why(source(&d, None)), &["no vehicles.meta in it. ", "OpenIV"]);
        put(&d.join("x/big.yft"), only_bones(&six));
        has(why(source(&d, None)), &["big is no car with four wheels and no motorbike"]);
        put(&d.join("x/oldcar_mods.rpf"), "x");
        has(why(source(&d, None)), &["no vehicles.meta in it", "take its files out with OpenIV"]);
        put(&d.join("x/OldCar.yft"), only_bones(&four));
        put(&d.join("x/broken.yft"), "x");
        put(&d.join("handling.meta"), a_handling("OLDCAR", "1500"));
        let s = source(&d, None).unwrap();
        assert_eq!((s.model.as_str(), s.bike, s.vehicles.is_none(), s.handling.is_none()), ("oldcar", false, true, true));
        // an archive with its tuning parts is named, and doesn't stop it
        assert!(s.unread.len() == 2 && s.unread[0].contains("broken.yft") && s.unread[1].contains("oldcar_mods.rpf: an archive"), "{:?}", s.unread);
        assert_eq!(yfts(&d, &s.model).unwrap(), (d.join("x/OldCar.yft"), Some(d.join("x/oldcar_hi.yft"))));
        // the record is the donor's, but for the make, and the handling is not used
        let donor = lent(&[]);
        let (own_, v, h) = own(&s, &donor, "vrnew", None).unwrap();
        assert_eq!(own_.record, pairs(&[(MAKE, "0x00000000")]));
        assert!(h.is_none() && own_.handling.is_empty() && v.done.is_empty() && !own_.bare && own_.without == [joaat("roof")]);
        assert!(v.left.iter().any(|l| l.0.ends_with("handling.meta") && l.1.contains("it drives like fast")), "{:?}", v.left);
        let p = newcar::package(&donor, "vrnew", "New", Some(&own_)).unwrap();
        let (new, old) = (fields_of(p.files.iter().find(|f| f.0.ends_with("vrnew/vehicleinfo.zmt")).unwrap().1, "vrnew"), fields_of(&donor.info, "fast"));
        for f in NUMBERS.iter().map(|n| n.1).chain(SWITCHES.iter().map(|s| s.1)).chain([BUOYANCY]) {
            assert_eq!(new[f], old[f], "{f}");
        }
        // the kind of the donor still has to fit
        let bike = lent(&[(joaat("type"), vec![7, 0, 0, 0])]);
        has(why(own(&s, &bike, "vrnew", None)), &["oldcar", "fast is a motorbike and this is a car"]);
        put(&d.join("bike/newbike.yft"), only_bones(&two));
        has(why(source(&d, None)), &["has 2 cars: name one with --car (newbike, oldcar)"]);
        let s = source(&d, Some("NewBike")).unwrap();
        assert!(s.bike && own(&s, &bike, "vrnew", None).unwrap().0.bare);
        has(why(own(&s, &donor, "vrnew", None)), &["it is a motorbike and fast is not"]);
        // a file that says what the car is comes first, also one that can't be read, and so does a dlc.rpf
        put(&d.join("dlc.rpf"), "x");
        has(why(source(&d, Some("oldcar"))), &["no vehicles.meta in it", "take its files out with OpenIV"]);
        std::fs::remove_file(d.join("dlc.rpf")).unwrap();
        put(&d.join("vehicles.meta"), "<broken");
        has(why(source(&d, Some("oldcar"))), &["no vehicles.meta in it (not readable: ", "vehicles.meta"]);
        put(&d.join("vehicles.meta"), meta(&[&a_car("vrCar")]));
        assert_eq!(source(&d, None).unwrap().model, "vrcar");
        let _ = std::fs::remove_dir_all(d);
    }

    /// The car's handling is on the new record, its roof part goes, and what is left out is known.
    #[test]
    fn a_folder_becomes_a_package() {
        let d = folder("whole");
        put(&d.join("vehicles.meta"), meta(&[&(a_car("vrCar") + "<steerWheelMult value=\"0.500000\" />")]));
        let donor = lent(&[]);
        let s = source(&d, None).unwrap();
        let (none, _, h) = own(&s, &donor, "vrnew", None).unwrap();
        assert!(h.is_none() && none.handling.is_empty() && none.colour.is_none());
        put(&d.join("handling.meta"), a_handling("VRHAND", "1500"));
        let s = source(&d, None).unwrap();
        let (own, v, h) = own(&s, &donor, "vrnew", Some(0xFFC8_1E1E)).unwrap();
        assert_eq!((v.done, h.unwrap().left[0].0.as_str()), (pairs(&[("steerWheelMult", "0.5")]), "fMystery"));
        assert_eq!((own.without.as_slice(), own.colour), (&[joaat("roof")][..], Some(0xFFC8_1E1E)));
        assert!(!own.bare);
        let p = newcar::package(&donor, "vrnew", "New", Some(&own)).unwrap();
        let info = p.files.iter().find(|f| f.0.ends_with("vrnew/vehicleinfo.zmt")).unwrap().1;
        assert_eq!(fields_of(info, "vrnew")["_0xDF187C80"], "0.5");
        let patch: serde_json::Value = serde_json::from_slice(&p.files["data.rpf/data/vehiclehandling.zmt.patch.json"]).unwrap();
        let last = patch["patches"].as_array().unwrap().last().unwrap();
        assert!(last["xpath"].as_str().unwrap().contains("'vrnew'") && last["set"] == "1500", "{last}");
        // a bike's copy loses the shop parts made for the donor's body
        put(&d.join("vehicles.meta"), meta(&[&a_car("vrCar").replace("TYPE_CAR", "TYPE_BIKE")]));
        let two = lent(&[(joaat("type"), vec![7, 0, 0, 0])]);
        assert!(super::own(&source(&d, None).unwrap(), &two, "vrnew", None).unwrap().0.bare);
        // a wrong value names the car and the file
        put(&d.join("vehicles.meta"), meta(&[&(a_car("vrCar") + "<steerWheelMult value=\"x\" />")]));
        has(why(super::own(&source(&d, None).unwrap(), &donor, "vrnew", None)), &["vrcar in ", "vehicles.meta", "steerWheelMult"]);
        let _ = std::fs::remove_dir_all(d);
    }

    const HANDLING_FILE: &str = "data.rpf/data/vehiclehandling.zmt.patch.json";

    /// The handling file `d` as XML, with `patch` put in as `mod pack` does.
    fn installed(d: &[u8], patch: &[u8], dir: &Path) -> String {
        let p = dir.join("vehiclehandling.zmt.patch.json");
        put(&p, String::from_utf8(patch.to_vec()).unwrap());
        let (virt, body) = resource_file(d.to_vec());
        let (new, virt) = crate::patch::apply(&p, d, body, virt.unwrap_or(0), "vehiclehandling.zmt").unwrap();
        crate::pso::to_xml(&new, virt, &crate::psin::Dict(&|_: u32| None)).unwrap().unwrap()
    }

    /// The handling items of `xml` under `name`, each as its records' types with their first field.
    fn records(xml: &str, name: &str) -> Vec<Vec<(String, String)>> {
        let doc = Document::parse(xml).unwrap();
        let name = format!("0x{:08X}", joaat(name));
        let get = |n: &Node, f: &str| n.children().find(|c| c.has_tag_name(f)).and_then(|c| c.text()).unwrap_or("").to_string();
        let first = |k: Node| k.children().find(Node::is_element).and_then(|f| f.text()).unwrap_or("").to_string();
        doc.descendants()
            .filter(|n| n.attribute("type") == Some("_0x90779A14") && get(n, "_0x93DB5464") == name)
            .map(|i| i.children().filter(|c| c.has_tag_name("_0x41C8DEC7")).flat_map(|l| l.children()).filter(Node::is_element).map(|k| (k.attribute("type").unwrap().to_string(), first(k))).collect())
            .collect()
    }

    /// A value whose record the stock car takes from a parent is set in the new car's own copy of it. One that no parent has
    /// a record for is left out by name. The stock car and its parents stay as they are.
    #[test]
    fn a_value_goes_into_a_record_the_stock_car_only_has_from_a_parent() {
        let d = folder("parents");
        put(&d.join("vehicles.meta"), meta(&[&a_car("vrCar")]));
        put(&d.join("handling.meta"), a_handling("VRHAND", "1500").replace("<fMystery", "<fInitialDriveMaxFlatVel value=\"150\" /><fSteeringLock value=\"180\" /><fMystery"));
        let s = source(&d, None).unwrap();
        let of = |own: &[_], parent: &[_], next: &[_]| {
            let items: [Handled; 3] = [("fast", 1, "p1", own), ("p1", 2, "p2", parent), ("p2", 3, "", next)];
            let donor = Donor { handling: handled(&items), ..lent(&[]) };
            let (own, _, h) = own_of(&s, &donor);
            let p = newcar::package(&donor, "vrnew", "New", Some(&own)).unwrap();
            let x = installed(&donor.handling, &p.files[HANDLING_FILE], &d);
            let was = crate::pso::to_xml(&donor.handling, 0, &crate::psin::Dict(&|_: u32| None)).unwrap().unwrap();
            for old in ["fast", "p1", "p2"] {
                assert_eq!(records(&x, old), records(&was, old));
            }
            let h = h.unwrap();
            let l = |l: Vec<String>| l.join(" ");
            (records(&x, "vrnew"), l(h.done.iter().map(|d| d.0.clone()).collect()), l(h.left.iter().map(|d| d.0.clone()).collect()))
        };
        let got = |l: &[([&str; 2], &str)]| vec![l.iter().map(|(t, v)| (t[0].to_string(), v.to_string())).collect::<Vec<_>>()];
        let turn = (180f64 * (std::f64::consts::PI / 180.0)) as f32;
        let speed = (150f64 * (1.32 / 3.6 / 0.9)) as f32;
        let (turn, speed) = (turn.to_string(), speed.to_string());
        let (all, left) = ("fMass fInitialDriveMaxFlatVel fSteeringLock".to_string(), "fMystery".to_string());
        let whole = got(&[(MASS, "1500"), (SPEED, &speed), (STEERING, &turn)]);
        assert_eq!(of(&[(MASS, 1.0), (SPEED, 1.0), (STEERING, 1.0)], &[], &[]), (whole.clone(), all.clone(), left.clone()));
        assert_eq!(of(&[(MASS, 1.0), (SPEED, 1.0)], &[(STEERING, 2.0)], &[]), (whole.clone(), all.clone(), left.clone()));
        assert_eq!(of(&[(MASS, 1.0)], &[(SPEED, 2.0)], &[(STEERING, 3.0)]), (whole.clone(), all.clone(), left.clone()));
        // a stock car with no records of its own: its list is empty in the file, and the new car's is written with all three
        assert_eq!(of(&[], &[(MASS, 2.0), (SPEED, 2.0)], &[(STEERING, 3.0)]), (whole, all, left));
        // nowhere: the value is named, not lost
        assert_eq!(of(&[(MASS, 1.0)], &[(SPEED, 2.0)], &[]), (got(&[(MASS, "1500"), (SPEED, &speed)]), "fMass fInitialDriveMaxFlatVel".into(), "fMystery fSteeringLock".into()));
        assert_eq!(of(&[], &[], &[]), (got(&[]), String::new(), "fMystery fMass fInitialDriveMaxFlatVel fSteeringLock".into()));
        let _ = std::fs::remove_dir_all(d);
    }

    fn own_of(s: &Source, donor: &Donor) -> (Own, Values, Option<gta5::Handling>) {
        own(s, donor, "vrnew", None).unwrap()
    }

    /// The game's own texts have a name for every make a new car can keep. Nothing is written.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_make_has_a_text_in_the_game() {
        let Some((root, ctx)) = crate::tests::game() else { return };
        let texts: Vec<_> = crate::lang::tables(&ctx, &root, "american").unwrap().into_values().flatten().collect();
        let start = |s: &str| s.to_uppercase().replace('Ü', "U").replace('Ö', "O").chars().take(2).collect::<String>();
        for m in MAKES {
            let t = &texts.iter().find(|t| t.0 == joaat(m)).unwrap_or_else(|| panic!("{m} has no text")).1;
            println!("{m}: {t}");
            assert_eq!(start(t), start(m), "{m}");
        }
    }

    /// Every field `gta5 handling` writes, on a copy of every car of the game: each is in the changed file or named as left out.
    /// Nothing is written into the game's folder.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_stock_car_takes_the_handling_values() {
        let fields = ["fMass", "fDriveBiasFront", "fSteeringLock", "fBrakeForce", "fBrakeBiasFront", "fHandBrakeForce", "fTractionBiasFront", "fLowSpeedTractionLossMult", "fInitialDriveMaxFlatVel", "fSuspensionUpperLimit", "fSuspensionLowerLimit", "fSuspensionRaise"];
        let values: String = fields.iter().map(|f| format!("<{f} value=\"0.5\" />")).collect();
        let meta = format!("<M><Item type=\"CHandlingData\"><handlingName>x</handlingName>{values}</Item></M>");
        let types = [MASS[0], STEERING[0], SPEED[0], "_0xC746F5ED"];
        let of = |game: &newcar::Game, car: &str, d: &Path| {
            let donor = game.donor(car).unwrap();
            let bare = newcar::handling_patch(&donor.handling, car, &newcar::handling_name(&donor).unwrap(), &[], "vrnew").unwrap();
            let own: Vec<_> = types.iter().filter(|t| bare["patches"][0]["add"].as_str().unwrap().contains(&format!("type=\"{t}\""))).collect();
            let mut h = gta5::handling(&meta, None, "vrnew").unwrap();
            fit(&mut h, &donor, "vrnew").unwrap();
            let mut p = newcar::handling_patch(&donor.handling, car, &newcar::handling_name(&donor).unwrap(), &h.records, "vrnew").unwrap();
            p["patches"].as_array_mut().unwrap().extend(h.patch["patches"].as_array().unwrap().iter().cloned());
            let x = installed(&donor.handling, &serde_json::to_vec(&p).unwrap(), d);
            let ops = h.patch["patches"].as_array().unwrap();
            assert!(ops.iter().all(|o| crate::patch::finds(&x, o["xpath"].as_str().unwrap()).unwrap()), "{car}");
            assert_eq!(h.done.len() + h.left.len(), fields.len(), "{car}");
            let new = &records(&x, "vrnew")[0];
            assert!(h.records.iter().all(|r| new.iter().any(|n| n.0 == *r)), "{car}");
            if own.len() < types.len() || ["banshee", "zion2", "stanier", "boxville", "double"].contains(&car) {
                println!("{car}: own {own:?}, now {} records", new.len());
            }
            (own.len() < types.len(), h.left.into_iter().map(|l| l.0).collect::<Vec<_>>())
        };
        // each half of the cars on its own thread, with a game folder of its own
        let half = |k: usize| {
            let (root, mut ctx) = crate::tests::game()?;
            // the archives inside others are found by their names
            ctx.names = vicerpf_core::names::Names::load(vicerpf_core::names::Names::default_path()).unwrap();
            let game = newcar::Game::open(&ctx, &root).unwrap();
            let d = folder(&format!("every{k}"));
            let cars = game.cars().unwrap().into_iter().skip(k).step_by(2);
            let all: Vec<_> = cars.map(|car| (std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| of(&game, &car, &d))), car)).map(|(r, car)| {
                if r.is_err() {
                    println!("{car}: FAILS");
                }
                (car, r.ok())
            }).collect();
            let _ = std::fs::remove_dir_all(d);
            Some(all)
        };
        let all = std::thread::scope(|s| {
            let other = s.spawn(|| half(1));
            let mut all = half(0)?;
            all.extend(other.join().unwrap()?);
            Some(all)
        });
        let Some(all) = all else { return };
        let (mut left, mut filled, mut bad) = (std::collections::BTreeMap::<String, Vec<String>>::new(), 0, Vec::new());
        let n = all.len();
        for (car, r) in all {
            let Some((lacks, l)) = r else {
                bad.push(car);
                continue;
            };
            filled += lacks as usize;
            l.into_iter().for_each(|f| left.entry(f).or_default().push(car.clone()));
        }
        println!("{} of {n} cars take the values, {filled} of them lack one of the four records", n - bad.len());
        for (f, cars) in left {
            println!("{f} left out on {}: {}", cars.len(), cars.join(" "));
        }
        assert!(bad.is_empty(), "{bad:?}");
    }

    /// The car's `.yft` files are found wherever they are, in small or capital letters, and nothing is guessed.
    #[test]
    fn the_cars_own_models_are_found() {
        let d = folder("yft");
        let put = |f: &str| {
            let p = f.split('/').fold(d.clone(), |p, part| p.join(part));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
            p
        };
        put("data/vehicles.meta");
        put("stream/other.yft");
        put("stream/vrcar.ytd");
        has(why(yfts(&d, "vrCar")), &["no vrCar.yft in it", "OpenIV", "--body"]);
        let hi = put("stream/hi/vrcar_hi.yft");
        // the more detailed model alone is not the car
        has(why(yfts(&d, "vrCar")), &["no vrCar.yft in it"]);
        let car = put("stream/VRCAR.YFT");
        assert_eq!(yfts(&d, "vrCar").unwrap(), (car.clone(), Some(hi.clone())));
        std::fs::remove_file(&hi).unwrap();
        assert_eq!(yfts(&d, "vrCar").unwrap(), (car.clone(), None));
        let two = put("again/vrcar.yft");
        has(why(yfts(&d, "vrCar")), &["have the same name", &car.display().to_string(), &two.display().to_string()]);
        let _ = std::fs::remove_dir_all(d);
    }

    /// Each converted file goes to the donor's model of the same level, whatever their order.
    #[test]
    fn a_converted_body_goes_to_its_level() {
        let models = with_body(&[], false).models;
        let file = |n: u8| crate::carwrite::to_sized(&[n; 32], 16);
        let out = bodies(vec![("_hi", file(3)), ("_mid", file(2)), ("", file(1))], &models).unwrap();
        for ((rest, d), (level, n)) in out.iter().zip([(".zft", 1), ("_mid.zft", 2), ("_hi.zft", 3)]) {
            assert_eq!(rest, level);
            assert_eq!(resource_file(d.clone()), (Some(16), vec![n; 32]));
        }
        has(why(bodies(vec![("", file(1))], &models)), &["no body for _mid.zft"]);
        has(why(bodies(vec![("", vec![0; 40]), ("_mid", file(2)), ("_hi", file(3))], &models)), &["does not read back"]);
    }
}
