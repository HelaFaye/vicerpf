//! vicerpf: list and extract GTA VI (Xbox Series 1.0.2.1) RPF9 archives.
//!
//! Paths name an archive on disk, then entries inside it, through nested archives:
//! `levels.rpf/vehicles.rpf/picador.zft`. Archives hold only hashes of names; names come from a local
//! list built from the user's own copy (`vicerpf names build`), and unnamed entries show as 16 hex digits.

mod addon;
mod audiosettings;
mod awc;
mod bound;
mod carbody;
mod carcage;
mod carplates;
mod carwheels;
mod carwrite;
mod catalog;
mod animdict;
mod clip;
mod cloth;
mod motion;
mod map;
mod convert;
mod dav;
mod decompile;
mod face;
mod faceshape;
mod fitlevels;
mod foreign;
mod farthin;
mod freespace;
mod fxdb;
mod gta5;
mod handling;
mod gta5files;
mod gta5mod;
mod gta5prop;
mod gta5texts;
mod groundcut;
mod gui;
mod hashtool;
mod heightmap;
mod interior;
mod lang;
mod levels;
mod launcher;
mod lights;
mod live;
mod mapmod;
mod maprows;
mod mcp;

/// Set while stdout carries a protocol (`vicerpf mcp`): what writes says nothing there.
static QUIET: AtomicBool = AtomicBool::new(false);

fn quiet() -> bool {
    QUIET.load(Ordering::Relaxed)
}
mod fragment;
mod framefilter;
mod graph;
mod jointlimit;
mod modpack;
mod menu;
mod movenet;
mod matcher;
mod model;
mod modeledit;
mod mods;
mod natives;
mod navmesh;
mod newcar;
mod newclip;
mod newped;
mod package;
mod particles;
mod patch;
mod pedfit;
mod pedhair;
mod pedmod;
mod pedpicture;
mod pedwrite;
mod place;
mod plainground;
mod plugins;
mod psin;
mod pso;
mod raytrace;
mod rbf;
mod refs;
mod rig;
mod rooms;
mod said;
mod script;
mod search;
mod sound;
mod surfacemask;
mod tables;
mod texlabels;
mod texttable;
mod texture;
mod thin;
mod things;
mod ttpf;
mod tui;
mod unconvert;
mod unpack;
mod update;
mod vehicle;
mod water;
mod world;
mod ydd;
mod ydr;
mod yft;
mod ymap;
mod ytd;
mod zasd;
mod zbn;

use vicerpf_core::{exe, hash, names, rpf, verify, write};

