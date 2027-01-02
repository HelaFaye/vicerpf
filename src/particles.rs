//! `.zpt` (resource type 72): the particle effects of one dictionary, to JSON and its numbers back into the file.
//! docs/FORMAT.md, "Particle effects (type 72)".
//!
//! Most curves are in the file twice, as keys and as a row of a small texture, so `apply` writes a changed one into both.

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use vicerpf_core::hash::{joaat, name64};

use crate::clip::{u16_at, u32_at};
use crate::movenet::float;

type Obj = Map<String, Value>;

/// What a field of a behaviour holds.
#[derive(Clone, Copy)]
enum T {
    Curve,
    Float,
    Int,
    Short,
    Byte,
    Hash,
    Text,
    Floats(usize),
    Bytes8,
    Names64,
    Array,
}
use T::*;

/// Offset, the hash the game knows it by, a name that has this hash (empty: none found), type.
type Field = (usize, u32, &'static str, T);

/// The behaviours by the bit that says a particle has one: name, size, fields. From the game's own tables of its classes.
#[rustfmt::skip]
const BEHAVIOURS: [(&str, usize, &[Field]); 30] = [
    ("ptxu_CameraEvolution", 0x60, &[
        (0x8, 0xC77E6019, "", Curve), (0x48, 0x3B9F4ED6, "referencePositionOffset", Floats(3)), (0x54, 0xDC0BF912, "referenceSpace", Int),
        (0x58, 0x1B2D94DC, "referencePosition", Int), (0x5C, 0x71847BF8, "", Byte), (0x5D, 0xDFD958B6, "", Byte), (0x5E, 0xE600E71F, "", Byte),
    ]),
    ("ptxu_Age", 0x10, &[
        (0x8, 0x27ED7FB5, "frameBased", Byte), (0x9, 0x94A1676B, "FilterLod", Byte),
    ]),
    ("ptxu_Acceleration", 0xA0, &[
        (0x8, 0xFD3715FC, "", Curve), (0x48, 0xB4636D4D, "", Curve), (0x88, 0xDC0BF912, "referenceSpace", Int), (0x8C, 0xC9EF0648, "", Byte),
        (0x8D, 0xDA1E10B2, "enableGravity", Byte),
    ]),
    ("ptxu_Attractor", 0x48, &[
        (0x8, 0x2D0DFDE4, "", Curve),
    ]),
    ("ptxu_Velocity", 0x68, &[
        (0x8, 0xD5AC2588, "", Curve), (0x48, 0x18628E26, "", Int), (0x4C, 0x9F6E21A9, "", Int), (0x50, 0x22F28DD4, "", Int),
        (0x54, 0x95AA5A3A, "", Int), (0x58, 0x55173C6B, "", Byte), (0x5C, 0xA92E3683, "maxSpeed", Float),
    ]),
    ("ptxu_Rotation", 0x120, &[
        (0x8, 0xE3A7541B, "", Curve), (0x48, 0x821646FF, "", Curve), (0x88, 0x2A70F141, "", Curve), (0xC8, 0x5C6EC35C, "", Curve),
        (0x108, 0xB8953D62, "", Int), (0x10C, 0x6A6B131F, "", Int), (0x110, 0xC60C854A, "", Float), (0x114, 0x1AB55AA8, "", Byte),
        (0x115, 0x841437A5, "", Byte), (0x116, 0x9B6BC1E8, "", Byte),
    ]),
    ("ptxu_Noise", 0x68, &[
        (0x8, 0xDA123719, "", Curve), (0x48, 0xDC0BF912, "referenceSpace", Int), (0x4C, 0x270EADFC, "", Int), (0x50, 0x80DF1ADA, "", Float),
        (0x54, 0x931CBF55, "", Float), (0x58, 0xDD5B53D1, "", Float), (0x5C, 0x274D4294, "", Float), (0x60, 0x80F5A617, "", Byte),
        (0x61, 0xB5A050A2, "offsetMode", Byte),
    ]),
    ("ptxu_Size", 0x118, &[
        (0x8, 0x1F8D2D72, "", Curve), (0x48, 0x201910D2, "", Curve), (0x88, 0x948CC7F8, "", Curve), (0xC8, 0xAEB0C2DA, "", Curve),
        (0x108, 0x270EADFC, "", Int), (0x10C, 0x0EB0B286, "", Byte), (0x10D, 0xA791F964, "", Byte), (0x110, 0xAABAC738, "", Float),
        (0x114, 0xFF1B84BE, "", Float),
    ]),
    ("ptxu_Dampening", 0x90, &[
        (0x8, 0xFD3715FC, "", Curve), (0x48, 0xB4636D4D, "", Curve), (0x88, 0xDC0BF912, "referenceSpace", Int), (0x8C, 0x00CC84AE, "", Byte),
    ]),
    ("ptxu_MatrixWeight", 0x68, &[
        (0x8, 0xA044B779, "", Curve), (0x48, 0xDC0BF912, "referenceSpace", Int), (0x4C, 0xDE7EA88F, "", Int), (0x50, 0x2CF2BC21, "", Int),
        (0x54, 0x5BA8EB52, "", Byte), (0x58, 0x7F368B17, "", Float), (0x5C, 0xE6AA45AC, "", Float),
    ]),
    ("ptxu_River", 0x18, &[
        (0x8, 0xADEA0FBA, "velocityMult", Float), (0xC, 0xB7333EAB, "", Float), (0x10, 0xA613DCAF, "", Float), (0x14, 0xFA453DB8, "", Byte),
        (0x15, 0xD59555C7, "", Byte),
    ]),
    ("ptxu_Wind", 0x60, &[
        (0x8, 0xD17BC948, "", Curve), (0x48, 0x626C002B, "", Float), (0x4C, 0x177E3A8E, "", Float), (0x50, 0x5A8FE023, "maxWindSpeed", Float),
        (0x54, 0x1A4D8EC7, "", Float), (0x58, 0x52BB2173, "", Byte), (0x59, 0xCFBE05F1, "", Byte),
    ]),
    ("ptxu_ZCull", 0xA0, &[
        (0x8, 0x70038E57, "", Curve), (0x48, 0x18FD10EF, "", Curve), (0x88, 0xCF785495, "referenceAxis", Floats(3)), (0x94, 0x68155C83, "mode", Int),
        (0x98, 0xDC0BF912, "referenceSpace", Int),
    ]),
    ("ptxu_ModifierCull", 0x18, &[
        (0x8, 0xE8A4D9E6, "filterName", Text), (0x10, 0x43635B74, "", Int),
    ]),
    ("ptxu_ModifierForce", 0x18, &[
        (0x8, 0xE8A4D9E6, "filterName", Text), (0x10, 0x43635B74, "", Int), (0x14, 0x73950215, "", Float),
    ]),
    ("ptxu_ModifierRestrict", 0x18, &[
        (0x8, 0xE8A4D9E6, "filterName", Text), (0x10, 0x43635B74, "", Int),
    ]),
    ("ptxu_Collision", 0xC8, &[
        (0x8, 0x1B6194D5, "", Short), (0xA, 0x40B92A61, "", Byte), (0xB, 0x2C65D030, "", Byte), (0xC, 0x32032501, "", Byte),
        (0xD, 0xBE759D9A, "", Byte), (0x10, 0x2C0A6B86, "", Floats(5)), (0x24, 0x1C8F102D, "", Float), (0x28, 0x54DF2C9F, "", Curve),
        (0x68, 0x918F7C7E, "", Curve), (0xA8, 0x68D4A888, "", Int), (0xAC, 0x122228BE, "", Float), (0xB0, 0xC3EB9554, "radiusMult", Float),
        (0xB4, 0x37F39FE9, "overrideMinRadius", Float), (0xB8, 0x5FC1F61B, "", Int), (0xBC, 0xC11AD5A5, "restSpeed", Float),
        (0xC0, 0x8B35488C, "drag", Float), (0xC4, 0xC0387FB7, "", Float),
    ]),
    ("ptxu_AnimateTexture", 0x78, &[
        (0x8, 0xBE492C48, "", Curve), (0x48, 0x270EADFC, "", Int), (0x4C, 0x14461517, "", Int), (0x50, 0xAD5CD89F, "loopMode", Int),
        (0x54, 0xB14A6E40, "", Byte), (0x55, 0xDC2AA04F, "frameBlendMode", Byte), (0x56, 0xA01AC855, "", Byte), (0x58, 0x97F085FC, "", Int),
        (0x5C, 0xA5DC065D, "", Int), (0x60, 0x4C6E49BD, "", Float), (0x64, 0x026133CD, "", Float), (0x68, 0xCE756752, "", Float),
        (0x6C, 0xB9035E29, "", Byte), (0x70, 0xC60C854A, "", Float), (0x74, 0x33FA7B04, "animMode", Int),
    ]),
    ("ptxu_UvDistortion", 0xC0, &[
        (0x8, 0x19C38C4D, "", Curve), (0x48, 0x269000C2, "", Curve), (0x88, 0x780952FD, "velocityA", Floats(2)),
        (0x90, 0x6CCF3C89, "velocityB", Floats(2)), (0x98, 0xAA89E5D0, "textureScaleA", Floats(2)), (0xA0, 0x457B1BA4, "textureScaleB", Floats(2)),
        (0xB0, 0xCADF5B92, "roomFromMin", Floats(4)),
    ]),
    ("ptxu_Colour", 0x1E0, &[
        (0x8, 0xDB6873B0, "", Curve), (0x48, 0x9B753215, "", Curve), (0x88, 0xF955EDD5, "", Curve), (0xC8, 0xBF11F94E, "", Curve),
        (0x108, 0x8CB8949C, "", Curve), (0x148, 0x229B405F, "", Curve), (0x188, 0x7FC1D1C3, "", Floats(5)), (0x19C, 0x4C4A36C4, "", Int),
        (0x1A0, 0x270EADFC, "", Int), (0x1A4, 0xAD101DB6, "", Float), (0x1A8, 0xF3652A53, "", Float), (0x1AC, 0xDE9B80B4, "", Float),
        (0x1B0, 0xFE0352CE, "", Bytes8), (0x1BC, 0xC5B09F87, "", Float), (0x1C0, 0x92339CDF, "", Float), (0x1C4, 0x4D348486, "", Float),
        (0x1C8, 0x5817053B, "", Float), (0x1CC, 0xBE887477, "", Float), (0x1D0, 0x4D66893D, "", Float), (0x1D4, 0x30CE0B68, "", Byte),
        (0x1D5, 0xF8FBD65C, "", Byte), (0x1D6, 0x328CFB69, "", Byte), (0x1D7, 0x6AA01228, "", Byte), (0x1D8, 0x3E3C0EAC, "", Byte),
        (0x1D9, 0x79511708, "", Byte),
    ]),
    ("ptxu_ModifierTint", 0x30, &[
        (0x8, 0xE8A4D9E6, "filterName", Text), (0x10, 0x43635B74, "", Int),
    ]),
    ("ptxu_Decal", 0xA8, &[
        (0x8, 0x9E0C8033, "", Curve), (0x48, 0xA4082B16, "", Floats(2)), (0x50, 0x2980859F, "", Float), (0x54, 0x8D5F930D, "decalId", Int),
        (0x58, 0x470BBF41, "", Float), (0x5C, 0x2D256DBC, "", Float), (0x60, 0xBC756765, "fadeInTime", Float), (0x64, 0x4ACA6A1F, "", Float),
        (0x68, 0x4E3E3CEA, "", Float), (0x6C, 0x0AA452CC, "", Float), (0x70, 0x29562933, "", Float), (0x74, 0xCA045448, "projectionDepth", Float),
        (0x78, 0xEC2FDDA8, "distanceScale", Float), (0x7C, 0xC69273D4, "liquidName", Hash), (0x80, 0x7394EF6E, "flipU", Byte),
        (0x81, 0x5D25C290, "flipV", Byte), (0x82, 0x315A8CDE, "", Byte), (0x83, 0x8285484A, "", Byte), (0x84, 0x110A0F91, "isDirectional", Byte),
        (0x85, 0x76F389C7, "", Byte), (0x86, 0x86347B40, "", Byte), (0x87, 0x795D9854, "", Byte), (0x88, 0x2E422D53, "", Byte),
        (0x89, 0x8EAAF2C0, "ignoreZoom", Byte), (0x90, 0x9D1B5F6A, "tintAmountOverride", Float), (0x94, 0x94A08D0E, "projDecalId", Int),
        (0x98, 0x809F9620, "fadeOutTime", Float), (0x9C, 0xCC2B9445, "", Float), (0xA0, 0x0D5B334D, "", Float),
    ]),
    ("ptxu_Liquid", 0x38, &[
        (0x8, 0x470BBF41, "", Float), (0xC, 0xC69273D4, "liquidName", Hash), (0x10, 0x250491C1, "", Float), (0x14, 0x33102E20, "", Float),
        (0x18, 0x631F82CF, "", Float), (0x1C, 0x7D6EA0FD, "", Float), (0x20, 0x207D4CB2, "", Float), (0x24, 0x7B65BCD7, "", Float),
        (0x28, 0xD109F24A, "", Float), (0x2C, 0x7239BB6D, "", Float), (0x30, 0x7B572C0B, "", Float), (0x34, 0x76F389C7, "", Byte),
    ]),
    ("ptxu_Light", 0x270, &[
        (0x8, 0x321AE26C, "", Curve), (0x48, 0x1FE5A593, "", Curve), (0x88, 0xA44E2D78, "", Curve), (0xC8, 0x51D28102, "", Curve),
        (0x108, 0xDE87AFDA, "", Curve), (0x148, 0x756F5790, "", Curve), (0x188, 0x05EC4E0D, "", Curve), (0x1C8, 0xAB4A1C09, "", Curve),
        (0x208, 0x856671D7, "", Curve), (0x248, 0x1CBBBE30, "lightType", Int), (0x24C, 0x383857EA, "wrapAmount", Float),
        (0x250, 0x345D14AD, "falloffBias", Float), (0x254, 0x27FEBBA8, "volumeIntensity", Float), (0x258, 0x3A77C87A, "volumeScale", Float),
        (0x25C, 0x4BAA50C5, "roughnessMod", Float), (0x260, 0x9639A173, "", Float), (0x264, 0xFE7A6B58, "lightFlags", Int),
        (0x268, 0xDAE93379, "shadowBlur", Byte), (0x269, 0xED7C0C96, "", Byte), (0x26C, 0x6EF29997, "", Float),
    ]),
    ("ptxu_FogVolume", 0x1E0, &[
        (0x8, 0x90262FDB, "", Curve), (0x48, 0x25C7C0E1, "", Curve), (0x88, 0xF60A70A0, "", Curve), (0xC8, 0x27251057, "", Curve),
        (0x108, 0x2AD22A7B, "", Curve), (0x148, 0xE7E73D26, "", Curve), (0x188, 0x877977FD, "", Curve), (0x1C8, 0xB1E6EEC8, "", Floats(2)),
        (0x1D0, 0x7A3FAAE8, "densityFalloff", Float), (0x1D4, 0xCCC9E443, "distanceFalloff", Float), (0x1D8, 0x4003775E, "", Byte),
        (0x1D9, 0x76F389C7, "", Byte), (0x1DA, 0x588BC6D1, "", Byte), (0x1DC, 0x405C2E95, "", Hash),
    ]),
    ("ptxu_CloudVolume", 0x328, &[
        (0x8, 0x90262FDB, "", Curve), (0x48, 0x25C7C0E1, "", Curve), (0x88, 0xF60A70A0, "", Curve), (0xC8, 0x2AD22A7B, "", Curve),
        (0x108, 0xE7E73D26, "", Curve), (0x148, 0x27251057, "", Curve), (0x188, 0x0A8DBC21, "", Curve), (0x1C8, 0x4E655366, "", Curve),
        (0x208, 0x75047546, "", Curve), (0x248, 0x9653A300, "", Curve), (0x288, 0x8D02ED3B, "", Curve), (0x2C8, 0xD0E0C718, "", Floats(3)),
        (0x2D4, 0x541E143A, "", Floats(3)), (0x2E0, 0x774B8BB1, "", Floats(3)), (0x2EC, 0xFB04C62B, "ambientColour", Floats(3)),
        (0x2F8, 0x3EA1D7DB, "", Int), (0x2FC, 0xCCD84DCF, "", Float), (0x300, 0xA01B78CD, "noiseTextureScale", Float), (0x304, 0x3100509C, "", Float),
        (0x308, 0xCB3B5386, "noiseFrequency", Float), (0x30C, 0x116828BE, "", Byte), (0x30D, 0x3C6C08A5, "", Byte), (0x30E, 0xEE688209, "", Byte),
        (0x30F, 0xACE10865, "castShadow", Byte), (0x310, 0x4003775E, "", Byte), (0x311, 0xD8F42446, "", Byte), (0x312, 0x76F389C7, "", Byte),
        (0x313, 0xBE19E7C9, "", Byte), (0x314, 0x588BC6D1, "", Byte), (0x315, 0x45B6BC16, "", Byte),
    ]),
    ("ptxu_GameObject", 0x60, &[
        (0x8, 0xD0A7DCF2, "names", Names64), (0x18, 0xDAEE4255, "ratios", Array), (0x48, 0x757CF4C7, "conversionType", Int),
        (0x4C, 0x67D26872, "flags", Int), (0x50, 0x298B462F, "", Float), (0x54, 0x1F39B9A4, "", Float), (0x58, 0x12EA1FB9, "fadeDistance", Float),
    ]),
    ("ptxd_Sprite", 0x50, &[
        (0x8, 0x6C173D31, "", Float), (0xC, 0xAEE9C2D5, "", Float), (0x10, 0xECA57487, "alignAxis", Floats(3)), (0x1C, 0xBE604946, "", Int),
        (0x20, 0x300968B7, "", Float), (0x24, 0x11F9C30B, "", Float), (0x28, 0xCA045448, "projectionDepth", Float), (0x2C, 0xE405BDA8, "", Float),
        (0x30, 0x6236C981, "tessellationU", Int), (0x34, 0x0D8F2033, "tessellationV", Int), (0x38, 0xA783E57D, "lightingQuality", Byte),
        (0x39, 0xE714594A, "", Byte), (0x3A, 0xC9BC399F, "", Byte), (0x3B, 0xE0A3FA84, "nearClip", Byte), (0x3C, 0xEE0379A9, "farClip", Byte),
        (0x3D, 0xD28ED59D, "uvClip", Byte), (0x3E, 0x0BAC03FC, "disableDraw", Byte), (0x3F, 0xC80A9245, "", Byte), (0x40, 0xFA4876C0, "", Byte),
        (0x41, 0x6AEAAC8E, "", Byte), (0x42, 0x6432C722, "", Byte), (0x45, 0x7B5D6742, "", Byte), (0x46, 0xB762AABE, "", Byte),
        (0x47, 0x2F2EEA6F, "", Byte), (0x48, 0x68166A2A, "", Float), (0x4C, 0x0873E892, "transmissionProfile", Hash),
    ]),
    ("ptxd_Trail", 0x88, &[
        (0x8, 0x430E54F2, "", Curve), (0x48, 0xECA57487, "alignAxis", Floats(3)), (0x54, 0xBE604946, "", Int),
        (0x58, 0x6236C981, "tessellationU", Int), (0x5C, 0x0D8F2033, "tessellationV", Int), (0x60, 0x12A4394B, "textureMode", Int),
        (0x64, 0x9592A600, "", Byte), (0x65, 0x6432C722, "", Byte), (0x68, 0xCA045448, "projectionDepth", Float), (0x6C, 0xE405BDA8, "", Float),
        (0x70, 0xA783E57D, "lightingQuality", Byte), (0x71, 0x7394EF6E, "flipU", Byte), (0x72, 0x5D25C290, "flipV", Byte),
        (0x73, 0x0BAC03FC, "disableDraw", Byte), (0x74, 0x7B5D6742, "", Byte), (0x75, 0xB762AABE, "", Byte), (0x78, 0x68166A2A, "", Float),
        (0x7C, 0xA58DF975, "", Float), (0x80, 0x0873E892, "transmissionProfile", Hash), (0x84, 0x9E471BD9, "endFadeDistance", Float),
    ]),
    ("ptxd_Model", 0x20, &[
        (0x8, 0xF5563F38, "", Float), (0xC, 0xB575F101, "nearFade", Float), (0x10, 0xE405BDA8, "", Float), (0x14, 0x0BAC03FC, "disableDraw", Byte),
        (0x16, 0x6432C722, "", Byte), (0x18, 0x7B5D6742, "", Byte),
    ]),
];

/// The curves that are baked into a particle's texture, in the order of its pixels: the bit of the behaviour, the curve's
/// offset in it, and its id, which is the same in every file.
#[rustfmt::skip]
const BAKED: [(usize, usize, u32); 29] = [
    (2, 0x8, 0x30E327D4), (2, 0x48, 0x412A554C), (5, 0x8, 0x1C256BA4), (5, 0x48, 0x351ED852), (5, 0x88, 0xF0274F77), (5, 0xC8, 0x687B4382),
    (8, 0x8, 0xD0EF73C5), (8, 0x48, 0x64C7FC25), (9, 0x8, 0xE7AF1A2C), (7, 0x8, 0x1F641348), (7, 0x48, 0x3DC78098), (7, 0x88, 0xA67A1155),
    (7, 0xC8, 0xD5C0FCE5), (19, 0x8, 0x8306B23A), (19, 0x48, 0xE7851995), (19, 0x88, 0xC1444D14), (19, 0xC8, 0x6DFBA680), (19, 0x108, 0xA0930BB2),
    (19, 0x148, 0xD24DEF27), (17, 0x8, 0x2946E76F), (3, 0x8, 0x53708FA6), (6, 0x8, 0xDE748AF4), (16, 0x28, 0x61532D47), (16, 0x68, 0x686F965F),
    (12, 0x8, 0xCE9ADBFD), (12, 0x48, 0xEA6AFABA), (11, 0x8, 0x89DCE430), (4, 0x8, 0x2ABAAE94), (0, 0x8, 0x6D576C8D),
];

/// The curves of a shader: offset, whether a value is two f32 and not one half, a word that is the same in all files, and
/// the row and the channel of its texture that it is baked into.
const POINTS: [(usize, bool, u32, usize, usize); 7] = [
    (0x68, false, 3, 0, 0),
    (0x80, false, 2, 0, 1),
    (0x98, true, 7, 1, 2),
    (0xB0, true, 6, 1, 0),
    (0xC8, true, 6, 0, 2),
    (0xE0, false, 2, 3, 0),
    (0xF8, false, 1, 3, 1),
];

/// A row of a baked texture: 16 pixels of four halves, and as many zero bytes.
const ROW: usize = 256;

/// How a value that the JSON shows is written.
#[derive(Clone, Copy, PartialEq, Debug)]
enum To {
    Float,
    Int,
    Short,
    Byte,
    Hash,
    Name64,
    /// A word whose meaning is not known: written as what `word` shows it as.
    Word,
    /// A hash that stays as it is.
    Kept,
    /// The time of a key: f32, or u16 where 65535 is 1.
    Time,
    Time16,
    Half,
}

/// The keys of a curve: where the first one is, and how many.
#[derive(Clone, Copy)]
struct Keys {
    at: usize,
    n: usize,
}

/// A second copy of something, worked out from the first one.
enum Copied {
    /// A curve at the first `samples` of 16 times, from `to` on.
    Curve { keys: Keys, to: usize, samples: usize },
    /// The same for a curve of a shader, which has one or two channels of each pixel.
    Points { times: usize, values: usize, n: usize, wide: bool, to: usize },
    /// The constants of a shader.
    Constants { at: usize, to: usize },
}

struct R<'a> {
    d: &'a [u8],
    virt: usize,
    /// The bytes that belong to an object read so far. No byte belongs to two, so a loop of pointers is an error.
    own: Vec<bool>,
    /// Texts and name nodes, which more than one object can point to.
    shared: HashSet<usize>,
    names: &'a dyn Fn(u32) -> Option<String>,
    /// Where each value is that can be changed. With it the JSON has the value's place in this list instead of the value, also
    /// for a 0 that is left out without it.
    spots: Option<RefCell<Vec<(usize, To)>>>,
    /// Every curve that has keys, those of the last behaviours by their place in `BAKED`, and what is there twice.
    curves: Vec<Keys>,
    slots: Vec<(usize, Keys)>,
    copies: Vec<Copied>,
}