use anyhow::{bail, ensure, Context, Result};
use clap::{Parser, Subcommand};
use exe::Exe;
use names::Names;
use rayon::prelude::*;
use rpf::{Archive, Entry};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Parser)]
#[command(version, about = "List, extract, convert, verify and rebuild GTA VI RPF9 archives")]
struct Cli {
    /// The game executable the keys are read from (default: the game's executable above the archive)
    #[arg(long, global = true)]
    exe: Option<PathBuf>,
    /// The name list (default: VICERPF_NAMES, else names.txt in the vicerpf data folder)
    #[arg(long, global = true)]
    names: Option<PathBuf>,
    /// Output JSON: one object per line for lists, one object for summaries
    #[arg(long, global = true)]
    json: bool,
    /// The layer the game runs under, for the default mods folder: victory (the default), larp, darner or vodka
    #[arg(long, global = true, value_enum)]
    layer: Option<mods::Layer>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum CarCmd {
    /// Write a mod that adds one of the game's cars again under a new name, with its own handling, class and shown
    /// name and the same models, sound and parts; every car of the game stays as it is
    Copy {
        /// The car to copy, by its model name (banshee)
        car: String,
        /// The new car's name: 1 to 15 of a-z, 0-9 and _
        name: String,
        /// The game folder
        #[arg(long)]
        game: PathBuf,
        /// The mod folder to write, for `mod install`: a new one, or an empty one
        #[arg(short, long)]
        out: PathBuf,
        /// The name players see (default: the new car's name)
        #[arg(long)]
        shown: Option<String>,
        /// The mods folder whose mods may not have the new name (default: the --layer's, as for `mod install`)
        #[arg(long, value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum Gta5Cmd {
    /// Every file in a mod, with its kind, size and resource version, and where an .oiv package puts it
    Ls {
        /// An .oiv package, an .rpf archive that isn't encrypted, a folder, or a single file
        path: PathBuf,
    },
    /// The cars of a GTA V handling.meta as a mod for the GTA VI cars of the same name, or one car's for the car --to names
    Handling {
        /// The handling.meta
        meta: PathBuf,
        /// The GTA VI car that gets one car's values, by its handling name (banshee)
        #[arg(long, conflicts_with = "game")]
        to: Option<String>,
        /// With --to: the car in the handling.meta, when it has more than one
        #[arg(long, requires = "to", conflicts_with = "game")]
        car: Option<String>,
        /// The game folder: converts every car that GTA VI has too. It is only read
        #[arg(long)]
        game: Option<PathBuf>,
        /// With --game: only cars with the same name in both games, no guesses from names that are alike
        #[arg(long, conflicts_with = "to")]
        exact: bool,
        /// With --game: this GTA V car goes on this GTA VI car (dominator2=dominator7); give it once for each pair
        #[arg(long, value_name = "NAME=GTA6NAME", conflicts_with = "to")]
        pair: Vec<String>,
        /// The mod folder to write, for `mod init` and `mod pack`
        #[arg(short, long)]
        out: PathBuf,
    },
    /// A GTA V model (.ydr) as a .glb, with the diffuse textures and normal maps that are inside it. For a
    /// prop or a piece of a building, not a ped or a car: one with bones stands still. What is not converted is listed
    Model {
        /// The .ydr
        ydr: PathBuf,
        /// The .glb to write
        #[arg(short, long)]
        out: PathBuf,
        /// Also write the collision inside it to this .glb, its triangles only
        #[arg(long)]
        collision: Option<PathBuf>,
    },
    /// A GTA V car (.yft) as a .glb: its body on its bones, each wheel in its place, every level, and the doors and extras
    /// by name. Most cars have their textures in a .ytd, and the ones inside the .yft come with it. What is not converted
    /// is listed
    Car {
        /// The .yft
        yft: PathBuf,
        /// The car's _hi.yft, which has the most detailed level
        #[arg(long)]
        hi: Option<PathBuf>,
        /// The .glb to write
        #[arg(short, long)]
        out: PathBuf,
    },
    /// A GTA V car's or motorbike's body on a stock GTA VI one, the donor: its _hi, _mid and far files, for a mod's stream
    /// folder. The donor keeps its materials and the collision of its body. A car's wheels go where the car has them, in
    /// the car's sizes, and a bike's stay. What is left out and what will look wrong is listed
    Body {
        /// The .yft
        yft: PathBuf,
        /// The car's _hi.yft, which has the most detailed level
        #[arg(long)]
        hi: Option<PathBuf>,
        /// banshee, zion2, feroci (for a car with four doors) or boxville (for a van), or double for a motorbike. Without
        /// it vicerpf picks the double for a bike, the feroci for a car with rear doors, and the banshee or zion2 for any
        /// other car, whichever has the closer wheelbase
        #[arg(long)]
        donor: Option<String>,
        /// The game folder, where the donor's files are read
        #[arg(long)]
        game: PathBuf,
        /// The name of the files, for a car added next to the donor. Without it they replace the donor
        #[arg(long)]
        name: Option<String>,
        /// The folder to write the three files in
        #[arg(short, long)]
        out: PathBuf,
    },
    /// Puts the shape of a static GTA V model (.ydr) in the place of a stock GTA VI prop, as a mod folder for `mod pack`.
    /// The prop keeps its own textures, collision and draw distance
    Prop {
        /// The .ydr
        ydr: PathBuf,
        /// The game folder
        #[arg(long)]
        game: PathBuf,
        /// The prop that gets the shape, by its path in the game folder (levels.rpf/.../<prop>.zdr); it has to have one part
        #[arg(long)]
        into: String,
        /// The mod folder to write
        #[arg(short, long)]
        out: PathBuf,
    },
    /// A GTA V ped's body in a part of a GTA VI ped, moved onto that ped's bones and weighted to them, so that it walks
    /// with the game's animations. All of it goes in one place of the donor's part, and the rest of the part is emptied
    Ped {
        /// The .ydd
        ydd: PathBuf,
        /// The ped's .yft, which has the bones. Without it vicerpf takes the .yft of the same name next to the .ydd
        #[arg(long)]
        yft: Option<PathBuf>,
        /// The part of the GTA VI ped that is written over, a .zdd from `cat --loose`
        #[arg(long)]
        donor: PathBuf,
        /// The skeleton of the GTA VI ped, a .zft from `cat --loose`
        #[arg(long)]
        skeleton: PathBuf,
        /// Another part the GTA VI ped wears, written with nothing in it next to --out under its own name; can be given
        /// more than once
        #[arg(long)]
        empty: Vec<PathBuf>,
        /// Writes the ped's textures as one PNG of 1024 x 1024 for the donor's colour picture, and puts the body's texture
        /// coordinates on it
        #[arg(long)]
        picture: Option<PathBuf>,
        /// The ped's textures, for --picture. Without it vicerpf takes the .ytd of the same name next to the .ydd
        #[arg(long, requires = "picture")]
        ytd: Option<PathBuf>,
        /// The .zdd to write
        #[arg(short, long)]
        out: PathBuf,
    },
    /// A GTA V ped as one more ped of GTA VI, under its own name: its body goes on the bones of one of the game's peds, so
    /// it walks with the game's animations, and no ped of the game changes
    AddonPed {
        /// The ped mod as you downloaded it: a .zip, an .oiv, a dlc.rpf, a folder with any of them in it, or the ped's .ydd
        /// with its .ytd and .yft beside it
        ped: PathBuf,
        /// Which ped of the mod, when it has more than one: the name the error lists
        #[arg(long)]
        pick: Option<String>,
        /// Every ped of the mod, each under its own name; the ones that can't be made are listed
        #[arg(long, conflicts_with_all = ["pick", "name", "wear", "yft", "ytd"])]
        all: bool,
        /// The game's ped to build it on: its bones, walk and voice. Any ped with the right build, man or woman (default: a
        /// woman of the game when the mod's name for the ped says so, like a_f_y_beach_01, else cs_ricardo_diaz)
        #[arg(long)]
        to: Option<String>,
        /// The new ped's name: 1 to 24 of a to z, 0 to 9 and _ (default: its name in the mod)
        #[arg(long)]
        name: Option<String>,
        /// A part for the ped to wear, like uppr_003_u, for a ped with a choice of them; can be given more than once.
        /// Without it the lowest number of each kind is taken that goes with the rest
        #[arg(long)]
        wear: Vec<String>,
        /// The ped's .yft, which has the bones (default: the one of the same name next to the .ydd)
        #[arg(long)]
        yft: Option<PathBuf>,
        /// The ped's textures (default: the .ytd of the same name next to the .ydd)
        #[arg(long)]
        ytd: Option<PathBuf>,
        /// The game folder
        #[arg(long)]
        game: PathBuf,
        /// The folder to write; one with peds this command or `ped copy` wrote gets the ped added to it
        #[arg(short, long)]
        out: PathBuf,
        /// Also put it in your mods folder, ready to play. Close the game first
        #[arg(long)]
        install: bool,
        /// The mods folder for --install (default: the --layer's, as for `mod install`)
        #[arg(long, requires = "install", value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
    },
    /// A GTA V mod as you downloaded it, made into mods for GTA VI: vicerpf finds the cars, peds, map or handling in it and makes
    /// a folder for each. Cars and peds come in under names of their own, and handling changes the cars the game has
    Convert {
        /// The mod: a .zip, .rar, .7z, .oiv or .rpf, or a folder. A car's files have to be in one folder
        #[arg(value_name = "MOD")]
        from: PathBuf,
        /// Which one of the mod, by the name the command lists; can be given more than once (default: all of them)
        #[arg(long)]
        pick: Vec<String>,
        /// What of the game to build it on: a car, or a ped (default: the best fit)
        #[arg(long)]
        to: Option<String>,
        /// Its name in the game: a to z, 0 to 9 and _, up to 15 for a car and 24 for the rest (default: its name in the mod)
        #[arg(long)]
        name: Option<String>,
        /// The name players see, for a car
        #[arg(long)]
        shown: Option<String>,
        /// A car's body colour, as RRGGBB (default: the game car's)
        #[arg(long, value_parser = addon::colour)]
        colour: Option<u32>,
        /// Where a map goes: x,y,z (default: an open lawn)
        #[arg(long, value_parser = place::spot, allow_hyphen_values = true)]
        at: Option<[f32; 3]>,
        /// Degrees to turn a map, anticlockwise seen from above
        #[arg(long, value_parser = place::degrees, allow_hyphen_values = true)]
        turn: Option<f32>,
        /// Hang no lamps in a map
        #[arg(long)]
        no_lamps: bool,
        /// The game folder
        #[arg(long)]
        game: PathBuf,
        /// The folder to write them in: a new one, or an empty one
        #[arg(short, long)]
        out: PathBuf,
        /// Your mods folder: the new names keep clear of what is in it (default: the --layer's, as for `mod install`)
        #[arg(long, value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
    },
    /// A GTA V map mod as one more place in GTA VI: its models under names of their own, its collision and its maps, in one
    /// pack at a spot you choose. No model of the game changes
    AddonMap {
        /// The folder with the mod's .ymap, .ytyp, .ydr, .yft, .ytd and .ybn files, taken out of its .rpf
        folder: PathBuf,
        /// The game folder
        #[arg(long)]
        game: PathBuf,
        /// A folder with files you exported from your own GTA V (.ydr, .ytyp, .ytd, .ybn and gtxd.meta or gtxd.ymt), for the models,
        /// pictures and collision that the mod uses and does not have. Only the ones it needs are taken
        #[arg(long)]
        gta5: Option<PathBuf>,
        /// The new map's name, which every new file starts with: 1 to 24 of a to z, 0 to 9 and _
        #[arg(long)]
        name: String,
        /// Where it goes: x,y,z
        #[arg(long, value_parser = place::spot, allow_hyphen_values = true)]
        at: [f32; 3],
        /// The point of the GTA V map that lands on --at, x,y,z; without it the middle of the map, at its lowest height
        #[arg(long, value_parser = place::spot, allow_hyphen_values = true)]
        from: Option<[f32; 3]>,
        /// Degrees to turn it, anticlockwise seen from above
        #[arg(long, default_value_t = 0.0, value_parser = place::degrees, allow_hyphen_values = true)]
        turn: f32,
        /// A folder or file of the mod to leave out, by its name, such as changed copies of GTA V's own maps. Can be given
        /// more than once
        #[arg(long)]
        skip: Vec<String>,
        /// Hang one of the game's ceiling lamps here, x,y,z in GTA VI, for a room that is dark. Can be given more than once
        #[arg(long, value_parser = place::spot, allow_hyphen_values = true)]
        lamp: Vec<[f32; 3]>,
        /// Hang no lamps. Without this and --lamp, one hangs at each light of the mod that is right under a
        /// ceiling of its own model, and more in rooms that are still dark
        #[arg(long, conflicts_with = "lamp")]
        no_lamps: bool,
        /// Keep all of the mod's ground. Without this only what is within about 1 m of its models goes in, and yards
        /// with this ground on most sides
        #[arg(long)]
        whole_ground: bool,
        /// The new folder to write, not in the game folder
        #[arg(short, long)]
        out: PathBuf,
    },
    /// GTA V collision (a .ybn, or what is inside a .ydr or .yft) as GTA VI's (.zbn): triangles, boxes, spheres, capsules and
    /// cylinders, with their materials
    Collision {
        /// The .ybn, or a .ydr or .yft with collision inside
        file: PathBuf,
        /// A GTA VI model (.zdr, from `vicerpf cat --loose` or a sized resource file) to put the collision inside, as a
        /// placed prop has it; -o is then the .zdr to write
        #[arg(long)]
        into: Option<PathBuf>,
        /// The .zbn to write
        #[arg(short, long)]
        out: PathBuf,
        /// Moves it: the point of the GTA V map that lands on --at, x,y,z. `gta5 place` prints the one it used. For the
        /// collision in a .ydr it's 0,0,0, the model's own zero point
        #[arg(long, value_parser = place::spot, allow_hyphen_values = true, requires = "at")]
        from: Option<[f32; 3]>,
        /// Where that point goes: x,y,z
        #[arg(long, value_parser = place::spot, allow_hyphen_values = true, requires = "from")]
        at: Option<[f32; 3]>,
        /// Degrees to turn it about that point, anticlockwise seen from above
        #[arg(long, default_value_t = 0.0, value_parser = place::degrees, allow_hyphen_values = true, requires = "at")]
        turn: f32,
    },
    /// What a GTA V map file places (.ymap), or what a .ytyp describes: models and interiors
    Map {
        /// The .ymap and .ytyp files
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// GTA V map files (.ymap and .ytyp) as GTA VI's (.zmap, .ztyp and .zmt), at a new spot: models, and interiors with
    /// their rooms and portals. What is left out is listed
    Place {
        /// The .ymap and .ytyp files, in the folder with the models: the names come from the files there
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// The game folder: the new files start from small ones of the game
        #[arg(long)]
        game: PathBuf,
        /// The name of the new files: a to z, 0 to 9 and _. Pick one the game doesn't have: that isn't checked
        #[arg(long)]
        name: String,
        /// Where it goes: x,y,z
        #[arg(long, value_parser = place::spot, allow_hyphen_values = true)]
        at: [f32; 3],
        /// The point of the GTA V map that lands on --at, x,y,z; without it the middle of the map, at its lowest height
        #[arg(long, value_parser = place::spot, allow_hyphen_values = true)]
        from: Option<[f32; 3]>,
        /// Degrees to turn it, anticlockwise seen from above
        #[arg(long, default_value_t = 0.0, value_parser = place::degrees, allow_hyphen_values = true)]
        turn: f32,
        /// The folder to write the files to, not in the game folder
        #[arg(short, long)]
        out: PathBuf,
    },
    /// A GTA V texture dictionary (.ytd) as a GTA VI one (.ztd), or with --map its textures for GTA VI's texture stores,
    /// where a car's body textures are; textures GTA VI has no match for are listed
    Textures {
        /// The .ytd, or a .ydr or .yft with textures inside
        ytd: PathBuf,
        /// The .ztd to write: at its place in a mod folder, `mod pack` puts it in the archive. With --map: the mod folder
        #[arg(short, long)]
        out: PathBuf,
        /// A text file that says which texture replaces which, one a line: GTA V name, GTA VI name (or its 16 hex digits)
        #[arg(long, requires = "game")]
        map: Option<PathBuf>,
        /// With --map: the game folder, where the store of each texture is looked up
        #[arg(long, requires = "map")]
        game: Option<PathBuf>,
    },
    /// Write a mod that adds a GTA V add-on car or motorbike as a new one: its converted body, its own handling and the values of its
    /// vehicles.meta, on a copy of one of the game's cars, which lends its seats, wheels, parts and sound. A mod that replaces a
    /// car has only the body, so everything else is the game car's
    Addon {
        /// The car's folder, with its .yft and .meta files anywhere in it
        dir: PathBuf,
        /// The game's car to build it on, by its model name: one of about the same size and doors, without a folding roof (banshee), and double for a motorbike
        #[arg(long)]
        to: String,
        /// A folder with three models you converted yourself (`mycar.zft`, `mycar_mid.zft`, `mycar_hi.zft`). Without it the
        /// car's own .yft files are converted, and --to is banshee, feroci for a car with four doors, boxville for a van, or double for
        /// a motorbike
        #[arg(long)]
        body: Option<PathBuf>,
        /// The car in the folder, by its model name, when it has more than one
        #[arg(long)]
        car: Option<String>,
        /// The new car's name: 1 to 15 of a-z, 0-9 and _ (default: its model name)
        #[arg(long)]
        name: Option<String>,
        /// The name players see (default: the new car's name)
        #[arg(long)]
        shown: Option<String>,
        /// The body colour, as RRGGBB (default: the game car's)
        #[arg(long, value_parser = addon::colour)]
        colour: Option<u32>,
        /// The game folder
        #[arg(long)]
        game: PathBuf,
        /// The mod folder to write, for `mod install`: a new one, or an empty one
        #[arg(short, long)]
        out: PathBuf,
        /// The mods folder whose mods may not have the new name (default: the --layer's, as for `mod install`)
        #[arg(long, value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum TextureCmd {
    /// The stored bytes of an Xbox texture with a PNG at level 0 and every other level made from it (block
    /// compression and tiling included), as `replace` writes them into an archive: for a tool that writes a texture
    /// into the running game. Its size, format and layout come from the texture object's header as it is in memory
    Encode {
        /// The PNG, at the texture's size
        image: PathBuf,
        /// The texture object's bytes from its start, at least 0x48 (width +0x38, height +0x3A, format code +0x3F,
        /// tile mode +0x40, levels +0x42, stored size u32 +0x08 times u16 +0x0C & 0xFFF)
        #[arg(long, required_unless_present = "store")]
        header: Option<PathBuf>,
        /// Instead of --header: a texture store (.ttpf); with --key, -o is a folder that gets each of the texture's
        /// chunks inflated, as <file offset>.bin, and chunks.json
        #[arg(long, requires = "key", conflicts_with_all = ["header", "stored"])]
        store: Option<PathBuf>,
        /// With --store: the texture's key, 16 hex digits or its name, as `convert` names it
        #[arg(long)]
        key: Option<String>,
        /// The texture's current stored bytes: what the image leaves alone keeps them; without it, zeros
        #[arg(long)]
        stored: Option<PathBuf>,
        /// Where the stored bytes go; - writes them to standard output and nothing else
        #[arg(short, long)]
        out: PathBuf,
    },
    /// The chunks of a store's texture as the game reads them: each one's file offset, stored size, codec (stored,
    /// zlib or bcpack), the size it inflates to and the levels it holds; with --offset, the texture and chunk that
    /// hold a file offset
    Chunks {
        /// The texture store (.ttpf)
        store: PathBuf,
        /// The texture's key: 16 hex digits or its name
        #[arg(required_unless_present = "offset")]
        key: Option<String>,
        /// A file offset (0x hex or decimal), instead of a key
        #[arg(long)]
        offset: Option<String>,
    },
}

#[derive(Subcommand)]
enum LangCmd {
    /// Write every text table of a language (data.rpf/data/lang/<language>_final.rpf) as one PO file:
    /// msgctxt <table>/0x<label hash>, msgid the --source language's text, msgstr this language's
    Export {
        /// The game folder
        game: PathBuf,
        /// The language: american, german, chinesesimp, ... (its archive's name without _final.rpf)
        language: String,
        /// The PO file to write
        #[arg(short, long)]
        out: PathBuf,
        /// The language whose texts go in msgid, for the translator to read (default: the language itself)
        #[arg(long)]
        source: Option<String>,
        /// Write over a file that is there (without it, that is an error)
        #[arg(long)]
        overwrite: bool,
    },
    /// Make a mod folder of the texts a PO file (from `lang export`) changes: one JSON a table, as
    /// `convert` writes them, for `mod init`, `mod pack` and `mod install`
    Import {
        /// The game folder
        game: PathBuf,
        /// The PO file
        po: PathBuf,
        /// The mod folder to write into
        #[arg(short, long)]
        out: PathBuf,
        /// Write over tables that are there with other contents (without it, that is an error)
        #[arg(long)]
        overwrite: bool,
    },
}

#[derive(Subcommand)]
enum Cmd {
    /// Header and table-of-contents summary of an archive
    Info { path: String },
    /// List the entries of an archive
    Ls {
        path: String,
        /// Also list inside nested archives
        #[arg(short, long)]
        recursive: bool,
        /// Sizes, location and how each entry is stored
        #[arg(short, long)]
        long: bool,
    },
    /// Convert entries to formats other tools read: PSIN and RBF0 files (menu and HUD layouts) and other PSO resources to XML, text tables to JSON, textures to PNG/DDS (also loose .ttpf stores), AWC audio to Ogg Opus (PCM sounds and impulse responses to WAV, XMA2 sounds to XMA), models to glTF, menus to SWF
    Convert {
        /// An entry, or an archive (all its entries)
        path: String,
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
        /// Also inside nested archives
        #[arg(short, long)]
        recursive: bool,
        /// Write each texture as DDS, with all its levels, instead of PNG (a format without a PNG form
        /// always is: BC2, BC6H and the floats DXGI 10 and 41). `mod pack` takes it back as it is
        #[arg(long)]
        dds: bool,
        /// Write each Opus sound as a 16-bit WAV at 48 kHz instead of Ogg Opus (PCM sounds are WAV
        /// anyway). `mod pack` takes a WAV, Ogg Vorbis, FLAC or MP3 back and encodes it as the sound is held
        #[arg(long)]
        wav: bool,
        /// Write over files that are there with other contents (without it they stay as they are, each
        /// is named, and the command ends with an error)
        #[arg(long)]
        overwrite: bool,
        /// Write the models of the archive whose name matches (* and ?) into one glTF, named after
        /// the pattern, on the bones of --skeleton: a ped's parts ("cs_name_*+hi.zdd") as one model
        /// with one armature. Give it several times to pick the parts (head, shirt, trousers, ...);
        /// "<archive>/<pattern>" takes parts of another archive (the arms of metapeds_hand.rpf); a
        /// pattern that matches no model is an error. A part whose shaders name no base colour gets
        /// a stand-in: the one a kit lists for it (a skin tone), else its texture set's albedo
        /// (<set>_c0_000_ab), not the colours the game composes
        #[arg(long, value_name = "PATTERN", requires = "skeleton", conflicts_with_all = ["recursive", "dds"])]
        join: Vec<String>,
        /// With --join: the entry that holds the skeleton, by its full path. A ped's is a fragment
        /// (.zft) of metaped_fragments.rpf; a part's bones meet its bones by the hash of their name
        #[arg(long, value_name = "ENTRY", requires = "join")]
        skeleton: Option<String>,
        /// An animation clip (a .zcd or .zad entry, by its full path) to add to each model written, as a glTF animation:
        /// the bone rotations and translations of the bones the model has (a ped's walk on its skeleton).
        /// A .zcd with several clips gives all of its animations; <file>.zcd/<clip> gives what that one clip shows (since 0.19.0)
        #[arg(long, value_name = "ENTRY")]
        clip: Option<String>,
        /// Add the expressions of a ped's head to its model as shape keys (glTF morph targets): `expression 0` and on,
        /// one for each weight the game gives a face. With --join the head of the whole ped gets them
        #[arg(long)]
        face: bool,
    },
    /// A script program (a .zscript entry) as C-like text, to standard output: its functions with if/else,
    /// loops and switches, natives by name (VICERPF_NATIVES), calls into other programs by their program's name.
    /// It reads every program of the entry's archive (calls, types and vtables come from the others), which takes
    /// a few seconds. A function whose stack effects are not all known comes out as its listing
    Script {
        /// The program, by its full path (.../story000_script.rpf/<nested>.rpf/<name>.zscript)
        path: String,
        /// Only the function that starts at this code offset (f_1a2b or 0x1a2b)
        #[arg(long)]
        function: Option<String>,
    },
    /// Write an archive's header and table of contents, decrypted, to standard output (for a hex
    /// editor: docs/rpf9.hexpat is an ImHex pattern for it)
    Toc { path: String },
    /// Write one entry, decoded, to standard output
    Cat {
        path: String,
        /// The stored bytes, not decrypted or decompressed
        #[arg(long)]
        raw: bool,
        /// A resource (a model, a texture dictionary) as a loose streamed file for the mod loader: the
        /// decoded entry under its 16-byte RSC8 header (loose\<mod>\stream\<file> in the mods folder)
        #[arg(long, conflicts_with = "raw")]
        loose: bool,
    },
    /// Extract entries, decoded, into a folder (named entries go to their own paths)
    Extract {
        path: String,
        /// Output folder
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
        /// Only entries whose name matches (* and ?)
        #[arg(short, long, default_value = "*")]
        pattern: String,
        /// Extract the contents of nested archives instead of the archives themselves
        #[arg(short, long)]
        recursive: bool,
        /// Write over files that are there with other contents (without it they stay as they are, each
        /// is named, and the command ends with an error)
        #[arg(long)]
        overwrite: bool,
    },
    /// Search every archive under a folder (nested ones included) for entries matching a pattern;
    /// instant once `index` has been run
    Find { dir: PathBuf, pattern: String },
    /// Browse a package or an archive in the terminal: folders and archives, a preview of each entry,
    /// a filter (/), and marked entries (Space) extracted with x
    Tui {
        /// A game folder or one archive
        path: PathBuf,
        /// Where x extracts to
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
        /// x writes over files that are there with other contents (without it they stay as they are and
        /// count as failed)
        #[arg(long)]
        overwrite: bool,
    },
    /// Serve the package as a read-only WebDAV share: archives are folders, entries files decoded when
    /// read. Map it as a drive (Windows: net use V: http://127.0.0.1:8090/) or open it in a file manager
    Mount {
        dir: PathBuf,
        #[arg(long, default_value_t = 8090)]
        port: u16,
    },
    /// Serve the package to AI agents over the Model Context Protocol (stdio): list, info, read, find,
    /// convert, refs and hash tools; with --out (outside the game folder) also extract, convert's `out`, check, pack
    /// and patch, which read and write only below that folder
    Mcp {
        dir: PathBuf,
        /// The folder the agent may write below (made when it is first written to); without it the agent can write nothing
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Save a list of every entry of the package, which `find` then searches instead of the archives
    Index { dir: PathBuf },
    /// Entries whose decoded contents contain a string
    Grep {
        /// A folder of archives, or one archive
        path: PathBuf,
        pattern: String,
        /// ASCII case-insensitive
        #[arg(short, long)]
        ignore_case: bool,
        /// Skip entries larger than this many MB
        #[arg(long, default_value_t = 64)]
        max_mb: u64,
    },
    /// Entries added, removed and changed between two builds (folders) or two archives, by name; an
    /// entry has changed when its digest or size has, so no data is read
    Diff {
        old: PathBuf,
        new: PathBuf,
        /// Also write the changes as a Markdown changelog (per archive and type, then every entry)
        #[arg(long)]
        changelog: Option<PathBuf>,
        /// Write over a --changelog file that is there already (without it that is an error)
        #[arg(long)]
        overwrite: bool,
        /// Also name the installed mods (in this mods folder, or the default one with an empty value)
        /// that change entries the new build changed or removed: they need checking and `mod redeploy`
        #[arg(long, num_args = 0..=1, default_missing_value = "", value_parser = mods::folder_or_usual())]
        mods: Option<PathBuf>,
        /// Compare what the builds hold instead of their entries: vehicles, weapons, clothing and other items,
        /// text labels and natives (two game folders; Xbox against PS5 works)
        #[arg(long)]
        things: bool,
    },
    /// Write a copy of an archive with one entry's contents replaced (nested archives included)
    Replace {
        /// The entry: archive.rpf/inner.rpf/name.ext
        path: String,
        /// Its new contents
        file: PathBuf,
        /// The archive to write (a copy of the outermost archive)
        #[arg(short, long)]
        out: PathBuf,
        /// Write over an archive that is there already (without it that is an error)
        #[arg(long)]
        overwrite: bool,
    },
    /// Write a copy of an archive with an entry taken out (nested archives included)
    Delete {
        /// The entry: archive.rpf/inner.rpf/name.ext
        path: String,
        /// The archive to write (a copy of the outermost archive)
        #[arg(short, long)]
        out: PathBuf,
        /// Write over an archive that is there already (without it that is an error)
        #[arg(long)]
        overwrite: bool,
    },
    /// Write a copy of an archive with an entry renamed: it keeps its contents
    Rename {
        /// The entry: archive.rpf/inner.rpf/name.ext
        path: String,
        /// Its new name, with its extension (`setup2.xml`, `foo.zmt`): it stays in its folder. With a folder
        /// (`data/foo.zmt`) it is the whole path in the archive, and `/foo.zmt` puts it in no folder
        name: String,
        #[arg(short, long)]
        out: PathBuf,
        /// Write over an archive that is there already (without it that is an error)
        #[arg(long)]
        overwrite: bool,
    },
    /// Write a copy of an archive with a file added (or the entry of that name replaced)
    Add {
        /// The archive (nested ones included)
        archive: String,
        /// The entry's name, with its type's extension (`data/foo.zmt`) or its own (`setup2.xml`)
        name: String,
        file: PathBuf,
        #[arg(short, long)]
        out: PathBuf,
        /// Write over an archive that is there already (without it that is an error)
        #[arg(long)]
        overwrite: bool,
        /// Take the other columns of this entry of the archive, of the same type (a stock prop's, for a new prop)
        #[arg(long)]
        like: Option<String>,
        /// The model's texture list, by name or 16-digit hash (default: the textures the model names)
        #[arg(long, value_delimiter = ',')]
        textures: Vec<String>,
    },
    /// Write a copy of an archive with every file under a folder added or replaced (their paths
    /// relative to the folder are the entry names, as `extract` writes them)
    Repack {
        archive: String,
        dir: PathBuf,
        #[arg(short, long)]
        out: PathBuf,
        /// Write over an archive that is there already (without it that is an error)
        #[arg(long)]
        overwrite: bool,
        /// The folder's files are the only entries: a new archive, laid out (columns, encryption) as `archive` is
        #[arg(long)]
        only: bool,
        /// Added entries take the other columns of this entry of `archive`, of the same type (a stock prop's, for new props)
        #[arg(long)]
        like: Option<String>,
    },
    /// Check archives: signatures, entry layout, names against their joaat, with --data that every entry
    /// decodes, with --deep also that it reads as what it is. Exits non-zero when anything fails.
    Verify {
        /// An archive (nested ones included), a folder of them, or a texture store (.ttpf)
        path: String,
        /// Also decode every entry (every texture of a store)
        #[arg(long)]
        data: bool,
        /// Also decode every entry and read each of a kind vicerpf reads (text tables, PSIN and PSO, RBF0,
        /// texture dictionaries, AWC, models) as `convert` does: about three times as long as --data
        #[arg(long)]
        deep: bool,
    },
    /// Build or inspect the name list
    Names {
        #[command(subcommand)]
        cmd: NamesCmd,
    },
    /// Which entries mention a name (as text, joaat or name64; a 32-bit hash as the joaat of the names that
    /// have it), and which an entry mentions (for a model also the textures its shaders name, every map,
    /// and where each is held); `refs <game> build` first reads the package once
    Refs {
        /// The game folder
        dir: PathBuf,
        /// A name (picador), an entry path, a name64 or a 32-bit hash (0x...); "build" builds the index
        what: String,
        /// Also list, among the names an entry uses, joaat matches and text matches of names under 6
        /// characters or shared by more than 8 entries (some are chance matches)
        #[arg(long)]
        all: bool,
        /// With build: skip entries larger than this many MB
        #[arg(long, default_value_t = 64)]
        max_mb: u64,
    },
    /// Every call of a native in the game's scripts, with its arguments: by name (with VICERPF_NATIVES,
    /// ViceHook's native table) or by its id (0x and 16 hex digits)
    RefsNative {
        /// The game folder
        dir: PathBuf,
        /// The native: NAME, NAMESPACE::NAME or its id
        native: String,
    },
    /// Entries whose path or decoded text (PSIN and RBF0 as XML, text tables, texture names, text files) holds
    /// all the words, or a "quoted phrase", each with the line that matched; `search <game> build`
    /// first builds the full-text index
    Search {
        /// The game folder
        dir: PathBuf,
        /// Words, or "build" to build the index
        #[arg(required = true)]
        query: Vec<String>,
        /// With build: skip entries larger than this many MB
        #[arg(long, default_value_t = 64)]
        max_mb: u64,
        /// With build: also index the XML of the PSO resources that are not text tables (map files,
        /// vehicle metadata ...), which are otherwise found by their path only
        #[arg(long)]
        resources: bool,
    },
    /// A whole language of the game's text tables as one PO file for translators, and back as a mod
    Lang {
        #[command(subcommand)]
        cmd: LangCmd,
    },
    /// Makes a car mod: `copy` adds one of the game's cars again under a new name
    Car {
        #[command(subcommand)]
        cmd: CarCmd,
    },
    /// Turns GTA V mods into GTA VI ones: `ls` lists what is in a mod, `model` and `car` write a .glb, and the others convert it
    Gta5 {
        #[command(subcommand)]
        cmd: Gta5Cmd,
    },
    /// A texture by itself, with no game folder: `encode` makes its stored bytes from a PNG
    Texture {
        #[command(subcommand)]
        cmd: TextureCmd,
    },
    /// The game's hashes of text: joaat (32-bit: labels, script and model names) and name64
    /// (64-bit: archive entry names, of the lowercase name without its extension). A first word `joaat`,
    /// `murmur` or `name64` followed by texts prints only that hash, one bare line per text: `hash joaat <text>...`
    Hash { texts: Vec<String> },
    /// The names whose joaat or name64 is a hash (hex, or decimal: negative for a signed joaat; eight or
    /// sixteen digits of 0 to 9 are looked up both ways), from the name list and, with --exe, the
    /// executable's strings; a hash no name has is looked up in the full-text indexes (`search build`)
    Whatis {
        #[arg(allow_negative_numbers = true)]
        hash: String,
    },
    /// Catalogs of the game's things from its metadata: `weapons` (each weapon's display name and base model),
    /// `items` (every item the game names, by kind), `peds` (the peds' base fragments by kind), `props` (every prop model
    /// by category), `interiors` (every interior, unique or instanced, with its count of models)
    Catalog {
        /// What to list: weapons, items, peds, props or interiors; export writes weapons, vehicles, peds, clothing,
        /// kits, parts, paints and shop items with stable keys (JSON and CSV) into --out; glb writes one vehicle's,
        /// weapon's, ped's or clothing item's model by its key as a .glb to make a thumbnail from (catalog glb <game> vehicle <key> -o car.glb)
        kind: String,
        /// The game folder
        dir: PathBuf,
        /// Also convert each named weapon's model (each ped, each prop, or each interior's models together) into this
        /// folder as a .glb, to make its picture from
        #[arg(long)]
        glb: Option<PathBuf>,
        /// With export: the folder for <kind>.json and <kind>.csv; with glb: the .glb file
        #[arg(long, short)]
        out: Option<PathBuf>,
        /// With glb: the kind (vehicle, weapon, ped or clothing) and the key, as catalog export gives them
        what: Vec<String>,
    },
    /// A new model in a donor prop's place: `convert`'s .glb of the donor with its vertices moved to draw MODEL (a
    /// .glb or an .obj), written to --out for `mod pack` to put back. The donor's vertex and triangle counts stay, so
    /// the donor needs at least as many triangles that share no corner as the model has triangles; the rest are
    /// folded into the model's centre
    Fit {
        /// The donor's .glb, as `convert` wrote it
        donor: PathBuf,
        /// The model to draw: a glTF binary or a Wavefront OBJ
        model: PathBuf,
        /// Where the fitted .glb goes (name it <entry>.glb in the mod folder)
        #[arg(short, long)]
        out: PathBuf,
        /// Write over a file that is there already (without it that is an error)
        #[arg(long)]
        overwrite: bool,
    },
    /// Whether a newer vicerpf is out; with your yes (or --yes) its archive for this computer, checked against the
    /// release's SHA256SUMS, saved into --out. Nothing is checked unless you run this, and nothing is replaced
    Update {
        /// Download without asking
        #[arg(long)]
        yes: bool,
        /// Where to save the archive
        #[arg(short, long, default_value = ".")]
        out: PathBuf,
    },
    /// The world map: `build` reads every map file of the package once into map.bin in the vicerpf data folder
    /// (each entity's position, archetype, map file and layer), which the desktop window's Map draws; `export`
    /// writes map.bin's entities as CSV: world x, y, z, model name and hash, layer and map file
    Map {
        /// What to do: build or export
        what: String,
        /// The game folder
        dir: PathBuf,
        /// build: write the index here instead of the data folder; export: write the CSV here instead of
        /// standard output
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// A desktop browser for the package: preview (text, hex, tables, PSIN, textures, audio), extract
    /// (drag entries out), replace (drop files on entries, textures and sounds) and build a mod
    Gui {
        /// The game folder
        dir: PathBuf,
        /// Where staged changes are kept (default: vicerpf/gui-work in the local data folder)
        #[arg(long)]
        work: Option<PathBuf>,
        /// The mods folder mods are installed into (default: the --layer's; without one, the launcher picked in the window, else VIctory's)
        #[arg(long, value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
        /// Open in the web browser instead of a window
        #[arg(long)]
        browser: bool,
        /// Only serve it (print the address; open it in any browser)
        #[arg(long)]
        serve: bool,
        /// With --serve: end when standard input closes, after a change to the mods that is under way is through
        #[arg(long, requires = "serve")]
        stop_on_stdin_close: bool,
        /// With --serve: the program that starts it asks for the launcher, so nothing goes into a mods folder before one is picked
        #[arg(long, requires = "serve")]
        ask_launcher: bool,
    },
    /// Mods for the mod loader (vicerpf_mods.dll, github.com/0x000NULL/vicerpf-modloader)
    Mod {
        #[command(subcommand)]
        cmd: ModCmd,
    },
    /// Add peds to the game under names of their own
    Ped {
        #[command(subcommand)]
        cmd: PedCmd,
    },
}

#[derive(Subcommand)]
enum PedCmd {
    /// Put the peds in a folder `ped copy` or `gta5 addon-ped` made in your mods folder. Close the game first
    Install {
        /// The game folder
        game: PathBuf,
        /// The folder with the peds (their -o)
        dir: PathBuf,
        /// The mods folder (default: the --layer's, as for `mod install`)
        #[arg(long, value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
    },
    /// Copy a ped of the game under a new name, with a body and picture of your own if you give them
    Copy {
        /// The game's folder
        game: PathBuf,
        /// The ped to copy, like cs_ricardo_diaz
        donor: String,
        /// The new ped's name: a to z, 0 to 9 and _
        name: String,
        /// The folder to write; one this command wrote gets the ped added to it
        #[arg(short, long)]
        out: PathBuf,
        /// A folder with the donor's piece at its three levels of detail, with a body of your own in them
        #[arg(long, value_name = "DIR", requires = "picture")]
        body: Option<PathBuf>,
        /// The new ped's picture: a PNG of 1024x1024, opaque
        #[arg(long, value_name = "PNG")]
        picture: Option<PathBuf>,
        /// Also put it in your mods folder, ready to play. Close the game first
        #[arg(long)]
        install: bool,
        /// The mods folder for --install (default: the --layer's, as for `mod install`)
        #[arg(long, requires = "install", value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum ModCmd {
    /// Rebuild the archives that a folder of loose files goes into (laid out like the package:
    /// common.rpf/data/version.txt, nested archives included) into the mods folder. Files as `convert`
    /// writes them go back into their entries: <entry>.xml (PSIN and RBF0 files, other PSO resources), <entry>.json (text tables,
    /// audio settings, .mrf, .zdatb, .zfd, .zft, .znv, .zpt and .zmmd files), <entry>.ztd/<texture>.png or .dds, <store>.ttpf/<texture>.png or .dds (texture stores),
    /// <entry>.opus or <entry>/<NNN_hash>.opus, or .wav for a PCM sound (AWC sounds), <entry>.glb (models: the moved vertices, normals and texture coordinates of a .glb that `convert` wrote)
    Pack {
        /// The game folder
        game: PathBuf,
        /// The loose files
        src: PathBuf,
        /// Where the rebuilt archives go: the rpf folder beside the mod loader (with --loose, a folder for the loose files)
        #[arg(short, long)]
        out: PathBuf,
        /// Write the files as the mod loader reads them loose, <mount>/<path> (common for common.rpf, platform for
        /// data.rpf, audio for audio.rpf) and g/<path> for a whole archive or texture store, nothing rebuilt in place:
        /// the data/ of a mod package with loose files (ViceHook's docs/PACKAGE.md)
        #[arg(long)]
        loose: bool,
    },
    /// Check a mod folder without writing anything: every file names an entry or a converted form
    /// of one, converted files go back (image sizes, labels, sound channels), raw files keep their
    /// entry's kind and a resource's physical block and read as its format (a file for a nested archive
    /// as an archive that passes verify's table checks). Lists every problem; exits non-zero on errors
    Check {
        /// The game folder
        game: PathBuf,
        /// The mod folder
        src: PathBuf,
        /// The mods folder it is for: also say when the mod loader is not there, or too old for a mod with its own pack
        #[arg(long, value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
    },
    /// Write a mod's manifest (vicerpf-mod.json), listing every file in the folder (but those at its top,
    /// and with --game those in no folder named as one of the game's archives or texture stores). In a manifest
    /// that is there it brings the files and the game version up to date and keeps every other field
    Init {
        /// The mod folder (files laid out as for `mod pack`)
        dir: PathBuf,
        #[arg(long)]
        name: String,
        /// The mod's version (default: 1.0)
        #[arg(long)]
        version: Option<String>,
        #[arg(long)]
        author: Option<String>,
        #[arg(long)]
        description: Option<String>,
        /// The game version it is for (default: the game folder's, from --game)
        #[arg(long)]
        build: Option<String>,
        /// The game folder, for the version
        #[arg(long)]
        game: Option<PathBuf>,
        /// The place in the load order the mod asks for (1 = first, lowest priority), which `mod install`
        /// gives it (`mod order` still moves it); without it, it goes last
        #[arg(long)]
        order: Option<u64>,
    },
    /// Install a mod (a folder with vicerpf-mod.json, or a zip of one) at the place in the load order its manifest asks
    /// for, else at the end, or upgrade it in place, and rebuild for the mod loader the archives it goes
    /// into, from every installed mod's files for them; all or nothing: when anything fails the mods folder is as it was
    Install {
        /// The game folder
        game: PathBuf,
        /// The mod folder, or the .zip the mod came in
        src: PathBuf,
        /// The mods folder (default: the --layer's; VIctory's, VICTORY_HOME\mods or %LOCALAPPDATA%\victory\mods, without one)
        #[arg(long, value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
        /// Install a mod made for another game version
        #[arg(long)]
        force: bool,
    },
    /// Put the mod loader (vicerpf_mods.dll) into the mods folder, so the game opens rebuilt archives: the
    /// release this vicerpf names, downloaded from github.com/0x000NULL/vicerpf-modloader after asking and
    /// checked against its SHA-256, or a file you give with --from
    Loader {
        /// The mods folder (default: the --layer's; VIctory's, VICTORY_HOME\mods or %LOCALAPPDATA%\victory\mods, without one)
        #[arg(long, value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
        /// The loader file to copy, instead of downloading it (a build of your own)
        #[arg(long)]
        from: Option<PathBuf>,
        /// Download without asking
        #[arg(long)]
        yes: bool,
    },
    /// Remove an installed mod and rebuild (or delete) the archives it went into
    Uninstall {
        /// The game folder
        game: PathBuf,
        name: String,
        #[arg(long, value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
    },
    /// Turn an installed mod off: the game starts without it, and vicerpf keeps its files
    Off {
        /// The game folder
        game: PathBuf,
        name: String,
        #[arg(long, value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
    },
    /// Turn a mod on again that is off, in the place it had in the load order
    On {
        /// The game folder
        game: PathBuf,
        name: String,
        #[arg(long, value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
    },
    /// The installed mods in load order (later ones win), and the entries more than one changes
    List {
        #[arg(long, value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
        /// The game folder: warn when the game has been updated since the mods were built
        #[arg(long)]
        game: Option<PathBuf>,
    },
    /// Pack a mod folder for the mod loader, then watch it: edits that keep an entry's size are written
    /// into the rebuilt archives while the game runs (it sees them when it next reads the entry)
    Live {
        /// The game folder
        game: PathBuf,
        /// The mod folder
        src: PathBuf,
        /// Where the rebuilt archives go (default: rpf in the mods folder; there the installed mods are
        /// packed with it, and get their own archives back when it stops)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Stop (as Ctrl+C does) when standard input closes: how the desktop window stops it
        #[arg(long, hide = true)]
        stop_on_stdin_close: bool,
    },
    /// Which entries of the rebuilt archives the game read in its last run (from the mod loader's log),
    /// and which of those mods changed: whether a mod was used
    Reads {
        /// The game folder
        game: PathBuf,
        #[arg(long, value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
        /// VIctory's DirectStorage request log (`VICTORY_DSTORAGE_LOG`) as well: the textures of rebuilt
        /// stores the game read, and whether it read the bytes mods changed
        #[arg(long)]
        dstorage: Option<PathBuf>,
        /// List every entry of the rebuilt archives the game read, not only the changed ones
        #[arg(long)]
        all: bool,
    },
    /// Rebuild the installed mods from the game as it is now (after a game update)
    Redeploy {
        /// The game folder
        game: PathBuf,
        #[arg(long, value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
    },
    /// A mod folder as one zip to share: its manifest (checked) at the top and the files it lists, as `mod install`
    /// takes it
    Zip {
        /// The mod folder (with vicerpf-mod.json)
        dir: PathBuf,
        /// The zip to write (default: <name>-<version>.zip beside the folder)
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Move a mod in the load order (1 = first, lowest priority) and rebuild
    Order {
        /// The game folder
        game: PathBuf,
        name: String,
        position: usize,
        #[arg(long, value_parser = mods::folder_arg())]
        mods: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum NamesCmd {
    /// Collect names from the game's own files (the executable and every entry's contents) and add the
    /// ones that match an entry to the name list
    Build {
        /// The game folder
        dir: PathBuf,
        /// Skip entries larger than this many MB
        #[arg(long, default_value_t = 32)]
        max_mb: u64,
        /// Skip reading the archives' contents (only the lists and the loose files)
        #[arg(long)]
        no_scan: bool,
        /// Also add the names in these files that match an entry (other name lists: any text, one or more
        /// names per line, such as `name`, `name<TAB>source` or `0xHASH name`)
        #[arg(long)]
        add: Vec<PathBuf>,
        /// Do not download ViceViewerVI's public name list (MIT, github.com/rpfexplorer/ViceViewerVI), which
        /// is otherwise added as with --add
        #[arg(long)]
        offline: bool,
        /// Save the quick part of the list first (the list in vicerpf, the public list, the loose files and the
        /// quick rules), then go on with the rest. The window makes its list this way
        #[arg(long, conflicts_with_all = ["with_source", "offline", "no_scan", "add"])]
        quick_first: bool,
        /// Also write each name the build found with how it found it, `name<TAB>how` (a game file, or a rule
        /// of the names build: format, number, letter, ...; gzip when FILE ends in .gz);
        /// names/vicerpf-names.tsv.gz is this file for the package alone (--offline, from an empty list)
        #[arg(long, value_name = "FILE")]
        with_source: Option<PathBuf>,
    },
    /// Label the texture stores' textures whose names the build left out, from where the game uses them
    /// (vehicle stickers and liveries by their vehicle, textures by the models that name them), and write the
    /// labels beside the name list (texture-labels.tsv); the viewer and convert show them next to the hash
    Textures {
        /// The game folder
        dir: PathBuf,
    },
    /// How many entries of each archive the name list names; with --unnamed, which archives and entry
    /// types have the most entries it does not name
    Stats {
        dir: PathBuf,
        /// List archives and entry types by number of unnamed entries, most first
        #[arg(long)]
        unnamed: bool,
    },
    /// Write the name list as ViceViewerVI's list is laid out (gzip, `name<TAB>source` lines): names only,
    /// no game data; to share names with other tools
    Export {
        /// The file to write (.gz: compressed)
        out: PathBuf,
        /// Only the names this list (any layout, .gz or not) does not have: what yours adds to it
        #[arg(long)]
        missing_from: Option<PathBuf>,
        /// Every name, each with its source (the third-party list's file, or vicerpf); without this only the
        /// names no list under the data folder's `third_party` holds
        #[arg(long)]
        all: bool,
    },
}

struct Ctx {
    exe: Exe,
    names: Names,
    failed: AtomicUsize, // archives that would not open (reported as they are found)
    json: bool,
    /// the converters added without changing vicerpf (vicerpf_core::plugin): the command plugins of
    /// VICERPF_PLUGINS, else of plugins/ in the data folder
    plugins: Vec<Box<dyn vicerpf_core::plugin::Converter>>,
    /// `--overwrite`: what `extract` and `convert` write goes over files that are there with other contents (`put_new`)
    overwrite: AtomicBool,
    /// the `.glb` files `convert` wrote, or found the same: the ones `--clip` goes into
    models: std::sync::Mutex<std::collections::BTreeSet<PathBuf>>,
}

/// The plugins: they are programs, so they come only from `VICERPF_PLUGINS` or the data folder, never from
/// beside a name list a command was given; a run that loads some says which on stderr.
fn plugins() -> Result<Vec<Box<dyn vicerpf_core::plugin::Converter>>> {
    let Some(dir) = std::env::var_os("VICERPF_PLUGINS").map(PathBuf::from).or_else(|| Names::data_dir().map(|d| d.join("plugins"))) else { return Ok(Vec::new()) };
    let found = vicerpf_core::plugin::load(&dir)?;
    if !found.is_empty() {
        eprintln!("vicerpf: plugins from {} (programs that run with your rights): {}", dir.display(), found.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", "));
    }
    Ok(found.into_iter().map(|p| Box::new(p) as Box<dyn vicerpf_core::plugin::Converter>).collect())
}

/// A path for JSON output, as `display` prints it. A path itself ends the program there when its name is not Unicode text,
/// after the work is done.
pub(crate) fn shown(p: impl AsRef<Path>) -> String {
    p.as_ref().display().to_string()
}

/// One line of JSON output.
fn emit(out: &mut dyn Write, v: serde_json::Value) -> Result<()> {
    writeln!(out, "{v}")?;
    Ok(())
}

/// The game folder a start from the desktop opens without asking: the one the program is in (or under),
/// else the one in `saved`, written when one was last chosen.
#[cfg(any(windows, test))]
fn known_game_folder(here: &Path, saved: &Path) -> Option<PathBuf> {
    game_folder(here).or_else(|| game_folder(Path::new(std::fs::read_to_string(saved).ok()?.trim())))
}

/// `d` or the folder above it that holds the game: the executable and at least one archive (a copy of
/// the executable alone, kept for study, is not the game). The window checks a build to compare with by it, on any system.
pub(crate) fn game_folder(d: &Path) -> Option<PathBuf> {
    let rpf = |e: std::fs::DirEntry| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("rpf"));
    d.ancestors().find(|d| d.is_absolute() && vicerpf_core::platform::PLATFORMS.iter().any(|p| d.join(p.exe).is_file()) && std::fs::read_dir(d).is_ok_and(|mut r| r.any(|e| e.is_ok_and(rpf)))).map(Path::to_path_buf)
}

/// Started by a double click (no arguments, and a console of its own rather than a shell's): the game
/// folder the desktop app opens, asked for once.
#[cfg(windows)]
fn desktop_folder() -> Option<PathBuf> {
    use std::io::IsTerminal;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
    }
    let mut ids = [0u32; 2];
    if std::env::args_os().len() != 1 || !std::io::stdout().is_terminal() || unsafe { GetConsoleProcessList(ids.as_mut_ptr(), 2) } != 1 {
        return None;
    }
    let here = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let saved = Names::default_path()?.with_file_name("gui-folder.txt");
    if let Some(d) = known_game_folder(&here, &saved) {
        return Some(d);
    }
    let exe = vicerpf_core::platform::PLATFORMS.iter().map(|p| p.exe).collect::<Vec<_>>().join(" or ");
    println!("Choose the GTA VI game folder (the one that holds {exe}) in the dialog.");
    fn fail(msg: String) -> ! {
        eprintln!("{msg} Press Enter to close.");
        let _ = std::io::stdin().read_line(&mut String::new());
        std::process::exit(1);
    }
    let picked = match browse_folder(&format!("vicerpf: choose the GTA VI game folder (the one that holds {exe})")) {
        Ok(Some(p)) => p,
        Ok(None) => std::process::exit(0), // cancelled
        Err(e) => fail(e.into()),
    };
    match game_folder(&picked) {
        Some(d) => {
            let _ = saved.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(&saved, d.display().to_string());
            Some(d)
        }
        None => fail(format!("{} is not the game folder: neither it nor a folder above it holds {exe} and archives (.rpf).", picked.display())),
    }
}

/// The system's folder dialog (in this process: no other program to find, start or trust): the folder
/// chosen, or the path typed into its box when that is no folder; None when it is cancelled.
#[cfg(windows)]
pub(crate) fn browse_folder(title: &str) -> std::result::Result<Option<PathBuf>, &'static str> {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    type Callback = extern "system" fn(*mut c_void, u32, isize, isize) -> i32;
    #[repr(C)]
    struct BrowseInfo {
        owner: *mut c_void,
        root: *const c_void,
        display: *mut u16,
        title: *const u16,
        flags: u32,
        callback: Option<Callback>,
        param: isize,
        image: i32,
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHBrowseForFolderW(info: *mut BrowseInfo) -> *mut c_void;
        fn SHGetPathFromIDListEx(list: *const c_void, path: *mut u16, len: u32, opts: u32) -> i32;
    }
    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: *const c_void, model: u32) -> i32;
        fn CoTaskMemFree(p: *mut c_void);
    }
    #[link(name = "user32")]
    extern "system" {
        fn SetProcessDpiAwarenessContext(context: isize) -> i32;
    }
    unsafe fn wide(p: *const u16) -> PathBuf {
        OsString::from_wide(std::slice::from_raw_parts(p, (0..).take_while(|&i| *p.add(i) != 0).count())).into()
    }
    // BFFM_VALIDATEFAILEDW (4): the path typed into the box is no folder; keep it to name it, close the dialog
    extern "system" fn typed(_: *mut c_void, msg: u32, text: isize, out: isize) -> i32 {
        if msg == 4 {
            unsafe { *(out as *mut Option<PathBuf>) = Some(wide(text as *const u16)) };
        }
        0
    }
    let mut bad: Option<PathBuf> = None;
    let title: Vec<u16> = std::ffi::OsStr::new(title).encode_wide().chain([0]).collect();
    let mut display = [0u16; 260];
    let mut path = vec![0u16; 32768]; // a game folder may lie deeper than 259 characters
    // folders on disk only (1), a box to type or paste the path in (0x10) checked (0x20), the resizable dialog (0x40), no New Folder button (0x200)
    let mut info = BrowseInfo { owner: std::ptr::null_mut(), root: std::ptr::null(), display: display.as_mut_ptr(), title: title.as_ptr(), flags: 0x271, callback: Some(typed), param: &mut bad as *mut _ as isize, image: 0 };
    unsafe {
        // drawn sharp on a scaled display: per-monitor v2 (-4), what the window sets later anyway
        SetProcessDpiAwarenessContext(-4);
        // the resizable dialog needs COM in a single-threaded apartment, which the window's WebView wants too
        CoInitializeEx(std::ptr::null(), 2);
        let list = SHBrowseForFolderW(&mut info);
        // after a failed check the dialog still returns the folder selected in the tree: the typed path wins
        if list.is_null() || bad.is_some() {
            CoTaskMemFree(list);
            return Ok(bad);
        }
        let ok = SHGetPathFromIDListEx(list, path.as_mut_ptr(), path.len() as u32, 0) != 0;
        CoTaskMemFree(list);
        if !ok {
            return Err("the folder dialog gave no path on disk for the folder chosen.");
        }
        Ok(Some(wide(path.as_ptr())))
    }
}

#[cfg(not(windows))]
fn desktop_folder() -> Option<PathBuf> {
    None
}

/// `text` with no path into the temporary folders a mod goes through (`vicerpf_core::temp::folder`: a zip sent to the window, a zip
/// unpacked, another tool's package, a GTA V mod to convert), which are gone when a person reads it: a file in one is named as it is in the mod.
pub(crate) fn no_temp(text: String) -> String {
    let start = std::env::temp_dir().join("vicerpf-").display().to_string();
    let mut parts = text.split(start.as_str());
    let mut out = parts.next().unwrap_or_default().to_string();
    for p in parts {
        // the rest of the folder's name (zip-1234-0123456789abcdef), then the path inside it
        let in_name = |c: char| c.is_ascii_alphanumeric() || c == '-';
        let (name, inside) = p.split_at(p.find(|c| !in_name(c)).unwrap_or(p.len()));
        let numbers = |rest: &str| {
            let (pid, random) = rest.split_once('-').unwrap_or((rest, "0"));
            !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) && random.bytes().all(|b| b.is_ascii_hexdigit())
        };
        let of_a_mod = |k: &&str| name.strip_prefix(*k).and_then(|r| r.strip_prefix('-')).is_some_and(numbers);
        let Some(kind) = ["install", "check", "zip", "check-zip", "foreign", "foreign-check", "window", "convert"].into_iter().find(of_a_mod) else {
            out.push_str(&start);
            out.push_str(p);
            continue;
        };
        // a package of another tool is made into a mod folder one level down, `mod`, and a GTA V mod is copied into `in`
        let own = match kind {
            "foreign" | "foreign-check" => Some("mod"),
            "convert" => Some("in"),
            _ => None,
        };
        let inside = match own.and_then(|o| inside.strip_prefix(['/', '\\'])?.strip_prefix(o)) {
            Some(rest) if !rest.starts_with(|c| in_name(c) || c == '.' || c == '_') => rest,
            _ => inside,
        };
        match inside.strip_prefix(['/', '\\']) {
            Some(file) => out.push_str(file),
            None => {
                out.push_str("the mod");
                out.push_str(inside);
            }
        }
    }
    out
}

/// An error as shown to a person: its chain, and what to do when the cause is one a person can fix.
pub(crate) fn explain(e: &anyhow::Error) -> String {
    let io = e.chain().find_map(|c| c.downcast_ref::<std::io::Error>());
    let hint = match io.map(|io| (io.kind(), io.raw_os_error())) {
        // (said already)
        _ if e.is::<mods::InUse>() => "",
        // ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION
        Some((_, Some(32 | 33))) if cfg!(windows) => " (a program has the file open: close the game, or the program showing the file, and try again)",
        Some((std::io::ErrorKind::PermissionDenied, _)) => " (access refused: the file may be open in the game or another program, or read-only)",
        Some((std::io::ErrorKind::StorageFull, _)) => " (the disk is full: a rebuilt archive needs as much free space as the original, 28.5 GB for audio.rpf)",
        _ => "",
    };
    no_temp(format!("{e:#}{hint}"))
}

/// Whether the cause is a file another program holds open (ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION).
pub(crate) fn held(e: &anyhow::Error) -> bool {
    cfg!(windows) && e.chain().filter_map(|c| c.downcast_ref::<std::io::Error>()).any(|io| matches!(io.raw_os_error(), Some(32 | 33)))
}

/// The exit code and the one line `main` prints for an error (docs/TOOLS.md): 3 when a file is held open by another
/// program (the running game holds packs.rpf), else 1. The line is the whole error: its causes, then what to do,
/// joined, so a program that calls vicerpf can show stderr's last line as it is.
pub(crate) fn failure(e: &anyhow::Error) -> (i32, String) {
    let one = |t: String| t.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("; ");
    if let (true, Some(zip)) = (held(e), e.downcast_ref::<mods::HeldZip>()) {
        (3, format!("{} is open in another program: close whatever has it open and run this again ({})", zip.0.display(), one(no_temp(format!("{e:#}")))))
    } else if e.is::<mods::InUse>() {
        (3, one(no_temp(format!("{e:#}"))))
    } else if held(e) {
        (3, format!("a game file is open in another program, most likely the running game: close the game and try again ({})", one(no_temp(format!("{e:#}")))))
    } else {
        (1, one(explain(e)))
    }
}

fn main() {
    let desktop = desktop_folder();
    let cli = match &desktop {
        Some(d) => Cli::parse_from([std::ffi::OsString::from("vicerpf"), "gui".into(), d.clone().into_os_string()]),
        None => Cli::parse(),
    };
    // only the `mod` commands: the others' output is as their readers know it, and `cat` writes a file there
    let json = cli.json && matches!(cli.cmd, Cmd::Mod { .. });
    said::set_json(json);
    if let Err(e) = run(cli) {
        // output piped into a program that stopped reading (`| head`) is not an error
        if e.chain().any(|c| c.downcast_ref::<std::io::Error>().is_some_and(|io| io.kind() == std::io::ErrorKind::BrokenPipe)) {
            return;
        }
        let (code, line) = failure(&e);
        if desktop.is_some() {
            // a remembered folder that cannot be read fails the same way at every start: ask again next time
            if Names::default_path().is_some_and(|p| std::fs::remove_file(p.with_file_name("gui-folder.txt")).is_ok()) {
                eprintln!("The next start asks for the game folder again.");
            }
            // the console closes with the program: leave the message up until it is read
            eprintln!("error: {line}");
            eprintln!("Press Enter to close.");
            let _ = std::io::stdin().read_line(&mut String::new());
            std::process::exit(code);
        }
        if json && !quiet() {
            // (a program that stopped reading is no second error)
            let _ = emit(&mut std::io::stdout(), said::error_line(&e, &line));
        }
        eprintln!("error: {line}");
        std::process::exit(code);
    }
}

fn run(cli: Cli) -> Result<()> {
    if let Some(l) = cli.layer {
        mods::set_layer(l);
        if l == mods::Layer::Darner && matches!(cli.cmd, Cmd::Mod { cmd: ModCmd::Check { mods: None, .. } }) {
            // it uses no mods folder, but says too which mods are still in the one of 0.18.0
            let _ = mods::default_root();
        }
    }
    // a list asked for by name must exist (without one, names show as hashes): only `names build` makes it
    if let Some(p) = cli.names.as_ref().filter(|p| !p.is_file() && !matches!(cli.cmd, Cmd::Names { cmd: NamesCmd::Build { .. } })) {
        bail!("--names {}: no such file (`vicerpf names build <game> --names {}` makes one)", p.display(), p.display());
    }
    // mod commands that need no game executable
    let mods_root = |m: &Option<PathBuf>| m.clone().map_or_else(mods::default_root, Ok);
    // a default mods folder that can't be told or isn't there has no names to keep clear of
    let installed = |m: &Option<PathBuf>| -> Result<Option<PathBuf>> { Ok(if m.is_some() { Some(mods_root(m)?) } else { mods_root(m).ok().filter(|r| r.is_dir()) }) };
    match &cli.cmd {
        Cmd::Mod { cmd: ModCmd::Init { dir, name, version, author, description, build, game, order } } => {
            let build = match (build, game) {
                (Some(b), _) => b.clone(),
                (None, Some(g)) => mods::game_build(g)?,
                (None, None) => bail!("give --build or --game"),
            };
            let mut m = serde_json::json!({ "name": name, "build": build });
            for (k, v) in [("version", version), ("author", author), ("description", description)] {
                if let Some(v) = v {
                    m[k] = v.as_str().into();
                }
            }
            if let Some(o) = order {
                m["order"] = (*o).into();
            }
            return mods::init_with(dir, m, game.as_deref());
        }
        Cmd::Mod { cmd: ModCmd::List { mods, game } } => {
            // a plugin's converted file conflicts with its entry: the plugins' extensions
            let exts: Vec<String> = plugins()?.iter().map(|p| p.ext().to_string()).collect();
            return mods::list(cli.json, &mods_root(mods)?, game.as_deref(), &exts);
        }
        Cmd::Mod { cmd: ModCmd::Loader { mods, from, yes } } => return mods::loader(&mods_root(mods)?, from.as_deref(), *yes),
        Cmd::Mod { cmd: ModCmd::Zip { dir, out } } => return mods::zip(dir, out.as_deref()).map(|_| ()),
        Cmd::Hash { texts } => {
            hashtool::hash(texts, cli.json);
            return Ok(());
        }
        Cmd::Names { cmd: NamesCmd::Export { out, missing_from, all } } => {
            let names = Names::load(cli.names.clone().or_else(Names::default_path))?;
            return hashtool::export(&names, out, missing_from.as_deref(), *all);
        }
        Cmd::Whatis { hash } => {
            let names = Names::load(cli.names.clone().or_else(Names::default_path))?;
            return hashtool::whatis(hash, &names, cli.exe.as_deref(), cli.json);
        }
        // a query reads only the index: no executable or name list to load
        Cmd::Search { dir, query, .. } if query.join(" ") != "build" => {
            let n = search::search(cli.names.clone().or_else(Names::default_path).as_deref(), dir, &query.join(" "), cli.json, &mut std::io::stdout().lock())?;
            if !cli.json { eprintln!("{n} entries") }
            return Ok(());
        }
        // a texture store needs no executable: its tables as the game reads them
        Cmd::Verify { path, data, deep } if path.to_ascii_lowercase().ends_with(".ttpf") && Path::new(path).is_file() => {
            let problems = ttpf::verify(Path::new(path), *data || *deep)?;
            for p in &problems {
                if cli.json { println!("{}", serde_json::json!({ "store": path, "problem": p })) } else { println!("{path}: {p}") }
            }
            if cli.json { println!("{}", serde_json::json!({ "stores": 1, "problems": problems.len() })) } else { println!("1 texture store: {} problems", problems.len()) }
            if !problems.is_empty() { bail!("{} problems", problems.len()) }
            return Ok(());
        }
        _ => {}
    }
    // needs no game
    if let Cmd::Update { yes, out } = &cli.cmd {
        return update::run(*yes, out);
    }
    if let Cmd::Texture { cmd: TextureCmd::Chunks { store, key, offset } } = &cli.cmd {
        let st = ttpf::Store::open(store).with_context(|| store.display().to_string())?;
        let (t, at) = match (key, offset) {
            (Some(k), _) => (st.find(k).with_context(|| format!("{}: no texture {k}", store.display()))?, None),
            (None, Some(o)) => {
                let o = o.strip_prefix("0x").map_or_else(|| o.parse().ok(), |h| u64::from_str_radix(h, 16).ok()).with_context(|| format!("{o} is not an offset"))?;
                let (t, i) = st.at_offset(o).with_context(|| format!("{}: no texture's chunk holds offset 0x{o:x}", store.display()))?;
                (t, Some(i))
            }
            _ => bail!("give a key or --offset"),
        };
        let cs = st.chunks(t)?;
        let j = serde_json::json!({ "key": format!("{:016x}", t.hash), "width": t.width, "height": t.height, "dxgi": t.dxgi, "levels": t.mips, "chunk": at, "chunks": cs.iter().map(|c| c.json()).collect::<Vec<_>>() });
        if cli.json {
            println!("{j}");
        } else {
            println!("{:016x}: {}x{}, DXGI {}, {} levels, {} chunks{}", t.hash, t.width, t.height, t.dxgi, t.mips, cs.len(), at.map_or(String::new(), |i| format!("; the offset is in chunk {i}")));
            for (i, c) in cs.iter().enumerate() {
                println!("  {i}: offset 0x{:x}, stored {}, {}, inflates to {}, levels {:?}", c.offset, c.stored, c.how(), c.size, c.levels);
            }
        }
        return Ok(());
    }
    if let Cmd::Texture { cmd: TextureCmd::Encode { image, store: Some(store), key: Some(key), out, .. } } = &cli.cmd {
        let img = texture::read_png(&std::fs::read(image).with_context(|| image.display().to_string())?).with_context(|| image.display().to_string())?;
        let st = ttpf::Store::open(store).with_context(|| store.display().to_string())?;
        let t = st.find(key).with_context(|| format!("{}: no texture {key}", store.display()))?;
        let parts = st.encode_chunks(t, &img)?;
        std::fs::create_dir_all(out).with_context(|| out.display().to_string())?;
        for (c, b) in &parts {
            put_new(&out.join(format!("{}.bin", c.offset)), b, true)?;
        }
        let j = serde_json::json!({ "key": format!("{:016x}", t.hash), "store": shown(store), "chunks": parts.iter().map(|(c, _)| { let mut v = c.json(); v["file"] = format!("{}.bin", c.offset).into(); v }).collect::<Vec<_>>() });
        put_new(&out.join("chunks.json"), (serde_json::to_string_pretty(&j)? + "\n").as_bytes(), true)?;
        eprintln!("{}: {} chunks", out.display(), parts.len());
        return Ok(());
    }
    if let Cmd::Texture { cmd: TextureCmd::Encode { image, header: Some(header), stored, out, .. } } = &cli.cmd {
        let read = |p: &PathBuf| std::fs::read(p).with_context(|| p.display().to_string());
        let img = texture::read_png(&read(image)?).with_context(|| image.display().to_string())?;
        let old = stored.as_ref().map(read).transpose()?;
        let bytes = texture::encode_stored(&read(header)?, old.as_deref(), &img)?;
        if out.as_os_str() == "-" {
            use std::io::Write;
            let mut o = std::io::stdout().lock();
            o.write_all(&bytes)?;
            o.flush()?;
        } else {
            write_whole(out, |f| Ok(f.write_all(&bytes)?), |_| Ok(()))?;
            eprintln!("{}: {} bytes", out.display(), bytes.len());
        }
        return Ok(());
    }
    match &cli.cmd {
        Cmd::Gta5 { cmd: Gta5Cmd::Ls { path } } => return gta5::print_ls(path, cli.json),
        Cmd::Gta5 { cmd: Gta5Cmd::Handling { meta, to: Some(to), car, out, .. } } => return gta5::print_handling(meta, car.as_deref(), to, out, cli.json),
        Cmd::Gta5 { cmd: Gta5Cmd::Handling { game: None, .. } } => bail!("give --game <game folder> to convert every car, or --to <GTA VI car> for one"),
        Cmd::Gta5 { cmd: Gta5Cmd::Textures { ytd, out, map: Some(map), game: Some(game) } } => {
            let exe = Exe::load(&match &cli.exe { Some(p) => p.clone(), None => Exe::find(game)? })?;
            return ytd::print_stores(ytd, map, game, &convert::open_stores(&exe, game), out, cli.json);
        }
        Cmd::Gta5 { cmd: Gta5Cmd::Textures { ytd, out, .. } } => return ytd::print(ytd, out, cli.json),
        Cmd::Gta5 { cmd: Gta5Cmd::Model { ydr, out, collision } } => return ydr::print(ydr, out, collision.as_deref(), cli.json),
        Cmd::Gta5 { cmd: Gta5Cmd::Map { files } } => return ymap::print(files, cli.json),
        Cmd::Gta5 { cmd: Gta5Cmd::Collision { file, into, out, from, at, turn } } => {
            return zbn::print(file, into.as_deref(), out, from.zip(*at).map(|(from, at)| place::Spot { from, at, turn: *turn }), cli.json);
        }
        Cmd::Gta5 { cmd: Gta5Cmd::Place { files, game, name, at, from, turn, out } } => {
            let exe = Exe::load(&match &cli.exe { Some(p) => p.clone(), None => Exe::find(game)? })?;
            let names = Names::load(cli.names.clone().or_else(Names::default_path))?;
            let ctx = Ctx { exe, names, failed: AtomicUsize::new(0), json: cli.json, plugins: Vec::new(), overwrite: Default::default(), models: Default::default() };
            return place::print(&ctx, &place::Ask { files, game, name, from: *from, at: *at, turn: *turn, out });
        }
        Cmd::Gta5 { cmd: Gta5Cmd::Car { yft, hi, out } } => return yft::print(yft, hi.as_deref(), out, cli.json),
        Cmd::Gta5 { cmd: Gta5Cmd::Body { yft, hi, donor, game, name, out } } => {
            let exe = Exe::load(&match &cli.exe { Some(p) => p.clone(), None => Exe::find(game)? })?;
            return carbody::print(&exe, yft, hi.as_deref(), donor.as_deref(), game, name.as_deref(), out, cli.json);
        }
        Cmd::Gta5 { cmd: Gta5Cmd::Ped { ydd, yft, donor, skeleton, empty, picture, ytd, out } } => return ydd::print(ydd, yft.as_deref(), donor, skeleton, empty, picture.as_deref().map(|p| (p, ytd.as_deref())), out, cli.json),
        _ => {}
    }
    if let Cmd::Fit { donor, model, out, overwrite } = &cli.cmd {
        not_an_input(out, &[donor, model])?;
        free_name(out, *overwrite)?;
        let tris = modeledit::model_triangles(&std::fs::read(model).with_context(|| model.display().to_string())?)?;
        let (glb, used, could) = modeledit::fit(&std::fs::read(donor).with_context(|| donor.display().to_string())?, &tris)?;
        make_folder_of(out)?;
        write_whole(out, |f| Ok(f.write_all(&glb)?), |_| free_name(out, *overwrite))?;
        if cli.json {
            println!("{}", serde_json::json!({ "out": shown(out), "triangles": used, "donor_free": could }));
        } else {
            println!("{}: {used} triangles of the model placed, of {could} the donor could give", out.display());
        }
        return Ok(());
    }
    let start = match &cli.cmd {
        Cmd::Info { path } | Cmd::Toc { path } | Cmd::Script { path, .. } | Cmd::Convert { path, .. } | Cmd::Ls { path, .. } | Cmd::Cat { path, .. } | Cmd::Extract { path, .. } => split(path)?.0,
        Cmd::Catalog { dir, .. } | Cmd::Map { dir, .. } | Cmd::Find { dir, .. } | Cmd::Index { dir } | Cmd::Refs { dir, .. } | Cmd::RefsNative { dir, .. } | Cmd::Search { dir, .. } | Cmd::Gui { dir, .. } | Cmd::Mount { dir, .. } | Cmd::Mcp { dir, .. } | Cmd::Names { cmd: NamesCmd::Build { dir, .. } | NamesCmd::Textures { dir } | NamesCmd::Stats { dir, .. } } => dir.clone(),
        Cmd::Mod { cmd: ModCmd::Pack { game, .. } | ModCmd::Install { game, .. } | ModCmd::Uninstall { game, .. } | ModCmd::Off { game, .. } | ModCmd::On { game, .. } | ModCmd::Order { game, .. } | ModCmd::Redeploy { game, .. } | ModCmd::Check { game, .. } | ModCmd::Reads { game, .. } | ModCmd::Live { game, .. } } => game.clone(),
        Cmd::Gta5 { cmd: Gta5Cmd::Prop { game, .. } } => game.clone(),
        Cmd::Lang { cmd: LangCmd::Export { game, .. } | LangCmd::Import { game, .. } } => game.clone(),
        Cmd::Car { cmd: CarCmd::Copy { game, .. } } | Cmd::Gta5 { cmd: Gta5Cmd::Addon { game, .. } | Gta5Cmd::AddonPed { game, .. } | Gta5Cmd::AddonMap { game, .. } | Gta5Cmd::Convert { game, .. } } => game.clone(),
        Cmd::Ped { cmd: PedCmd::Copy { game, .. } | PedCmd::Install { game, .. } } => game.clone(),
        Cmd::Mod { cmd: ModCmd::Init { .. } | ModCmd::List { .. } | ModCmd::Loader { .. } | ModCmd::Zip { .. } } | Cmd::Hash { .. } | Cmd::Whatis { .. } | Cmd::Names { cmd: NamesCmd::Export { .. } } => unreachable!(),
        Cmd::Gta5 { cmd: Gta5Cmd::Handling { game: Some(game), .. } } => game.clone(),
        Cmd::Gta5 { cmd: Gta5Cmd::Ls { .. } | Gta5Cmd::Handling { .. } | Gta5Cmd::Textures { .. } | Gta5Cmd::Model { .. } | Gta5Cmd::Map { .. } | Gta5Cmd::Place { .. } | Gta5Cmd::Collision { .. } | Gta5Cmd::Car { .. } | Gta5Cmd::Body { .. } | Gta5Cmd::Ped { .. } } => unreachable!("handled before the game is looked for"),
        Cmd::Update { .. } | Cmd::Fit { .. } | Cmd::Texture { .. } => unreachable!("handled before the game is looked for"),
        Cmd::Grep { path, .. } | Cmd::Diff { old: path, .. } | Cmd::Tui { path, .. } => path.clone(),
        Cmd::Verify { path, .. } => if Path::new(path).is_dir() { PathBuf::from(path) } else { split(path)?.0 },
        Cmd::Replace { path, .. } | Cmd::Delete { path, .. } | Cmd::Rename { path, .. } | Cmd::Add { archive: path, .. } | Cmd::Repack { archive: path, .. } => split(path)?.0,
    };
    // a texture store needs no executable (and no key): without one the platform is the only one there is
    let store = matches!(&cli.cmd, Cmd::Convert { path, .. } if [Path::new(path), Path::new(path).parent().unwrap_or(Path::new(""))].iter().any(|p| p.to_string_lossy().to_ascii_lowercase().ends_with(".ttpf") && p.is_file()));
    let exe_path = match &cli.exe { Some(p) => p.clone(), None => Exe::find(&start).or_else(|err| if store { Ok(PathBuf::new()) } else { Err(err) })? };
    let names_path = cli.names.clone().or_else(Names::default_path);
    let names = Names::load(names_path.clone())?;
    let overwrite = match &cli.cmd {
        Cmd::Convert { overwrite, .. } | Cmd::Extract { overwrite, .. } | Cmd::Tui { overwrite, .. } => *overwrite,
        // it makes its own pictures and models again
        Cmd::Catalog { .. } => true,
        _ => false,
    };
    let mut ctx = Ctx { exe: if exe_path.as_os_str().is_empty() { Exe::empty() } else { Exe::load(&exe_path)? }, plugins: plugins()?, names, failed: AtomicUsize::new(0), json: cli.json, overwrite: AtomicBool::new(overwrite), models: Default::default() };
    match cli.cmd {
        Cmd::Gta5 { cmd: Gta5Cmd::Prop { ydr, game, into, out } } => gta5prop::print(&ctx, &ydr, &game, &into, &out),
        Cmd::Info { path } => info(&ctx, &ctx.open(&path)?.0),
        Cmd::Lang { cmd: LangCmd::Export { game, language, out, source, overwrite } } => lang::export(&ctx, &game, &language, source.as_deref(), &out, overwrite),
        Cmd::Lang { cmd: LangCmd::Import { game, po, out, overwrite } } => lang::import(&ctx, &game, &po, &out, overwrite),
        Cmd::Car { cmd: CarCmd::Copy { car, name, game, out, shown, mods } } => {
            let root = installed(&mods)?;
            newcar::copy(&ctx, &game, &car, &name, shown.as_deref(), root.as_deref(), &out)
        }
        Cmd::Gta5 { cmd: Gta5Cmd::Addon { dir, to, body, car, name, shown, colour, game, out, mods } } => {
            let root = installed(&mods)?;
            let ask = addon::Ask { dir: &dir, ours: false, to: &to, body: body.as_deref(), car: car.as_deref(), name: name.as_deref(), shown: shown.as_deref(), colour, installed: root.as_deref(), out: &out };
            addon::run(&ctx, &game, &ask).map(drop)
        }
        Cmd::Gta5 { cmd: Gta5Cmd::Convert { from, pick, to, name, shown, colour, at, turn, no_lamps, game, out, mods } } => {
            let root = installed(&mods)?;
            gui::convert(&ctx, &gui::Convert { from: &from, game: &game, out: &out, pick: &pick, to: to.as_deref(), name: name.as_deref(), shown: shown.as_deref(), colour, at, turn, no_lamps, installed: root.as_deref() })
        }
        Cmd::Ls { path, recursive, long } => {
            let (a, _) = ctx.open(&path)?;
            ctx.ls(&a, recursive, long, &mut std::io::stdout().lock())
        }
        Cmd::Script { path, function } => {
            let only = match function {
                Some(f) => Some(usize::from_str_radix(f.trim_start_matches("f_").trim_start_matches("0x"), 16).with_context(|| format!("--function {f}: not a code offset"))?),
                None => None,
            };
            let (a, e) = ctx.open(&path)?;
            let e = e.with_context(|| format!("{path} is an archive: give one of its .zscript entries"))?;
            let progs = convert::programs(&ctx, &a)?;
            let consts = convert::script_consts(&ctx, &exe_path);
            let pk = decompile::Package::new(&progs, script::named())?.with_consts(&consts);
            print!("{}", pk.program(&ctx.name(&e), only)?);
            Ok(())
        }
        Cmd::Convert { path, out, recursive, dds, wav, join, skeleton, clip, face, overwrite: _ } => {
            if face {
                let _ = face::ON.set(());
            }
            let done = convert::run(&ctx, &exe_path, &path, &out, recursive, dds, wav, skeleton.as_deref().map(|s| (&join[..], s)));
            // the models that were written get the clip, also when another entry failed
            let added = match clip {
                Some(c) => clip::add_to_written(&ctx, &c),
                None => Ok(()),
            };
            done.and(added)
        }
        Cmd::Toc { path } => {
            let (a, e) = ctx.open(&path)?;
            if e.is_some() { bail!("{path} is an entry, not an archive") }
            std::io::stdout().lock().write_all(&a.raw_toc(&ctx.exe)?.0)?;
            Ok(())
        }
        Cmd::Cat { path, raw, loose } => {
            let (a, e) = ctx.open(&path)?;
            let e = e.context("name an entry inside the archive")?;
            let bytes = if raw {
                a.read_raw(&e)?
            } else if loose {
                ensure!(e.virt > 0, "{path} is not a resource, so it has no loose streamed form");
                write::loose_resource(&a.resource_location(&ctx.exe, &e)?, &a.read(&ctx.exe, &e)?, Some(e.virt))?
            } else {
                a.read(&ctx.exe, &e)?
            };
            std::io::stdout().lock().write_all(&bytes)?;
            Ok(())
        }
        Cmd::Extract { path, out, pattern, recursive, overwrite: _ } => {
            let (a, e) = ctx.open(&path)?;
            let n = Stats::default();
            match e {
                Some(e) => ctx.extract_one(&a, &e, &out, &n),
                None => ctx.extract_all(&exe_path, &a, &out, &pattern, recursive, &n),
            }
            let (ok, failed) = (n.ok.into_inner(), n.failed.into_inner());
            if ctx.json {
                emit(&mut std::io::stdout(), serde_json::json!({ "extracted": ok, "failed": failed }))?;
            } else {
                println!("{ok} extracted, {failed} failed");
            }
            if failed > 0 { bail!("{failed} entries failed") }
            Ok(())
        }
        Cmd::Find { dir, pattern } => {
            let out = &mut std::io::stdout().lock();
            if let Some(text) = package::indexed(&ctx, &dir)? {
                for path in text.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split('\t').next()) {
                    let name = path.rsplit_once(".rpf/").map_or(path, |(_, n)| n);
                    if glob(&pattern, name) || glob(&pattern, path) {
                        if ctx.json { emit(out, serde_json::json!({ "path": path }))? } else { writeln!(out, "{path}")? }
                    }
                }
                return Ok(());
            }
            ctx.walk(&dir, &mut |a, _, name| {
                if glob(&pattern, name) || glob(&pattern, &format!("{}/{name}", a.label)) {
                    let path = format!("{}/{name}", a.label);
                    if ctx.json { emit(out, serde_json::json!({ "path": path }))? } else { writeln!(out, "{path}")? }
                }
                Ok(())
            })
        }
        Cmd::Names { cmd: NamesCmd::Build { dir, max_mb, quick_first: true, .. } } => names_quick_first(ctx, &dir, max_mb),
        Cmd::Names { cmd: NamesCmd::Build { dir, max_mb, add, no_scan, offline, with_source, .. } } => names_build(ctx, &dir, max_mb, &add, !no_scan, !offline, Pass::Whole, with_source.as_deref()),
        Cmd::Names { cmd: NamesCmd::Stats { dir, unnamed } } => names_stats(&ctx, &dir, unnamed),
        Cmd::Names { cmd: NamesCmd::Textures { dir } } => {
            // real names first: the ones the game builds from two words of other names go into the name list
            let _lock = match ctx.names.path.clone() {
                Some(p) => {
                    let (lock, waited) = Names::lock(&p, || eprintln!("another vicerpf is making the name list: waiting for it"));
                    if waited {
                        ctx.names = Names::load(Some(p))?;
                    }
                    lock
                }
                None => None,
            };
            let textures: HashSet<u64> = model::Stores::open(&dir).hashes().collect();
            let pairs = texlabels::word_pairs(ctx.names.all(), &textures);
            let added = pairs.iter().filter(|n| ctx.names.add_how(n, "texture: two words of known names")).count();
            if added > 0 {
                let p = ctx.names.path.clone().context("no place for the name list: pass --names")?;
                ctx.names.save(&p)?;
            }
            println!("{} texture names from two words ({added} new in the name list)", pairs.len());
            let labels = texlabels::build(&ctx, &dir)?;
            let p = texlabels::path().context("no data folder for texture-labels.tsv")?;
            texlabels::save(&labels, &p)?;
            let kinds = ["/sticker_", "/livery_", "/texture"].map(|k| labels.values().filter(|l| l.contains(k)).count());
            println!("{} textures labelled ({} stickers, {} liveries, {} by model), written to {}", labels.len(), kinds[0], kinds[1], kinds[2], p.display());
            Ok(())
        }
        Cmd::Index { dir } => package::build_index(&ctx, &dir).map(|_| ()),
        Cmd::Catalog { kind, dir, glb, out, what } => match kind.as_str() {
            "export" => catalog::export(&ctx, &exe_path, &dir, &out.context("catalog export needs --out <folder>")?),
            "glb" => match &what[..] {
                [k, key] => catalog::glb_one(&mut ctx, &exe_path, &dir, k, &key.to_ascii_lowercase(), &out.context("catalog glb needs -o <file.glb>")?),
                _ => bail!("catalog glb <game> <kind> <key> -o <file.glb>: kind vehicle, weapon, ped or clothing, key as catalog export gives it"),
            },
            "weapons" => catalog::run(&ctx, &exe_path, &dir, glb.as_deref()),
            "items" => catalog::items(&ctx, &dir),
            "peds" => catalog::peds(&ctx, &exe_path, &dir, glb.as_deref()),
            "props" => catalog::props(&ctx, &exe_path, &dir, glb.as_deref()),
            "interiors" => catalog::interiors(&ctx, &exe_path, &dir, glb.as_deref()),
            k => bail!("no catalog of {k}: vicerpf lists weapons, items, peds, props and interiors, exports them with export, and writes one's model with glb"),
        },
        Cmd::Gta5 { cmd: Gta5Cmd::Handling { meta, game: Some(game), exact, pair, out, .. } } => handling::print(&ctx, &game, &meta, &out, exact, &pair),
        Cmd::Gta5 { cmd: Gta5Cmd::AddonPed { ped, pick, all, to, name, wear, yft, ytd, game, out, install, mods } } => ydd::addon(&ctx, &ydd::Addon { install: install.then(|| mods_root(&mods)).transpose()?.as_deref(), ped: &ped, pick: pick.as_deref(), all, to: to.as_deref(), name: name.as_deref(), wear: &wear, yft: yft.as_deref(), ytd: ytd.as_deref(), game: &game, out: &out }),
        Cmd::Gta5 { cmd: Gta5Cmd::AddonMap { folder, game, gta5, name, at, from, turn, skip, lamp, no_lamps, whole_ground, out } } => mapmod::addon(&ctx, &mapmod::Ask { folder: &folder, game: &game, gta5: gta5.as_deref(), name: &name, at, from, turn, skip: &skip, lamps: &lamp, no_lamps, whole_ground, out: &out }).map(drop),
        Cmd::Gta5 { cmd: Gta5Cmd::Ls { .. } | Gta5Cmd::Handling { .. } | Gta5Cmd::Textures { .. } | Gta5Cmd::Model { .. } | Gta5Cmd::Map { .. } | Gta5Cmd::Place { .. } | Gta5Cmd::Collision { .. } | Gta5Cmd::Car { .. } | Gta5Cmd::Body { .. } | Gta5Cmd::Ped { .. } } => unreachable!("handled before the game is looked for"),
        Cmd::Update { .. } | Cmd::Fit { .. } | Cmd::Texture { .. } => unreachable!("handled before the game is looked for"),
        Cmd::Map { what, dir, out } => match what.as_str() {
            "build" => map::build(&ctx, &dir, out.as_deref()),
            "export" => {
                let p = map::index_path().context("no vicerpf data folder")?;
                let index = std::fs::read(&p).with_context(|| format!("reading {}: run `vicerpf map build` first", p.display()))?;
                let names: HashMap<u32, &str> = ctx.names.all().map(|n| (vicerpf_core::hash::joaat(n), n)).collect();
                let name = |h: u32| names.get(&h).map(|n| n.to_string());
                let n = match &out {
                    Some(o) => {
                        let mut n = 0;
                        write_whole(o, |f| { n = map::export(&index, name, f)?; Ok(()) }, |_| Ok(()))?;
                        n
                    }
                    None => map::export(&index, name, &mut std::io::stdout().lock())?,
                };
                eprintln!("{n} entities");
                Ok(())
            }
            w => bail!("map {w}: vicerpf map takes build or export"),
        },
        Cmd::RefsNative { dir, native } => natives::refs(&ctx, &exe_path, &dir, &native),
        Cmd::Refs { dir, what, all, max_mb } => if what == "build" { refs::build(&ctx, &dir, max_mb) } else { refs::query(&ctx, &dir, &what, all, &mut std::io::stdout().lock()) },
        Cmd::Search { dir, max_mb, resources, .. } => search::build(&ctx, &exe_path, &dir, max_mb, resources),
        Cmd::Mount { dir, port } => dav::serve(&ctx, &dir, port),
        Cmd::Mcp { dir, out } => mcp::serve(&ctx, &dir, out.as_deref()),
        Cmd::Ped { cmd: PedCmd::Install { game, dir, mods } } => newped::put_in(&ctx, &game, &dir, &mods_root(&mods)?),
        Cmd::Ped { cmd: PedCmd::Copy { game, donor, name, out, body, picture, install, mods } } => {
            let root = install.then(|| mods_root(&mods)).transpose()?;
            let picture = picture.map(|p| std::fs::read(&p).with_context(|| format!("reading {}", p.display()))).transpose()?;
            newped::copy(&ctx, &newped::Copy { game: &game, donor: &donor, name: &name, out: &out, body: body.as_deref().map(newped::Body::Folder), picture, bumps: None, shine: None, notes: &Default::default() })?;
            newped::finish(&ctx, &game, &out, root.as_deref())
        }
        Cmd::Mod { cmd: ModCmd::Pack { game, src, out, loose: false } } => modpack::pack(&ctx, &game, &src, &out),
        Cmd::Mod { cmd: ModCmd::Pack { game, src, out, loose: true } } => {
            for w in modpack::pack_loose(&ctx, &game, &src, &out)? {
                println!("{w}");
            }
            Ok(())
        }
        Cmd::Mod { cmd: ModCmd::Install { game, src, mods, force } } => mods::install_from(&ctx, &game, &mods_root(&mods)?, &src, force).map(drop),
        Cmd::Mod { cmd: ModCmd::Off { game, name, mods } } => newped::turn_off(&ctx, &game, &mods_root(&mods)?, &name).map(drop),
        Cmd::Mod { cmd: ModCmd::On { game, name, mods } } => newped::turn_on(&ctx, &game, &mods_root(&mods)?, &name).map(drop),
        Cmd::Mod { cmd: ModCmd::Uninstall { game, name, mods } } => mods::uninstall(&ctx, &game, &mods_root(&mods)?, &name).map(drop),
        Cmd::Mod { cmd: ModCmd::Order { game, name, position, mods } } => mods::order(&ctx, &game, &mods_root(&mods)?, &name, position).map(drop),
        Cmd::Mod { cmd: ModCmd::Redeploy { game, mods } } => mods::redeploy(&ctx, &game, &mods_root(&mods)?),
        Cmd::Mod { cmd: ModCmd::Check { game, src, mods } } => modpack::check(&ctx, &game, &src, mods.as_deref()),
        Cmd::Mod { cmd: ModCmd::Reads { game, mods, dstorage, all } } => mods::reads(&ctx, &game, &mods_root(&mods)?, dstorage.as_deref(), all),
        Cmd::Mod { cmd: ModCmd::Live { game, src, out, stop_on_stdin_close } } => {
            live::live(&ctx, &game, &src, out.as_deref(), cli.exe.as_deref(), stop_on_stdin_close)
        }
        Cmd::Gui { dir, work, mods, browser, serve, stop_on_stdin_close, ask_launcher } => gui::run(&ctx, &dir, &exe_path, names_path, std::env::args_os().len() == 1, work, mods, if serve { gui::Open::No { until_stdin_closes: stop_on_stdin_close, asks: ask_launcher } } else if browser { gui::Open::Browser } else { gui::Open::Window }),
        Cmd::Mod { cmd: ModCmd::Init { .. } | ModCmd::List { .. } | ModCmd::Loader { .. } | ModCmd::Zip { .. } } | Cmd::Hash { .. } | Cmd::Whatis { .. } | Cmd::Names { cmd: NamesCmd::Export { .. } } => unreachable!(),
        Cmd::Tui { path, out, overwrite: _ } => tui::run(&ctx, &exe_path, &path, &out),
        Cmd::Grep { path, pattern, ignore_case, max_mb } => {
            let n = package::grep(&ctx, &path, &pattern, ignore_case, max_mb)?;
            if !ctx.json { eprintln!("{n} entries") }
            Ok(())
        }
        Cmd::Diff { old, new, changelog, overwrite, mods, things } => {
            if let Some(p) = &changelog {
                not_an_input(p, &[&old, &new])?;
                free_name(p, overwrite)?;
            }
            let json = ctx.json;
            // each side's keys come from its own executable
            let new_exe = Exe::find(&new).unwrap_or(exe_path.clone());
            let other = Ctx { exe: Exe::load(&new_exe)?, names: Names::load(cli.names.clone().or_else(Names::default_path))?, failed: AtomicUsize::new(0), json, plugins: Vec::new(), overwrite: Default::default(), models: Default::default() };
            if things {
                return things::run(&ctx, &exe_path, &old, &other, &new_exe, &new);
            }
            // two archives compare under one name
            let label = old.is_file().then(|| old.file_name().unwrap_or_default().to_string_lossy().into_owned());
            let d = package::diff(package::rows(&ctx, &old, label.as_deref())?, package::rows(&other, &new, label.as_deref())?);
            // the installed mods the update touches, said on stderr and in the changelog
            let hit = match mods {
                Some(m) => mods::affected(&if m.as_os_str().is_empty() { mods::default_root()? } else { m }, &d, &mods::plugin_exts(&ctx))?,
                None => Vec::new(),
            };
            if let Some(p) = changelog {
                let name = |p: &Path| p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned());
                let (mut o, mut n) = (name(&old), name(&new));
                if o == n {
                    // same final name: tell them apart by the folder above
                    let up = |p: &Path, s: &str| p.parent().and_then(|d| d.file_name()).map_or_else(|| s.to_string(), |d| format!("{}/{s}", d.to_string_lossy()));
                    (o, n) = (up(&old, &o), up(&new, &n));
                }
                write_whole(&p, |f| {
                    package::changelog(&d, &o, &n, f)?;
                    if !hit.is_empty() {
                        writeln!(f, "\n## Installed mods the update touches\n")?;
                        for l in &hit {
                            writeln!(f, "- {l}")?;
                        }
                    }
                    Ok(())
                }, |_| free_name(&p, overwrite))?;
            }
            package::print_diff(&d, json)
        }
        Cmd::Replace { path, file, out, overwrite } => {
            not_an_input(&out, &[&file])?;
            let (chain, a, e) = ctx.chain(&path)?;
            new_archive(&chain, &a, &out, overwrite)?;
            let e = e.context("name an entry, not an archive")?;
            let (virt, bytes) = modpack::resource_file(std::fs::read(&file).with_context(|| format!("reading {}", file.display()))?);
            let c = write::Change { virt, name: e.name, hash32: e.hash32, ty: e.ty, bytes, raw: e.ty == Some(0) };
            ctx.write(chain, a, vec![c], &out, overwrite)
        }
        Cmd::Delete { path, out, overwrite } => {
            let (chain, a, e) = ctx.chain(&path)?;
            new_archive(&chain, &a, &out, overwrite)?;
            let e = e.context("name an entry, not an archive")?;
            ctx.write_edits(chain, a, Vec::new(), &write::Edits { delete: vec![(e.name, e.ty)], ..Default::default() }, &out, overwrite)
        }
        Cmd::Rename { path, name, out, overwrite } => {
            let (chain, a, e) = ctx.chain(&path)?;
            new_archive(&chain, &a, &out, overwrite)?;
            let e = e.context("name an entry, not an archive")?;
            let name = ctx.new_name(&e, &path, &name)?.context("give the entry's new name")?;
            let (new, _, hash32) = write::naming(&ctx.exe, &name);
            ctx.write_edits(chain, a, Vec::new(), &write::Edits { rename: vec![((e.name, e.ty), new, hash32)], ..Default::default() }, &out, overwrite)
        }
        Cmd::Add { archive, name, file, out, overwrite, like, textures } => {
            let (chain, a, e) = ctx.chain(&archive)?;
            if e.is_some() { bail!("{archive} is an entry, not an archive") }
            not_an_input(&out, &[&file])?;
            new_archive(&chain, &a, &out, overwrite)?;
            let (virt, bytes) = modpack::resource_file(std::fs::read(&file).with_context(|| format!("reading {}", file.display()))?);
            let (name, ty, hash32) = write::naming(&ctx.exe, &name);
            let mut edits = write::Edits::default();
            if let Some(l) = like {
                let e = a.entries.iter().find(|e| ctx.names_entry(&l, e)).with_context(|| format!("{l} is not in {archive}"))?;
                edits.like.push(((name, ty), (e.name, e.ty)));
            }
            if !textures.is_empty() {
                let hash = |t: &String| u64::from_str_radix(t, 16).ok().filter(|_| t.len() == 16).unwrap_or_else(|| vicerpf_core::hash::name64(&t.to_ascii_lowercase()));
                edits.textures.push(((name, ty), textures.iter().map(hash).collect()));
            }
            ctx.write_edits(chain, a, vec![write::Change { virt, name, hash32, ty, bytes, raw: ty == Some(0) }], &edits, &out, overwrite)
        }
        Cmd::Repack { archive, dir, out, overwrite, only, like } => {
            let (chain, a, e) = ctx.chain(&archive)?;
            if e.is_some() { bail!("{archive} is an entry, not an archive") }
            new_archive(&chain, &a, &out, overwrite)?;
            ensure!(!out.is_file() || !mods::under(&out, &dir)?, "{} is in the folder being read: write to another file", out.display());
            let (changes, delete) = ctx.repack_changes(&a, &dir, only)?;
            let mut edits = write::Edits { delete, ..Default::default() };
            if let Some(l) = like {
                let e = a.entries.iter().find(|e| ctx.names_entry(&l, e)).with_context(|| format!("{l} is not in {archive}"))?;
                edits.like = changes.iter().filter(|c| c.ty == e.ty && !a.entries.iter().any(|x| x.name == c.name && x.ty == c.ty)).map(|c| ((c.name, c.ty), (e.name, e.ty))).collect();
                ensure!(!edits.like.is_empty(), "--like {l}: no added file is of its type, so there is nothing for it to do");
            }
            let alone = chain.is_empty();
            ctx.write_edits(chain, a, changes, &edits, &out, overwrite)?;
            if only && alone {
                // an id of its own (header +0x10), from its file name: two mounted archives with one id may clash
                use std::io::{Seek, SeekFrom};
                let id = vicerpf_core::hash::name64(&out.file_stem().unwrap_or_default().to_string_lossy().to_lowercase());
                let mut f = std::fs::OpenOptions::new().write(true).open(&out)?;
                f.seek(SeekFrom::Start(0x10))?;
                f.write_all(&id.to_le_bytes())?;
            }
            Ok(())
        }
        Cmd::Verify { path, data, deep } => {
            let archives = if Path::new(&path).is_dir() {
                ctx.archives(Path::new(&path))?
            } else {
                let (a, e) = ctx.open(&path)?;
                if e.is_some() { bail!("{path} is an entry, not an archive") }
                let mut all = Vec::new();
                ctx.nested_all(a, &mut all);
                all
            };
            let (mut problems, mut notes) = (ctx.failed.load(Ordering::Relaxed), 0);
            let out = &mut std::io::stdout().lock();
            // with --deep an entry of a kind vicerpf reads must also read as one, as `convert` and `mod check` read it
            let data = data || deep;
            let read = |e: &Entry, d: &[u8]| -> Option<String> {
                if !deep {
                    return None;
                }
                let name = ctx.name(e);
                modpack::unreadable(ctx.exe.platform, d, &name, e.virt).map(|p| format!("{name}: {p}"))
            };
            for a in &archives {
                let (bad, note) = verify::archive(&ctx.exe, &ctx.names, a, data.then_some(&read as &(dyn Fn(&Entry, &[u8]) -> Option<String> + Sync)));
                for (p, kind) in bad.iter().map(|p| (p, "problem")).chain(note.iter().map(|p| (p, "note"))) {
                    if ctx.json { emit(out, serde_json::json!({ "archive": a.label, kind: p }))? } else { writeln!(out, "{}: {}{p}", a.label, if kind == "note" { "note: " } else { "" })? }
                }
                (problems, notes) = (problems + bad.len(), notes + note.len());
            }
            let entries: usize = archives.iter().map(|a| a.entries.len()).sum();
            if ctx.json {
                emit(out, serde_json::json!({ "archives": archives.len(), "entries": entries, "decoded": data, "read": deep, "problems": problems, "notes": notes }))?;
            } else {
                writeln!(out, "{} archives, {entries} entries{}: {problems} problems{}", archives.len(), if deep { " decoded and read" } else if data { " decoded" } else { "" }, if notes > 0 { format!(", {notes} notes") } else { String::new() })?;
            }
            if problems > 0 { bail!("{problems} problems") }
            Ok(())
        }
    }
}

/// `path` = an archive on disk, then entry names: returns the file and the rest of the path.
fn split(path: &str) -> Result<(PathBuf, Vec<String>)> {
    // the shortest prefix, cut at a separator or the whole text, that is a file: the operating system reads
    // the prefix itself (drive, UNC share, \\?\ form), nothing is rebuilt from parts
    let cuts = path.match_indices(['/', '\\']).map(|(i, _)| i).chain([path.len()]);
    for i in cuts {
        let file = Path::new(&path[..i]);
        if file.is_file() {
            return Ok((file.to_path_buf(), path[i..].split(['/', '\\']).filter(|s| !s.is_empty()).map(|s| s.to_string()).collect()));
        }
    }
    bail!("{path}: no archive file in this path")
}

/// `Ctx::open`: the archive has no such entry (any other error is a real one).
#[derive(Debug)]
pub struct NoEntry(String);
impl std::fmt::Display for NoEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for NoEntry {}

/// A name from data (an entry's, a texture's) as a relative path that stays in the folder it is joined
/// to and names no other file there: '/' and '\' separate its parts (written with '/'), empty parts and a
/// root are dropped, and in each part `<>:"|?*` and control characters become '_', as do trailing dots and
/// spaces (Windows drops them: `x.` would be `x`, `..` the folder above), and a Windows device name
/// (`CON`, `nul.txt`) gets a '_' in front.
fn safe(name: &str) -> String {
    let parts: Vec<String> = name
        .split(['/', '\\'])
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut s: String = p.chars().map(|c| if "<>:\"|?*".contains(c) || c.is_control() { '_' } else { c }).collect();
            let kept = s.trim_end_matches(['.', ' ']).len();
            s.replace_range(kept.., &"_".repeat(s.len() - kept));
            if device(&s) { format!("_{s}") } else { s }
        })
        .collect();
    if parts.is_empty() { "_".into() } else { parts.join("/") }
}