/// The parts of one object that are shown under a name, or always hold the same value.
struct Known {
    at: usize,
    len: usize,
    ranges: Vec<(usize, usize)>,
    /// The other words can be changed.
    free: bool,
}

impl Known {
    fn new(at: usize, len: usize, ranges: &[(usize, usize)]) -> Known {
        Known { at, len, ranges: ranges.to_vec(), free: true }
    }
    /// The other words stay as they are: they belong to the curves' own bookkeeping.
    fn kept(mut self) -> Known {
        self.free = false;
        self
    }
    /// A word that is `v` in all of the game's files is only shown when it is something else.
    fn same(mut self, r: &R, o: usize, v: u32) -> Result<Known> {
        if u32_at(r.d, self.at + o)? == v {
            self.ranges.push((o, 4));
        }
        Ok(self)
    }
}

fn number(v: u32) -> Value {
    float(v).map(Value::Number).unwrap_or_else(|| format!("0x{v:08X}").into())
}

/// A word whose meaning is not known: a number if it looks like one.
fn word(v: u32) -> Value {
    let x = f32::from_bits(v).abs();
    if v < 0x10000 {
        v.into()
    } else if (1e-5..1e7).contains(&x) {
        number(v)
    } else {
        format!("0x{v:08X}").into()
    }
}