/// The joaat of the name `name` is the hash of, from any entry of `a` with that hash that has one: some types have none
/// (a drawable). It cannot be made from the hash.
fn joaat_of(a: &Archive, name: u64) -> Option<u32> {
    a.entries.iter().filter(|e| e.name == name).find_map(|e| e.hash32.filter(|&j| j != 0))
}

/// `out`, with the folder `file` (an archive or a texture store) has in the game folder after it: what
/// `convert` and `extract` write below it is then laid out as the package is, so `mod check` and `mod pack`
/// take it. The game folder is the one of the executable `exe`. `out` as it is for a file at its top, for one
/// outside it, and when `out` ends with that folder already (`-o dub/pack/story000`).
fn placed(exe: &Path, file: &Path, out: &Path) -> PathBuf {
    if exe.as_os_str().is_empty() {
        return out.to_path_buf();
    }
    // the folder of a bare file name is empty: it is the current one
    let dir = |p: &Path| p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf();
    let (game, dir) = (dir(exe), dir(file));
    // as the disk names them, else as they are written: a link in the game folder can lead out of it
    let on_disk = || below(&game.canonicalize().ok()?, &dir.canonicalize().ok()?);
    let written = || below(&plain(&game)?, &plain(&dir)?);
    let Some(folder) = on_disk().or_else(written).filter(|f| !f.as_os_str().is_empty()) else { return out.to_path_buf() };
    let lower = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>();
    if plain(out).is_some_and(|o| lower(&o).ends_with(&lower(&folder))) {
        return out.to_path_buf();
    }
    out.join(folder)
}