impl<'a> R<'a> {
    fn new(d: &'a [u8], virt: usize, names: &'a dyn Fn(u32) -> Option<String>) -> R<'a> {
        R { d, virt, own: vec![false; d.len()], shared: HashSet::new(), names, spots: None, curves: Vec::new(), slots: Vec::new(), copies: Vec::new() }
    }

    /// The value at `o`, for the JSON.
    fn value(&self, o: usize, to: To) -> Result<Value> {
        if let Some(spots) = &self.spots {
            let mut spots = spots.borrow_mut();
            spots.push((o, to));
            return Ok(format!("\0{}", spots.len() - 1).into());
        }
        Ok(match to {
            To::Float | To::Time => number(u32_at(self.d, o)?),
            To::Int => (u32_at(self.d, o)? as i32).into(),
            To::Short => u16_at(self.d, o)?.into(),
            To::Byte => (*self.d.get(o).context("shorter than its fields")?).into(),
            To::Hash | To::Kept => self.hash(u32_at(self.d, o)?),
            To::Name64 => format!("0x{:016X}", self.u64(o)?).into(),
            To::Word => word(u32_at(self.d, o)?),
            // six places are more than the 16 bits of a time hold
            To::Time16 => json!((u16_at(self.d, o)? as f64 / 65535.0 * 1e6).round() / 1e6),
            To::Half => number(half(u16_at(self.d, o)?).to_bits()),
        })
    }

    /// `n` values from `o` on, `step` bytes apart.
    fn values(&self, o: usize, step: usize, n: usize, to: To) -> Result<Vec<Value>> {
        (0..n).map(|i| self.value(o + step * i, to)).collect()
    }

    /// Whether the JSON has the `len` bytes at `o`: it leaves out what is 0.
    fn shown(&self, o: usize, len: usize) -> Result<bool> {
        Ok(self.spots.is_some() || self.d.get(o..o + len).context("shorter than its fields")?.iter().any(|&b| b != 0))
    }

    fn u64(&self, o: usize) -> Result<u64> {
        Ok(u32_at(self.d, o)? as u64 | (u32_at(self.d, o + 4)? as u64) << 32)
    }

    fn hash(&self, v: u32) -> Value {
        (self.names)(v).filter(|n| joaat(n) == v && !n.starts_with("0x")).unwrap_or_else(|| format!("0x{v:08X}")).into()
    }

    fn ptr(&self, o: usize) -> Result<Option<usize>> {
        let q = self.u64(o)?;
        let (from, to, at) = match q >> 28 {
            0 if q == 0 => return Ok(None),
            5 => (0, self.virt, q as usize & 0xFFF_FFFF),
            6 => (self.virt, self.d.len(), self.virt + (q as usize & 0xFFF_FFFF)),
            _ => bail!("0x{q:X} at 0x{o:X} is not a pointer"),
        };
        ensure!((from..to).contains(&at), "the pointer 0x{q:X} at 0x{o:X} leads out of its block");
        Ok(Some(at))
    }

    fn some(&self, o: usize, what: &str) -> Result<usize> {
        self.ptr(o)?.with_context(|| format!("no {what} at 0x{o:X}"))
    }

    fn take(&mut self, at: usize, len: usize, what: &str) -> Result<()> {
        let end = at.checked_add(len).filter(|&e| e <= if at < self.virt { self.virt } else { self.d.len() });
        let own = &mut self.own[at..end.with_context(|| format!("{what} at 0x{at:X} runs past the end"))?];
        ensure!(!own.contains(&true), "{what} at 0x{at:X} lies over another object");
        own.fill(true);
        Ok(())
    }

    /// Pointer, u16 count, u16 capacity, u32 0. Gives the offset of each item.
    fn array(&mut self, o: usize, size: usize, what: &str) -> Result<Vec<usize>> {
        let n = u16_at(self.d, o + 8)? as usize;
        let Some(at) = self.ptr(o)? else {
            ensure!(n == 0, "{n} {what} at 0x{o:X} without a place");
            return Ok(Vec::new());
        };
        self.take(at, n * size, what)?;
        Ok((0..n).map(|i| at + i * size).collect())
    }

    /// An array of pointers: where each one leads.
    fn pointers(&mut self, o: usize, what: &str) -> Result<Vec<usize>> {
        self.array(o, 8, what)?.into_iter().map(|p| self.some(p, what)).collect()
    }

    fn text(&mut self, o: usize) -> Result<Option<String>> {
        let Some(at) = self.ptr(o)? else { return Ok(None) };
        let len = self.d[at..].iter().take(256).position(|&b| b == 0).context("a text without an end")?;
        if self.shared.insert(at) {
            self.take(at, len + 1, "a text")?;
        }
        Ok(Some(std::str::from_utf8(&self.d[at..at + len]).with_context(|| format!("the text at 0x{at:X}"))?.to_string()))
    }

    fn name(&mut self, o: usize) -> Result<String> {
        self.text(o)?.with_context(|| format!("no name at 0x{o:X}"))
    }

    /// The words that are not 0 and not in `k`, by their offset.
    fn rest(&self, m: &mut Obj, k: &Known) -> Result<()> {
        for o in (0..k.len).step_by(4) {
            let b: [u8; 4] = std::array::from_fn(|i| if k.ranges.iter().any(|&(a, n)| (a..a + n).contains(&(o + i))) { 0 } else { self.d[k.at + o + i] });
            let v = u32::from_le_bytes(b);
            if v != 0 {
                let free = k.free && v == u32_at(self.d, k.at + o)?;
                m.insert(format!("+{o:X}"), if free { self.value(k.at + o, To::Word)? } else { word(v) });
            }
        }
        Ok(())
    }

    /// [time, x, y, z, w] of each key. The second word is 1 / (time since the key before) and is not shown.
    fn keys(&mut self, o: usize) -> Result<(Value, Keys)> {
        let at = self.array(o, 0x20, "keys")?;
        let keys = Keys { at: at.first().copied().unwrap_or(0), n: at.len() };
        if keys.n > 0 {
            self.curves.push(keys);
        }
        let each = |k: usize| {
            let mut key = vec![self.value(k, To::Time)?];
            key.extend(self.values(k + 0x10, 4, 4, To::Float)?);
            Ok(Value::from(key))
        };
        Ok((at.into_iter().map(each).collect::<Result<_>>()?, keys))
    }

    /// A curve over the time of its owner. None if it has no keys.
    fn curve(&mut self, o: usize) -> Result<Option<(Value, Keys)>> {
        let (list, keys) = self.keys(o + 8)?;
        let (id, flags) = (u32_at(self.d, o + 0x28)?, u32_at(self.d, o + 0x30)?);
        let mut v = Obj::new();
        v.insert("id".into(), format!("0x{id:08X}").into());
        if flags != 0 {
            v.insert("flags".into(), flags.into());
        }
        self.rest(&mut v, &Known::new(o, 0x40, &[(8, 0x10), (0x28, 4), (0x30, 4)]).kept())?;
        Ok((keys.n > 0).then(|| {
            v.insert("keys".into(), list);
            (v.into(), keys)
        }))
    }

    fn curves(&mut self, m: &mut Obj, at: usize, n: usize) -> Result<()> {
        let mut all = Vec::new();
        for i in 0..n {
            all.extend(self.curve(at + 0x40 * i)?.map(|c| c.0));
        }
        if !all.is_empty() {
            m.insert("curves".into(), all.into());
        }
        Ok(())
    }

    /// How curves change with a number that the game's code gives, like the speed of a car.
    /// Gives those that a particle's texture has: their place in `BAKED`, the number's place in the names, and the keys.
    fn evolutions(&mut self, m: &mut Obj, o: usize) -> Result<Vec<(usize, usize, Keys)>> {
        let mut baked = Vec::new();
        let Some(at) = self.ptr(o)? else { return Ok(baked) };
        self.take(at, 0x38, "evolutions")?;
        let mut names = Vec::new();
        for e in self.array(at, 0x18, "evolution names")? {
            names.push(self.name(e)?);
        }
        let mut changed = Vec::new();
        for p in self.array(at + 0x10, 0x18, "evolved curves")? {
            let id = u32_at(self.d, p + 0x10)?;
            for c in self.array(p, 0x30, "evolved curves")? {
                let by = u32_at(self.d, c + 0x20)? as usize;
                let mut v = Obj::new();
                v.insert("id".into(), format!("0x{id:08X}").into());
                v.insert("evolution".into(), names.get(by).with_context(|| format!("evolution {by} of {}", names.len()))?.as_str().into());
                let (list, keys) = self.keys(c)?;
                v.insert("keys".into(), list);
                baked.extend(BAKED.iter().position(|b| b.2 == id).map(|slot| (slot, by, keys)));
                self.rest(&mut v, &Known::new(c, 0x30, &[(0, 0x10), (0x20, 4)]).kept())?;
                let row = u32_at(self.d, p + 0x14)?;
                if row != 0 {
                    v.insert("+14 of its row".into(), word(row));
                }
                changed.push(v);
            }
        }
        self.map(at + 0x20)?;
        m.insert("evolutions".into(), json!({ "names": names, "curves": changed }));
        baked.sort_by_key(|b| (b.0, b.1));
        Ok(baked)
    }

    /// The keys of a hash map and where they are: pointer to its buckets, u32 how many; a node is u32 hash, value, pointer to the next one.
    fn map(&mut self, o: usize) -> Result<Vec<(u32, usize)>> {
        let (Some(at), n) = (self.ptr(o)?, u32_at(self.d, o + 8)? as usize) else { return Ok(Vec::new()) };
        self.take(at, n * 8, "a hash map")?;
        let mut keys = Vec::new();
        for i in 0..n {
            let mut next = self.ptr(at + 8 * i)?;
            while let Some(node) = next {
                self.take(node, 0x18, "a node of a hash map")?;
                keys.push((u32_at(self.d, node)?, node));
                next = self.ptr(node + 0x10)?;
            }
        }
        keys.sort_unstable();
        Ok(keys)
    }

    /// A texture that curves are baked into: its pixels and how many bytes they are.
    fn texture(&mut self, o: usize) -> Result<Option<(usize, usize)>> {
        let Some(at) = self.ptr(o)? else { return Ok(None) };
        self.take(at, 0x50, "a texture")?;
        let (data, view, node) = (self.some(at + 0x18, "pixels")?, self.some(at + 0x28, "view")?, self.some(at + 0x30, "name")?);
        let len = u32_at(self.d, at + 8)? as usize * 8;
        self.take(data, len, "pixels")?;
        self.take(view, 0x20, "a view")?;
        if self.shared.insert(node) {
            // eight zero bytes, then the text itself
            let len = self.d[node..].iter().skip(8).position(|&b| b == 0).context("a texture name without an end")?;
            self.take(node, 8 + len + 1, "a texture name")?;
        }
        Ok(Some((data, len)))
    }

    /// Adds a copy that has its last byte before `end` in a texture.
    fn copied(&mut self, (pixels, len): (usize, usize), end: usize, make: impl FnOnce(usize) -> Copied) -> Result<()> {
        ensure!(end <= len, "a texture of 0x{len:X} bytes at 0x{pixels:X}, too small for its curves");
        self.copies.push(make(pixels));
        Ok(())
    }

    fn behaviour(&mut self, at: usize, bit: usize) -> Result<Value> {
        let (name, size, fields) = BEHAVIOURS[bit];
        self.take(at, size, name)?;
        let (mut m, mut known) = (Obj::new(), Vec::new());
        for &(o, hash, label, t) in fields {
            let x = at + o;
            let one = |len: usize, to: To| Ok::<_, anyhow::Error>((len, if self.shown(x, len)? { Some(self.value(x, to)?) } else { None }));
            let some = |step: usize, n: usize, to: To| Ok::<_, anyhow::Error>((step * n, if self.shown(x, step * n)? { Some(self.values(x, step, n, to)?.into()) } else { None }));
            let (len, v): (usize, Option<Value>) = match t {
                Curve => {
                    let (v, keys) = self.curve(x)?.unzip();
                    self.slots.extend(BAKED.iter().position(|b| (b.0, b.1) == (bit, o)).zip(keys));
                    (0x40, v)
                }
                Float => one(4, To::Float)?,
                Int => one(4, To::Int)?,
                Short => one(2, To::Short)?,
                Byte => one(1, To::Byte)?,
                Hash => one(4, To::Hash)?,
                Text => (8, self.text(x)?.map(Value::from)),
                Floats(n) => some(4, n, To::Float)?,
                Bytes8 => some(1, 8, To::Byte)?,
                Names64 | Array => {
                    let (size, to) = if matches!(t, Array) { (4, To::Float) } else { (8, To::Name64) };
                    let items = self.array(x, size, label)?;
                    (0x10, if items.is_empty() { None } else { Some(self.values(items[0], size, items.len(), to)?.into()) })
                }
            };
            known.push((o, len));
            if let Some(v) = v {
                m.insert(if label.is_empty() { format!("0x{hash:08X}") } else { label.to_string() }, v);
            }
        }
        if name == "ptxu_GameObject" {
            // two arrays that the class table does not list: places for the running game, the same in every file
            self.array(at + 0x28, 8, "slots")?;
            self.array(at + 0x38, 0x10, "states")?;
            known.push((0x28, 0x20));
        }
        self.rest(&mut m, &Known::new(at, size, &known))?;
        m.insert("type".into(), name.into());
        Ok(m.into())
    }

    /// The space particles start in (0), are aimed at (1), or are drawn to (2).
    fn domain(&mut self, at: usize, slot: usize) -> Result<Value> {
        let kind = u32_at(self.d, at + 0x18C)?;
        ensure!(kind < 5, "a domain of kind {kind}");
        let size = if kind == 4 { 0x1C8 } else { 0x1B0 };
        self.take(at, size, "a domain")?;
        let mut m = Obj::new();
        m.insert("slot".into(), slot.into());
        m.insert("kind".into(), kind.into());
        self.curves(&mut m, at + 8, 6)?;
        self.pointers(at + 0x198, "curves")?;
        let mut k = Known::new(at, size, &[(0, 0x188), (0x18C, 4), (0x198, 0x10)]).same(self, 0x188, slot as u32)?.same(self, 0x194, 2.1f32.to_bits())?;
        if kind == 4 {
            let mesh = self.name(at + 0x1B0)?;
            k = k.same(self, 0x1C0, joaat(&mesh))?;
            k.ranges.push((0x1B0, 8));
            m.insert("mesh".into(), mesh.into());
        }
        self.rest(&mut m, &k)?;
        Ok(m.into())
    }

    fn effect(&mut self, at: usize) -> Result<Value> {
        self.take(at, 0x240, "an effect")?;
        let mut m = Obj::new();
        m.insert("name".into(), self.name(at + 0x20)?.into());
        m.insert("loops".into(), self.value(at + 0x50, To::Int)?);
        self.evolutions(&mut m, at + 0x48)?;
        self.curves(&mut m, at + 0xC0, 5)?;
        self.pointers(at + 0x200, "curves")?;
        let mut events = Vec::new();
        for (i, e) in self.pointers(at + 0x38, "events")?.into_iter().enumerate() {
            events.push(self.event(e, i as u32).with_context(|| format!("event {i}"))?);
        }
        m.insert("events".into(), events.into());
        let k = Known::new(at, 0x240, &[(0x20, 8), (0x38, 0x1C), (0xC0, 0x150)]).same(self, 0x10, 1)?;
        self.rest(&mut m, &k.same(self, 0x18, 4.2f32.to_bits())?.same(self, 0x23C, 100f32.to_bits())?)?;
        Ok(m.into())
    }

    fn event(&mut self, at: usize, i: u32) -> Result<Value> {
        self.take(at, 0x88, "an event")?;
        let mut m = Obj::new();
        m.insert("emitter".into(), self.name(at + 0x40)?.into());
        m.insert("particle".into(), self.name(at + 0x48)?.into());
        m.insert("start".into(), self.value(at + 0x10, To::Float)?);
        m.insert("end".into(), self.value(at + 0x14, To::Float)?);
        let evolved = self.evolutions(&mut m, at + 0x30)?;
        if let Some(x) = self.ptr(at + 0x60)? {
            self.take(x, 0x90, "evolution data")?;
            if let Some(texture) = self.texture(x + 0x80)? {
                // eight rows that say which row a curve has, then the rows
                for (i, (_, _, keys)) in evolved.into_iter().enumerate() {
                    let row = (8 + i) * ROW;
                    self.copied(texture, row + ROW, |p| Copied::Curve { keys, to: p + row, samples: 16 })?;
                }
            }
            let mut v = Obj::new();
            self.rest(&mut v, &Known::new(x, 0x90, &[(0x80, 8)]).kept())?;
            if !v.is_empty() {
                m.insert("evolution_data".into(), v.into());
            }
        }
        self.rest(&mut m, &Known::new(at, 0x88, &[(0x10, 8), (0x30, 8), (0x40, 0x28)]).same(self, 8, i)?)?;
        Ok(m.into())
    }

    fn emitter(&mut self, at: usize) -> Result<Value> {
        self.take(at, 0x300, "an emitter")?;
        let mut m = Obj::new();
        m.insert("name".into(), self.name(at + 0x20)?.into());
        m.insert("users".into(), u32_at(self.d, at + 0x10)?.into());
        let mut domains = Vec::new();
        for i in 0..3 {
            if let Some(d) = self.ptr(at + 0x30 + 8 * i)? {
                domains.push(self.domain(d, i).with_context(|| format!("domain {i}"))?);
            }
        }
        m.insert("domains".into(), domains.into());
        self.curves(&mut m, at + 0x48, 10)?;
        self.pointers(at + 0x2C8, "curves")?;
        self.rest(&mut m, &Known::new(at, 0x300, &[(0x10, 4), (0x20, 8), (0x30, 0x2A8)]).same(self, 0x18, 4.1f32.to_bits())?)?;
        Ok(m.into())
    }

    fn particle(&mut self, at: usize) -> Result<Value> {
        self.take(at, 0x430, "a particle")?;
        let mut known = vec![(0x10, 4), (0x178, 0x18 + 8), (0x1B8, 0x18), (0x1E0, 0x1D0), (0x3B0, 0x28), (0x411, 1)];
        let mut m = Obj::new();
        m.insert("name".into(), self.name(at + 0x178)?.into());
        m.insert("users".into(), u32_at(self.d, at + 0x10)?.into());
        let mut spawns = Vec::new();
        for i in 0..3 {
            let o = 0x68 + 0x70 * i;
            known.push((o + 8, 8));
            if let Some(effect) = self.text(at + o + 8)?.filter(|t| !t.is_empty()) {
                spawns.push(json!({ "slot": i, "effect": effect }));
            }
        }
        if !spawns.is_empty() {
            m.insert("spawns".into(), spawns.into());
        }
        let mask = self.u64(at + 0x180)?;
        let bits: Vec<usize> = (0..64).filter(|b| mask >> b & 1 == 1).collect();
        let list = self.pointers(at + 0x188, "behaviours")?;
        ensure!(list.len() == bits.len() && bits.iter().all(|&b| b < BEHAVIOURS.len()), "{} behaviours for the bits 0x{mask:X}", list.len());
        self.slots.clear();
        let behaviours: Result<Value> = list.into_iter().zip(bits).map(|(p, b)| self.behaviour(p, b).with_context(|| BEHAVIOURS[b].0)).collect();
        m.insert("behaviours".into(), behaviours?);
        if let Some(texture) = self.texture(at + 0x1B8)? {
            // two rows with a pixel for each curve, then a row for each curve that has more than one key
            let mut slots = std::mem::take(&mut self.slots);
            slots.sort_by_key(|s| s.0);
            let mut row = 2 * ROW;
            for (slot, keys) in slots {
                let (to, samples) = if keys.n == 1 { (slot / 16 * ROW + slot % 16 * 8, 1) } else { (row, 16) };
                if keys.n > 1 {
                    row += ROW;
                }
                self.copied(texture, to + samples * 8, |p| Copied::Curve { keys, to: p + to, samples })?;
            }
        }
        let draws = self.d[at + 0x411];
        m.insert("draws".into(), ["sprite", "model", "trail"].get(draws as usize).with_context(|| format!("drawn as {draws}"))?.to_string().into());
        let mut links = Vec::new();
        for l in self.array(at + 0x1C0, 0x58, "links")? {
            let name = self.d[l..l + 0x40].split(|&b| b == 0).next().unwrap_or_default();
            let mut v = json!({ "name": std::str::from_utf8(name).context("the name of a link")? });
            v["ids"] = self.array(l + 0x40, 4, "links")?.into_iter().map(|p| self.value(p, To::Kept)).collect::<Result<_>>()?;
            v["+50"] = self.value(l + 0x50, To::Kept)?;
            links.push(v);
        }
        if !links.is_empty() {
            m.insert("links".into(), links.into());
        }
        let list = self.array(at + 0x3B0, 0x20, "models")?;
        self.array(at + 0x3C0, 8, "places for models")?;
        if let Some(chances) = self.ptr(at + 0x3D0)? {
            self.take(chances, 4 * list.len(), "chances")?;
            let mut models = Vec::new();
            for (i, x) in list.into_iter().enumerate() {
                models.push(json!({ "model": self.name(x)?, "chance": self.value(chances + 4 * i, To::Float)? }));
            }
            m.insert("models".into(), models.into());
        }
        m.insert("shader".into(), self.shader(at + 0x1E0).context("the shader")?);
        self.rest(&mut m, &Known::new(at, 0x430, &known).same(self, 0x3E0, 7)?)?;
        Ok(m.into())
    }

    fn shader(&mut self, at: usize) -> Result<Value> {
        let mut m = Obj::new();
        m.insert("constants".into(), self.values(at, 4, 26, To::Float)?.into());
        let mut k = Known::new(at, 0x1D0, &[(0, 0x68), (0x110, 0x70), (0x190, 0x10), (0x1A8, 0x10), (0x1C8, 4)]).same(self, 0x188, 1)?;
        let texture = self.texture(at + 0x1A8)?;
        for (o, wide, tag, row, channel) in POINTS {
            let n = u32_at(self.d, at + o + 0x10)? as usize;
            k.ranges.push((o, 0x14));
            k = k.same(self, o + 0x14, tag)?;
            let (Some(times), Some(values)) = (self.ptr(at + o)?, self.ptr(at + o + 8)?) else {
                ensure!(n == 0, "{n} keys without a place");
                continue;
            };
            ensure!(n <= 16, "{n} keys, more than 16");
            self.take(times, 0x20, "times")?;
            self.take(values, n * if wide { 8 } else { 2 }, "values")?;
            let mut keys = Vec::new();
            for i in 0..n {
                let mut key = vec![self.value(times + 2 * i, To::Time16)?];
                key.extend(if wide { self.values(values + 8 * i, 4, 2, To::Float)? } else { vec![self.value(values + 2 * i, To::Half)?] });
                keys.push(key);
            }
            if let Some(texture) = texture.filter(|_| n > 0) {
                self.copied(texture, (row + 1) * ROW, |p| Copied::Points { times, values, n, wide, to: p + row * ROW + channel * 2 })?;
            }
            m.insert(format!("curve_{o:X}"), json!(keys));
        }
        // by slot; most are empty
        let mut textures = Vec::new();
        for i in 0..14 {
            let o = at + 0x110 + 8 * i;
            if self.u64(o)? != 0 {
                textures.push(json!({ "slot": i, "texture": self.value(o, To::Name64)? }));
            }
        }
        if !textures.is_empty() {
            m.insert("textures".into(), textures.into());
        }
        let options = self.array(at + 0x190, 8, "options")?;
        m.insert("options".into(), options.into_iter().map(|o| self.values(o, 4, 2, To::Kept).map(Value::from)).collect::<Result<_>>()?);
        m.insert("variant".into(), self.value(at + 0x1C8, To::Kept)?);
        if let Some(buffer) = self.ptr(at + 0x1B0)? {
            // the constants again, for the graphics card
            self.take(buffer, 0x40, "a buffer")?;
            let data = self.some(buffer + 0x18, "buffer")?;
            self.take(data, 0x70, "a buffer")?;
            self.copies.push(Copied::Constants { at, to: data });
        }
        self.rest(&mut m, &k)?;
        Ok(m.into())
    }

    /// Sorted hashes of names and the objects they stand for, in the same order.
    fn dictionary(&mut self, o: usize, what: &str, each: fn(&mut Self, usize) -> Result<Value>) -> Result<Value> {
        let at = self.some(o, what)?;
        self.take(at, 0x40, what)?;
        let hashes = self.array(at + 0x20, 4, what)?;
        let list = self.pointers(at + 0x30, what)?;
        ensure!(hashes.len() == list.len(), "{} hashes for {} {what}", hashes.len(), list.len());
        let mut all = Vec::new();
        for (h, p) in hashes.into_iter().zip(list) {
            let hash = u32_at(self.d, h)?;
            let v = each(self, p).with_context(|| format!("{what}: {} at 0x{p:X}", self.hash(hash)))?;
            let name = v["name"].as_str().unwrap_or_default();
            ensure!(joaat(name) == hash, "{what}: {name} is under the hash 0x{hash:08X}");
            all.push(v);
        }
        Ok(all.into())
    }

    fn file(&mut self) -> Result<Value> {
        self.take(0, 0x70, "the root")?;
        let mut m = Obj::new();
        m.insert("name".into(), self.name(0x10)?.into());
        let pages = self.some(8, "page map")?;
        let n = self.d.get(pages + 8..pages + 10).context("no page map")?;
        let n = n[0] as usize + n[1] as usize;
        self.take(pages, 0x10 + 8 * n, "the page map")?;
        let table = self.some(0x20, "curve table")?;
        self.take(table, 0x20, "the curve table")?;
        self.array(table + 8, 0x10, "rows of the curve table")?;
        for (o, key) in [(0x40, "+40"), (0x58, "+58")] {
            let hashes: Result<Value> = self.map(o)?.into_iter().map(|h| self.value(h.1, To::Kept)).collect();
            m.insert(key.into(), hashes?);
        }
        m.insert("effects".into(), self.dictionary(0x28, "effects", Self::effect)?);
        m.insert("emitters".into(), self.dictionary(0x30, "emitters", Self::emitter)?);
        m.insert("particles".into(), self.dictionary(0x38, "particles", Self::particle)?);
        self.rest(&mut m, &Known::new(0, 0x70, &[(8, 0x10), (0x20, 0x34), (0x58, 0x14)]).kept())?;
        Ok(m.into())
    }
}