/// `p` from the root, with no `.` or `..` in it.
fn plain(p: &Path) -> Option<PathBuf> {
    let mut full = PathBuf::new();
    for c in std::path::absolute(p).ok()?.components() {
        if c == std::path::Component::ParentDir { full.pop(); } else { full.push(c) }
    }
    Some(full)
}

/// The path of `dir` under `game`, in any letter case where the system does not tell them apart.
fn below(game: &Path, dir: &Path) -> Option<PathBuf> {
    let same = |a: &std::ffi::OsStr, b: &std::ffi::OsStr| a == b || cfg!(windows) && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase();
    let mut rest = dir.components();
    game.components().all(|g| rest.next().is_some_and(|d| same(g.as_os_str(), d.as_os_str()))).then(|| rest.as_path().to_path_buf())
}

/// Whether Windows keeps a file name for a device: `CON`, `nul.txt`, `COM1`, and `COM` or `LPT` with a superscript digit too.
pub(crate) fn device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        || stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")).is_some_and(|n| n.len() == n.chars().next().map_or(0, char::len_utf8) && n.starts_with(|c: char| c.is_ascii_digit() || "\u{b9}\u{b2}\u{b3}".contains(c)))
}

/// The file `p` taken for `name` in this run, or an error when another name already took it: `safe` makes
/// `a:b` and `a_b` one name, and Windows does not tell `A` from `a`, so two entries would otherwise write
/// one file without a word.
fn claim(p: &Path, name: &str) -> Result<()> {
    static TAKEN: std::sync::Mutex<BTreeMap<String, String>> = std::sync::Mutex::new(BTreeMap::new());
    let key = p.to_string_lossy();
    let key = if cfg!(target_os = "linux") { key.into_owned() } else { key.to_lowercase() };
    let mut taken = TAKEN.lock().unwrap_or_else(|e| e.into_inner());
    match taken.get(&key) {
        Some(other) if other != name => bail!("{} is already the file of {other}: their names come out as one file name, so {name} is not written", p.display()),
        _ => {
            taken.insert(key, name.to_string());
            Ok(())
        }
    }
}

impl Ctx {
    /// How an entry is shown: its name, or its hash as 16 hex digits, plus the extension of its type.
    fn name(&self, e: &Entry) -> String {
        let ext = e.ty.and_then(|t| self.exe.ext(t));
        let base = match self.names.get(e.name) { Some(n) => n.to_string(), None => format!("{:016x}", e.name) };
        match ext { Some(x) => format!("{base}.{x}"), None => base }
    }

    /// Whether `s` (a shown name, a name with or without its extension, or 16 hex digits) names `e`.
    fn names_entry(&self, s: &str, e: &Entry) -> bool {
        let lower = s.to_ascii_lowercase();
        let ext = e.ty.and_then(|t| self.exe.ext(t));
        // a type extension that is not this entry's names another entry (navmeshes_swaps.zmt and the
        // archive navmeshes_swaps.rpf share a name hash)
        let typed = |x: &str| (0..=0x20u8).any(|t| self.exe.ext(t) == Some(x));
        if let Some((_, x)) = lower.rsplit_once('.') {
            if typed(x) && ext != Some(x) {
                return false;
            }
        }
        let stem = match ext { Some(x) => lower.strip_suffix(&format!(".{x}")).unwrap_or(&lower), None => &lower };
        let hex = stem.len() == 16 && u64::from_str_radix(stem, 16).is_ok_and(|h| h == e.name);
        hex || hash::name64(stem) == e.name
    }

    /// The whole name `e`, which `path` ends with, takes when it is renamed to `new`: a name's hash is of the
    /// entry's path in its archive, so a name without a folder keeps `e`'s own. None when `new` has no name.
    fn new_name(&self, e: &Entry, path: &str, new: &str) -> Result<Option<String>> {
        let new = new.trim().replace('\\', "/");
        if new.is_empty() || new.ends_with('/') {
            return Ok(None);
        }
        if let Some((folder, _)) = new.rsplit_once('/') {
            if folder.to_ascii_lowercase().split('/').any(|p| p.ends_with(".rpf")) {
                bail!("{new}: the new name is the entry's path inside its archive, so leave the archive out");
            }
            return Ok(Some(new.trim_start_matches('/').to_string()));
        }
        let path = path.replace('\\', "/");
        let own = std::iter::successors(Some(path.as_str()), |p| p.split_once('/').map(|x| x.1)).find(|p| p.contains('/') && self.names_entry(p, e));
        let folder = own.or_else(|| self.names.get(e.name)).and_then(|p| p.rsplit_once('/'));
        Ok(Some(folder.map_or(new.clone(), |(f, _)| format!("{f}/{new}"))))
    }

    /// The archive a path names, and the entry when it names one. Names may hold '/', so each step takes
    /// the longest run of path parts that names an entry.
    fn open(&self, path: &str) -> Result<(Archive, Option<Entry>)> {
        self.open_from(path, false)
    }

    /// `open`, without keeping the archive file open (`modpack::Unmapped`): for a file that is written over or renamed
    /// while the archive is in use.
    fn open_unmapped(&self, path: &str) -> Result<(Archive, Option<Entry>)> {
        self.open_from(path, true)
    }

    fn open_from(&self, path: &str, unmapped: bool) -> Result<(Archive, Option<Entry>)> {
        let (file, parts) = split(path)?;
        let mut a = if unmapped { modpack::open_unmapped(self, &file)? } else { Archive::open(&self.exe, &file)? };
        let mut i = 0;
        while i < parts.len() {
            let found = (i + 1..=parts.len()).rev().find_map(|j| {
                let s = parts[i..j].join("/");
                a.entries.iter().find(|e| self.names_entry(&s, e)).map(|e| (j, e.clone()))
            });
            let (j, e) = found.ok_or_else(|| NoEntry(format!("{} is not in {}", parts[i..].join("/"), a.label)))?;
            if j == parts.len() && !a.is_archive(&e) {
                return Ok((a, Some(e)));
            }
            if !a.is_archive(&e) {
                // a file below a file (a converted form such as a texture in a .ztd): no entry of its own
                return Err(NoEntry(format!("{} is not in {}", parts[j..].join("/"), self.name(&e))).into());
            }
            a = a.nested(&self.exe, &e, &self.name(&e))?;
            i = j;
        }
        Ok((a, None))
    }

    /// Like `open`, also returning each enclosing archive with the entry of the next one.
    fn chain(&self, path: &str) -> Result<(Vec<(Archive, Entry)>, Archive, Option<Entry>)> {
        let (file, parts) = split(path)?;
        let mut a = Archive::open(&self.exe, &file)?;
        let mut chain = Vec::new();
        let mut i = 0;
        while i < parts.len() {
            let found = (i + 1..=parts.len()).rev().find_map(|j| {
                let s = parts[i..j].join("/");
                a.entries.iter().find(|e| self.names_entry(&s, e)).map(|e| (j, e.clone()))
            });
            let (j, e) = found.with_context(|| format!("{} is not in {}", parts[i..].join("/"), a.label))?;
            if j == parts.len() && !a.is_archive(&e) {
                return Ok((chain, a, Some(e)));
            }
            let inner = a.nested(&self.exe, &e, &self.name(&e))?;
            chain.push((a, e));
            a = inner;
            i = j;
        }
        Ok((chain, a, None))
    }