fn half(h: u16) -> f32 {
    let (e, f) = ((h >> 10 & 31) as i32, (h & 1023) as f32);
    let x = match e {
        0 => f / 16_777_216.0,
        31 if f == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (1.0 + f / 1024.0) * 2f32.powi(e - 15),
    };
    if h >> 15 == 1 { -x } else { x }
}

/// The file, and where its first byte is that is not 0 and belongs to nothing.
fn read(d: &[u8], virt: usize, names: &dyn Fn(u32) -> Option<String>) -> Result<(Value, Option<usize>)> {
    ensure!(virt <= d.len(), "shorter than its virtual block");
    let mut r = R::new(d, virt, names);
    let v = r.file()?;
    let left = r.own.iter().zip(d).position(|(own, &b)| !own && b != 0);
    Ok((v, left))
}

pub fn to_json(d: &[u8], virt: usize, dict: &crate::psin::Dict) -> Result<String> {
    let mut out = String::new();
    let (v, left) = read(d, virt, dict.0)?;
    ensure!(left.is_none(), "a byte at 0x{:X} belongs to nothing", left.unwrap_or(0));
    crate::movenet::print(&v, 0, &mut out);
    out.push('\n');
    Ok(out)
}

/// The half that the baked textures have for `x`: its last bits are cut off, not rounded.
fn cut(x: f32) -> u16 {
    let u = x.to_bits();
    let sign = (u >> 16 & 0x8000) as u16;
    match (u >> 23 & 255) as i32 - 112 {
        ..0 => sign,
        e @ 0..31 => sign | (e as u16) << 10 | (u >> 13 & 0x3FF) as u16,
        _ => sign | 0x7BFF,
    }
}