    /// What `repack` does to `a`: the files below `dir` as changes, and with `only` the entries no file is for,
    /// to be taken out.
    fn repack_changes(&self, a: &Archive, dir: &Path, only: bool) -> Result<(Vec<write::Change>, Vec<(u64, Option<u8>)>)> {
        let mut changes: Vec<write::Change> = Vec::new();
        let mut from: HashMap<(u64, Option<u8>), String> = HashMap::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for f in std::fs::read_dir(&d).with_context(|| format!("reading {}", d.display()))? {
                let p = f?.path();
                if p.is_dir() { stack.push(p); continue }
                let rel = p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/");
                let (name, ty, hash32) = self.repack_target(a, &rel)?;
                if let Some(other) = from.insert((name, ty), rel.clone()) {
                    bail!("two files, {other} and {rel}, are for one entry of {}: leave one out", a.label);
                }
                let (virt, bytes) = modpack::resource_file(std::fs::read(&p)?);
                changes.push(write::Change { virt, name, hash32, ty, bytes, raw: ty == Some(0) });
            }
        }
        if !only {
            return Ok((changes, Vec::new()));
        }
        ensure!(!changes.is_empty(), "{} holds no files, and --only keeps only what the folder has a file for: nothing of {} would be left. Give the folder with the files to keep", dir.display(), a.label);
        // a change without a type is for the entry of its name that has none, or else for the one whose type has no
        // extension (write::plan_edits)
        let extless = |e: &Entry| e.ty.is_some_and(|t| self.exe.ext(t).is_none()) && !a.entries.iter().any(|o| o.name == e.name && o.ty.is_none());
        let kept = |e: &Entry| from.contains_key(&(e.name, e.ty)) || (from.contains_key(&(e.name, None)) && extless(e));
        let delete = a.entries.iter().filter(|e| !kept(e)).map(|e| (e.name, e.ty)).collect();
        Ok((changes, delete))
    }

    /// The entry of `a` a file `rel` of the folder given to `repack` is for: its name hash, type and joaat. A file
    /// named by 16 hex digits is for the entry of that hash its extension names (several entries may share a hash,
    /// each with a type of its own), or for a new one.
    fn repack_target(&self, a: &Archive, rel: &str) -> Result<(u64, Option<u8>, Option<u32>)> {
        let types = |fit: &[&Entry]| fit.iter().map(|e| e.ty.map_or("none".into(), |t| t.to_string())).collect::<Vec<_>>().join(", ");
        let named = write::naming(&self.exe, rel);
        let ext = rel.rsplit_once('.').map(|x| x.1.to_ascii_lowercase());
        // by the extension, not the type `naming` gives for it: two types may share one (106 and 112 are both .znmd)
        let fits = |e: &&Entry| ext.is_some() && e.ty.and_then(|t| self.exe.ext(t)) == ext.as_deref();
        let Some(h) = rel.split('.').next().filter(|s| s.len() == 16).and_then(|s| u64::from_str_radix(s, 16).ok()) else {
            let fit: Vec<&Entry> = a.entries.iter().filter(|e| e.name == named.0).filter(fits).collect();
            return match fit[..] {
                [] => Ok(named),
                [e] => Ok((named.0, e.ty, named.2)),
                _ => bail!("{rel} fits {} entries of {} (types {}): which one it is for is not known", fit.len(), a.label, types(&fit)),
            };
        };
        let all: Vec<&Entry> = a.entries.iter().filter(|e| e.name == h).collect();
        let typed = named.1.is_some();
        let mut fit: Vec<&Entry> = match &ext {
            // the name `extract` gives the entry whose type has no extension, if one has
            None => match all.iter().copied().filter(|e| e.ty.is_some_and(|t| self.exe.ext(t).is_none())).collect::<Vec<_>>() {
                one if one.len() == 1 => one,
                _ => all.clone(),
            },
            Some(_) => all.iter().copied().filter(fits).collect(),
        };
        if let Some(x) = &ext {
            // an entry without a type is extracted under an extension its contents suggest (`sniff`)
            let guess = ["rpf", "pso", "sgd", "rbf", "xml", "bin"].contains(&x.as_str());
            let untyped = all.iter().copied().filter(|e| e.ty.is_none());
            if all.len() == 1 && guess {
                fit.extend(untyped);
            } else if guess {
                for e in untyped {
                    if a.is_archive(e) && x == "rpf" || a.read(&self.exe, e).is_ok_and(|b| sniff(&b) == x) {
                        fit.push(e);
                    }
                }
            }
            if fit.is_empty() && !typed {
                fit = all.iter().copied().filter(|e| e.ty.is_none_or(|t| self.exe.ext(t).is_none())).collect();
            }
        }
        let shown = || all.iter().map(|e| self.name(e)).collect::<Vec<_>>().join(", ");
        match fit[..] {
            [e] => Ok((e.name, e.ty, e.hash32)),
            [] if all.is_empty() || typed => {
                let hash32 = joaat_of(a, h);
                if hash32.is_none() && !write::no_joaat(&self.exe, named.1) && a.entries.iter().any(|e| e.hash32.is_some()) {
                    eprintln!("warning: {rel} is new in {} and its joaat is not known, so the game may not find it. Name the file by its full name instead of its hash", a.label);
                }
                Ok((h, named.1, hash32))
            }
            [] => bail!("{rel} names no entry of {}: that hash is {} there. Give the file that extension", a.label, shown()),
            // the extension tells nothing more
            _ if fit.iter().all(|e| self.name(e) == self.name(fit[0])) => bail!("{rel} fits {} entries of {} (types {}): which one it is for is not known", fit.len(), a.label, types(&fit)),
            _ => bail!("{rel} fits {} entries of {} ({}): give the file the extension of the one it is for", fit.len(), a.label, shown()),
        }
    }

    /// Rebuilds `a` with `changes`, then each enclosing archive with the one inside replaced, and writes
    /// the outermost to `out`; reads it back to check the changed entries. A file that came up at `out` meanwhile stays,
    /// unless `overwrite`.
    fn write(&self, chain: Vec<(Archive, Entry)>, a: Archive, changes: Vec<write::Change>, out: &Path, overwrite: bool) -> Result<()> {
        self.write_edits(chain, a, changes, &write::Edits::default(), out, overwrite)
    }

    /// `write` with entries of the innermost archive taken out or renamed (`edits`).
    fn write_edits(&self, mut chain: Vec<(Archive, Entry)>, a: Archive, changes: Vec<write::Change>, edits: &write::Edits, out: &Path, overwrite: bool) -> Result<()> {
        not_the_source(&chain, &a, out)?;
        modpack::cut_changes(self, &a, &changes)?;
        let mut edits = edits.clone();
        let label = |i: usize| format!("{}: entry {:016x}", a.label, changes[i].name);
        for i in modpack::texture_lists(self, &a, changes.iter(), &mut edits, &label)? {
            eprintln!("warning: {}: entry {:016x}: {}", a.label, changes[i].name, modpack::UNLISTED);
        }
        for w in maprows::map_rows(self, &a, &changes, &mut edits, &label)? {
            eprintln!("warning: {w}");
        }
        for i in write::without_joaat(&self.exe, &a, &changes) {
            eprintln!("warning: {}: {}", label(i), modpack::NO_JOAAT);
        }
        let edits = &edits;
        let none = write::Edits::default();
        let edits_n = (edits.delete.len(), edits.rename.len());
        let mut edits = Some(edits);

        let expect: Vec<(u64, Vec<u8>)> = changes.iter().map(|c| (c.name, c.bytes.clone())).collect();
        let path: Vec<u64> = chain.iter().map(|(_, e)| e.name).collect();
        let (n, label) = (changes.len(), a.label.clone());
        let mut current = a;
        let mut changes = changes;
        while let Some((parent, e)) = chain.pop() {
            let mut inner = Vec::new();
            write::rebuild_edits(&self.exe, &current, changes, edits.take().unwrap_or(&none), &mut inner)?;
            changes = vec![write::Change { virt: None, name: e.name, hash32: e.hash32, ty: e.ty, bytes: inner, raw: true }];
            current = parent;
        }
        make_folder_of(out)?;
        let edits = edits.take().unwrap_or(&none);
        write_whole(out, |f| write::rebuild_edits(&self.exe, &current, changes, edits, f).map(|_| ()), |tmp| {
            self.reads_back(tmp, &path, &expect)?;
            free_name(out, overwrite)
        })?;
        if quiet() {
        } else if self.json {
            emit(&mut std::io::stdout(), serde_json::json!({ "written": shown(out), "changed": n, "archive": label }))?;
        } else {
            println!("{} written: {}{label}", out.display(), match (n, edits_n) {
                (n, (0, 0)) => format!("{n} entries changed in "),
                (0, (d, r)) => format!("{d} taken out and {r} renamed in "),
                (n, (d, r)) => format!("{n} entries changed, {d} taken out and {r} renamed in "),
            });
        }
        Ok(())
    }

    /// Whether the archive file `written` holds `expect` (name hash, contents) in the archive the name hashes `path`
    /// lead to.
    fn reads_back(&self, written: &Path, path: &[u64], expect: &[(u64, Vec<u8>)]) -> Result<()> {
        // no handle is kept open: the file is renamed next
        let mut back = modpack::open_unmapped(self, written).context("reading back the archive written")?;
        for &h in path {
            let e = back.entries.iter().find(|e| e.name == h && back.is_archive(e)).cloned().with_context(|| format!("{h:016x} missing from what was written"))?;
            back = back.nested(&self.exe, &e, &self.name(&e))?;
        }
        // two entries may share a name: one of them holds the new contents
        for (name, bytes) in expect {
            let mut found = back.entries.iter().filter(|e| e.name == *name).peekable();
            ensure!(found.peek().is_some(), "{name:016x} missing from what was written");
            let mut same = false;
            for e in found {
                same = same || back.is_archive(e) || back.read(&self.exe, e)? == *bytes;
            }
            ensure!(same, "{name:016x} reads back differently");
        }
        Ok(())
    }

    fn entry_json(&self, path: &str, e: &Entry) -> serde_json::Value {
        serde_json::json!({
            "path": path,
            "name": self.names.get(e.name),
            "hash": format!("{:016x}", e.name),
            "type": e.ty.and_then(|t| self.exe.ext(t)),
            "size": e.size,
            "stored": e.stored,
            "offset": e.offset,
            "encrypted": e.cipher.is_some(),
            "chunks": e.chunks.len(),
            "chunk_format": e.chunk_fmt,
            "chunk_sizes": e.chunks.iter().map(|c| c.size).collect::<Vec<_>>(),
            "chunk_stored": e.chunks.iter().map(|c| [c.stored, c.pad, c.codec as u32]).collect::<Vec<_>>(),
            "lead": if e.chunks.is_empty() { 0 } else { e.stored.saturating_sub(e.chunks.iter().map(|c| (c.stored + c.pad) as u64).sum()) },
            "joaat": e.hash32.map(|h| format!("{h:08x}")),
            "digest": e.digest.map(|d| format!("{d:016x}")),
            "virtual": (e.virt > 0).then_some(e.virt),
        })
    }

    fn ls(&self, a: &Archive, recursive: bool, long: bool, out: &mut dyn Write) -> Result<()> {
        for e in &a.entries {
            let name = format!("{}/{}", a.label, self.name(e));
            if self.json {
                emit(out, self.entry_json(&name, e))?;
            } else if long {
                let how = format!("{}{}", if e.cipher.is_some() { "E" } else { "-" }, if e.chunks.is_empty() { "-".into() } else { format!("Z{}", e.chunks.len()) });
                let h32 = e.hash32.map(|k| format!("{k:08x}")).unwrap_or_else(|| "-".repeat(8));
                let dg = e.digest.map(|k| format!("{k:016x}")).unwrap_or_else(|| "-".repeat(16));
                writeln!(out, "{:>12} {:>12} {:>14x} {how:<6} {h32} {dg} {name}", e.size, e.stored, e.offset)?;
            } else {
                writeln!(out, "{name}")?;
            }
            if recursive && a.is_archive(e) {
                self.ls(&a.nested(&self.exe, e, &self.name(e))?, recursive, long, out)?;
            }
        }
        Ok(())
    }

    fn extract_one(&self, a: &Archive, e: &Entry, dir: &Path, n: &Stats) {
        let r = (|| -> Result<()> {
            let data = a.read(&self.exe, e)?;
            let mut name = self.name(e);
            if e.ty.is_none() && self.names.get(e.name).is_none() {
                name = format!("{name}.{}", sniff(&data));
            }
            let p = dir.join(safe(&name));
            claim(&p, &format!("{}/{name}", a.label))?;
            put_new(&p, &data, self.overwrite.load(Ordering::Relaxed))
        })();
        match r {
            Ok(()) => { n.ok.fetch_add(1, Ordering::Relaxed); }
            Err(err) => { n.failed.fetch_add(1, Ordering::Relaxed); eprintln!("{}/{}: {err:#}", a.label, self.name(e)) }
        }
    }

    /// `extract` of a whole archive, laid out as the package is (`placed`).
    fn extract_all(&self, exe: &Path, a: &Archive, out: &Path, pattern: &str, recursive: bool, n: &Stats) {
        self.extract(a, &placed(exe, &a.path, out), pattern, recursive, n)
    }

    fn extract(&self, a: &Archive, out: &Path, pattern: &str, recursive: bool, n: &Stats) {
        let dir = out.join(safe(&a.label));
        let (nested, files): (Vec<&Entry>, Vec<&Entry>) = a.entries.iter().partition(|e| recursive && a.is_archive(e));
        files.par_iter().filter(|e| glob(pattern, &self.name(e))).for_each(|e| self.extract_one(a, e, &dir, n));
        for e in nested {
            match a.nested(&self.exe, e, &self.name(e)) {
                Ok(inner) => self.extract(&inner, out, pattern, recursive, n),
                Err(err) => { n.failed.fetch_add(1, Ordering::Relaxed); eprintln!("{}/{}: {err:#}", a.label, self.name(e)) }
            }
        }
    }

    /// Every archive under `dir` (nested ones included), labelled relative to `dir`.
    fn archives(&self, dir: &Path) -> Result<Vec<Archive>> {
        let mut files = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for f in std::fs::read_dir(&d).with_context(|| format!("reading {}", d.display()))? {
                let p = f?.path();
                if p.is_dir() { stack.push(p) } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("rpf")) { files.push(p) }
            }
        }
        files.sort();
        let tops: Vec<Archive> = files
            .par_iter()
            .filter_map(|f| {
                let rel = f.strip_prefix(dir).unwrap_or(f).to_string_lossy().replace('\\', "/");
                match Archive::open(&self.exe, f) {
                    Ok(mut a) => { a.label = rel; Some(a) }
                    Err(e) => { eprintln!("{rel}: {e:#}"); self.failed.fetch_add(1, Ordering::Relaxed); None }
                }
            })
            .collect();
        Ok(self.with_nested(tops))
    }

    fn nested_all(&self, a: Archive, all: &mut Vec<Archive>) {
        all.extend(self.with_nested(vec![a]));
    }

    /// Each of `archives` followed by the archives in it, at any depth, in their order.
    fn with_nested(&self, archives: Vec<Archive>) -> Vec<Archive> {
        let each: Vec<Vec<Archive>> = archives.into_par_iter().map(|a| self.and_nested(a)).collect();
        each.into_iter().flatten().collect()
    }

    fn and_nested(&self, a: Archive) -> Vec<Archive> {
        let inner: Vec<Archive> = a
            .entries
            .par_iter()
            .filter(|e| a.is_archive(e))
            .filter_map(|e| {
                a.nested(&self.exe, e, &self.name(e))
                    .map_err(|err| { eprintln!("{}/{}: {err:#}", a.label, self.name(e)); self.failed.fetch_add(1, Ordering::Relaxed); })
                    .ok()
            })
            .collect();
        let mut all = vec![a];
        all.extend(self.with_nested(inner));
        all
    }

    /// Calls `f` with every entry under `dir` and its shown name.
    pub(crate) fn walk(&self, dir: &Path, f: &mut dyn FnMut(&Archive, &Entry, &str) -> Result<()>) -> Result<()> {
        for a in self.archives(dir)? {
            for e in &a.entries {
                f(&a, e, &self.name(e))?;
            }
        }
        Ok(())
    }
}

/// An error when `out` is the archive file that is read: the one `chain` starts with, or `a` when it is in no other. The
/// files are compared, not their paths: a hard link and a path through a share name the same one.
fn not_the_source(chain: &[(Archive, Entry)], a: &Archive, out: &Path) -> Result<()> {
    let top = chain.first().map_or(&a.path, |c| &c.0.path);
    ensure!(!mods::one_file(out, top)?, "{} is the archive being read: write to another file", out.display());
    Ok(())
}

/// An error when `out` is one of `files`, which the command reads (`mods::one_file`).
pub(crate) fn not_an_input(out: &Path, files: &[&Path]) -> Result<()> {
    for f in files {
        ensure!(!mods::one_file(out, f)?, "{} is a file being read: write to another file", out.display());
    }
    Ok(())
}

/// An error when `out`, the archive a command is to write, is the one it reads (`not_the_source`), or is a file that is
/// there and `overwrite` isn't given. A device or a pipe is no such file.
pub(crate) fn new_archive(chain: &[(Archive, Entry)], a: &Archive, out: &Path, overwrite: bool) -> Result<()> {
    not_the_source(chain, a, out)?;
    free_name(out, overwrite)
}

/// An error when a file is at `out` and `overwrite` isn't given. Asked before the work, and again just before the new
/// file takes the name.
fn free_name(out: &Path, overwrite: bool) -> Result<()> {
    ensure!(overwrite || !out.is_file(), "{} is there and stays as it is: --overwrite writes over it", out.display());
    Ok(())
}

/// Makes the folder that the file `out` goes into.
fn make_folder_of(out: &Path) -> Result<()> {
    if let Some(d) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
    }
    Ok(())
}

#[derive(Default)]
struct Stats { ok: AtomicUsize, failed: AtomicUsize }

/// Writes `bytes` as the file `p`, its folders made. A file that is there with the same contents is left alone; one with
/// other contents stays as it is and is an error, unless `overwrite`: then the new one is written beside it and takes its
/// name, so the old one is there until the new one is whole, and what is in it stays under any other name it has.
pub(crate) fn put_new(p: &Path, bytes: &[u8], overwrite: bool) -> Result<()> {
    let writing = || format!("writing {}", p.display());
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).with_context(writing)?;
    }
    if overwrite {
        match std::fs::metadata(p) {
            // (written again only when it changes: `write_whole` waits for the disk)
            Ok(m) if m.is_file() && m.len() == bytes.len() as u64 && std::fs::read(p).is_ok_and(|b| b == bytes) => return Ok(()),
            Err(_) if !device_path(p) => {}
            _ => return write_whole(p, |f| Ok(f.write_all(bytes)?), |_| Ok(())),
        }
        let tmp = mods::partial(p);
        let done = mods::new_file(&tmp).and_then(|mut f| f.write_all(bytes)).and_then(|()| mods::patiently(|| std::fs::rename(&tmp, p)));
        if done.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        return done.with_context(writing);
    }
    // the file is made only if there is none, so one that comes up meanwhile stays too
    match std::fs::OpenOptions::new().write(true).create_new(true).open(p) {
        Ok(mut f) => {
            let done = f.write_all(bytes);
            drop(f);
            if done.is_err() {
                let _ = std::fs::remove_file(p);
            }
            done.with_context(writing)
        }
        Err(err) => match std::fs::metadata(p) {
            Ok(m) if m.is_file() => {
                // the size first: a file is read only when it can be the same
                let same = m.len() == bytes.len() as u64 && std::fs::read(p).with_context(|| format!("reading {}", p.display()))? == bytes;
                ensure!(same, "{} is there with other contents and stays as it is: --overwrite writes over it", p.display());
                Ok(())
            }
            _ => Err(err).with_context(writing),
        },
    }
}

/// Whether `p` is a device such as NUL: Windows gives no metadata for it, but its full path is \\.\NUL.
fn device_path(p: &Path) -> bool {
    cfg!(windows) && std::path::absolute(p).is_ok_and(|p| p.as_os_str().to_string_lossy().starts_with(r"\\.\"))
}

/// Writes `out` whole or not at all: `fill` writes a new file beside it, which takes its name once `check` passed.
/// When either fails, the new file goes and what `out` was stays. An `out` that is read-only is an error on every system.
pub(crate) fn write_whole(out: &Path, fill: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> Result<()>, check: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let creating = || format!("creating {}", out.display());
    let there = std::fs::metadata(out).ok();
    if there.is_none() && device_path(out) || there.as_ref().is_some_and(|m| !m.is_file()) {
        // a device or a pipe is written to, never replaced (a folder is an error here)
        let mut f = std::io::BufWriter::new(std::fs::File::create(out).with_context(creating)?);
        fill(&mut f)?;
        return Ok(f.flush()?);
    }
    if let Some(m) = &there {
        ensure!(!m.permissions().readonly(), "{} is read-only: it stays as it is", out.display());
        // elsewhere than on Windows a rename goes over a file that can't be written, so ask the file itself
        if cfg!(unix) {
            std::fs::OpenOptions::new().write(true).open(out).with_context(|| format!("writing {}", out.display()))?;
        }
    }
    // a link stays one: the file it names is replaced
    let out = if there.is_some() { std::fs::canonicalize(out).with_context(creating)? } else { out.to_path_buf() };
    out.file_name().with_context(creating)?;
    let tmp = mods::partial(&out);
    let done = (|| {
        let mut f = std::io::BufWriter::new(mods::new_file(&tmp).with_context(creating)?);
        fill(&mut f)?;
        f.into_inner().map_err(|e| e.into_error()).with_context(|| format!("writing {}", out.display()))?.sync_all()?;
        check(&tmp)?;
        mods::patiently(|| std::fs::rename(&tmp, &out)).with_context(|| format!("replacing {}", out.display()))
    })();
    if done.is_err() {
        let _ = mods::patiently(|| std::fs::remove_file(&tmp));
    }
    done
}

fn sniff(data: &[u8]) -> &'static str {
    let d = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    match d.get(..4).unwrap_or(d) {
        b"9FPR" => "rpf",
        b"PSIN" => "pso",
        b"SGD5" => "sgd",
        b"RBF0" => "rbf",
        _ if d.starts_with(b"<") => "xml",
        _ => "bin",
    }
}

fn info(ctx: &Ctx, a: &Archive) -> Result<()> {
    let h = &a.header;
    if ctx.json {
        let mut types = BTreeMap::<String, usize>::new();
        for e in &a.entries {
            *types.entry(e.ty.map_or("none".into(), |t| ctx.exe.ext(t).map_or_else(|| format!("type {t}"), str::to_string))).or_default() += 1;
        }
        return emit(&mut std::io::stdout(), serde_json::json!({
            "archive": a.label,
            "id": format!("{:016x}", h.id()),
            "platform": a.platform.name,
            "entries": a.entries.len(),
            "toc_size": h.toc_size(),
            "toc_end": h.toc_end(),
            "toc_cipher": h.crypt(),
            "encrypted": a.entries.iter().filter(|e| e.cipher.is_some()).count(),
            "compressed": a.entries.iter().filter(|e| !e.chunks.is_empty()).count(),
            "named": a.entries.iter().filter(|e| ctx.names.get(e.name).is_some()).count(),
            "decoded_bytes": a.entries.iter().map(|e| e.size).sum::<u64>(),
            "types": types,
            "columns": a.columns.iter().map(|(h, r, s)| serde_json::json!({ "hash": format!("{h:016x}"), "values": r, "stride": s })).collect::<Vec<_>>(),
        }));
    }
    println!("{}", a.label);
    println!("  id          {:016x}", h.id());
    println!("  platform    {}", a.platform.name);
    println!("  entries     {}", h.entries());
    println!("  TOC         0x{:X} bytes (ends 0x{:X})", h.toc_size(), h.toc_end());
    println!("  TOC cipher  0x{:02X}", h.crypt());
    let enc = a.entries.iter().filter(|e| e.cipher.is_some()).count();
    let packed = a.entries.iter().filter(|e| !e.chunks.is_empty()).count();
    let named = a.entries.iter().filter(|e| ctx.names.get(e.name).is_some()).count();
    let total: u64 = a.entries.iter().map(|e| e.size).sum();
    println!("  encrypted   {enc}, compressed {packed}, {} MB decoded", total >> 20);
    println!("  named       {named} of {}", a.entries.len());
    let mut types = BTreeMap::<String, usize>::new();
    for e in &a.entries {
        let t = match e.ty { Some(t) => ctx.exe.ext(t).map_or_else(|| format!("type {t}"), str::to_string), None => "(none)".into() };
        *types.entry(t).or_default() += 1;
    }
    println!("  types       {}", types.iter().map(|(t, n)| format!("{t} {n}")).collect::<Vec<_>>().join(", "));
    println!("  columns");
    for (hash, rows, stride) in &a.columns {
        println!("    {hash:016x}  {rows:>7} values x {stride} bytes");
    }
    Ok(())
}

/// The hashes that still want a name, with a bit for each in front: the rules try billions of names and nearly all
/// of them are no entry's, which the bit alone says.
struct Need {
    set: HashSet<u64>,
    bits: Vec<u64>,
}

impl Need {
    const BITS: u64 = 1 << 25;

    fn new(set: HashSet<u64>) -> Need {
        let mut bits = vec![0; (Need::BITS / 64) as usize];
        for h in &set {
            let b = h % Need::BITS;
            bits[(b / 64) as usize] |= 1 << (b % 64);
        }
        Need { set, bits }
    }

    fn contains(&self, h: &u64) -> bool {
        let b = h % Need::BITS;
        self.bits[(b / 64) as usize] >> (b % 64) & 1 == 1 && self.set.contains(h)
    }

    fn len(&self) -> usize {
        self.set.len()
    }
}

/// The names of vicerpf's own list, `name<TAB>how`: what `names build --offline --with-source` made of Xbox 1.0.2.1.
fn own_names() -> Result<String> {
    use std::io::Read;
    let mut text = String::new();
    flate2::read::GzDecoder::new(&include_bytes!("../names/vicerpf-names.tsv.gz")[..]).read_to_string(&mut text)?;
    Ok(text)
}

/// What one `names_build` makes: the whole list, or for the window its quick part and then the rest.
#[derive(Clone, Copy, PartialEq)]
enum Pass {
    Whole,
    /// the archives' contents are not read
    Quick,
    Rest,
}

/// The threads for the part of the list that is made while the person goes on, maybe into the game: at most half of the cores, and
/// processor, disk and memory go to every other program first.
fn behind() -> Result<rayon::ThreadPool> {
    let half = std::thread::available_parallelism().map_or(1, |n| n.get() / 2);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(half.clamp(1, rayon::current_num_threads()));
    #[cfg(windows)]
    let pool = {
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn GetCurrentThread() -> isize;
            fn SetPriorityClass(process: isize, class: u32) -> i32;
            fn SetThreadPriority(thread: isize, priority: i32) -> i32;
        }
        // IDLE_PRIORITY_CLASS
        unsafe { SetPriorityClass(GetCurrentProcess(), 0x40) };
        // THREAD_MODE_BACKGROUND_BEGIN, on each thread: PROCESS_MODE_BACKGROUND_BEGIN keeps the program's memory so small that the
        // list wasn't done after 20 minutes
        pool.start_handler(|_| {
            unsafe { SetThreadPriority(GetCurrentThread(), 0x0001_0000) };
        })
    };
    Ok(pool.build()?)
}

/// Puts this thread behind every normal one, so a game that runs beside a long job gets the processor first.
fn below_normal() {
    #[cfg(windows)]
    {
        extern "system" {
            fn GetCurrentThread() -> isize;
            fn SetThreadPriority(thread: isize, priority: i32) -> i32;
        }
        // THREAD_PRIORITY_BELOW_NORMAL
        unsafe { SetThreadPriority(GetCurrentThread(), -1) };
    }
}

/// `names build --quick-first`: the list can be used after the quick part, and gets the rest behind it. A list that has its quick
/// part goes on from there.
fn names_quick_first(ctx: Ctx, dir: &Path, max_mb: u64) -> Result<()> {
    let path = ctx.names.path.clone().context("no place for the name list: pass --names")?;
    let whole = |ctx: Ctx, fetch| -> Result<()> { behind()?.install(|| names_build(ctx, dir, max_mb, &[], true, fetch, Pass::Rest, None)) };
    if ctx.names.len() > 0 && Names::part(&path).as_deref() == Some(names::PART_QUICK) {
        return whole(ctx, false);
    }
    let mut names = Names::default();
    names.path = Some(path.clone());
    let next = Ctx { exe: ctx.exe.clone(), names, failed: Default::default(), json: ctx.json, plugins: Vec::new(), overwrite: Default::default(), models: Default::default() };
    names_build(ctx, dir, max_mb, &[], false, true, Pass::Quick, None)?;
    let Some(part) = Names::part(&path) else { return Ok(()) };
    eprintln!("the list can be used. Going on with the names that are written in the archives");
    whole(next, part == names::PART_DOWNLOAD)
}

#[allow(clippy::too_many_arguments)]
fn names_build(mut ctx: Ctx, dir: &Path, max_mb: u64, add: &[PathBuf], scan: bool, fetch: bool, pass: Pass, sources: Option<&Path>) -> Result<()> {
    let path = ctx.names.path.clone().context("no place for the name list: pass --names")?;
    let (_lock, waited) = Names::lock(&path, || eprintln!("another vicerpf is making the name list: waiting for it"));
    if waited || pass == Pass::Rest || (ctx.names.len() == 0 && path.exists()) {
        ctx.names = Names::load(Some(path.clone()))?;
        // another window's build made it
        let there = match (pass, Names::part(&path).as_deref()) {
            (Pass::Whole, _) => false,
            (_, None) => true,
            (pass, Some(part)) => pass == Pass::Quick && part == names::PART_QUICK,
        };
        if there && ctx.names.len() > 0 {
            eprintln!("the other vicerpf made it: {} names in {}", ctx.names.len(), path.display());
            return Ok(());
        }
    }
    let before = ctx.names.len();
    let part = Names::part(&path);
    // downloaded while the archives are read
    let public = fetch.then(|| std::thread::spawn(|| public_names(&[2, 5, 15])));
    let step = |n: u32, what: &str| eprintln!("step {n} of 5: {what}");
    step(1, "reading the archives' tables");
    let archives = ctx.archives(dir)?;
    let mut need: HashSet<u64> = archives.iter().flat_map(|a| a.entries.iter().map(|e| e.name)).collect();
    // the texture stores key textures by the same hash of their names: those are names to find too
    let stores = model::Stores::open(dir);
    let textures = stores.hashes().filter(|h| need.insert(*h)).count();
    let need = Need::new(need);
    eprintln!("{} archives, {} distinct names to find ({textures} of them textures of the stores), {} known", archives.len(), need.len(), ctx.names.len());
    // each name with the file it was found in; an entry as \x01<archive index>\x01<hash>, its path written at the end
    let found = std::sync::Mutex::new(HashMap::<String, String>::new());
    let formats = std::sync::Mutex::new(HashSet::<String>::new());
    let check = |data: &[u8], src: &str, local: &mut HashMap<String, String>| {
        names::tokens(data, |t| {
            if t.contains('%') {
                // format strings: expanded after the scan; kept per variant (mount prefix and folders cut)
                let mut f = formats.lock().unwrap();
                names::variants(t, |v| { f.insert(v.to_string()); });
            }
            names::variants(t, |v| {
                if need.contains(&hash::name64(v)) && !local.contains_key(v) {
                    local.insert(v.to_string(), src.to_string());
                }
            })
        })
    };
    // name lists, then the loose files of the package (the executable among them), then every entry's contents
    step(2, "the name lists");
    let mut local = HashMap::new();
    // the list written with --with-source says where this build found each name, so it starts from nothing
    if sources.is_none() {
        let own = own_names()?;
        local.extend(own.lines().filter_map(|l| l.split_once('\t')).filter(|(n, _)| need.contains(&hash::name64(n))).map(|(n, w)| (n.to_string(), w.to_string())));
        eprintln!("vicerpf's own list: {} names", local.len());
    }
    let mut missing = false;
    if let Some(t) = public {
        match t.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the download stopped"))) {
            Ok(text) => {
                check(&text, PUBLIC_NAMES, &mut local);
                eprintln!("{PUBLIC_NAMES}: {} names", local.len());
            }
            // the list there is holds all that is left to find quickly
            Err(err) if pass == Pass::Quick && before > 0 && part.as_deref() != Some(names::PART_STOPPED) => bail!("{PUBLIC_NAMES} not read ({err:#}); the name list stays as it was"),
            Err(err) => {
                missing = true;
                eprintln!("warning: {PUBLIC_NAMES} not read ({err:#}); going on without it");
            }
        }
    }
    for f in add {
        let text = std::fs::read(f).with_context(|| format!("reading {}", f.display()))?;
        check(&text, &f.display().to_string(), &mut local);
        eprintln!("{}: {} names", f.display(), local.len());
    }
    // most names are known now: the window can show them while the rest is found
    if before == 0 && sources.is_none() {
        for (n, w) in &local {
            ctx.names.add_how(n, w);
        }
        Names::set_part(&path, Some(names::PART_STOPPED))?;
        ctx.names.save(&path)?;
        eprintln!("the first {} names are in {}", ctx.names.len(), path.display());
    }
    step(3, if scan { "names in the game's files" } else { "names in the game's loose files" });
    let mut loose = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for f in std::fs::read_dir(&d)? {
            let p = f?.path();
            if p.is_dir() { stack.push(p) } else if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("rpf")) { loose.push(p) }
        }
    }
    loose.sort();
    let read = |p: &PathBuf| -> Result<HashMap<String, String>> {
        use std::io::Read;
        // large loose files are texture databases: only their first 64 MB (where their index is) is read
        let size = std::fs::metadata(p)?.len();
        let (mut data, mut names) = (Vec::new(), HashMap::new());
        std::fs::File::open(p)?.take(if size <= 256 << 20 { size } else { 64 << 20 }).read_to_end(&mut data)?;
        check(&data, &p.strip_prefix(dir).unwrap_or(p).to_string_lossy().replace('\\', "/"), &mut names);
        Ok(names)
    };
    // a few at a time: some are large. In their order, so that a name is said to be from the first file with it
    for some in loose.chunks(16) {
        for names in some.par_iter().map(read).collect::<Result<Vec<_>>>()? {
            for (n, s) in names {
                local.entry(n).or_insert(s);
            }
        }
    }
    eprintln!("lists and loose files: {} names, {} format strings", local.len(), formats.lock().unwrap().len());
    found.lock().unwrap().extend(local);
    if scan {
        let jobs: Vec<(usize, &Archive, &Entry)> = archives
            .iter()
            .enumerate()
            .flat_map(|(i, a)| a.entries.iter().filter(|e| e.ty != Some(0) && e.size <= max_mb << 20).map(move |e| (i, a, e)))
            .collect();
        let done = AtomicUsize::new(0);
        let total = jobs.len();
        jobs.par_iter().for_each(|&(i, a, e)| {
            let mut local = HashMap::new();
            if let Ok(data) = a.read(&ctx.exe, e) {
                check(&data, &format!("\x01{i:06}\x01{:016x}", e.name), &mut local);
            }
            if !local.is_empty() {
                // the first file in package order, whatever order the threads read them in (lists and loose files first)
                let mut f = found.lock().unwrap();
                for (n, s) in local {
                    let w = f.entry(n).or_insert_with(|| s.clone());
                    if w.starts_with('\x01') && s < *w {
                        *w = s;
                    }
                }
            }
            let d = done.fetch_add(1, Ordering::Relaxed) + 1;
            if d % 50_000 == 0 {
                eprintln!("  {d} of {total} entries read, {} names", found.lock().unwrap().len());
            }
        });
    }
    if missing && scan {
        // the scan took minutes: GitHub may answer now
        if let Ok(text) = public_names(&[]) {
            missing = false;
            let mut local = HashMap::new();
            check(&text, PUBLIC_NAMES, &mut local);
            eprintln!("{PUBLIC_NAMES}, tried again: {} names", local.len());
            let mut f = found.lock().unwrap();
            for (n, s) in local {
                f.insert(n, s);
            }
        }
    }
    let (found, formats) = (found.into_inner().unwrap(), formats.into_inner().unwrap());
    step(4, "names made from the known ones");
    finish_build(ctx, before, found, formats, &need, &path, dir, archives, sources)?;
    // beside the list, for the window's next start; a build asked to leave the download out says nothing of it
    if missing {
        Names::set_part(&path, Some(names::PART_DOWNLOAD))?;
        eprintln!("the public name list is missing in it: `vicerpf names build` tries again");
    } else if pass == Pass::Quick {
        // a list that was whole before stays one
        if before == 0 || part.is_some() {
            Names::set_part(&path, Some(names::PART_QUICK))?;
        }
    } else if fetch || part.as_deref() != Some(names::PART_DOWNLOAD) {
        Names::set_part(&path, None)?;
    }
    Ok(())
}