/// The time of a column of a baked texture. A division by 15 gives other last bits.
fn column(i: usize) -> f32 {
    i as f32 * (1.0 / 15.0)
}

impl Copied {
    /// Whether it is made from the byte at `o`.
    fn has(&self, o: usize) -> bool {
        match *self {
            Copied::Curve { keys, .. } => (keys.at..keys.at + 0x20 * keys.n).contains(&o),
            Copied::Points { times, values, n, wide, .. } => (times..times + 2 * n).contains(&o) || (values..values + n * if wide { 8 } else { 2 }).contains(&o),
            Copied::Constants { at, .. } => (at..at + 0x68).contains(&o),
        }
    }

    /// Writes it the way the files have it.
    fn write(&self, d: &mut [u8]) -> Result<()> {
        let f = |d: &[u8], o: usize| u32_at(d, o).map(f32::from_bits);
        match *self {
            Copied::Curve { keys: Keys { at, n }, to, samples } => {
                for i in 0..samples {
                    let t = column(i);
                    let mut next = 0;
                    while next < n && t >= f(d, at + 0x20 * next)? {
                        next += 1;
                    }
                    for c in 0..4 {
                        let v = |d: &[u8], j: usize| f(d, at + 0x20 * j + 0x10 + 4 * c);
                        let x = match next {
                            _ if n == 0 => 0.0,
                            0 => v(d, 0)?,
                            _ if next == n => v(d, n - 1)?,
                            j => v(d, j - 1)? + (v(d, j)? - v(d, j - 1)?) * ((t - f(d, at + 0x20 * (j - 1))?) * f(d, at + 0x20 * j + 4)?),
                        };
                        put(d, to + 8 * i + 2 * c, &cut(x).to_le_bytes())?;
                    }
                }
            }
            Copied::Points { times, values, n, wide, to } => {
                let time = |d: &[u8], j: usize| Ok::<_, anyhow::Error>(u16_at(d, times + 2 * j)? as f32 / 65535.0);
                for i in 0..16 {
                    let t = column(i);
                    let mut next = 0;
                    while next < n && t > time(d, next)? {
                        next += 1;
                    }
                    for c in 0..1 + wide as usize {
                        let v = |d: &[u8], j: usize| if wide { f(d, values + 8 * j + 4 * c) } else { Ok(half(u16_at(d, values + 2 * j)?)) };
                        let x = match next {
                            0 => v(d, 0)?,
                            _ if next == n => v(d, n - 1)?,
                            j => v(d, j - 1)? + (v(d, j)? - v(d, j - 1)?) * ((t - time(d, j - 1)?) / (time(d, j)? - time(d, j - 1)?)),
                        };
                        put(d, to + 8 * i + 2 * c, &cut(x).to_le_bytes())?;
                    }
                }
            }
            Copied::Constants { at, to } => {
                let all = d.get(at..at + 0x68).context("constants past the end")?.to_vec();
                put(d, to, &all)?;
            }
        }
        Ok(())
    }
}

fn put(d: &mut [u8], o: usize, b: &[u8]) -> Result<()> {
    d.get_mut(o..o + b.len()).context("a value past the end")?.copy_from_slice(b);
    Ok(())
}

/// A value of the JSON that is not the entry's: where it goes and its bytes.
#[derive(Clone, PartialEq, Debug)]
pub struct Edit {
    at: usize,
    bytes: Vec<u8>,
}

/// The bytes of `v` at a place that holds `to`. `old` is what the JSON of the entry has there, None for a 0 that it leaves out.
fn bytes(to: To, old: Option<&Value>, v: &Value) -> Result<Vec<u8>> {
    let whole = |from: i64, end: i64| {
        let x = v.as_i64().or_else(|| v.as_f64().filter(|x| x.fract() == 0.0).map(|x| x as i64)).with_context(|| format!("{v} is not a whole number"))?;
        ensure!((from..=end).contains(&x), "{v} is not from {from} to {end}");
        Ok(x)
    };
    let real = || v.as_f64().map(|x| x as f32).filter(|x| x.is_finite()).with_context(|| format!("{v} is not a number that fits"));
    let part = || real().and_then(|x| if (0.0..=1.0).contains(&x) { Ok(x) } else { bail!("the time {v} is not from 0 to 1") });
    let hex = |digits: usize| v.as_str().and_then(|s| s.strip_prefix("0x")).map(|s| u64::from_str_radix(s, 16).ok().filter(|_| s.len() <= digits).with_context(|| format!("{v} is not a number of {digits} hex digits")));
    let text = || v.as_str().filter(|s| !s.is_empty()).with_context(|| format!("{v} is not a name or a hash"));
    Ok(match to {
        To::Float => real()?.to_le_bytes().to_vec(),
        To::Time => part()?.to_le_bytes().to_vec(),
        To::Time16 => ((part()? as f64 * 65535.0).round() as u16).to_le_bytes().to_vec(),
        To::Half => {
            let x = real()?;
            ensure!(x.abs() <= 65504.0, "{v} is not from -65504 to 65504");
            half::f16::from_f32(x).to_le_bytes().to_vec()
        }
        To::Int => (whole(i32::MIN as i64, i32::MAX as i64)? as i32).to_le_bytes().to_vec(),
        To::Short => (whole(0, 0xFFFF)? as u16).to_le_bytes().to_vec(),
        To::Byte => vec![whole(0, 255)? as u8],
        To::Hash | To::Kept => match hex(8) {
            Some(h) => h? as u32,
            None => joaat(text()?),
        }.to_le_bytes().to_vec(),
        To::Name64 => match hex(16) {
            Some(h) => h?,
            None => name64(text()?),
        }.to_le_bytes().to_vec(),
        To::Word => match (hex(8), old) {
            (Some(h), _) => h? as u32,
            (_, Some(Value::Number(n))) if n.is_u64() => whole(0, 0xFFFF)? as u32,
            (_, Some(Value::Number(_))) => real()?.to_bits(),
            _ => bail!("{v} is not a number of 8 hex digits, like 0x3F800000"),
        }.to_le_bytes().to_vec(),
    })
}

/// Goes through the JSON of an entry (`old`), the same with places for values (`spot`) and an edited one (`new`).
struct Walk<'a> {
    d: &'a [u8],
    spots: Vec<(usize, To)>,
    copies: Vec<Copied>,
    out: Vec<Edit>,
}

impl Walk<'_> {
    fn spot(&self, v: &Value) -> Option<(usize, To)> {
        self.spots.get(v.as_str()?.strip_prefix('\0')?.parse::<usize>().ok()?).copied()
    }

    fn go(&mut self, path: &str, old: Option<&Value>, spot: &Value, new: &Value) -> Result<()> {
        if let Some((at, to)) = self.spot(spot) {
            if old.is_some_and(|old| same(old, new)) {
                return Ok(());
            }
            let bytes = bytes(to, old, new).with_context(|| path.to_string())?;
            if self.d.get(at..at + bytes.len()) != Some(&bytes[..]) {
                ensure!(to != To::Kept, "{path} cannot be changed");
                if to == To::Float && self.copies.iter().any(|c| !matches!(c, Copied::Constants { .. }) && c.has(at)) {
                    ensure!(new.as_f64().is_some_and(|x| x.abs() <= 65504.0), "{path}: {new} is not from -65504 to 65504, which is all that the baked copy of this curve can hold");
                }
                self.out.push(Edit { at, bytes });
            }
            return Ok(());
        }
        match (spot, new) {
            (Value::Object(s), Value::Object(n)) => {
                if let Some(k) = n.keys().find(|k| !s.contains_key(*k)) {
                    bail!("{path}/{k}: the entry has no such value, and nothing can be added");
                }
                for (k, s) in s {
                    let old = old.and_then(|o| o.get(k));
                    match n.get(k) {
                        Some(n) => self.go(&format!("{path}/{k}"), old, s, n)?,
                        None => ensure!(old.is_none(), "{path}/{k} is missing, and nothing can be taken out"),
                    }
                }
            }
            (Value::Array(s), Value::Array(n)) => {
                ensure!(s.len() == n.len(), "{path} has {} items and the entry's has {}: nothing can be added or taken out", n.len(), s.len());
                for (i, (s, new)) in s.iter().zip(n).enumerate() {
                    let name = s["name"].as_str().or(s["type"].as_str()).map_or(i.to_string(), str::to_string);
                    self.go(&format!("{path}/{name}"), old.and_then(|o| o.get(i)), s, new)?;
                }
                if s.first().and_then(|k| self.spot(k.get(0)?)).is_some_and(|s| matches!(s.1, To::Time | To::Time16)) {
                    let times: Vec<f64> = n.iter().filter_map(|k| k[0].as_f64()).collect();
                    ensure!(times.is_sorted(), "{path}: a key has an earlier time than the one before it");
                }
            }
            _ => ensure!(same(spot, new), "{path} cannot be changed"),
        }
        Ok(())
    }
}

/// 250 and 250.0 are the same.
fn same(a: &Value, b: &Value) -> bool {
    a == b || a.is_number() && a.as_f64() == b.as_f64()
}

/// What `text`, the JSON of the file `d` edited, changes in it.
pub fn edits(d: &[u8], virt: usize, text: &str) -> Result<Vec<Edit>> {
    let new: Value = serde_json::from_str(text).context("it is not JSON")?;
    let none = |_: u32| None;
    let old = read(d, virt, &none)?.0;
    let mut r = R::new(d, virt, &none);
    r.spots = Some(RefCell::default());
    let spot = r.file()?;
    let mut w = Walk { d, spots: r.spots.map(RefCell::into_inner).unwrap_or_default(), copies: r.copies, out: Vec::new() };
    w.go("", Some(&old), &spot, &new)?;
    Ok(w.out)
}