/// ViceViewerVI's name list (MIT): read at run time and kept only in the user's own list, never shipped.
const PUBLIC_NAMES: &str = "https://raw.githubusercontent.com/rpfexplorer/ViceViewerVI/main/src/names.txt.gz";

/// The public list, asked for again after each of `waits` (seconds) while it does not come: GitHub answers 503 at times.
fn public_names(waits: &[u64]) -> Result<Vec<u8>> {
    let mut waits = waits.iter();
    loop {
        match public_names_once() {
            Err(e) => match waits.next() {
                Some(s) => {
                    eprintln!("{PUBLIC_NAMES}: {e:#}; trying again in {s} seconds");
                    std::thread::sleep(std::time::Duration::from_secs(*s));
                }
                None => return Err(e),
            },
            ok => return ok,
        }
    }
}

fn public_names_once() -> Result<Vec<u8>> {
    use std::io::Read;
    let secs = |s| Some(std::time::Duration::from_secs(s));
    // a server that says nothing must not hold the build up for good
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(secs(15)).timeout_recv_response(secs(30)).timeout_recv_body(secs(300)).build().into();
    let gz = agent.get(PUBLIC_NAMES).call()?.body_mut().with_config().limit(256 << 20).read_to_vec()?;
    let mut text = Vec::new();
    flate2::read::GzDecoder::new(&gz[..]).read_to_end(&mut text)?;
    Ok(text)
}

/// What the unnamed map files hold about their own names: (archive index, entry hash, the joaat of the name, the
/// parent's joaat, numbers of their data: the least and greatest LOD distance of their entities, an
/// entity's own or else its archetype's from the package's .ztyp files, rounded, floored and ceiled, and
/// the entity count).
fn map_facts(ctx: &Ctx, archives: &[Archive]) -> Vec<(usize, u64, u32, u32, Vec<u32>, u32, u32)> {
    let tag = |n: &str| format!("<_0x{:08X}>", hash::joaat(n));
    let (name, lod, arch, parent) = (tag("name"), "<_0xBF74DFA7>", "<_0xA023A02C>", "<_0x6C0F9C8C>");
    let field = |s: &str, t: &str| -> Option<String> { let a = s.find(t)? + t.len(); Some(s[a..a + s[a..].find('<')?].to_string()) };
    let hex = |v: String| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok();
    let xml = |a: &Archive, e: &Entry| {
        let none = |_: u32| None;
        a.read(&ctx.exe, e).ok().and_then(|d| pso::to_xml(&d, e.virt, &psin::Dict(&none)).ok().flatten())
    };
    let of = |x: &str| archives.iter().enumerate().flat_map(|(i, a)| a.entries.iter().filter(|e| e.virt > 0 && e.ty.and_then(|t| ctx.exe.ext(t)) == Some(x)).map(move |e| (i, a, e))).collect::<Vec<_>>();
    // archetypes: each item's first name and LOD distance (its extensions come after them)
    let types: HashMap<u32, f32> = of("ztyp")
        .par_iter()
        .flat_map_iter(|(_, a, e)| {
            let x = xml(a, e).unwrap_or_default();
            x.split("<Item type=").filter_map(|it| Some((hex(field(it, &name)?)?, field(it, lod)?.parse::<f32>().ok()?))).collect::<Vec<_>>()
        })
        .collect();
    let maps: Vec<_> = of("zmap").into_iter().filter(|(_, _, e)| ctx.names.get(e.name).is_none()).collect();
    maps.par_iter()
        .filter_map(|&(i, a, e)| {
            let x = xml(a, e)?;
            let (own, p) = (hex(field(&x, &name)?)?, hex(field(&x, parent)?)?);
            let mut d = Vec::new();
            for it in x.split("<Item type=").filter(|it| it.contains(arch)) {
                let l: f32 = field(it, lod)?.parse().ok()?;
                d.push(if l < 0.0 { *types.get(&hex(field(it, arch)?)?)? } else { l });
            }
            if d.is_empty() || p == 0 {
                return None;
            }
            let (lo, hi) = (d.iter().copied().fold(f32::MAX, f32::min), d.iter().copied().fold(0.0, f32::max));
            let mut n: Vec<u32> = [lo.round(), lo.floor(), lo.ceil(), hi.round(), hi.floor(), hi.ceil(), d.len() as f32].iter().map(|v| *v as u32).collect();
            n.sort_unstable();
            n.dedup();
            Some((i, e.name, own, p, n, lo.round() as u32, hi.round() as u32))
        })
        .collect()
}

/// The candidates `f` makes for each of `jobs` that name an entry. Candidates must be lowercase (their
/// hash is taken as they are).
fn hits<T: Sync>(jobs: &[T], need: &Need, f: impl Fn(&T, &mut dyn FnMut(&str)) + Sync) -> HashSet<String> {
    jobs.par_iter()
        .fold(HashSet::new, |mut acc, j| {
            f(j, &mut |c: &str| {
                if need.contains(&hash::murmur3_lo(c.as_bytes())) {
                    acc.insert(c.to_string());
                }
            });
            acc
        })
        .reduce(HashSet::new, |mut a, b| { a.extend(b); a })
}

/// Texts in the order they were first seen. The rules below only ever learn more names, so what a rule has tried
/// of a list is a count, and the next round or pass tries what came after it.
#[derive(Default)]
struct Seen {
    list: Vec<String>,
    set: HashSet<u64>,
}

impl Seen {
    fn more<S: AsRef<str>>(&mut self, texts: impl IntoIterator<Item = S>) {
        for t in texts {
            if self.set.insert(hash::murmur3_lo(t.as_ref().as_bytes())) {
                self.list.push(t.as_ref().to_string());
            }
        }
    }
}

/// Adds `got` to the list as made by `rule`; how many were new.
fn keep(names: &mut Names, got: impl IntoIterator<Item = String>, rule: &str) -> usize {
    got.into_iter().filter(|n| names.add_how(n, rule)).count()
}

/// Adds `found` (each name with the file it was found in), then the names the rules of names::RULES make
/// from the known ones, every rule in turn until a pass adds under 100. With `sources`, writes there each
/// name with how it was found.
#[allow(clippy::too_many_arguments)]
fn finish_build(mut ctx: Ctx, before: usize, found: HashMap<String, String>, formats: HashSet<String>, need: &Need, path: &Path, dir: &Path, archives: Vec<Archive>, sources: Option<&Path>) -> Result<()> {
    for (n, w) in &found {
        ctx.names.add_how(n, w);
    }
    let formats: Vec<String> = formats.into_iter().collect();
    let new = keep(&mut ctx.names, hits(&formats, need, |f, out| names::format_names(f, out)), "format");
    eprintln!("{} format strings: {new} new", formats.len());
    let new = keep(&mut ctx.names, hits(names::PATTERNS, need, |f, out| names::format_names(f, out)), "pattern");
    eprintln!("patterns: {new} new");
    // occlusion data is filed under 32-bit values written in decimal (`18590720`): every one is tried
    let lows: Vec<u64> = (0..1u64 << 32).step_by(1 << 20).collect();
    let new = keep(&mut ctx.names, hits(&lows, need, |&lo, out| {
        use std::fmt::Write as _;
        let mut buf = String::new();
        for v in lo..lo + (1 << 20) {
            buf.clear();
            let _ = write!(buf, "{v}");
            out(&buf);
        }
    }), "decimal");
    eprintln!("decimal numbers: {new} new");
    let mut new = 0;
    for (n, round) in names::SPEECH_NAMES.lines().filter_map(|l| l.split_once('\t')) {
        let how = if round.starts_with("nsmart") { format!("speech: {round}") } else { format!("speech: {round}, see tools/speechsearch") };
        if need.contains(&hash::name64(n)) && ctx.names.add_how(n, &how) {
            new += 1;
        }
    }
    eprintln!("speech names of the speech searches: {new} new");
    let mut new = 0;
    for (n, rule) in names::SEARCH_NAMES.lines().filter_map(|l| l.split_once('\t')) {
        if need.contains(&hash::name64(n)) && ctx.names.add_how(n, &format!("search: {rule}")) {
            new += 1;
        }
    }
    eprintln!("names of the statistical search: {new} new");
    // the numbered rules see each name once: names fed to them, templates expanded, letter places changed
    let (mut fed, mut seen, mut slots) = (HashSet::<String>::new(), HashSet::<String>::new(), HashSet::<String>::new());
    let mut pairs = HashMap::<String, (usize, String, [usize; 2])>::new();
    let mut series = HashMap::<String, usize>::new();
    let mut based = HashSet::<String>::new();
    let mut facts: Option<Vec<(usize, u64, u32, u32, Vec<u32>, u32, u32)>> = None;
    // what the rules that go around all names have tried: each start the first ends, each wrapping the first names
    let (mut all, mut starts, mut ends) = (Seen::default(), Seen::default(), Seen::default());
    let mut joined = Vec::<usize>::new();
    let mut wrapped = HashMap::<(String, String), usize>::new();
    let mut filled = 0;
    let (mut by_shape, mut shaped) = (HashMap::<String, Vec<String>>::new(), 0);
    let mut affixed = HashMap::<names::Affix, usize>::new();
    let mut siblings = vec![0; archives.len()];
    let sformats: Vec<(String, String, Vec<u64>)> = {
        let mut set = HashSet::new();
        if let Some(d) = Exe::find(dir).ok().and_then(|p| std::fs::read(p).ok()) {
            names::tokens(&d, |t| {
                if let Some(f) = names::s_format(t) {
                    set.insert(f);
                }
            });
        }
        set.into_iter().collect()
    };
    for pass in 1..=6 {
        let at = ctx.names.len();
        // the start of a known name on its own (`csc_mlm_dlvr3` from `csc_mlm_dlvr3_po_rmndr`: text tables
        // are named after the conversations their lines belong to)
        let (alone, _) = names::parts(ctx.names.all(), 1);
        let new = keep(&mut ctx.names, alone.into_iter().filter(|s| need.contains(&hash::name64(s))).collect::<Vec<_>>(), "start");
        eprintln!("pass {pass}: starts of names, {new} new");
        if pass == 1 {
            // map swaps: `<swap>_navmesh[x][y]` and `<swap>_coverregion[x][y]`, the swap names being the strings
            // of the *_swaps manifests (navmeshes_swaps.zmt) and the cells those of the known grid names
            let cells: Vec<(u32, u32)> = ctx.names.all().flat_map(|n| {
                let mut v = Vec::new();
                let mut rest = n;
                while let Some(i) = rest.find('[') {
                    let t = &rest[i + 1..];
                    let parse = |t: &str| -> Option<(u32, u32, usize)> {
                        let (x, t2) = t.split_once("][")?;
                        let (y, _) = t2.split_once(']')?;
                        Some((x.parse().ok()?, y.parse().ok()?, x.len() + y.len() + 3))
                    };
                    match parse(t) {
                        Some((x, y, len)) => { v.push((x, y)); rest = &t[len..]; }
                        None => rest = t,
                    }
                }
                v
            }).collect::<HashSet<_>>().into_iter().collect();
            let mut swaps = HashSet::new();
            for a in archives.iter().filter(|a| a.label.contains("navmeshes")) {
                for e in a.entries.iter().filter(|e| e.ty != Some(0) && ctx.names.get(e.name).is_some_and(|n| n.ends_with("_swaps"))) {
                    if let Ok(d) = a.read(&ctx.exe, e) {
                        names::tokens(&d, |t| { swaps.insert(t.to_ascii_lowercase()); });
                    }
                }
            }
            let swaps: Vec<String> = swaps.into_iter().collect();
            let new = keep(&mut ctx.names, hits(&swaps, need, |s, out| {
                for &(x, y) in &cells {
                    for kind in ["navmesh", "coverregion"] {
                        out(&format!("{s}_{kind}[{x}][{y}]"));
                    }
                }
            }), "swap");
            eprintln!("map swaps: {} swaps x {} cells, {new} new", swaps.len(), cells.len());
        }
        // a known name's start joined to another's end (parts seen five times or more: ~1.6e9 tries a round)
        for round in 1..=4 {
            let (s, e) = names::parts(ctx.names.all(), 5);
            starts.more(s);
            ends.more(e);
            joined.resize(starts.list.len(), 0);
            let jobs: Vec<(&str, &[String])> = starts.list.iter().zip(&joined).map(|(s, &n)| (s.as_str(), &ends.list[n..])).collect();
            let tries: usize = jobs.iter().map(|j| j.1.len()).sum();
            let got = hits(&jobs, need, |(s, ends), out| {
                let mut buf = String::new();
                for e in *ends {
                    buf.clear();
                    buf.push_str(s);
                    buf.push_str(e);
                    out(&buf);
                }
            });
            joined.fill(ends.list.len());
            let new = keep(&mut ctx.names, got, "join");
            eprintln!("joined names, round {round}: {} starts x {} ends, {tries} not tried yet, {new} new", starts.list.len(), ends.list.len());
            if new < 1000 { break }
        }
        // a wrapping seen around known names, around every name (`clothsim_<model>_cloth001`: up to
        // 4,000 wrappings x 1.2e6 names a round)
        for round in 1..=3 {
            all.more(ctx.names.all());
            let wraps = names::wraps(all.list.iter().map(String::as_str), 2, 4000);
            // in pieces of names, so that a few new wrappings around all names still keep every thread busy
            let jobs: Vec<(&(String, String), &[String])> = wraps
                .iter()
                .flat_map(|w| all.list[wrapped.get(w).copied().unwrap_or(0)..].chunks(20_000).map(move |c| (w, c)))
                .collect();
            let got = hits(&jobs, need, |((p, s), names), out| {
                let mut buf = String::new();
                for b in *names {
                    buf.clear();
                    buf.push_str(p);
                    buf.push_str(b);
                    buf.push_str(s);
                    out(&buf);
                }
            });
            let count = wraps.len();
            wrapped.extend(wraps.into_iter().map(|w| (w, all.list.len())));
            let new = keep(&mut ctx.names, got, "wrap");
            eprintln!("wrapped names, round {round}: {count} wrappings, {new} new");
            if new < 200 { break }
        }
        for round in 1..=4 {
            // one expansion per template; grids (two numbers) only when four names share the template, and a
            // series (every number below 100,000) when twenty do; each single letter once per template
            let fresh: Vec<String> = ctx.names.all().filter(|n| !fed.contains(*n)).map(str::to_string).collect();
            fed.extend(fresh.iter().cloned());
            let fresh_names = fresh.clone();
            let mut jobs: Vec<(String, Vec<usize>)> = Vec::new();
            let mut wide: Vec<(String, usize)> = Vec::new();
            let mut lettered: Vec<(String, usize)> = Vec::new();
            for n in fresh {
                let runs = names::digit_runs(&n);
                for k in 0..runs.len().min(6) {
                    let t = names::template(&n, &runs, &[k]);
                    let c = series.entry(t.clone()).or_default();
                    *c += 1;
                    if *c == 20 {
                        wide.push((n.clone(), k));
                    }
                    if seen.insert(t) {
                        jobs.push((n.clone(), vec![k]));
                    }
                    for k2 in k + 1..runs.len().min(k + 3) {
                        let slot = pairs.entry(names::template(&n, &runs, &[k, k2])).or_insert((0, n.clone(), [k, k2]));
                        slot.0 += 1;
                        if slot.0 == 4 {
                            jobs.push((slot.1.clone(), slot.2.to_vec()));
                        }
                    }
                }
                for i in names::letter_slots(&n) {
                    if slots.insert(format!("{}\x01{}", &n[..i], &n[i + 1..])) {
                        lettered.push((n.clone(), i));
                    }
                }
            }
            let got = hits(&jobs, need, |(n, which), out| {
                let runs = names::digit_runs(n);
                names::expand(n, &runs, which, &mut *out);
                if let [k] = which[..] {
                    names::widen(n, &runs, k, out);
                }
            });
            let got_wide = hits(&wide, need, |(n, k), out| names::expand_series(n, &names::digit_runs(n), *k, out));
            let got_letters = hits(&lettered, need, |(n, i), out| names::letters(n, *i, out));
            let got_counts = hits(&fresh_names, need, |n, out| {
                use std::fmt::Write as _;
                let mut buf = String::new();
                for v in 0..100 {
                    buf.clear();
                    let _ = write!(buf, "{n}{v}");
                    out(&buf);
                }
            });
            let new = [keep(&mut ctx.names, got, "number"), keep(&mut ctx.names, got_wide, "series"), keep(&mut ctx.names, got_letters, "letter"), keep(&mut ctx.names, got_counts, "count")];
            eprintln!("numbered names, round {round}: {} templates, {} series, {} letter places; {} + {} + {} + {} new", jobs.len(), wide.len(), lettered.len(), new[0], new[1], new[2], new[3]);
            if new.iter().sum::<usize>() == 0 { break }
        }
        // entries named after their own archive and a number: waterfogatlas.rpf holds waterfogatlas-924
        // (each archive once its name is known)
        let bases: Vec<String> = archives
            .iter()
            .flat_map(|a| a.entries.iter().filter(|e| a.is_archive(e)).filter_map(|e| ctx.names.get(e.name)))
            .map(|n| n.rsplit('/').next().unwrap_or(n).to_string())
            .filter(|b| based.insert(b.clone()))
            .collect();
        let new = keep(&mut ctx.names, hits(&bases, need, |b, out| {
            for v in 0..10_000 {
                for sep in ["-", "_", ""] {
                    out(&format!("{b}{sep}{v}"));
                    for w in 2..=4 {
                        if v < 10u32.pow(w as u32 - 1) {
                            out(&format!("{b}{sep}{v:0w$}"));
                        }
                    }
                }
            }
        }), "archive");
        eprintln!("names of archives with a number: {new} new");
        // hair and fur motion, scenario scenes and scripted scenes from the known drawables and dictionaries
        let got = {
            let bases: Vec<String> = ctx.names.all().filter_map(|n| n.strip_suffix("_full")).map(str::to_string).collect::<HashSet<_>>().into_iter().collect();
            hits(&bases, need, |b, out| names::hair_parts(b, out))
        };
        let new = keep(&mut ctx.names, got, "hairpart");
        eprintln!("hair and fur parts: {new} new");
        let got = {
            let bases: Vec<String> = archives
                .iter()
                .filter(|a| a.label.contains("metaped") || a.label.contains("secondary_motion"))
                .flat_map(|a| a.entries.iter().filter_map(|e| ctx.names.get(e.name)))
                .map(|n| n.rsplit_once("_lod").filter(|(_, d)| d.len() == 1 && d.as_bytes()[0].is_ascii_digit()).map_or(n, |(b, _)| b).to_string())
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            hits(&bases, need, |b, out| names::hair_parts_wide(b, out))
        };
        let new = keep(&mut ctx.names, got, "hairwide");
        eprintln!("hair and fur parts on any ped name: {new} new");
        let got = {
            let mut paths = HashSet::new();
            let mut words = HashSet::new();
            for n in ctx.names.all() {
                let Some(rest) = n.strip_prefix("ambient@scenarios@").or_else(|| n.strip_prefix("ambient@iteminteraction@scenarios@")) else { continue };
                let parts: Vec<&str> = rest.split('@').collect();
                for k in 1..=parts.len() {
                    paths.insert(parts[..k].join("@"));
                }
                words.extend(parts.iter().map(|p| p.to_string()));
            }
            let (paths, words): (Vec<String>, Vec<String>) = (paths.into_iter().collect(), words.into_iter().collect());
            hits(&paths, need, |p, out| names::scenes(p, &words, out))
        };
        let new = keep(&mut ctx.names, got, "scene");
        eprintln!("scenario scenes: {new} new");
        let got = {
            let mut dicts = HashSet::new();
            for n in ctx.names.all().filter(|n| n.starts_with("scripted@")) {
                let parts: Vec<&str> = n.split('@').collect();
                for k in 3..=parts.len() {
                    dicts.insert(parts[..k].join("@"));
                }
            }
            let dicts: Vec<String> = dicts.into_iter().collect();
            hits(&dicts, need, |d, out| names::scripted(d, out))
        };
        let new = keep(&mut ctx.names, got, "scripted");
        eprintln!("scripted scenes: {new} new");
        // map files from their own data: parent, a word of the folder's names, a counter, data numbers
        if facts.is_none() {
            facts = Some(map_facts(&ctx, &archives));
            eprintln!("unnamed map files with their own name hash and data: {}", facts.as_ref().unwrap().len());
        }
        let got = {
            let by_joaat: HashMap<u32, &str> = ctx.names.all().map(|n| (hash::joaat(n), n)).collect();
            // the 16 commonest words of each archive's known names
            let mut words = HashMap::<usize, Vec<String>>::new();
            let jobs: Vec<(String, Vec<String>, Vec<u32>, u32)> = facts.as_ref().unwrap().iter().filter(|f| ctx.names.get(f.1).is_none()).filter_map(|(i, _, own, p, n, _, _)| {
                let stem = by_joaat.get(p)?.to_string();
                let w = words.entry(*i).or_insert_with(|| {
                    let mut c = HashMap::<&str, usize>::new();
                    for e in &archives[*i].entries {
                        for t in ctx.names.get(e.name).unwrap_or("").split('_').filter(|t| t.len() > 1 && !t.bytes().all(|b| b.is_ascii_digit())) {
                            *c.entry(t).or_default() += 1;
                        }
                    }
                    let mut v: Vec<_> = c.into_iter().collect();
                    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
                    v.into_iter().take(16).map(|(t, _)| t.to_string()).collect()
                });
                Some((stem, w.clone(), n.clone(), *own))
            }).collect();
            hits(&jobs, need, |(stem, w, n, own), out| names::data_names(stem, w, n, *own, out))
        };
        let new = keep(&mut ctx.names, got, "data");
        eprintln!("map files from their own data: {new} new");
        // the same with up to three words: of the archive's own path (both singular and plural), the
        // commonest of its folder's names and of all known map file names, 24 at most a file
        let got = {
            let words = |names: &mut dyn Iterator<Item = &str>, n: usize| -> Vec<String> {
                let mut c = HashMap::<String, usize>::new();
                for nm in names {
                    for t in nm.split(['_', '/', '@']).filter(|t| t.len() > 1 && !t.bytes().all(|b| b.is_ascii_digit())) {
                        *c.entry(t.to_string()).or_default() += 1;
                    }
                }
                let mut v: Vec<_> = c.into_iter().collect();
                v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                v.into_iter().take(n).map(|(t, _)| t).collect()
            };
            let maps = words(&mut archives.iter().flat_map(|a| a.entries.iter().filter(|e| e.ty.and_then(|t| ctx.exe.ext(t)) == Some("zmap")).filter_map(|e| ctx.names.get(e.name))), 16);
            let by_joaat: HashMap<u32, &str> = ctx.names.all().map(|n| (hash::joaat(n), n)).collect();
            let mut pools = HashMap::<usize, Vec<String>>::new();
            let jobs: Vec<(String, Vec<String>, u32, u32, u32)> = facts.as_ref().unwrap().iter().filter(|f| ctx.names.get(f.1).is_none()).filter_map(|(i, _, own, p, _, lo, hi)| {
                let stem = by_joaat.get(p)?.to_string();
                let pool = pools.entry(*i).or_insert_with(|| {
                    let mut v: Vec<String> = Vec::new();
                    for t in archives[*i].label.split(['/', '.', '_']).filter(|t| t.len() > 1 && t != &"rpf" && !t.bytes().all(|b| b.is_ascii_digit())) {
                        for w in [t.to_string(), format!("{t}s"), t.strip_suffix('s').unwrap_or(t).to_string()] {
                            if !v.contains(&w) { v.push(w) }
                        }
                    }
                    for w in words(&mut archives[*i].entries.iter().filter_map(|e| ctx.names.get(e.name)), 16).into_iter().chain(maps.iter().cloned()) {
                        if !v.contains(&w) { v.push(w) }
                    }
                    v.truncate(24);
                    v
                });
                Some((stem, pool.clone(), *lo, *hi, *own))
            }).collect();
            hits(&jobs, need, |(stem, pool, lo, hi, own), out| names::data_names2(stem, pool, *lo, *hi, *own, out))
        };
        let new = keep(&mut ctx.names, got, "data2");
        eprintln!("map files from their own data and up to three words: {new} new");
        // map files named by LOD level and range, and the bounds of LOD levels' children
        let levels = names::lod_words(ctx.names.all());
        let got = {
            let by_joaat: HashMap<u32, &str> = ctx.names.all().map(|n| (hash::joaat(n), n)).collect();
            let jobs: Vec<(String, Vec<String>, u32, u32, u32)> = facts.as_ref().unwrap().iter().filter(|f| ctx.names.get(f.1).is_none()).filter_map(|(i, _, own, p, _, lo, hi)| {
                let words: Vec<String> = archives[*i].label.split(['/', '.', '_']).filter(|t| t.len() > 1 && *t != "rpf" && !t.bytes().any(|b| b.is_ascii_digit())).map(str::to_string).collect::<HashSet<_>>().into_iter().collect();
                Some((by_joaat.get(p)?.to_string(), words, *lo, *hi, *own))
            }).collect();
            hits(&jobs, need, |(p, w, lo, hi, own), out| names::lod_ranges(p, w, &levels, *lo, *hi, *own, out))
        };
        let new = keep(&mut ctx.names, got, "lodrange");
        eprintln!("map files by LOD range: {new} new");
        let got = {
            let mut stems: HashSet<String> = ctx.names.all().map(|n| n.strip_suffix("_hd").unwrap_or(n).to_string()).collect();
            for a in &archives {
                stems.extend(a.label.split('/').map(|c| c.trim_end_matches(".rpf").to_string()));
            }
            let stems: Vec<String> = stems.into_iter().collect();
            hits(&stems, need, |st, out| names::lod_children(st, &levels, out))
        };
        let new = keep(&mut ctx.names, got, "lodchildren");
        eprintln!("children of LOD levels: {new} new");
        // the executable's own format strings with a %s, around every known name
        let got = {
            all.more(ctx.names.all());
            hits(&all.list[filled..], need, |n, out| {
                for (p, s, b) in &sformats {
                    names::affix(p, n, s, b, &mut *out);
                }
            })
        };
        filled = all.list.len();
        let new = keep(&mut ctx.names, got, "sformat");
        eprintln!("the executable's %s formats: {} formats, {new} new", sformats.len());
        // the wrappings of names::AFFIXES around the known names of their shape (or every known name)
        let got = {
            all.more(ctx.names.all());
            for n in &all.list[shaped..] {
                let shape = names::shape(n);
                // a terrain tile also written without its `_` (`minimap_n09w07_3d01_water_std0`)
                if ["n#_w#", "n#_e#", "s#_w#", "s#_e#"].contains(&shape.as_str()) {
                    let c = n.replace('_', "");
                    by_shape.entry(names::shape(&c)).or_default().push(c);
                }
                by_shape.entry(shape).or_default().push(n.clone());
            }
            shaped = all.list.len();
            let affixes = names::learn_affixes(all.list.iter().map(String::as_str));
            eprintln!("wrappings learned from the known names: {}", affixes.len());
            let inners = |a: &names::Affix| -> &[String] { if a.1 == "*" { &all.list } else { by_shape.get(&a.1).map_or(&[], Vec::as_slice) } };
            let jobs: Vec<(&names::Affix, &[String])> = affixes
                .iter()
                .flat_map(|a| inners(a)[affixed.get(a).copied().unwrap_or(0)..].chunks(20_000).map(move |c| (a, c)))
                .collect();
            let got = hits(&jobs, need, |((p, _, s, b), names), out| {
                for n in *names {
                    names::affix(p, n, s, b, &mut *out);
                }
            });
            let tried: Vec<usize> = affixes.iter().map(|a| inners(a).len()).collect();
            affixed.extend(affixes.into_iter().zip(tried));
            got
        };
        let new = keep(&mut ctx.names, got, "affix");
        eprintln!("affixed names: {new} new");
        // the starts and ends of the names of one archive joined: siblings share parts seen nowhere else
        let got = {
            let mut groups: Vec<Vec<&str>> = archives.iter().map(|a| a.entries.iter().filter_map(|e| ctx.names.get(e.name)).collect()).collect();
            // an archive with no new name since the last pass makes nothing new
            for (g, known) in groups.iter_mut().zip(&mut siblings) {
                if g.len() == std::mem::replace(known, g.len()) {
                    g.clear();
                }
            }
            hits(&groups, need, |g, out| {
                let (starts, ends) = names::parts(g.iter().copied(), 1);
                // shortcut: an archive whose parts make over 4e8 pairs is skipped (none on 1.0.2.1 named so far)
                if starts.len() * ends.len() > 400_000_000 { return }
                let mut buf = String::new();
                for s in &starts {
                    for e in &ends {
                        buf.clear();
                        buf.push_str(s);
                        buf.push_str(e);
                        out(&buf);
                    }
                }
            })
        };
        let new = keep(&mut ctx.names, got, "sibling");
        eprintln!("names of one archive joined: {new} new");
        let added = ctx.names.len() - at;
        eprintln!("pass {pass}: {added} new names");
        if added < 100 { break }
    }
    eprintln!("step 5 of 5: writing the list");
    ctx.names.save(path)?;
    eprintln!("{} new names, {} in {}", ctx.names.len() - before, ctx.names.len(), path.display());
    // names by how they were found: a rule, or a file
    let mut by = BTreeMap::<&str, usize>::new();
    for n in ctx.names.all() {
        let w = ctx.names.how(hash::name64(n)).unwrap_or("(an earlier list)");
        *by.entry(names::RULES.iter().map(|r| r.0).find(|r| *r == w).unwrap_or(if w.starts_with('(') { w } else { "(a game file)" })).or_default() += 1;
    }
    eprintln!("found by: {}", by.iter().map(|(w, n)| format!("{w} {n}")).collect::<Vec<_>>().join(", "));
    if let Some(out) = sources {
        // an entry's place in the package, as its path once the names are known
        let fin = ctx.archives(dir)?;
        let place: HashMap<(usize, u64), String> = fin.iter().enumerate().flat_map(|(i, a)| a.entries.iter().map(move |e| ((i, e.name), (a, e)))).map(|(k, (a, e))| (k, format!("{}/{}", a.label, ctx.name(e)))).collect();
        let n = ctx.names.save_how(out, |w| {
            let Some(rest) = w.strip_prefix('\x01') else { return w.to_string() };
            let (i, h) = rest.split_once('\x01').unwrap_or_default();
            match (i.parse::<usize>(), u64::from_str_radix(h, 16)) {
                (Ok(i), Ok(h)) => place.get(&(i, h)).cloned().unwrap_or_else(|| format!("{h:016x}")),
                _ => w.to_string(),
            }
        })?;
        eprintln!("{n} names with how they were found in {}", out.display());
    }
    names_stats(&ctx, dir, false)
}