/// The file `d` with `edits` in place, and all that is worked out from them.
pub fn apply(d: &[u8], virt: usize, edits: &[Edit]) -> Result<Vec<u8>> {
    let mut out = d.to_vec();
    if edits.is_empty() {
        return Ok(out);
    }
    let none = |_: u32| None;
    let mut r = R::new(d, virt, &none);
    r.file()?;
    let mut changed = BTreeSet::new();
    for e in edits {
        put(&mut out, e.at, &e.bytes)?;
        changed.insert(e.at);
    }
    let order = "two changes of one curve give a key an earlier time than the one before it";
    for &Keys { at, n } in &r.curves {
        for j in 1..n {
            let o = at + 0x20 * j;
            if changed.contains(&o) || changed.contains(&(o - 0x20)) {
                let since = f32::from_bits(u32_at(&out, o)?) - f32::from_bits(u32_at(&out, o - 0x20)?);
                ensure!(since >= 0.0, "{order}");
                let per = if since > 0.0 { 1.0 / since } else { 0.0 };
                ensure!(per.is_finite(), "two keys of one curve are {since:e} apart, which is too close: give them the same time or move one");
                put(&mut out, o + 4, &per.to_le_bytes())?;
            }
        }
    }
    for c in r.copies.iter().filter(|c| changed.iter().any(|&o| c.has(o))) {
        if let &Copied::Points { times, n, .. } = c {
            let times = (0..n).map(|i| u16_at(&out, times + 2 * i)).collect::<Result<Vec<_>>>()?;
            ensure!(times.is_sorted(), "{order}");
        }
        c.write(&mut out)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A virtual block that grows, and what goes into the physical one.
    #[derive(Default)]
    struct Made {
        v: Vec<u8>,
        p: Vec<u8>,
        pixels: Vec<(usize, usize)>,
    }

    impl Made {
        fn new(&mut self, len: usize) -> usize {
            let at = self.v.len();
            self.v.resize(at + len.next_multiple_of(16), 0);
            at
        }
        fn put(&mut self, at: usize, b: &[u8]) {
            self.v[at..at + b.len()].copy_from_slice(b);
        }
        fn u(&mut self, at: usize, v: u32) {
            self.put(at, &v.to_le_bytes());
        }
        fn f(&mut self, at: usize, v: &[f32]) {
            self.put(at, &v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>());
        }
        fn to(&mut self, at: usize, target: usize) {
            self.put(at, &(0x5000_0000 + target as u64).to_le_bytes());
        }
        fn text(&mut self, at: usize, t: &str) {
            let p = self.new(t.len() + 1);
            self.put(p, t.as_bytes());
            self.to(at, p);
        }
        fn array(&mut self, at: usize, size: usize, n: usize) -> usize {
            let p = self.new(size * n);
            self.to(at, p);
            self.put(at + 8, &[n as u16, n as u16].map(u16::to_le_bytes).concat());
            p
        }
        fn list(&mut self, at: usize, items: &[usize]) {
            let p = self.array(at, 8, items.len());
            for (i, &x) in items.iter().enumerate() {
                self.to(p + 8 * i, x);
            }
        }
        fn curve(&mut self, at: usize, id: u32, keys: &[[f32; 5]]) {
            self.u(at + 0x28, id);
            self.keys(at + 8, keys);
        }
        fn keys(&mut self, at: usize, keys: &[[f32; 5]]) {
            let p = self.array(at, 0x20, keys.len());
            for (i, k) in keys.iter().enumerate() {
                self.f(p + 0x20 * i, &k[..1]);
                self.f(p + 0x20 * i + 0x10, &k[1..]);
            }
        }
        fn map(&mut self, at: usize, hash: u32) {
            let (b, n) = (self.new(8), self.new(0x18));
            self.to(at, b);
            self.u(at + 8, 1);
            self.u(at + 16, 1);
            self.to(b, n);
            self.u(n, hash);
        }
        fn physical(&mut self, at: usize, len: usize) {
            self.pixels.push((at, self.p.len()));
            self.p.resize(self.p.len() + len, 0);
        }
        fn texture(&mut self, at: usize, rows: usize) {
            let (t, view, name) = (self.new(0x50), self.new(0x20), self.new(0x18));
            self.to(at, t);
            self.u(t + 8, 32 * rows as u32);
            self.physical(t + 0x18, 256 * rows);
            self.to(t + 0x28, view);
            self.to(t + 0x30, name);
            self.put(name + 8, b"baked");
        }
        fn evolutions(&mut self, at: usize) {
            let e = self.new(0x38);
            self.to(at, e);
            let n = self.array(e, 0x18, 1);
            self.text(n, "speed");
            self.u(n + 8, joaat("speed"));
            let p = self.array(e + 0x10, 0x18, 1);
            self.u(p + 0x10, 0x11);
            let c = self.array(p, 0x30, 1);
            self.keys(c, &[[0.0, 2.0, 2.0, 0.0, 0.0]]);
            self.map(e + 0x20, 0x11);
        }
        fn dictionary(&mut self, at: usize, name: &str, item: usize) {
            let d = self.new(0x40);
            self.to(at, d);
            let h = self.array(d + 0x20, 4, 1);
            self.u(h, joaat(name));
            self.list(d + 0x30, &[item]);
        }
        fn done(mut self) -> (Vec<u8>, usize) {
            let virt = self.v.len();
            for (at, p) in std::mem::take(&mut self.pixels) {
                self.put(at, &(0x6000_0000 + p as u64).to_le_bytes());
            }
            self.v.extend(self.p);
            (self.v, virt)
        }
    }

    /// One effect with one event, one emitter with a mesh to start from, one particle with three behaviours.
    fn made_up() -> (Vec<u8>, usize) {
        let mut m = Made::default();
        m.new(0x70);
        m.text(0x10, "made_up");
        let pages = m.new(0x20);
        m.to(8, pages);
        m.put(pages + 8, &[1, 1]);
        let table = m.new(0x20);
        m.to(0x20, table);
        m.array(table + 8, 0x10, 1);
        m.map(0x40, 0x1234_5678);

        let fx = m.new(0x240);
        m.text(fx + 0x20, "smoke");
        m.u(fx + 0x10, 1);
        m.f(fx + 0x18, &[4.2]);
        m.u(fx + 0x50, u32::MAX);
        m.f(fx + 0x78, &[1.5]);
        m.f(fx + 0x23C, &[100.0]);
        m.evolutions(fx + 0x48);
        m.curve(fx + 0xC0, 0x21, &[[0.0, 1.0, 0.5, 0.25, 0.0]]);
        m.list(fx + 0x200, &[fx + 0xC0]);
        let ev = m.new(0x88);
        m.list(fx + 0x38, &[ev]);
        m.f(ev + 0x10, &[0.25, 1.0]);
        m.text(ev + 0x40, "chimney");
        m.text(ev + 0x48, "puff");
        let data = m.new(0x90);
        m.to(ev + 0x60, data);
        m.texture(data + 0x80, 8);

        let em = m.new(0x300);
        m.text(em + 0x20, "chimney");
        m.u(em + 0x10, 1);
        m.f(em + 0x18, &[4.1]);
        m.curve(em + 0x48, 0x11, &[[0.0, 5.0, 8.0, 0.0, 0.0], [0.5, 10.0, 16.0, 0.0, 0.0]]);
        let domain = m.new(0x1C8);
        m.to(em + 0x30, domain);
        m.u(domain + 0x18C, 4);
        m.f(domain + 0x194, &[2.1]);
        m.text(domain + 0x1B0, "roof");
        m.u(domain + 0x1C0, joaat("roof"));

        let pt = m.new(0x430);
        m.text(pt + 0x178, "puff");
        m.u(pt + 0x10, 1);
        m.text(pt + 0x70, "smoke");
        m.u(pt + 0x180, 1 << 1 | 1 << 7 | 1 << 29);
        let (age, size, model) = (m.new(0x10), m.new(0x118), m.new(0x20));
        m.list(pt + 0x188, &[age, size, model]);
        m.put(age + 8, &[1]);
        m.curve(size + 0x48, 0x31, &[[0.0, 0.5, 0.5, 0.0, 0.0]]);
        m.curve(size + 0x88, 0x32, &[[0.0, 1.0, 0.0, 0.0, 0.0], [0.5, 3.0, 0.0, 0.0, 0.0], [1.0, 3.0, 0.0, 0.0, 0.0]]);
        m.f(size + 0x114, &[2.0]);
        m.texture(pt + 0x1B8, 3);
        m.u(pt + 0x3E0, 7);
        m.put(pt + 0x411, &[1]);
        let l = m.array(pt + 0x1C0, 0x58, 1);
        m.put(l, b"wind");
        let x = m.array(pt + 0x3B0, 0x20, 1);
        m.text(x, "vfx/leaf");
        m.array(pt + 0x3C0, 8, 1);
        let chances = m.new(4);
        m.to(pt + 0x3D0, chances);
        m.f(chances, &[0.75]);
        let sh = pt + 0x1E0;
        m.f(sh, &[1.0, 2.0]);
        let (times, one) = (m.new(0x20), m.new(4));
        m.to(sh + 0x68, times);
        m.to(sh + 0x70, one);
        m.u(sh + 0x78, 2);
        m.u(sh + 0x7C, 3);
        m.put(times, &[0u16, 65535].map(u16::to_le_bytes).concat());
        m.put(one, &[0x3C00u16, 0xC100].map(u16::to_le_bytes).concat());
        m.u(sh + 0x118, 0x89AB_CDEF);
        m.u(sh + 0x11C, 0x0123_4567);
        let o = m.array(sh + 0x190, 8, 1);
        m.u(o, 0xAAAA_AAAA);
        m.texture(sh + 0x1A8, 4);
        let buffer = m.new(0x40);
        m.to(sh + 0x1B0, buffer);
        m.physical(buffer + 0x18, 0x70);

        m.dictionary(0x28, "smoke", fx);
        m.dictionary(0x30, "chimney", em);
        m.dictionary(0x38, "puff", pt);
        m.done()
    }

    const NONE: &dyn Fn(u32) -> Option<String> = &|_| None;

    #[test]
    fn a_file_reads_to_its_last_byte() {
        let (d, virt) = made_up();
        let (v, left) = read(&d, virt, NONE).unwrap();
        assert_eq!((&v["name"], &v["+40"], left), (&json!("made_up"), &json!(["0x12345678"]), None));
        let e = &v["effects"][0];
        assert_eq!((&e["name"], &e["loops"], &e["+78"], e.get("+18")), (&json!("smoke"), &json!(-1), &json!(1.5), None));
        assert_eq!(e["curves"], json!([{ "id": "0x00000021", "keys": [[0.0, 1.0, 0.5, 0.25, 0.0]] }]));
        assert_eq!(e["evolutions"], json!({ "names": ["speed"], "curves": [{ "id": "0x00000011", "evolution": "speed", "keys": [[0.0, 2.0, 2.0, 0.0, 0.0]] }] }));
        assert_eq!(e["events"], json!([{ "emitter": "chimney", "particle": "puff", "start": 0.25, "end": 1.0 }]));
        let m = &v["emitters"][0];
        assert_eq!(m["domains"], json!([{ "slot": 0, "kind": 4, "mesh": "roof" }]));
        assert_eq!(m["curves"][0]["keys"][1], json!([0.5, 10.0, 16.0, 0.0, 0.0]));
        let p = &v["particles"][0];
        assert_eq!((&p["draws"], &p["spawns"]), (&json!("model"), &json!([{ "slot": 0, "effect": "smoke" }])));
        assert_eq!(p["behaviours"][0], json!({ "type": "ptxu_Age", "frameBased": 1 }));
        assert_eq!((&p["behaviours"][1]["0x201910D2"]["keys"], &p["behaviours"][1]["0xFF1B84BE"]), (&json!([[0.0, 0.5, 0.5, 0.0, 0.0]]), &json!(2.0)));
        assert_eq!(p["behaviours"][1]["type"], "ptxu_Size");
        assert_eq!((&p["models"], &p["links"][0]["name"]), (&json!([{ "model": "vfx/leaf", "chance": 0.75 }]), &json!("wind")));
        let s = &p["shader"];
        assert_eq!((&s["curve_68"], &s["constants"][1]), (&json!([[0.0, 1.0], [1.0, -2.5]]), &json!(2.0)));
        assert_eq!(s["textures"], json!([{ "slot": 1, "texture": "0x0123456789ABCDEF" }]));
        let text = to_json(&d, virt, &crate::psin::Dict(NONE)).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), v);
    }

    #[test]
    fn a_broken_file_is_an_error() {
        let (good, virt) = made_up();
        for n in (0..good.len()).step_by(16) {
            assert!(read(&good[..n], n.min(virt), NONE).is_err(), "cut at {n}");
        }
        // every pointer in turn leads nowhere, to the root, and to itself: an error or a value, never a crash or a loop
        let (mut wrong, mut all) = (0, 0);
        for at in (0..virt).step_by(8) {
            if good[at + 3] == 0x50 || good[at + 3] == 0x60 {
                for to in [0x5FFF_FFF0u64, 0x5000_0000, 0x5000_0000 + at as u64, 0x7000_0000] {
                    let mut d = good.clone();
                    d[at..at + 8].copy_from_slice(&to.to_le_bytes());
                    wrong += read(&d, virt, NONE).is_err() as usize;
                    all += 1;
                }
            }
        }
        assert!(all > 150 && wrong * 20 > all * 17, "{wrong} of {all}");
        for (at, b) in (0..virt).map(|at| (at, 0xFF)) {
            let mut d = good.clone();
            d[at] = b;
            let _ = read(&d, virt, NONE);
        }
    }

    /// The entry's own JSON with one value changed, and the edits of it.
    fn change(path: &str, to: Value) -> Result<Vec<u8>> {
        let (d, virt) = made_up();
        let mut v = read(&d, virt, NONE).unwrap().0;
        *v.pointer_mut(path).unwrap() = to;
        apply(&d, virt, &edits(&d, virt, &v.to_string())?)
    }

    /// Where `new` is not the made-up file.
    fn places(new: &[u8]) -> Vec<usize> {
        let old = made_up().0;
        assert_eq!(old.len(), new.len());
        (0..old.len()).filter(|&i| old[i] != new[i]).collect()
    }

    #[test]
    fn a_number_goes_back_into_its_place() {
        let (d, virt) = made_up();
        let v = read(&d, virt, NONE).unwrap().0;
        assert_eq!(edits(&d, virt, &v.to_string()).unwrap(), []);
        assert_eq!(apply(&d, virt, &[]).unwrap(), d);
        for (path, to) in [
            ("/effects/0/loops", json!(3)),
            ("/effects/0/+78", json!(-2.5)),
            ("/effects/0/events/0/start", json!(0.75)),
            ("/effects/0/curves/0/keys/0/2", json!(7.0)),
            ("/particles/0/behaviours/0/frameBased", json!(4)),
            ("/particles/0/models/0/chance", json!(0.5)),
            ("/particles/0/shader/textures/0/texture", json!("0x00000000000000AB")),
            ("/particles/0/shader/curve_68/1/1", json!(0.5)),
        ] {
            let new = change(path, to.clone()).unwrap();
            assert!(!places(&new).is_empty(), "{path}");
            assert_eq!(read(&new, virt, NONE).unwrap().0.pointer(path), Some(&to), "{path}");
        }
        // a name does for a hash
        let new = change("/particles/0/shader/textures/0/texture", json!("vfx_smoke")).unwrap();
        assert_eq!(read(&new, virt, NONE).unwrap().0["particles"][0]["shader"]["textures"][0]["texture"], format!("0x{:016X}", name64("vfx_smoke")));
        // a value that the JSON leaves out because it is 0
        let mut v = v;
        v["particles"][0]["behaviours"][1]["0x201910D2"]["keys"][0][3] = json!(1.25);
        v["emitters"][0]["curves"][0]["keys"][0][4] = json!(9);
        assert_eq!(edits(&d, virt, &v.to_string()).unwrap().len(), 2);
    }

    #[test]
    fn a_changed_curve_is_baked_again() {
        let (d, virt) = made_up();
        let halves = |new: &[u8], at: usize| (0..64).map(|i| half(u16_at(new, at + 2 * i).unwrap())).collect::<Vec<_>>();
        // the curve with one key is a pixel, the one with three has a row of its own
        let mut r = R::new(&d, virt, NONE);
        r.file().unwrap();
        let curves: Vec<_> = r.copies.iter().filter_map(|c| if let Copied::Curve { keys, to, samples } = c { Some((keys.n, *to, *samples)) } else { None }).collect();
        let [(1, pixel, 1), (3, row, 16)] = curves[..] else { panic!("{curves:?}") };
        let size = "/particles/0/behaviours/1/0x201910D2/keys/0/1";
        assert_eq!(halves(&change(size, json!(0.25)).unwrap(), pixel)[..4], [0.25, 0.5, 0.0, 0.0]);

        let label = read(&d, virt, NONE).unwrap().0["particles"][0]["behaviours"][1].as_object().unwrap().iter().find(|b| b.1["id"] == "0x00000032").unwrap().0.clone();
        let new = change(&format!("/particles/0/behaviours/1/{label}/keys/1/0"), json!(0.25)).unwrap();
        let got = halves(&new, row);
        assert_eq!((got[0], got[4 * 15], got[1]), (1.0, 3.0, 0.0));
        assert!((got[4] - (1.0 + 2.0 * 4.0 / 15.0)).abs() < 0.002, "{}", got[4]);
        // 1 / the time since the key before goes along, for the key and the one after it
        let keys = r.curves.iter().find(|k| k.n == 3).unwrap().at;
        let per = |j: usize| f32::from_bits(u32_at(&new, keys + 0x20 * j + 4).unwrap());
        assert_eq!((per(0), per(1), per(2)), (0.0, 4.0, 1.0 / 0.75));

        let to = r.copies.iter().find_map(|c| if let Copied::Points { to, .. } = c { Some(*to) } else { None }).unwrap();
        let got = halves(&change("/particles/0/shader/curve_68/1/1", json!(3)).unwrap(), to);
        assert_eq!((got[0], got[4 * 15], got[1]), (1.0, 3.0, 0.0));
        let to = r.copies.iter().find_map(|c| if let Copied::Constants { to, .. } = c { Some(*to) } else { None }).unwrap();
        let new = change("/particles/0/shader/constants/1", json!(6)).unwrap();
        assert_eq!(u32_at(&new, to + 4).unwrap(), 6f32.to_bits());
    }

    #[test]
    fn what_cannot_go_back_says_so() {
        for (path, to, says) in [
            ("/name", json!("other"), "/name cannot be changed"),
            ("/+40/0", json!("0x12345679"), "/+40/0 cannot be changed"),
            ("/effects/0/loops", json!(1.5), "1.5 is not a whole number"),
            ("/effects/0/+78", json!("much"), "\"much\" is not a number that fits"),
            ("/effects/0/+78", json!(1e300), "not a number"),
            ("/effects/0/curves", json!([]), "/effects/smoke/curves has 0 items and the entry's has 1: nothing can be added or taken out"),
            ("/effects/0", json!({ "name": "smoke" }), "is missing, and nothing can be taken out"),
            ("/effects/0/events/0", json!({ "emitter": "chimney", "particle": "puff", "start": 0.25, "end": 1.0, "more": 1 }), "/effects/smoke/events/0/more: the entry has no such value, and nothing can be added"),
            ("/emitters/0/curves/0/keys/1/0", json!(1.5), "the time 1.5 is not from 0 to 1"),
            ("/emitters/0/curves/0/keys/0/0", json!(0.75), "/emitters/chimney/curves/0/keys: a key has an earlier time than the one before it"),
            ("/particles/0/shader/curve_68/1/1", json!(70000), "70000 is not from -65504 to 65504"),
            ("/particles/0/shader/textures/0/texture", json!("0x00112233445566778"), "is not a number of 16 hex digits"),
            ("/particles/0/behaviours/0/frameBased", json!(300), "300 is not from 0 to 255"),
        ] {
            let e = format!("{:#}", change(path, to).unwrap_err());
            assert!(e.contains(says), "{path}: {e}");
        }
    }

    /// No number of a baked curve in the game's own files is bigger. Some particles have no baked texture, and 100000 in their keys.
    #[test]
    fn a_baked_curve_has_the_range_of_a_half() {
        let size = "/particles/0/behaviours/1/0x201910D2/keys/0/1";
        assert!(change(size, json!(65504)).is_ok() && change(size, json!(-65504)).is_ok());
        for x in [65505.0, -70000.0] {
            let e = format!("{:#}", change(size, json!(x)).unwrap_err());
            assert!(e.contains("is not from -65504 to 65504, which is all"), "{e}");
        }
        // a curve that is only there as keys takes any number
        assert!(change("/emitters/0/curves/0/keys/0/1", json!(70000)).is_ok());
    }

    #[test]
    fn two_keys_are_not_too_close() {
        let (d, virt) = made_up();
        let label = read(&d, virt, NONE).unwrap().0["particles"][0]["behaviours"][1].as_object().unwrap().iter().find(|b| b.1["id"] == "0x00000032").unwrap().0.clone();
        let time = format!("/particles/0/behaviours/1/{label}/keys/1/0");
        let e = format!("{:#}", change(&time, json!(1e-39)).unwrap_err());
        assert!(e.contains("which is too close"), "{e}");
        assert!(change(&time, json!(1e-30)).is_ok() && change(&time, json!(0)).is_ok());
    }

    /// A name next to a hash has that hash: the game hashes the names of its classes' fields as they are written, capitals and all.
    #[test]
    fn the_names_have_their_hashes() {
        let cased = |s: &str| {
            let h = s.bytes().fold(0u32, |h, b| {
                let h = h.wrapping_add(b as u32);
                let h = h.wrapping_add(h << 10);
                h ^ h >> 6
            });
            let h = h.wrapping_add(h << 3);
            let h = h ^ h >> 11;
            h.wrapping_add(h << 15)
        };
        let mut named = 0;
        for (behaviour, size, fields) in BEHAVIOURS {
            for &(o, hash, name, _) in fields {
                assert!(o < size, "{behaviour} +{o:X}");
                assert!(name.is_empty() || cased(name) == hash, "{behaviour}: {name}");
                named += !name.is_empty() as usize;
            }
        }
        assert!(named > 60, "{named}");
    }

    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_particle_file() {
        let n = std::sync::Mutex::new([0usize; 12]);
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        ctx.names = vicerpf_core::names::Names::load(vicerpf_core::names::Names::default_path()).unwrap();
        let list = crate::convert::dictionary(&ctx, &dir.join("game_scarlett_master.exe"));
        crate::tests::every(&["pt"], |_, d, virt| {
            let (v, left) = read(d, virt, NONE)?;
            ensure!(left.is_none(), "a byte at 0x{:X} belongs to nothing", left.unwrap_or(0));
            let text = to_json(d, virt, &crate::psin::Dict(NONE))?;
            ensure!(serde_json::from_str::<Value>(&text)? == v, "the text does not read back");
            let len = |v: &Value| v.as_array().map_or(0, Vec::len);
            let of = |k: &str, l: &str| v[k].as_array().map_or(0, |a| a.iter().map(|x| len(&x[l])).sum::<usize>());
            let add = [len(&v["effects"]), of("effects", "events"), len(&v["emitters"]), len(&v["particles"]), of("particles", "behaviours"), text.len()];

            // what is there twice is what `apply` makes of the first copy, but for the last bit of a few numbers
            let mut r = R::new(d, virt, NONE);
            r.file()?;
            let (mut copies, mut off, mut big, curves) = (0, 0, 0, r.curves.len());
            for c in &r.copies {
                let mut new = d.to_vec();
                c.write(&mut new)?;
                copies += 1;
                if let Copied::Curve { keys: Keys { at, n }, .. } = *c {
                    big += (0..4 * n).filter(|i| u32_at(d, at + 0x20 * (i / 4) + 0x10 + 4 * (i % 4)).is_ok_and(|x| f32::from_bits(x).abs() > 65504.0)).count();
                }
                if new != d {
                    let bits: Vec<_> = (0..d.len() / 2).map(|i| (u16_at(d, 2 * i).unwrap(), u16_at(&new, 2 * i).unwrap())).filter(|(a, b)| a != b).collect();
                    ensure!(matches!(c, Copied::Points { .. }) && bits.iter().all(|(a, b)| a.abs_diff(*b) == 1), "a copy is different: {bits:X?}");
                    off += 1;
                }
            }
            for k in &r.curves {
                let mut before = None;
                for j in 0..k.n {
                    let (t, per) = (f32::from_bits(u32_at(d, k.at + 0x20 * j)?), f32::from_bits(u32_at(d, k.at + 0x20 * j + 4)?));
                    let since = t - before.unwrap_or(t);
                    ensure!((0.0..=1.0).contains(&t) && since >= 0.0, "the time {t} of key {j}");
                    // worked out before the times were rounded to six places
                    let fits = if since > 0.0 { (1.0 / per as f64 - since as f64).abs() < 1.2e-6 } else { per == 0.0 };
                    ensure!(fits, "{per} at key {j}, {since} after the one before it");
                    before = Some(t);
                }
            }

            // nothing changed, with and without names
            ensure!(edits(d, virt, &text)?.is_empty(), "its own JSON changes it");
            let of_hash = |h: u32| list.get(&h).cloned();
            let named = to_json(d, virt, &crate::psin::Dict(&of_hash))?;
            ensure!(edits(d, virt, &named)?.is_empty(), "its own JSON with names changes it");

            // every number changed, but for the times of the keys
            r = R::new(d, virt, NONE);
            r.spots = Some(RefCell::default());
            let tree = r.file()?;
            let spots = r.spots.take().unwrap().into_inner();
            fn fill(v: &mut Value, each: &dyn Fn(usize) -> Value) {
                match v {
                    Value::String(s) => {
                        if let Some(i) = s.strip_prefix('\0') {
                            *v = each(i.parse().unwrap());
                        }
                    }
                    Value::Array(a) => a.iter_mut().for_each(|v| fill(v, each)),
                    Value::Object(o) => o.values_mut().for_each(|v| fill(v, each)),
                    _ => {}
                }
            }
            r = R::new(d, virt, NONE);
            let mut want = tree;
            fill(&mut want, &|i| {
                let (o, to) = spots[i];
                match to {
                    To::Float => {
                        let x = f32::from_bits(u32_at(d, o).unwrap()) + 1.0;
                        number(if x == 0.0 { 2.0 } else { x }.to_bits())
                    }
                    To::Int | To::Short | To::Byte => 7.into(),
                    To::Hash => "0x00000007".into(),
                    _ => r.value(o, to).unwrap(),
                }
            });
            let changes = edits(d, virt, &want.to_string())?;
            let new = apply(d, virt, &changes)?;
            ensure!(read(&new, virt, NONE)?.0 == want, "the changed file reads differently");
            let add = [&add[..], &[copies, off, big, curves, spots.len(), changes.len()]].concat();
            n.lock().unwrap().iter_mut().zip(add).for_each(|(a, b)| *a += b);
            Ok(())
        });
        let n = n.into_inner().unwrap();
        println!("PASS effects, events, emitters, particles, behaviours, bytes of JSON, second copies, those a bit off, numbers over 65504 in them, curves, places, changes: {n:?}");
        assert!(n[6] > 0 && n[7] * 100 < n[6] && n[8] == 0 && n[9..].iter().all(|&n| n > 0));
    }
}