fn names_stats(ctx: &Ctx, dir: &Path, unnamed: bool) -> Result<()> {
    if unnamed {
        return unnamed_stats(ctx, dir);
    }
    // per archive on disk: entries, named, and of the named ones with a joaat column, those it disagrees with
    let mut by = BTreeMap::<String, [usize; 3]>::new();
    for a in ctx.archives(dir)? {
        let top = a.label.split_inclusive(".rpf").next().unwrap_or(&a.label).to_string();
        let slot = by.entry(top).or_default();
        slot[0] += a.entries.len();
        for e in &a.entries {
            if let Some(n) = ctx.names.get(e.name) {
                slot[1] += 1;
                slot[2] += e.hash32.is_some_and(|h| h != hash::joaat(n)) as usize;
            }
        }
    }
    let mut all = [0; 3];
    if ctx.json {
        let out = &mut std::io::stdout().lock();
        for (k, v) in &by {
            emit(out, serde_json::json!({ "archive": k, "entries": v[0], "named": v[1], "mismatch": v[2] }))?;
            for i in 0..3 { all[i] += v[i] }
        }
        return emit(out, serde_json::json!({ "archive": "all", "entries": all[0], "named": all[1], "mismatch": all[2] }));
    }
    println!("{:>9} {:>9} {:>6} {:>9}  archive", "entries", "named", "%", "mismatch");
    let row = |v: &[usize; 3], k: &str| println!("{:>9} {:>9} {:>6.1} {:>9}  {k}", v[0], v[1], 100.0 * v[1] as f64 / v[0].max(1) as f64, v[2]);
    for (k, v) in &by {
        row(v, k);
        for i in 0..3 { all[i] += v[i] }
    }
    row(&all, "all");
    Ok(())
}

/// `names stats --unnamed`: the entries the name list does not name, per archive on disk and per entry type,
/// most first. Reads tables of contents only.
fn unnamed_stats(ctx: &Ctx, dir: &Path) -> Result<()> {
    let (mut by_archive, mut by_type) = (BTreeMap::<String, usize>::new(), BTreeMap::<String, usize>::new());
    for a in ctx.archives(dir)? {
        let top = a.label.split_inclusive(".rpf").next().unwrap_or(&a.label).to_string();
        for e in a.entries.iter().filter(|e| ctx.names.get(e.name).is_none()) {
            *by_archive.entry(top.clone()).or_default() += 1;
            let ty = match e.ty { Some(t) => ctx.exe.ext(t).map_or(format!("type {t}"), |x| format!(".{x}")), None => "file".into() };
            *by_type.entry(ty).or_default() += 1;
        }
    }
    let most_first = |m: BTreeMap<String, usize>| { let mut v: Vec<_> = m.into_iter().collect(); v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0))); v };
    let (by_archive, by_type) = (most_first(by_archive), most_first(by_type));
    let out = &mut std::io::stdout().lock();
    for (title, key, rows) in [("archive", "archive", &by_archive), ("entry type", "type", &by_type)] {
        if !ctx.json { writeln!(out, "{:>9}  unnamed entries by {title}", "unnamed")? }
        for (k, n) in rows {
            if ctx.json { emit(out, serde_json::json!({ key: k, "unnamed": n }))? } else { writeln!(out, "{n:>9}  {k}")? }
        }
    }
    Ok(())
}

/// `*` and `?` wildcards, case-insensitive.
fn glob(p: &str, s: &str) -> bool {
    // bytes, ASCII case folded: names are ASCII, and `?` against a multi-byte character only misses
    let (p, s) = (p.as_bytes(), s.as_bytes());
    let eq = |a: u8, b: u8| a == b'?' || a.eq_ignore_ascii_case(&b);
    let (mut pi, mut si, mut star, mut mark) = (0, 0, None, 0);
    while si < s.len() {
        if pi < p.len() && p[pi] != b'*' && eq(p[pi], s[si]) { pi += 1; si += 1 }
        else if pi < p.len() && p[pi] == b'*' { star = Some(pi); mark = si; pi += 1 }
        else if let Some(st) = star { pi = st + 1; mark += 1; si = mark }
        else { return false }
    }
    p[pi..].iter().all(|&c| c == b'*')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name list asked for with `--names` must exist, and a negative decimal hash is an argument, not an option.
    #[test]
    fn a_missing_name_list_is_an_error_and_a_negative_hash_is_taken() {
        let missing = std::env::temp_dir().join(format!("vicerpf-no-names-{}.txt", std::process::id()));
        for args in [vec!["ls", "x.rpf"], vec!["whatis", "5"], vec!["names", "export", "o.txt"]] {
            let cli = Cli::try_parse_from(["vicerpf", "--names", missing.to_str().unwrap()].into_iter().chain(args)).unwrap();
            let e = format!("{:#}", run(cli).unwrap_err());
            assert!(e.contains("no such file") && e.contains("names build"), "{e}");
        }
        let cli = Cli::try_parse_from(["vicerpf", "whatis", "-131971534"]).unwrap();
        assert!(matches!(cli.cmd, Cmd::Whatis { hash } if hash == "-131971534"));
    }

    /// The bit in front of the hashes that want a name only says no when the set says no.
    #[test]
    fn the_hashes_that_want_a_name_are_found_behind_their_bits() {
        let need = Need::new([5, 5 + 2 * Need::BITS, 64, u64::MAX].into_iter().collect());
        assert_eq!(need.len(), 4);
        for h in [5, 5 + 2 * Need::BITS, 64, u64::MAX] {
            assert!(need.contains(&h), "{h}");
        }
        // the same bit as 5, another bit, and nothing
        for h in [5 + Need::BITS, 6, 0] {
            assert!(!need.contains(&h), "{h}");
        }
    }

    /// What a rule has tried of a list is a count, so a text never moves and never comes twice.
    #[test]
    fn a_text_seen_keeps_its_place() {
        let mut seen = Seen::default();
        seen.more(["b", "a", "b"]);
        seen.more(["a", "c", "b"]);
        assert_eq!(seen.list, ["b", "a", "c"]);
    }

    /// vicerpf's own list is in the program: a line that says what it is, then a name and how it was found in each.
    #[test]
    fn the_own_name_list_is_in_the_program() {
        let own = own_names().unwrap();
        assert!(own.starts_with("# ") && own.lines().count() > 700_000);
        assert!(own.lines().skip(1).all(|l| l.split_once('\t').is_some_and(|(n, how)| !n.is_empty() && !how.is_empty())));
    }

    /// `repack` in a folder of its own: an archive of (name hash, type, contents) entries beside a folder of files,
    /// with the types 0 to 3 named .rpf, .ztyp, .zmap and .xml, 4 with no extension, 5 named .zmap like 2.
    struct Repack { dir: PathBuf, ctx: Ctx }

    impl Repack {
        fn new(tag: &str, entries: &[(u64, Option<u8>, &[u8])], files: &[(&str, &[u8])]) -> Repack {
            use vicerpf_core::rpf::{COL_LOC, COL_NAME};
            // one folder for each: two of a tag never share it
            static N: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!("vicerpf-repack-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("in")).unwrap();
            let ctx = Ctx { exe: Exe::with_exts(&["rpf", "ztyp", "zmap", "xml", "", "zmap"]), ..modpack::tests::ctx() };
            write::empty_archive(&dir.join("start"), &[(COL_LOC, 24), (COL_NAME, 8)]);
            let changes = entries.iter().map(|&(name, ty, b)| write::Change { virt: None, name, hash32: None, ty, bytes: b.to_vec(), raw: ty == Some(0) }).collect();
            write::rebuild(&ctx.exe, &Archive::open(&ctx.exe, &dir.join("start")).unwrap(), changes, &mut std::fs::File::create(dir.join("a.rpf")).unwrap()).unwrap();
            for (n, b) in files {
                let f = dir.join("in").join(n);
                std::fs::create_dir_all(f.parent().unwrap()).unwrap();
                std::fs::write(f, b).unwrap();
            }
            Repack { dir, ctx }
        }

        /// The archive `repack` writes: its entries and their contents, sorted.
        fn run(&self, only: bool) -> Result<Vec<(u64, Option<u8>, String)>> {
            let a = Archive::open(&self.ctx.exe, &self.dir.join("a.rpf"))?;
            let (changes, delete) = self.ctx.repack_changes(&a, &self.dir.join("in"), only)?;
            let out = self.dir.join("out.rpf");
            self.ctx.write_edits(Vec::new(), a, changes, &write::Edits { delete, ..Default::default() }, &out, true)?;
            let b = modpack::open_unmapped(&self.ctx, &out)?;
            let mut all: Vec<_> = b.entries.iter().map(|e| (e.name, e.ty, String::from_utf8(b.read(&self.ctx.exe, e).unwrap()).unwrap())).collect();
            all.sort();
            Ok(all)
        }
    }

    impl Drop for Repack {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
    }

    const H: u64 = 0x0123_4567_89ab_cdef;

    fn want(all: &[(u64, Option<u8>, &str)]) -> Vec<(u64, Option<u8>, String)> {
        all.iter().map(|&(h, t, s)| (h, t, s.to_string())).collect()
    }

    /// A file named by its hash replaces the entry of its extension, not the first one of that hash.
    #[test]
    fn repack_matches_the_extension_of_a_hash_named_file() {
        let two: [(u64, Option<u8>, &[u8]); 2] = [(H, Some(1), b"types"), (H, Some(2), b"map")];
        for order in [[0, 1], [1, 0]] {
            let r = Repack::new("ext", &order.map(|i| two[i]), &[("0123456789abcdef.zmap", b"MAP"), ("0123456789abcdef.ztyp", b"TYPES")]);
            assert_eq!(r.run(false).unwrap(), want(&[(H, Some(1), "TYPES"), (H, Some(2), "MAP")]));
            let r = Repack::new("ext1", &order.map(|i| two[i]), &[("0123456789ABCDEF.zmap", b"MAP")]);
            assert_eq!(r.run(false).unwrap(), want(&[(H, Some(1), "types"), (H, Some(2), "MAP")]));
            // with --only the other entry of the hash has no file, so it goes
            assert_eq!(r.run(true).unwrap(), want(&[(H, Some(2), "MAP")]));
        }
    }

    /// `--only` with a folder that holds no files is refused by the folder's name, and what is at the output stays.
    #[test]
    fn repack_only_needs_a_file() {
        let r = Repack::new("only-none", &[(H, Some(2), b"map")], &[]);
        std::fs::create_dir_all(r.dir.join("in").join("data")).unwrap();
        let e = format!("{:#}", r.run(true).unwrap_err());
        assert!(e.contains(&r.dir.join("in").display().to_string()), "{e}");
        assert!(!r.dir.join("out.rpf").exists());
        // without it the archive is written as it was
        assert_eq!(r.run(false).unwrap(), want(&[(H, Some(2), "map")]));
    }

    /// Two types may share an extension (106 and 112 are both .znmd): the file is for the entry that is there,
    /// whether it is named by its hash or by its name.
    #[test]
    fn repack_replaces_an_entry_whose_extension_two_types_have() {
        let named = vicerpf_core::hash::name64("data/hi");
        let entries: [(u64, Option<u8>, &[u8]); 2] = [(H, Some(5), b"map"), (named, Some(5), b"hi")];
        let r = Repack::new("twotypes", &entries, &[("0123456789abcdef.zmap", b"MAP"), ("data/hi.zmap", b"HI")]);
        let mut all = want(&[(H, Some(5), "MAP"), (named, Some(5), "HI")]);
        all.sort();
        assert_eq!(r.run(false).unwrap(), all);
        assert_eq!(r.run(true).unwrap(), all);
        // both types under one hash: nothing in the file's name tells them apart
        let r = Repack::new("bothtypes", &[(H, Some(2), b"a"), (H, Some(5), b"b")], &[("0123456789abcdef.zmap", b"MAP")]);
        let e = format!("{:#}", r.run(false).unwrap_err());
        assert!(e.contains("fits 2 entries") && e.contains("types 2, 5"), "{e}");
    }

    /// `extract` gives an entry whose type has no extension a bare hash as its name, so that is what one means where
    /// another entry has the hash too.
    #[test]
    fn repack_takes_a_bare_hash_for_the_type_without_an_extension() {
        let r = Repack::new("noext", &[(H, Some(2), b"map"), (H, Some(4), b"four")], &[("0123456789abcdef", b"FOUR"), ("0123456789abcdef.zmap", b"MAP")]);
        assert_eq!(r.run(false).unwrap(), want(&[(H, Some(2), "MAP"), (H, Some(4), "FOUR")]));
    }

    /// What `extract` named by the contents goes back to the entry without an extension; a hash with a type the
    /// archive has no entry of is a new entry, and neither replaces another type's.
    #[test]
    fn repack_takes_back_what_extract_named() {
        let r = Repack::new("sniff", &[(H, None, b"\x01"), (H, Some(2), b"map"), (H + 1, None, b"<a/>"), (H + 2, Some(4), b"four")],
            &[("0123456789abcdef.bin", b"BIN"), ("0123456789abcdf0.xml", b"<b/>"), ("0123456789abcdf1", b"FOUR"), ("0123456789abcdf2.ztyp", b"new")]);
        assert_eq!(r.run(false).unwrap(), want(&[(H, None, "BIN"), (H, Some(2), "map"), (H + 1, None, "<b/>"), (H + 2, Some(4), "FOUR"), (H + 3, Some(1), "new")]));
        // with --only the entry whose type has no extension goes: the file is for the one without a type
        let r = Repack::new("untyped", &[(H, None, b"\x01"), (H, Some(4), b"four")], &[("0123456789abcdef.bin", b"BIN")]);
        assert_eq!(r.run(true).unwrap(), want(&[(H, None, "BIN")]));
        let r = Repack::new("other", &[(H, Some(2), b"map")], &[("0123456789abcdef.ztyp", b"TYPES")]);
        assert_eq!(r.run(false).unwrap(), want(&[(H, Some(1), "TYPES"), (H, Some(2), "map")]));
        // no extension: the only entry of the hash
        let r = Repack::new("bare", &[(H, Some(2), b"map")], &[("0123456789abcdef", b"MAP")]);
        assert_eq!(r.run(false).unwrap(), want(&[(H, Some(2), "MAP")]));
    }

    /// A new file named by its hash takes the joaat of an entry of that hash, also where the first of them is of a type
    /// that has none (.zmap).
    #[test]
    fn repack_gives_a_new_file_the_joaat_another_entry_of_its_hash_has() {
        let r = Repack::new("joaat", &[(H, Some(2), b"map"), (H, Some(1), b"types"), (H + 1, Some(2), b"map")], &[]);
        let mut a = Archive::open(&r.ctx.exe, &r.dir.join("a.rpf")).unwrap();
        for e in a.entries.iter_mut().filter(|e| e.ty == Some(1)) {
            e.hash32 = Some(77);
        }
        a.entries.sort_by_key(|e| e.hash32);
        assert_eq!((a.entries[0].name, a.entries[0].hash32), (H, None));
        assert_eq!(r.ctx.repack_target(&a, "0123456789abcdef.xml").unwrap(), (H, Some(3), Some(77)));
        assert_eq!(r.ctx.repack_target(&a, "0123456789abcdf0.xml").unwrap(), (H + 1, Some(3), None));
    }

    /// Where the entry meant is not known, or two files are for one entry, `repack` stops and names them.
    #[test]
    fn repack_stops_where_two_entries_fit() {
        let two: [(u64, Option<u8>, &[u8]); 2] = [(H, Some(1), b"types"), (H, Some(2), b"map")];
        for (file, says) in [("0123456789abcdef", "0123456789abcdef.ztyp, 0123456789abcdef.zmap"), ("0123456789abcdef.txt", "0123456789abcdef.ztyp, 0123456789abcdef.zmap")] {
            let r = Repack::new("fit", &two, &[(file, b"new")]);
            std::fs::write(r.dir.join("out.rpf"), b"good").unwrap();
            let e = format!("{:#}", r.run(false).unwrap_err());
            assert!(e.contains(file) && e.contains(says), "{e}");
            assert_eq!(std::fs::read(r.dir.join("out.rpf")).unwrap(), b"good");
        }
        let r = Repack::new("twice", &two, &[("0123456789abcdef.zmap", b"1"), ("0123456789ABCDEF.x.zmap", b"2")]);
        let e = format!("{:#}", r.run(false).unwrap_err());
        assert!(e.contains("two files"), "{e}");
    }

    /// A file written whole: a fault while it is written or read back leaves the old one, and nothing beside it.
    #[test]
    fn a_file_is_replaced_only_once_the_new_one_is_checked() {
        let d = std::env::temp_dir().join(format!("vicerpf-whole-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let out = d.join("out.rpf");
        let put = |b: &'static [u8]| move |f: &mut std::io::BufWriter<std::fs::File>| Ok(f.write_all(b)?);
        let files = || std::fs::read_dir(&d).unwrap().count();
        assert!(write_whole(&out, put(b"new"), |_| bail!("reads back differently")).is_err());
        assert_eq!(files(), 0);
        std::fs::write(&out, b"good").unwrap();
        assert!(write_whole(&out, put(b"new"), |_| bail!("reads back differently")).is_err());
        assert!(write_whole(&out, |f| { f.write_all(b"half")?; bail!("refused") }, |_| Ok(())).is_err());
        assert_eq!((std::fs::read(&out).unwrap(), files()), (b"good".to_vec(), 1));
        write_whole(&out, put(b"new"), |t| { assert_eq!(std::fs::read(t)?, b"new"); Ok(()) }).unwrap();
        assert_eq!((std::fs::read(&out).unwrap(), files()), (b"new".to_vec(), 1));
        assert!(write_whole(&d, put(b"new"), |_| Ok(())).is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    /// A file a command reads is no output for it, under another name too.
    #[test]
    fn a_file_that_is_read_is_not_written() {
        let d = std::env::temp_dir().join(format!("vicerpf-input-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        let (a, b, other) = (d.join("a.bin"), d.join("b.bin"), d.join("other.bin"));
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"a").unwrap();
        std::fs::hard_link(&b, &other).unwrap();
        for out in [&a, &b, &d.join("sub/../a.bin"), &other] {
            let e = not_an_input(out, &[&a, &b]).unwrap_err().to_string();
            assert!(e.contains("is a file being read"), "{e}");
        }
        // the same contents are not the same file, and a new file is none of them
        not_an_input(&a, &[&b]).unwrap();
        not_an_input(&d.join("new.bin"), &[&a, &b, &d]).unwrap();
        let _ = std::fs::remove_dir_all(d);
    }

    /// A file that is read-only is not replaced, on any system, and nothing is written beside it.
    #[test]
    fn a_read_only_file_is_not_replaced() {
        let d = std::env::temp_dir().join(format!("vicerpf-read-only-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let out = d.join("out.rpf");
        std::fs::write(&out, b"good").unwrap();
        let was = std::fs::metadata(&out).unwrap().permissions();
        let mut p = was.clone();
        p.set_readonly(true);
        std::fs::set_permissions(&out, p).unwrap();
        let e = write_whole(&out, |_| bail!("filled"), |_| Ok(())).unwrap_err().to_string();
        assert!(e.contains("out.rpf is read-only"), "{e}");
        assert_eq!((std::fs::read(&out).unwrap(), std::fs::read_dir(&d).unwrap().count()), (b"good".to_vec(), 1));
        std::fs::set_permissions(&out, was).unwrap();
        write_whole(&out, |f| Ok(f.write_all(b"new")?), |_| Ok(())).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(d);
    }

    /// The null device takes what is written and stays what it is: no file is renamed over it, or left beside it.
    #[test]
    fn the_null_device_is_written_to_and_not_replaced() {
        let null: &[&str] = if cfg!(windows) { &["NUL", "nul", r"\\.\NUL"] } else { &["/dev/null"] };
        for n in null {
            write_whole(Path::new(n), |f| Ok(f.write_all(b"new")?), |_| bail!("nothing to read back")).unwrap();
            assert!(!std::fs::metadata(n).is_ok_and(|m| m.is_file()), "{n}");
        }
        let (dir, start) = if cfg!(windows) { (".", "nul.") } else { ("/dev", "null.") };
        let left = std::fs::read_dir(dir).unwrap().filter(|f| f.as_ref().unwrap().file_name().to_string_lossy().to_lowercase().starts_with(start)).count();
        assert_eq!(left, 0);
    }

    /// The archive a command writes is a new file, or the null device: one that is there needs `--overwrite`, and the
    /// archive being read is refused with it too.
    #[test]
    fn an_archive_that_is_there_needs_overwrite() {
        let r = Repack::new("there", &[(H, Some(1), b"types")], &[]);
        let a = Archive::open(&r.ctx.exe, &r.dir.join("a.rpf")).unwrap();
        let out = r.dir.join("out.rpf");
        new_archive(&[], &a, &out, false).unwrap();
        new_archive(&[], &a, Path::new(if cfg!(windows) { "NUL" } else { "/dev/null" }), false).unwrap();
        std::fs::write(&out, b"another archive").unwrap();
        let e = new_archive(&[], &a, &out, false).unwrap_err().to_string();
        assert!(e.contains("out.rpf is there") && e.contains("--overwrite"), "{e}");
        new_archive(&[], &a, &out, true).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"another archive");
        for over in [false, true] {
            let e = new_archive(&[], &a, &r.dir.join("a.rpf"), over).unwrap_err().to_string();
            assert!(e.contains("is the archive being read"), "{e}");
        }
    }

    /// An edit that is refused leaves the file it would have written over as it was, and no other file.
    #[test]
    fn a_refused_edit_leaves_the_file_it_would_write_over() {
        let r = Repack::new("refused", &[(H, Some(1), b"types")], &[]);
        let out = r.dir.join("out.rpf");
        std::fs::write(&out, b"a good archive").unwrap();
        let files = || { let mut v: Vec<_> = std::fs::read_dir(&r.dir).unwrap().map(|f| f.unwrap().file_name()).collect(); v.sort(); v };
        let before = files();
        let a = Archive::open(&r.ctx.exe, &r.dir.join("a.rpf")).unwrap();
        let gone = write::Edits { delete: vec![(5, None)], ..Default::default() };
        assert!(r.ctx.write_edits(Vec::new(), a, Vec::new(), &gone, &out, true).is_err());
        assert_eq!(std::fs::read(&out).unwrap(), b"a good archive");
        assert_eq!(files(), before);
    }

    /// An edit is not written over the archive it reads, whatever name or path that is given by.
    #[test]
    fn an_edit_is_not_written_over_its_source() {
        let r = Repack::new("source", &[(H, Some(1), b"types")], &[("0123456789abcdef.ztyp", b"TYPES")]);
        let source = r.dir.join("a.rpf");
        std::fs::hard_link(&source, r.dir.join("same.rpf")).unwrap();
        let mut ways = vec![source.clone(), r.dir.join("in/../a.rpf"), r.dir.join("same.rpf"), source.canonicalize().unwrap()];
        #[cfg(windows)]
        ways.extend(mods::tests::by_share(&r.dir).iter().map(|d| d.join("a.rpf")));
        ways.push(r.dir.join("in/none/../../a.rpf"));
        let had = std::fs::read(&source).unwrap();
        for out in ways {
            // (a folder that is not there leads to no file on Linux and Mac)
            if !out.exists() {
                continue;
            }
            let a = Archive::open(&r.ctx.exe, &source).unwrap();
            let (changes, _) = r.ctx.repack_changes(&a, &r.dir.join("in"), false).unwrap();
            let e = r.ctx.write(Vec::new(), a, changes, &out, true).expect_err(&out.display().to_string());
            assert!(e.to_string().contains("is the archive being read"), "{e:#}");
            assert_eq!(std::fs::read(&source).unwrap(), had, "{}", out.display());
        }
        assert_eq!(r.run(false).unwrap(), want(&[(H, Some(1), "TYPES")]));
    }

    /// The files under `dir`, by their paths in it.
    fn written(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = modpack::files(dir).unwrap().into_iter().map(|f| f.0).collect();
        v.sort();
        v
    }

    /// A game folder with common.rpf at its top, pack/x/x.rpf (an archive in it too) and data/ttdb/ui/s.ttpf, and
    /// other/x.rpf outside it: what `convert` and `extract` write of each is where the package has it, so `mod
    /// check` takes it. An output folder that ends with the archive's folder does not get it twice.
    #[test]
    fn convert_and_extract_write_what_mod_check_takes() {
        let mut ctx = modpack::tests::ctx();
        for n in ["lang", "inner.rpf"] {
            ctx.names.add(n);
        }
        let dir = std::env::temp_dir().join(format!("vicerpf-placed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let game = dir.join("game");
        for d in ["game/pack/x", "game/data/ttdb/ui", "other"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let cols = [(rpf::COL_LOC, 24), (rpf::COL_NAME, 8)];
        let table = || ("lang", None, texttable::tests::table());
        let inner = dir.join("inner.rpf");
        modpack::tests::archive(&ctx, &inner, &cols, vec![table()]);
        let inner = std::fs::read(&inner).unwrap();
        for p in ["game/common.rpf", "game/pack/x/x.rpf", "other/x.rpf"] {
            modpack::tests::archive(&ctx, &dir.join(p), &cols, vec![table(), ("inner.rpf", Some(0), inner.clone())]);
        }
        ttpf::tests::store(&game.join("data/ttdb/ui/s.ttpf"));
        let exe = game.join("game_scarlett_master.exe");
        let convert = |from: &str, out: &str| {
            convert::run(&ctx, &exe, &dir.join(from).to_string_lossy(), &dir.join(out), true, false, false, None).unwrap();
        };
        let extract = |from: &str, out: &str| {
            let n = Stats::default();
            ctx.extract_all(&exe, &Archive::open(&ctx.exe, &dir.join(from)).unwrap(), &dir.join(out), "*", true, &n);
            assert_eq!((n.ok.into_inner(), n.failed.into_inner()), (2, 0));
        };
        let checked = |out: &str, files: usize| {
            let (n, r) = modpack::check_report(&ctx, &game, &dir.join(out), None).unwrap();
            assert!(n == files && r.errors.is_empty(), "{out}: {n} files, {:?}", r.errors);
        };

        convert("game/pack/x/x.rpf", "c");
        assert_eq!(written(&dir.join("c")), ["pack/x/x.rpf/inner.rpf/lang.json", "pack/x/x.rpf/lang.json"]);
        checked("c", 2);
        extract("game/pack/x/x.rpf", "e");
        assert_eq!(written(&dir.join("e")), ["pack/x/x.rpf/inner.rpf/lang", "pack/x/x.rpf/lang"]);
        checked("e", 2);
        // one texture of a store, and all of them
        convert("game/data/ttdb/ui/s.ttpf/0000000000000001", "t");
        assert_eq!(written(&dir.join("t")), ["data/ttdb/ui/s.ttpf/0000000000000001.png"]);
        checked("t", 1);
        convert("game/data/ttdb/ui/s.ttpf", "s");
        checked("s", 2);

        // the output folder ends with the archive's own: nothing is doubled
        convert("game/pack/x/x.rpf", "dub/Pack/X");
        extract("game/pack/x/x.rpf", "dubbed/pack/x");
        assert_eq!(written(&dir.join("dub/Pack/X")), ["x.rpf/inner.rpf/lang.json", "x.rpf/lang.json"]);
        assert_eq!(written(&dir.join("dubbed/pack/x")), ["x.rpf/inner.rpf/lang", "x.rpf/lang"]);
        checked("dubbed", 2);

        // at the top of the game folder, and outside it: no folder in front
        convert("game/common.rpf", "top");
        extract("game/common.rpf", "etop");
        assert_eq!(written(&dir.join("top")), ["common.rpf/inner.rpf/lang.json", "common.rpf/lang.json"]);
        assert_eq!(written(&dir.join("etop")), ["common.rpf/inner.rpf/lang", "common.rpf/lang"]);
        checked("top", 2);
        // again, over the same files
        convert("game/common.rpf", "top");
        extract("game/common.rpf", "etop");
        convert("other/x.rpf", "far");
        extract("other/x.rpf", "efar");
        assert_eq!(written(&dir.join("far")), ["x.rpf/inner.rpf/lang.json", "x.rpf/lang.json"]);
        assert_eq!(written(&dir.join("efar")), ["x.rpf/inner.rpf/lang", "x.rpf/lang"]);

        // the same archive, however its path is written
        let (x, out, want) = (game.join("pack/x/x.rpf"), dir.join("o"), dir.join("o/pack/x"));
        assert_eq!(placed(&exe, &x.canonicalize().unwrap(), &out), want);
        assert_eq!(placed(&exe, &game.join("data/../pack/x/../x/x.rpf"), &out), want);
        assert_eq!(placed(&dir.join("game/pack/../g.exe"), &x, &out), want);
        if cfg!(windows) {
            assert_eq!(placed(&exe, &dir.join("GAME/PACK/X/X.RPF"), &out), want);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `--overwrite` puts a new file in the old one's place. It does not write into the old one, which can have another name
    /// too; one that is read-only stays, and a device is written to.
    #[test]
    fn a_file_written_over_is_replaced() {
        let dir = std::env::temp_dir().join(format!("vicerpf-put-over-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (p, other) = (dir.join("a.txt"), dir.join("other.txt"));
        std::fs::write(&p, b"mine").unwrap();
        std::fs::hard_link(&p, &other).unwrap();
        assert!(put_new(&p, b"new", false).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"mine");
        put_new(&p, b"new", true).unwrap();
        assert_eq!((std::fs::read(&p).unwrap(), std::fs::read(&other).unwrap()), (b"new".to_vec(), b"mine".to_vec()));
        // a link stays one: the file it names is replaced
        #[cfg(unix)]
        {
            let link = dir.join("link.txt");
            std::os::unix::fs::symlink(&other, &link).unwrap();
            put_new(&link, b"through", true).unwrap();
            assert!(link.is_symlink() && std::fs::read(&other).unwrap() == b"through");
            std::fs::remove_file(&link).unwrap();
        }
        let was = std::fs::metadata(&p).unwrap().permissions();
        let mut locked = was.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&p, locked).unwrap();
        let e = put_new(&p, b"newer", true).unwrap_err().to_string();
        std::fs::set_permissions(&p, was).unwrap();
        assert!(e.contains("is read-only"), "{e}");
        assert_eq!(std::fs::read(&p).unwrap(), b"new");
        put_new(Path::new(if cfg!(windows) { "NUL" } else { "/dev/null" }), b"x", true).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `convert` and `extract` leave a file that is there with other contents as it is, write the others and end with an
    /// error; `--overwrite` writes over it.
    #[test]
    fn convert_and_extract_leave_other_files() {
        let mut ctx = modpack::tests::ctx();
        for n in ["a", "b"] {
            ctx.names.add(n);
        }
        let dir = std::env::temp_dir().join(format!("vicerpf-put-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("game")).unwrap();
        let (x, s, exe) = (dir.join("game/x.rpf"), dir.join("game/s.ttpf"), dir.join("game/g.exe"));
        let table = texttable::tests::table();
        modpack::tests::archive(&ctx, &x, &[(rpf::COL_LOC, 24), (rpf::COL_NAME, 8)], vec![("a", None, table.clone()), ("b", None, table)]);
        ttpf::tests::store(&s);
        let extract = |ctx: &Ctx| {
            let n = Stats::default();
            ctx.extract_all(&exe, &Archive::open(&ctx.exe, &x).unwrap(), &dir.join("e"), "*", false, &n);
            (n.ok.into_inner(), n.failed.into_inner())
        };
        let convert = |ctx: &Ctx, from: &Path, out: &str| convert::run(ctx, &exe, &from.to_string_lossy(), &dir.join(out), false, false, false, None).map_err(|e| e.to_string());
        let failed = || Err("1 entries failed".to_string());

        assert_eq!(extract(&ctx), (2, 0));
        convert(&ctx, &x, "c").unwrap();
        convert(&ctx, &s, "s").unwrap();
        let textures = written(&dir.join("s"));
        assert_eq!(textures.len(), 2, "{textures:?}");
        // the first file of each is someone's work, the second is gone
        let mine = [dir.join("e/x.rpf/a"), dir.join("c/x.rpf/a.json"), dir.join("s").join(&textures[0])];
        let gone = [dir.join("e/x.rpf/b"), dir.join("c/x.rpf/b.json"), dir.join("s").join(&textures[1])];
        let was: Vec<Vec<u8>> = mine.iter().map(|p| std::fs::read(p).unwrap()).collect();
        for p in &mine {
            std::fs::write(p, "my work").unwrap();
        }
        for p in &gone {
            std::fs::remove_file(p).unwrap();
        }
        assert_eq!(extract(&ctx), (1, 1));
        assert_eq!(convert(&ctx, &x, "c"), failed());
        assert_eq!(convert(&ctx, &s, "s"), failed());
        for (m, g) in mine.iter().zip(&gone) {
            assert_eq!(std::fs::read(m).unwrap(), b"my work", "{}", m.display());
            assert!(g.is_file(), "{}", g.display());
        }
        // as long as the entry, but another file
        let long = vec![b'x'; was[0].len()];
        std::fs::write(&mine[0], &long).unwrap();
        let e = put_new(&mine[0], &was[0], false).unwrap_err().to_string();
        assert!(e.contains("other contents") && e.contains("--overwrite"), "{e}");
        assert_eq!(std::fs::read(&mine[0]).unwrap(), long);
        // a folder is no file to compare with
        assert!(put_new(&dir.join("e"), b"x", false).is_err());

        let ctx = Ctx { overwrite: AtomicBool::new(true), ..ctx };
        assert_eq!(extract(&ctx), (2, 0));
        convert(&ctx, &x, "c").unwrap();
        convert(&ctx, &s, "s").unwrap();
        for (p, was) in mine.iter().zip(&was) {
            assert!(std::fs::read(p).unwrap() == *was, "{}", p.display());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Paths relative to the current folder, and those of folders that are not there.
    #[test]
    fn an_archive_is_placed_by_a_relative_path_too() {
        let here = std::env::current_dir().unwrap();
        let at = |exe: &Path, file: &str, out: &str| placed(exe, Path::new(file), Path::new(out));
        assert_eq!(at(Path::new("g.exe"), "pack/x/x.rpf", "out"), Path::new("out/pack/x"));
        assert_eq!(at(&here.join("g.exe"), "./no/../pack/x/x.rpf", "out"), Path::new("out/pack/x"));
        assert_eq!(at(Path::new("g/g.exe"), "g/pack/x/x.rpf", "a/pack/no/../x/"), Path::new("a/pack/no/../x/"));
        assert_eq!(at(Path::new("g.exe"), "x.rpf", "out"), Path::new("out"));
        assert_eq!(at(Path::new("g/g.exe"), "pack/x/x.rpf", "out"), Path::new("out"));
        // half of the folder's name is not the folder
        assert_eq!(at(Path::new("g.exe"), "pack/x/x.rpf", "a/mypack/x"), Path::new("a/mypack/x/pack/x"));
        // a texture store needs no executable
        assert_eq!(at(Path::new(""), "data/ttdb/ui/s.ttpf", "out"), Path::new("out"));
    }

    /// The window has no input to watch and asks for the launcher itself, so both flags need `--serve`.
    #[test]
    fn only_a_server_stops_when_its_input_closes() {
        for flag in ["--stop-on-stdin-close", "--ask-launcher"] {
            assert!(Cli::try_parse_from(["vicerpf", "gui", "G", "--serve", flag]).is_ok(), "{flag}");
            assert!(Cli::try_parse_from(["vicerpf", "gui", "G", flag]).is_err(), "{flag}");
        }
    }

    /// Both commands that make a ped can put it in the mods folder too, and `--mods` says which one, so it needs `--install`.
    #[test]
    fn a_new_ped_can_be_installed_at_once() {
        let addon = ["vicerpf", "gta5", "addon-ped", "a.zip", "--game", "G", "-o", "peds"];
        let copy = ["vicerpf", "ped", "copy", "G", "cs_ricardo_diaz", "mine", "-o", "peds"];
        for args in [addon, copy] {
            let with = |more: &[&'static str]| Cli::try_parse_from(args.iter().chain(more)).map(|c| match c.cmd {
                Cmd::Gta5 { cmd: Gta5Cmd::AddonPed { install, mods, .. } } | Cmd::Ped { cmd: PedCmd::Copy { install, mods, .. } } => (install, mods),
                _ => unreachable!(),
            });
            assert_eq!(with(&[]).ok(), Some((false, None)));
            assert_eq!(with(&["--install"]).ok(), Some((true, None)));
            assert_eq!(with(&["--install", "--mods", "M"]).ok(), Some((true, Some("M".into()))));
            assert!(with(&["--mods", "M"]).is_err());
        }
    }

    #[test]
    fn glob_matches_wildcards() {
        assert!(glob("*", "a/b"));
        assert!(glob("*.RPF", "levels.rpf/0123.rpf"));
        assert!(glob("0123????", "01234567"));
        assert!(!glob("*.xml", "abc.rpf"));
    }

    #[test]
    fn contents_name_their_extension() {
        assert_eq!(sniff(b"9FPR...."), "rpf");
        assert_eq!(sniff(b"\xEF\xBB\xBF<?xml"), "xml");
        assert_eq!(sniff(b"PSIN\0\0"), "pso");
        assert_eq!(sniff(b"\x00\x01"), "bin");
    }

    #[test]
    fn unsafe_path_parts_are_replaced() {
        assert_eq!(safe("a:b?"), "a_b_");
        assert_eq!(safe(".."), "__");
        // what a texture or entry name may hold: it stays below the folder it is joined to, and aliases nothing
        assert_eq!(safe(r"..\..\..\..\ESC1"), "__/__/__/__/ESC1");
        assert_eq!(safe("/etc/passwd"), "etc/passwd");
        assert_eq!(safe(r"\\server\share\x"), "server/share/x");
        assert_eq!(safe(r"C:\Windows\x.dll"), "C_/Windows/x.dll");
        assert_eq!(safe("a/./b//c"), "a/_/b/c");
        assert_eq!(safe("x. "), "x__");
        assert_eq!(safe("CON"), "_CON");
        assert_eq!(safe("data/nul.txt"), "data/_nul.txt");
        assert_eq!(safe("com1"), "_com1");
        assert_eq!(safe("LPT\u{b9}.txt"), "_LPT\u{b9}.txt");
        assert_eq!(safe("a/com\u{b3}"), "a/_com\u{b3}");
        assert_eq!(safe("com\u{b2}\u{b2}"), "com\u{b2}\u{b2}");
        assert_eq!(safe("com10"), "com10");
        assert_eq!(safe("console"), "console");
        assert_eq!(safe("stream:ads"), "stream_ads");
        assert_eq!(safe(""), "_");
        assert_eq!(safe("common.rpf/data/x.xml"), "common.rpf/data/x.xml");
        // two names of one file: the second is refused, the first may come again
        let d = std::env::temp_dir().join("vicerpf-claim");
        claim(&d.join(safe("a:b.txt")), "x.rpf/a:b.txt").unwrap();
        assert!(format!("{:#}", claim(&d.join(safe("a_b.txt")), "x.rpf/a_b.txt").unwrap_err()).contains("a_b.txt is not written"));
        claim(&d.join(safe("a:b.txt")), "x.rpf/a:b.txt").unwrap();
        claim(&d.join("b.txt"), "x.rpf/b.txt").unwrap();
        let base = Path::new("out");
        for hostile in [r"..\..\x", "../../x", "/x", r"\x", r"C:\x", "C:x", r"\\?\C:\x", "..", ".", "a/../../b"] {
            let p = base.join(safe(hostile));
            assert!(p.components().skip(1).all(|c| matches!(c, std::path::Component::Normal(_))), "{hostile} -> {}", p.display());
        }
    }

    /// The archive file is the shortest prefix of the path text that is a file, so a root, a UNC share and
    /// a verbatim prefix need no case of their own.
    #[test]
    fn the_archive_file_is_the_shortest_prefix_that_is_a_file() {
        let file = std::env::temp_dir().join(format!("vicerpf-split-{}.rpf", std::process::id()));
        std::fs::write(&file, b"x").unwrap();
        let want = (file.canonicalize().unwrap(), vec!["dir".to_string(), "name".to_string()]);
        let mut forms = vec![format!("{}/dir/name", file.display()), format!("{}\\dir//name/", file.display())];
        // the verbatim form of the canonical path (\\?\C:\...) is the one a rebuilding of the path cannot take
        forms.push(format!("{}/dir/name", file.canonicalize().unwrap().display()));
        for f in forms {
            let (found, rest) = split(&f).unwrap();
            assert_eq!((found.canonicalize().unwrap(), rest), want, "{f}");
        }
        assert!(split("no-such-dir/x.rpf/y").is_err());
        let _ = std::fs::remove_file(file);
    }

    /// A cause a person can fix gets what to do; any other error is shown as it is.
    #[test]
    fn an_error_says_what_to_do() {
        let e = |io: std::io::Error| explain(&anyhow::Error::from(io).context("writing x.rpf"));
        assert!(e(std::io::ErrorKind::StorageFull.into()).contains("the disk is full"));
        assert!(e(std::io::ErrorKind::PermissionDenied.into()).contains("access refused"));
        assert_eq!(e(std::io::ErrorKind::NotFound.into()), "writing x.rpf: entity not found");
        if cfg!(windows) {
            assert!(e(std::io::Error::from_raw_os_error(32)).contains("close the game"));
        }
    }

    /// An error is one line, its causes joined; a file another program holds (the running game) exits 3 with a
    /// plain sentence first, anything else 1 (docs/TOOLS.md).
    #[test]
    fn an_error_is_one_line_with_its_exit_code() {
        let many = anyhow::anyhow!("a.rpf: one problem\nb.rpf: another\n").context("checking the mod");
        assert_eq!(failure(&many), (1, "checking the mod: a.rpf: one problem; b.rpf: another".to_string()));
        if cfg!(windows) {
            let (code, line) = failure(&anyhow::Error::from(std::io::Error::from_raw_os_error(32)).context("opening packs.rpf"));
            assert!(code == 3 && line.starts_with("a game file is open in another program") && line.contains("close the game and try again (opening packs.rpf") && !line.contains('\n'), "{line}");
        }
    }

    /// A start from the desktop finds the game folder the program is in or under, else the one saved.
    /// A folder with the executable but no archive is not the game.
    #[test]
    fn a_double_click_finds_the_game_folder() {
        let dir = std::env::temp_dir().join(format!("vicerpf-desktop-{}", std::process::id()));
        let (game, tools, other, saved) = (dir.join("game"), dir.join("game").join("tools"), dir.join("other"), dir.join("saved.txt"));
        std::fs::create_dir_all(&tools).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        // a game folder above the temp folder on this machine is what every folder here finds first
        let outside = known_game_folder(&dir, &saved);
        std::fs::write(game.join("game_scarlett_master.exe"), b"").unwrap();
        std::fs::write(game.join("common.rpf"), b"").unwrap();
        std::fs::write(other.join("game_scarlett_master.exe"), b"").unwrap();
        assert_eq!(known_game_folder(&tools, &saved), Some(game.clone()));
        assert_eq!(known_game_folder(&other, &saved), outside);
        std::fs::write(&saved, format!("{}\n", game.display())).unwrap();
        assert_eq!(known_game_folder(&other, &saved), outside.or(Some(game)));
        let _ = std::fs::remove_dir_all(dir);
    }

    pub(crate) fn game() -> Option<(PathBuf, Ctx)> {
        let dir = PathBuf::from(std::env::var("VICERPF_GAME_DIR").ok()?);
        let exe = Exe::load(&dir.join("game_scarlett_master.exe")).unwrap();
        Some((dir, Ctx { exe, names: Names::default(), failed: AtomicUsize::new(0), json: false, plugins: Vec::new(), overwrite: Default::default(), models: Default::default() }))
    }

    /// With VICERPF_GAME_DIR: every entry of the package whose kind is one of `kinds` ("pm" for `.zpm`, ".gfx" as it is) goes through
    /// `check` with its bytes and the length of its virtual block. With `VICERPF_EVERY` = n only each nth one, from
    /// the `VICERPF_FROM`th, so n runs side by side cover them all. Prints how many passed and the first that did not.
    pub(crate) fn every(kinds: &[&str], check: impl Fn(&str, &[u8], usize) -> Result<()> + Sync) {
        let Some((dir, ctx)) = game() else { return };
        let var = |k: &str, or: usize| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
        let ctx = &ctx;
        let archives = ctx.archives(&dir).unwrap();
        let exts: Vec<String> = kinds.iter().map(|k| if k.starts_with('.') { k.to_string() } else { ctx.exe.platform.ext(k) }).collect();
        let all: Vec<_> = archives.iter().flat_map(|a| a.entries.iter().map(move |e| (a, e, ctx.name(e)))).filter(|(.., name)| exts.iter().any(|x| name.ends_with(x.as_str())))
            .skip(var("VICERPF_FROM", 0)).step_by(var("VICERPF_EVERY", 1).max(1)).collect();
        let bad: Vec<String> = all.par_iter().filter_map(|(a, e, name)| {
            a.read(&ctx.exe, e).and_then(|d| check(name, &d, e.virt as usize)).err().map(|err| format!("{}/{name}: {err:#}", a.label))
        }).collect();
        for b in bad.iter().take(20) {
            println!("e.g. {b}");
        }
        println!("{}: PASS {} of {}", kinds.join(" "), all.len() - bad.len(), all.len());
        assert!(!all.is_empty() && bad.is_empty());
    }

    /// With VICERPF_GAME_DIR: a temp folder whose `game/common.rpf` is a copy of the game's archive of billboard
    /// models, so a test can pack against it without writing a 76 GB levels.rpf.
    pub(crate) fn billboards(tag: &str) -> Option<(PathBuf, Ctx)> {
        let (dir, ctx) = game()?;
        let (a, _) = ctx.open(&format!("{}/levels.rpf/levels/americas/props/roadside/am_billboards.rpf", dir.to_string_lossy().replace('\\', "/"))).unwrap();
        let tmp = std::env::temp_dir().join(format!("vicerpf-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("game")).unwrap();
        std::fs::write(tmp.join("game/common.rpf"), a.src.read_at(a.base, a.len as usize).unwrap()).unwrap();
        Some((tmp, ctx))
    }

    /// With VICERPF_PS5_DIR (a PS5 game folder: eboot.bin, signed or not, and its archives): every archive opens and
    /// lists, every entry of common.rpf decodes, and with VICERPF_GAME_DIR too (the Xbox build) common.rpf holds the
    /// same entries with the same bytes. Prints the counts.
    #[test]
    #[ignore = "reads the PS5 package: VICERPF_PS5_DIR=... cargo test --release -- --ignored --nocapture"]
    fn ps5_archives_read_like_the_xbox_ones() {
        let Some(dir) = std::env::var_os("VICERPF_PS5_DIR").map(PathBuf::from) else { return };
        let exe = Exe::load(&dir.join("eboot.bin")).unwrap();
        assert_eq!(exe.platform.name, "PS5");
        let ctx = Ctx { exe, names: Names::default(), failed: AtomicUsize::new(0), json: false, plugins: Vec::new(), overwrite: Default::default(), models: Default::default() };
        let archives = ctx.archives(&dir).unwrap();
        let entries: usize = archives.iter().map(|a| a.entries.len()).sum();
        assert!(archives.iter().all(|a| !a.entries.is_empty() || a.label.contains("appdata")), "an archive with no entries");
        let common = archives.iter().find(|a| a.label.eq_ignore_ascii_case("common.rpf")).expect("common.rpf");
        let ps5: Vec<(u64, Vec<u8>)> = common.entries.iter().map(|e| (e.name, common.read(&ctx.exe, e).unwrap())).collect();
        println!("{} archives, {entries} entries; common.rpf: {} entries, all decoded", archives.len(), ps5.len());
        if let Some((xdir, xctx)) = game() {
            let xa = xctx.archives(&xdir).unwrap();
            let x = xa.iter().find(|a| a.label.eq_ignore_ascii_case("common.rpf")).unwrap();
            let xb: std::collections::HashMap<u64, Vec<u8>> = x.entries.iter().map(|e| (e.name, x.read(&xctx.exe, e).unwrap())).collect();
            let same = ps5.iter().filter(|(n, b)| xb.get(n) == Some(b)).count();
            println!("common.rpf: {same} of {} entries the same bytes as the Xbox build's ({} there)", ps5.len(), xb.len());
            assert!(same * 10 >= ps5.len() * 9, "fewer than 9 in 10 of common.rpf's entries match the Xbox build's");
        }
    }

    /// Every resource of the types `tys` in VICERPF_GAME_DIR as `f(path, type, bytes, virtual size)`,
    /// decoded only as far as its virtual block (the rest is zeros): the surveys of model.rs and
    /// texture.rs read about 2.5 GB this way instead of the 60 GB the whole entries take.
    pub(crate) fn virtual_blocks(tys: &[u8], mut f: impl FnMut(&str, u8, &[u8], usize)) {
        use std::io::Read;
        let Some((dir, ctx)) = game() else { return };
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| e.ty.is_some_and(|t| tys.contains(&t)) && e.virt > 0 && e.cipher.is_none()) {
                let virt = e.virt as usize;
                let mut d = vec![0u8; e.size as usize];
                let (mut at, mut pos) = (0, e.stored - e.chunks.iter().map(|c| (c.stored + c.pad) as u64).sum::<u64>());
                for c in &e.chunks {
                    if at >= virt {
                        break;
                    }
                    let piece = a.src.read_at(a.base + e.offset + pos, c.stored as usize).unwrap();
                    let want = (virt - at).min(c.size as usize);
                    match c.codec {
                        0 => d[at..at + want].copy_from_slice(&piece[..want]),
                        3 => flate2::read::ZlibDecoder::new(&piece[..]).read_exact(&mut d[at..at + want]).unwrap(),
                        x => panic!("{}/{}: codec {x}", a.label, ctx.name(e)),
                    }
                    (at, pos) = (at + c.size as usize, pos + (c.stored + c.pad) as u64);
                }
                f(&format!("{}/{}", a.label, ctx.name(e)), e.ty.unwrap(), &d, virt);
            }
        }
    }

    /// Every name of the published list (names/vicerpf-names.tsv.gz) says how it was found: a rule of the names
    /// build, or a game file (a path with an extension); and no name comes twice.
    #[test]
    fn every_published_name_says_how_it_was_found() {
        use std::io::Read;
        let gz = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("names/vicerpf-names.tsv.gz")).unwrap();
        let mut text = String::new();
        flate2::read::GzDecoder::new(&gz[..]).read_to_string(&mut text).unwrap();
        let mut seen = HashSet::new();
        assert!(text.starts_with(names::HOW_HEADER));
        for l in text.lines().skip(names::HOW_HEADER.lines().count()) {
            let (n, how) = l.split_once('\t').unwrap_or_else(|| panic!("no way given: {l}"));
            assert!(!n.is_empty() && n == n.to_ascii_lowercase() && seen.insert(n), "{l}");
            assert!(names::RULES.iter().any(|r| r.0 == how || how.starts_with(&format!("{}: ", r.0))) || how.contains('.'), "{l}");
        }
        assert!(seen.len() > 500_000, "{}", seen.len());
    }

    /// `names build --offline` from an empty list names more of 1.0.2.1 than the 54.8% it named before the
    /// letter, decimal, sibling, count, archive and affix rules, with no joaat column against a name; prints the coverage.
    #[test]
    #[ignore = "reads the whole package (about 9 minutes): VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn an_offline_build_names_most_entries() {
        let Some((dir, mut ctx)) = game() else { return };
        let list = std::env::temp_dir().join(format!("vicerpf-offline-{}.txt", std::process::id()));
        let how = list.with_extension("tsv.gz");
        ctx.names.path = Some(list.clone());
        names_build(ctx, &dir, 32, &[], true, false, Pass::Whole, Some(&how)).unwrap();
        let (_, mut ctx) = game().unwrap();
        ctx.names = Names::load(Some(list.clone())).unwrap();
        let (mut all, mut named, mut bad) = (0, 0, 0);
        for a in ctx.archives(&dir).unwrap() {
            for e in &a.entries {
                all += 1;
                if let Some(n) = ctx.names.get(e.name) {
                    named += 1;
                    bad += e.hash32.is_some_and(|h| h != hash::joaat(n)) as usize;
                }
            }
        }
        println!("{named} of {all} entries named ({:.1}%), {bad} joaat mismatches", 100.0 * named as f64 / all as f64);
        let _ = (std::fs::remove_file(list), std::fs::remove_file(how));
        assert_eq!(bad, 0);
        assert!(named as f64 / all as f64 > 0.548);
    }

    /// Decodes up to 300 entries (under 64 MB) of every archive and nested archive in VICERPF_GAME_DIR.
    #[test]
    #[ignore = "reads gigabytes: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn decodes_a_sample_of_every_archive() {
        let Some((dir, ctx)) = game() else { return };
        let (mut ok, mut bad) = (0, BTreeMap::<String, (usize, String)>::new());
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().take(300).filter(|e| !a.is_archive(e) && e.size < 64 << 20) {
                match a.read(&ctx.exe, e) {
                    Ok(d) if d.len() as u64 == e.size => ok += 1,
                    r => {
                        let why = r.map(|d| format!("size {} != {}", d.len(), e.size)).unwrap_or_else(|x| format!("{x:#}"));
                        let kind = why.split(" (").next().unwrap().to_string();
                        let slot = bad.entry(kind).or_insert((0, String::new()));
                        slot.0 += 1;
                        slot.1 = format!("{}/{:016x}: {why}", a.label, e.name);
                    }
                }
            }
        }
        println!("decoded {ok}");
        for (kind, (n, eg)) in &bad { println!("FAILED {n}: {kind}\n    e.g. {eg}") }
        assert!(bad.is_empty());
    }

    /// Against a real package, when VICERPF_GAME_DIR names one (the folder of game_scarlett_master.exe).
    #[test]
    fn reads_the_real_startup_archive() {
        let Some((dir, ctx)) = game() else { return };
        let a = Archive::open(&ctx.exe, &dir.join("appdata0.rpf")).unwrap();
        assert_eq!(a.entries.len(), 2);
        for e in &a.entries {
            let data = a.read(&ctx.exe, e).unwrap();
            assert_eq!((data.len() as u64, &data[..4]), (e.size, &b"PSIN"[..]));
        }
        // names resolve through their hash, with or without the type's extension
        let (_, e) = ctx.open(&format!("{}/data/version.txt", dir.join("common.rpf").display())).unwrap();
        assert!(e.is_some());
        // its signature verifies, and stops verifying when a signed byte (in the trailer) changes
        assert!(verify::archive(&ctx.exe, &ctx.names, &a, None).0.is_empty());
        let copy = std::env::temp_dir().join(format!("vicerpf-sig-{}.rpf", std::process::id()));
        let mut bytes = std::fs::read(&a.path).unwrap();
        bytes[a.header.toc_end() as usize] ^= 1;
        std::fs::write(&copy, bytes).unwrap();
        let (bad, _) = verify::archive(&ctx.exe, &ctx.names, &Archive::open(&ctx.exe, &copy).unwrap(), None);
        let _ = std::fs::remove_file(&copy); // shortcut: may fail while mapped (Windows); a temp file
        assert_eq!(bad, ["signature does not match the archive"]);
        // an archive vicerpf wrote has its TOC in the clear: its signature never matches, which is a note, not a problem
        let out = std::env::temp_dir().join(format!("vicerpf-note-{}.rpf", std::process::id()));
        let mut buf = Vec::new();
        let first = &a.entries[0];
        let change = write::Change { virt: None, name: first.name, hash32: first.hash32, ty: first.ty, bytes: a.read(&ctx.exe, first).unwrap(), raw: false };
        write::rebuild(&ctx.exe, &a, vec![change], &mut buf).unwrap();
        std::fs::write(&out, buf).unwrap();
        let (bad, notes) = verify::archive(&ctx.exe, &ctx.names, &Archive::open(&ctx.exe, &out).unwrap(), None);
        let _ = std::fs::remove_file(&out);
        assert!(bad.is_empty(), "{bad:?}");
        assert!(notes.iter().any(|n| n.starts_with("signature does not match (TOC in the clear")), "{notes:?}");
    }
}
