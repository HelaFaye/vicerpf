# RPF9 (GTA VI, Xbox Series 1.0.2.1)

Decoded from `game_scarlett_master.exe` (static analysis plus one run under VIctory that dumped the
TOC buffers the game parses; tool in `tools/rpfdump`). Addresses are virtual addresses at the image's
preferred base, `0x140000000`. No key material is stored here: `vicerpf` reads it from the user's
own executable.

## Header (0x40 bytes, plain)

| Offset | Type | Meaning |
|---|---|---|
| 0x00 | char[4] | `9FPR` |
| 0x04 | u32 | header + TOC + trailer size (what is read up front) |
| 0x08 | u32 | TOC end (start of the trailer) |
| 0x0C | u32 | length of the block after the last entry (below); the game does not read it. A multiple of 16, 0x30 to 0x1D2E0 over the 4,373 archives |
| 0x10 | u64 | archive id (compared by "9VFPR" link records) |
| 0x18 | u16, u16 | 0x7A00, section-A entry count (4 or 5) |
| 0x1C | u32 | section-B size (0x150 with chunks 1, 5, 6, 9) |
| 0x20 | u16 | column count |
| 0x22 | u16 | trailer column count (the last ones) |
| 0x24 | u32 | entry count |
| 0x28 | u32 | hash of the entry types the archive holds (below): when it is right, the game finds entries with a binary search |
| 0x2C | u8 | index width: 1, 2 or 4 bytes |
| 0x2D | u8 | bit 0: sections 16-aligned (always set) |
| 0x2E | u8 | TOC cipher: `>> 1` = descriptor (4: key 0x10000001, IV @0x1462FD470; 1: key 1, IV @0x1462FD460), bit 0 = A and B as one CBC stream |
| 0x30 | u32 | bytes of section B after the signature chunk (0x10 when only chunk 9 follows it): left out of the A+B stream, decrypted by the second one |

### Header +0x0C and +0x28

The game does not read +0x0C. It reads +0x28 when it opens an archive. Both are covered by the signature like
the rest of [0, 0x10) and [0x18, TOC end).

- +0x28 says that the table is sorted. On an archive's first open 0x1428CE230 calls 0x140C63230: it makes a bit
  mask with one bit per entry type in chunk 9, 1 when the game's table at 0x147A0B000 has another byte than 0xFF
  for the type, takes the CityHash32 of the mask and compares it with +0x28. When they are equal, entries are
  found with a binary search (Names and types); when not, the game walks the whole table, which is slower and
  finds the same entries, whatever their order. Worked out offline, the formula gives +0x28 on 12 of 12 archives.
  0x140C63230 makes the mask only when bit 3 of +0x2D is set. It is in the game's archives (0x0F), and vicerpf
  keeps +0x2D when it writes one.
- Nothing else reads the two fields in the archive code that was followed. Opening (0x141FB2600) reads the first 16 bytes and uses
  +0x04 or +0x08 (by mode: the whole TOC, or up to the trailer, the trailer then read into its own
  buffer); the layout (0x14087AF70 -> 0x14087AFF0) reads +0x1A, +0x1C, +0x20, +0x22, +0x24, +0x2C and
  +0x2D; decryption (0x140A34890) +0x1A, +0x1C, +0x2E and +0x30.
- vicerpf writes +0x0C as 0 and keeps +0x28 as it was (see Writing).

What they hold, from the 4,373 archives of 1.0.2.1:

- +0x28 is a function of the set of entry types (chunk 9): no type set has two values. One type: c0a92754
  for a type without a joaat (0, 2 to 6, 15 to 17, 73, 100, 108), da72573e for the others
  (11, 67, 70, 74, 87, 255, ...); two types: c0a92754,
  d98004d5 or 5a5b4c6f; three: abe9b070, 1c1945bb or d5c19f6b; four: 1481d21e or 333761b4; five:
  e7642d58. Several type sets have one value because the mask, not the list itself, is hashed.
- +0x0C is the length of the block after the last entry (next section): data.rpf 22,640 bytes for 699
  entries, appdata0.rpf 64 for 2, 0x1D2E0 for levels.rpf. It is not a function of the TOC (sizes, entry
  count, chunk or cipher counts: a linear fit over all archives misses by 10 KB at the median).

### Chunk 5 and the trailing block

Chunk 5 is `{ u32 key 0x10000003, u16 alg 0x10, iv[16] }`, the same in every archive. Every archive ends,
after its last entry, with a block of header +0x0C bytes. It is AES-CBC ciphertext: two archives with
two entries each share its first 16 bytes. Key 0x10000003 is not in the executable's key table
(present: 0x10000001, 2, 4, 0xE, 0x15 to 0x1A, 0x29 to 0x30), so the game cannot read the block and
neither can vicerpf. Rebuilt archives do not carry it, and their header +0x0C is 0.

## Sections (layout: 0x14087AFF0)

```
0x40          A  chunk directory: n x { u16 id, u16 0, u32 offset into B }, padded to 16
              B  chunk data, by id:
                 1  { u32 key, u16 alg, iv[16] }: key and IV of the rest of the TOC and the trailer
                 3  linked "\0\0\09VFPR" files { name[0x100], u64 id }
                 4  { u32 count, u32 index width, u64[count] } sorted texture hashes (1,398 archives; Writing)
                 5  { u32 key 0x10000003, u16 alg 0x10, iv[16] }, the same in every archive: the key of the trailing block (above)
                 6  signature (below)
                 7, 8, 11, 12  in some archives; not decoded
                 9  { u8 count, u8 types[count] }: the types of the archive's entries, sorted, 0xFF for
                    untyped (data.rpf: 03 00 0b 0e = rpf, zmt, zdatb); types 0x40 to 0x73 have a
                    second extension table (Entry types). 8 or 16 bytes.
align16       C  column descriptors: { u64 name hash, u32 distinct values, u32 data offset, u16 stride, u16, u32 }
align(width)  D  per entry, per main column: index of its value (all ones = none)
align8        E  column values (main columns)
TOC end       trailer: per entry, per trailer column: index; then align8: trailer column values
```

A value: `base + offset + stride * index` (0x1455B2600), base = E for the first
`columns - trailer columns` columns, the trailer data otherwise.

Checked against: the places of the sections, the layout function above; chunks 1, 5 and 6, the parts
below; chunk 4, its one reader (Writing). Chunk 3's records and chunk 9's types (and the link records
header +0x10 is compared with) are from the data, not checked against the executable.

## Encryption of the TOC (0x1408EC200 -> 0x140A34890, 0x1406BD040)

- `[0x40, A end + B size - header +0x30)` : AES-256-CBC, key 0x10000001, fixed IV.
- `[that, TOC end)` : AES-256-CBC with the key and IV of chunk 1 (per archive). No chunk 1: plain.
- `[TOC end, header +0x04)` (the trailer) : a second AES-256-CBC stream with chunk 1's key and IV,
  starting over from the IV (0x1408EC360).

## Signature (chunk 6; 0x1408EC210 -> 0x1428CE530 -> 0x140DAED40 -> 0x140DAED80)

Chunk 6 = { u8 scheme (1), u8 0, u16 key id (1), sig[0x100], 12 zero bytes }. The key is entry
`id << 32 | 5 << 24` of the key table: a 294-byte DER RSA-2048 public key (e = 65537) at 0x1466FD4B0.
The signature is RSA PKCS#1 v1.5 with SHA-256 over a 32-byte message that is itself a SHA-256:

    signature = RSA-sign( SHA-256( SHA-256( TOC[0, 0x10) || TOC[0x18, sig) || TOC[sig + 0x100, TOC end)
                                            || TOC[TOC end, header +0x04) ) ) )

- The regions are built by 0x141FB2380 (scheme 1's builder; vtable 0x1462FE760: build, size 0x20,
  fill 0x1428CE8A0 = SHA-256 of the regions). Header [0x10, 0x18) (the archive id) and the 256
  signature bytes are left out; the 12 zero bytes after the signature are in.
- The verifier (vtable 0x1462FE540, set up at 0x140DAEF80) is given that 32-byte digest as its message
  and hashes it again, hence the double SHA-256.
- The bytes are hashed as the game holds them at that point (0x1408EC210: 0x140A34890 decrypts, then
  0x1428CE530 checks, then 0x1406BD040 and 0x1408EC360 decrypt the rest): the first stream
  [0x40, A+B end) decrypted; chunk 1's stream [A+B end, TOC end) and the trailer still as on disk.

All 4,373 archives of 1.0.2.1 (nested ones included) verify this way, and `vicerpf verify` checks it. A
rebuilt archive cannot carry a valid signature without Rockstar's private key.
The check only runs when bit 0 of the mounting device's flags is clear (0x1408EC200: `mov al,[rdx+8];
test al,1; sete dl`), and a failed check fails the open; vicerpf's mod loader turns `sete dl` into
`xor dl,dl` in memory so rebuilt archives load.

forge9's issue #31 reports that a re-encrypted change to a top-level table stops the game on an `int3`
from "a consistency check, not the RSA signature", while changes to nested tables load. Our runs say the
`int3` is this check, reached another way. On 2026-12-01 a rebuilt `common.rpf` opened with the check
still on stopped the game in System Init on an `int3` at image+0x1CE6E13: the open failed and its caller
stopped. On 2026-12-17 a rebuilt top-level `data.rpf` (a table added to a nested archive) and `audio.rpf`
(a bank grown) loaded and were read with only the one instruction above changed, and no other check
stopped them. A change written in place leaves every table as it was, so it loads with the check on
(`vicerpf-signed.txt`). Nested tables are checked only when their device's bit 0 is clear; we have not
tested a rebuilt nested archive under an unchanged parent, so vicerpf asks for the switch whenever any
archive in the chain was rebuilt.

## Columns

| Hash | Stride | Meaning |
|---|---|---|
| 0x73BCB72DCE74F11F | 8 | name: low 64 bits of MurmurHash3 x64_128 (seed 0) of the lowercase name |
| 0xB7076B6245D35FB5 | 4 | joaat of the same name, on every entry looked up by it; 15 types have none (Names and types) |
| 0x33F70DFAF2C50989 | 24 | location: offset = (u64[0] & 2^40-1) << 4, stored = (u64[1] & 2^40-1) << 4, size = u64[2] & 2^44-1, type = byte +5, deflate flag = byte +6 (File data) |
| 0xBA180AFB232D1B4B | 20 | resource location: offset = u32[3] << 4, stored = u32[2] << 4, size = (u32[1] & ~0xF) + (u32[0] & 0x7FFFFFF0), type = byte +0x10, deflate flag = byte +0x11 (0 on every resource). u32[0] & 0x7FFFFFF0 is the virtual block's size and u32[1] & ~0xF the physical block's, exact (not page-rounded); the low bits are flags: u32[0] bit 31 and its low 4 bits, u32[1] low 4 bits. Each takes exactly one value per resource type (36 types, 1,153,560 resources); u32[1] & 0xF takes eight values over the types, not always 3 |
| 0x4EAA16DD829995BC | 16 | location: offset = u32[1] << 4, stored = u32[0] << 4, size = u64[1] & 2^48-1, type = byte +0xE, deflate flag = byte +0xF |
| 0x286030A358A789FB | 64 | file cipher, optional per entry (the reader asks has-column at 0x1428CD428): { u32 key, u16 alg 0x11, iv[16], u16, u64 head, u64 enc, u64 skip, u64 tail, u32 flags } |
| 0xE0C12D7A5D4884C5 | 8 | chunks: { u32 offset of the chunk table from this value, u16 count, u8 8 (in every 1.0.2.1 archive; new chunk values are written so), u8 format } |
| 0x97C27D974803FFEC, 0xD07A10F04686160D, 0x14DCDA113546FB3E, 0x14BB5EE5D9F29CA6, 0x24555172AC4A2929, 0xF87F70B45142A585 | 8 | arrays (below): { u32 offset of an array from this value, u32 count }. 0x97C27D's arrays are indices into chunk 4; 0xD07A10's are floats; 0x14BB5E's are 64-bit names, the collision of an interior (below); the other three are not decoded |
| 0xEA2E64902A50E4B8 | 12 | (trailer, 338 archives) { u32, u32 offset of an array from this value, u32 count }, the array of u32. On a `.zmap` they are the joaats of the names of the type files (`.ztyp`) the map uses, those of what is inside a placed interior too, and the first u32 is 1 when the map places one. The game keeps 31 at most. The game reads it at 0x1423D1975 (from 0x143E5BEE4) |
| 0x5A9C2ED48D5E0959 | 8 | (trailer, 316 archives) { u32 offset of an array from this value, u32 count }, the elements 12 bytes { u16 key, u16, u32 offset of a block from THIS VALUE (not from the element), u32 length }. 0x1428CFDB0 gets the value (0x145568B20, which jumps to the value lookup 0x140038300), finds the element of a key (0x1455B27C0: a binary search on the u16), and takes the block at value + [element + 4], [element + 8] bytes (0x1428CFE15 to 0x1428CFE2F); the key is the index of a 24-byte record found by a u64 in TOC chunk 11 (0x145568B10, 0x1428CFC50). Its callers are in 0x143E5BA20. Two kinds of block are read: the boxes of a map and a placed interior (Blocks of a map, below) |
| 0x2B551F38BCA38F34 | 8 | (trailer, 193 archives) { u32 offset of an array of u32 from this value, u32 count }. Its hash is nowhere in the executable, neither as 8 bytes nor as either half, so the game does not read it; in the archive looked at closer, its u32s equal the first u32 of rows of 0x658E1E |
| 0x354D34A2F99040D1 | 28 | (trailer, 970 archives) the box of a collision resource (type 6, `.zbn`): { f32 minimum xyz, f32 maximum xyz, u8 kind, 3 zero bytes } (read at 0x143E5CA90; Type 6 below) |
| 0xEACDFB5A68C99445 | 4 | (trailer, 315 archives) on a `.zmap`, the joaat of the map it belongs to (the file's field 0x6C0F9C8C) |
| 0x658E1EF6E7B629CA, 0x938FA71DA04CF30D | 80, 96 | (trailer, 316 and 59 archives) not decoded; neither hash is in the executable (as 8 bytes), so the game does not read them |
| 0x90456C0FBC4D5746 | 8 | inline u64 group tag: 3 distinct values over 1,258 entries of data.rpf (d44c036ddf80dd6d on 1,244). The game reads it at 0x141DEF294 and files (archive, entry) under the value in a table at 0x149E58218 (0x14155FFF0). On a `.ztyp` entry the tag `DLC_ITYP_REQUEST` (0x671EA456BA67AFB2) has the game load the file and keep it: added at 0x14274B660, taken out at 0x14274B730. The game doesn't load a map (`.zmap`) whose list of type files names one with this tag: the same map loaded once the tag was gone (seen in the game). None of the 3,678 type files the game's maps list has it |
| 0xB6F5BDB2C66DA2E9 | 8 | (trailer) the digest, on all 1,255,039 entries: the low 64 bits of MurmurHash3_x64_128, seed 0x7FFFFFFF, over the entry's stored bytes as they are in the archive (still encrypted and compressed, with the padding to 16 and any lead bytes), with one change: the finalization XORs in the length's low byte (`len & 0xFF`), not the whole length. The stored bytes `FORCE_EMPTY_RPF\0` (16 bytes) give 0xA0AE9368507B47E3. Checked on all 790,426 entries of the 2,550 archives vicerpf lists (top-level and nested, every storage form, 16 bytes to 14 GB); the entries of the other nested archives were not checked. The name plays no part (2,085 groups of entries with one digest have different names), and the same contents encrypted with another IV give another digest (the eight common.rpf entries that decode to the same 1398 bytes have eight values). The game never looks the column up (its hash is not in the executable, as 8 bytes or as either half); the signature covers it |

Location readers: 0x1400C6950 (offset), 0x141330AD0 (stored), 0x141331670 (size), 0x14056ED70 (type).

### Array columns

The six array columns hold `{ u32 offset of an array from the value's own address, u32 count }` (the
chunk column has the same shape). For 0x97C27D the game reads it in 0x1404657A0 (the column's hash is
loaded at 0x1404657B0): `value address + [value]`, `count = [value+4] & 0x1FFFFFFF`. It does not read
the top three bits of `[value+4]`: the object whose slot +0x3F8 gave the value (0x1404657BD) returns
for 4 from its slot +0x3E8 (0x1404657D9) something whose byte +4 is the element's width, and the
function reads elements of 1, 2 or 4 bytes with
0x1428D4B90, 0x1428D4BD0 or 0x1428D4C10. In the data `[value+4] >> 29` is 2 in 118,639 values and 1 in
16,285, and vicerpf takes it as the element's size in bytes (from the data, not from the executable).
The other five have 0 in those bits; their elements measure 8 bytes (0x14BB5E) or 4. The
columns are in 1,519 of the 4,373 archives (378,069 entries; all nested: levels.rpf 1,325, anim.rpf 81,
story000.rpf 63, packs.rpf 33, shared_minigame000.rpf 9, data.rpf 3, others 5). Four of the six are
trailer columns in 175 archives (0x14BB5E 91, 0x14DCDA 70, 0x24555172 13, 0xF87F70 1).

0x14BB5E is on 1,358 entries of levels.rpf, every one a `.zmt` with a `.zbn` of the same name beside it: the interiors.
Its u64s are the names of the `.zbn` files the interior's collision is in (read at 0x143E5C570). Each list has the
entry's own name, and 1,198 of them also `hi@` and that name (941 before it, 257 after it).

Where the arrays lie, in all 4,373 TOCs: the rows of a section (main, trailer) are followed by 0 or 8
zero bytes, then by one run per column that has out-of-line data, in column order; a run holds every
array of its column and ends where the next starts (the chunk tables are the chunk column's run). No
row has a count of 0 and no two rows share an array (363,676 rows). So a copy of an archive's arrays
can move each run as bytes, without knowing an element's size (Writing).

Three trailer columns point out of line the same way, into the area after the trailer rows, each with
one run of its own in that column order: 0xEA2E64902A50E4B8 (its offset at +4), 0x5A9C2ED48D5E0959 and
0x2B551F38BCA38F34 (at +0). 407 nested archives have them and none of the six: 316 with 0x5A9C2E
(levels.rpf 297, story000.rpf 10, shared_minigame000.rpf 9), the map metadata archives, and 91 of
levels.rpf with only 0xEA2E64, whose one array there is a zero u32. A 0x5A9C2E element's block lies
in the column's run, and no two of its values share an array, in every archive of the package. Its
blocks are found from the value's own address, so when a rebuild moves the value and the run apart,
every element's offset changes by what the value's own offset changes (Writing).

### Blocks of a map

TOC chunk 11 is `{ u32 kinds, u32 fields, u32 0 }`, then 24 bytes a kind `{ u64 hash, u16 size, u16 8, u16 its fields,
u16 0, u32 its first field, u32 0 }`, then 16 bytes a field. The place of a kind there is the key of its blocks in
0x5A9C2E, so look it up by its hash. The values below come from the `.zmap` itself. x, y and z are of
its boxes: `near` and `far` are its fields 0xDD22821F and 0xA22EA335 (where it streams in), `lo` and `hi` are 0x1C75BCF1
and 0x6D074437 (what is in it).

Both blocks are 0x68 bytes, and that is the length their element has. The list lies right after the block and is not in the
length: so in all 120,129 blocks of 1.0.2.1. Copy a block by its element alone and you lose its list.

0xF07B5F1820EA0B48, the map, 0x68 bytes and its list:

| Offset | Value |
|---|---|
| 0x00 | u8 bit 1 of `flags`, u8 1 when bit 0 of `flags` is off, u16 0 |
| 0x04 | f32 far y, lo x, lo z, near y, near z |
| 0x18 | u32 0x6A675035 |
| 0x1C | u32 offset of the list from the block, u32 count (both 0 for none): the 64-bit names of the maps in 0x75D16ADF |
| 0x24 | f32 far z, lo y, hi y, hi x, far x, hi z, near x |
| 0x40 | u64 0x9FA5986C, 0x2B52E465, 0x65876A4D, 0x2F42B680, 0xE5CDB664 |

0x44C9F77AD4685466, the interior the map places (an item of type 0x09CC28BE, one a map), 0x68 bytes and its list. Without it the game
gives the interior no collision:

| Offset | Value |
|---|---|
| 0x00 | u8 1 when 0xD89231BD is -1, 3 zero bytes |
| 0x04 | f32 lo x, hi y |
| 0x0C | u32 0x951BDD14, u32 0x8264E631 |
| 0x14 | f32 rotation x, hi z, hi x, lo z, position z |
| 0x28 | u32 joaat of the interior's name (0xA023A02C) |
| 0x2C | f32 position x, y |
| 0x34 | u32 0x1F837FB7 |
| 0x38 | f32 rotation z, w, lo y |
| 0x44 | u32 offset of the list from the block, u32 count (both 0 for none): the `ID` of every other thing of the map. Of the game's 2,590 interiors 2,441 have them in the file's order (372 of those have none) and 142 in another one. The other 7 are alone in their file and still have a list, one `ID` for each place in the interior's own 0x4578D050._0x91501139. For the 2 that were looked up, those are things of another map in the same archive, at those places |
| 0x4C | f32 rotation y |
| 0x50 | u64 the interior's name, u64 its `ID`, u64 its name again |

## Names and types

An entry is found by its type and either its 64-bit name hash or its joaat (0x14056F130, 0x14056EC70).

**The order of the table matters.** Entries are sorted by joaat (unsigned), and those without one come first,
sorted by their 64-bit name: so in all 4,373 archives of 1.0.2.1. With +0x28 right (Header) both lookups are binary
searches over the table as it lies. One entry in the wrong place isn't found, and it can hide others too: with a
new file put after the last entry of `common.rpf`, the same search misses that file and one of the game's own.
0x14056EC70 goes to the first entry of the joaat and walks on while the joaat is the same, so the order among
equal ones is free (518 pairs, each a `.zcg` and a `.zcgc` of one name).

An archive can lack the joaat column, when every type in it is found by the 64-bit name. A new file that the game looks up by
joaat is stored there without one, so 0x14056EC70 does not find it. vicerpf warns of that (`without_joaat` in core/src/write.rs).

Which entries have a joaat goes by type, with no exception in the 1,255,039 entries. None has one:
`rpf`, `zascd`, `zbdd`, `zbdr`, `zbft`, `zbn`, `zdd`, `zdr`, `zft`, `zmap`, `znv`, `zsm`, `zsp`, `ztd` and
`zvert`. Every other type has one, and so does every entry without a type. The lookup by 64-bit name (for types
whose byte in the table at 0x147A0B000 + 0x100 isn't 0xFF) wants an entry without one.

Names are paths relative to the archive's mount point (`data/ui/loose/map/data/gps`), or bare names in
most nested archives (`picador`), lowercase. A typed entry's name has no extension: the type supplies it
from the table of `char*` at 0x1462FCD30 (row 0, Xbox Series: `rpf zmf zdr zft zdd ztd zbn zbd zpd zbs
zsd zmt zsc zcs zdatb zbdr zbdd zbft zvert` for types 0 to 0x12; 0x144EBBC60). Types 0x40 to 0x73 take
theirs from a second table (0x14618D9E0, 0x144EBBCF0), which vicerpf reads too (Entry types). Type 0xFF
= none: the name keeps its own extension (`setup2.xml`). Nested archives are type 0. What the game does
with each type is in Entry types. The archives hold no names; the game keeps hash -> string tables only
at run time (0x14553D070, 0x144DA8040).

## File data (0x1428CD3B0, 0x1413307E0)

1. Read `stored` bytes at `offset` (relative to the archive's start; nested archives are entries
   stored raw, opened in place).
2. Lead bytes. A resource has 16 zero bytes ahead of its chunks: 1,153,560 of 1,153,560 resources. The
   game adds 16 to a resource's position (`mov edi,0x10` at 0x1425934B8, in the loader 0x142593450), so
   a resource stored without them is read 16 bytes late. None of the 24,492 files with a chunk table has
   any. The 16 are exact. The stored bytes are the lead, then the chunks, each padded to 16.
3. File cipher (alg 0x11): AES-256-CTR, 128-bit big-endian counter from the IV, over the chunk data
   (length L): the first `head` bytes, then `enc` of every `enc + skip` up to `max(L - tail, head)`,
   then all of the last `tail` bytes (0x1428CEBC0, 0x141616150); the counter follows the byte position.
   Descriptor: head, enc, skip, tail = u64s at +0x18, +0x20, +0x28, +0x30.
4. Chunks (0x14550DB40), per format:
   - 2: pad = (d >> 58) & 0xF, total = (d >> 28) & 0xFFFFFF0, size = (d & 0xFFFFFF) << 4, codec = d >> 62
   - 3: stored = 0x10000 - (d >> 16 & 0xFFFF), pad = d >> 16 & 0xF, size = 0x10000 - (d & 0xFFFF), codec = d >> 60 & 3,
     offset = (d >> 32 & 0xFFFFFFF) << 4
   - 4: pad = (d >> 52) & 0xF, total = (d >> 24) & 0xFFFFFF0, size = d & 0xFFFFFFF, codec = d >> 56 & 3

   A chunk's position is the sum of stored + pad of the chunks before it, from the end of the lead bytes,
   for formats 2, 3 and 4. The game does not read the format-3 offset field; it holds the same sum in
   units of 16 (the game's files have it, and the writer writes it). Written back, the words are
   `codec<<62 | pad<<58 | (stored+pad)/16<<32 | size/16` (2), `codec<<60 | offset/16<<32 |
   ((0x10000-stored)&0xFFFF)<<16 | ((0x10000-size)&0xFFFF)` (3) and `codec<<56 | pad<<52 |
   (stored+pad)/16<<28 | size` (4). All three re-encode every chunk of the 22 archives exactly.

   Codec 3 = zlib (streams start `78 DA`), 0 = stored. Only codec 3 is inflated; any other codec
   is a DirectStorage request without decompression whose destination size is the stored size. In the game's files codec
   3 holds exactly when stored < size and codec 0 when stored = size. Stored chunks are not rare:
   22,081 resources have one (levels.rpf 20,433, packs.rpf 1,157, story000.rpf 376,
   shared_minigame000.rpf 93, story000_script.rpf 11, anim.rpf 7, 4 in other archives; by type zbn 1,668, zmt 172, zdr 33,
   zdd 2, untyped 20,206). In 20 zdr and zdd it is in the physical block. No .ztd has one.
5. An entry without a chunk table is one raw deflate stream when the byte after the type byte of its
   location is 1: byte +6 of the 24-byte location, +0x11 of the resource location, +0xF of the 16-byte
   location (0x1400F62E0, vtable slot 0x2F8). It is 1 on exactly the 161 deflate entries (156 .zmt in
   data.rpf's credits archive, 4 in story000.rpf, 1 in levels.rpf) and 0 on every other entry. The test
   "size > stored" gives the same answer on all 1,255,039 entries.

### Storage forms

Every one of the 1,255,039 entries (22 archives, 4,373 with the nested ones) has one of these:

| Form | Entries | Format | Stored bytes |
|---|---|---|---|
| resource | 1,153,560 | 2: 1,139,128; 4: 14,432 | 16 lead bytes, chunks |
| file with a chunk table | 24,492 | 3: 24,436; 4: 56 | chunks of 64 KiB (the last smaller), no lead |
| file without a table | 76,826 | none | the bytes as they are (sounds `.awc`: 71,676 without a cipher begin with `ADAT`, nested archives 4,351, movies `.bk2` 797, others) |
| raw deflate | 161 | none | one deflate stream, flag byte 1 |

The 14,432 format-4 resources and the 56 format-4 files are in eight levels.rpf archives
(downtown_south, `ds_*`), where every table is format 4. The 56 files are one chunk each, at most 20,984
bytes. A table's cap on a piece is 32 MiB under format 2 and 8 MiB under format 4.

### Memory map of a resource

Loader 0x142593450 -> 0x1402B7EC0 -> 0x142A8C560 -> 0x1428C97C0 -> 0x1428C9960; map builder 0x144EFC910
and 0x144EFCAA0. The game builds the map from the two size words of the location alone: at most four
map blocks, of `virtual & 0x7FFF0000`, `virtual & 0xFFF0`, `physical & 0xFFFF0000` and `physical & 0xFFF0`
bytes (zero ones left out), with source bases 0x50000000 and 0x60000000 running on. It takes the chunk
table as it is and pours the chunks into those map blocks in table order; the next map block starts when the
cursor reaches the map block's size. So the chunk sizes must fill each map block exactly, and no chunk may
straddle the end of the 64 KiB-multiple part. A chunk does not get memory of its own: pieces of 32 MiB
(8 MiB under format 4) share one map block.

The game's own tables do this: each block is cut into pieces of the cap, then the whole 64 KiB part of
what is left, then the remainder (for example 262,144 + 4,096). The virtual block comes first, then the
physical. In all 1,153,560 resources nothing lies across two blocks, and a texture's pixels start exactly
at a chunk boundary.

The map blocks are not one after the other in memory: a virtual block of 0xF0A20 bytes was given 0xF0000 at
0x301DD00000 and 0xA20 at 0x301C39F000. So a structure, or an array of them, that lies across the end of the
whole 64 KiB part is broken. vicerpf up to 0.9.9 could write one when it added items to a PSO resource: the
archetypes of such a `.ztyp` lay across 0xF0000, and the game, which constructs them one after the other
(0x144E95360), stopped at a write past the first block's end (0x144E95778, from its crash dump, 2026-12-21).
Now the block is padded to a whole 64 KiB then, and `verify --deep`, `mod check` and `mod pack` name a region
that lies across two blocks (src/pso/resource.rs `cut_region`).

The two crashes of 2026-12-02 were in the texture dictionary's place function 0x1423C5540 (handler
vtable 0x1461CF7C0, object vtable 0x146623780; root: +0x08 page map, +0x20 hash array, +0x30 pointer
array, count u16 +0x38). The value 1 that the pointer fix-up 0x144DA62D0 stopped on is the dictionary's
own +0x18 field, read 16 bytes too far in: the lead bytes were missing.

### Loose resources

A resource can also be read from a loose file (the mod loader's `stream` folder). The game's raw streamer
(vtable 0x1431CDD0; it adds a file at 0x1413DEF20) asks the file's device for resource info (vtable +0x1A8).
The local device's (0x1428C6A60) reads the file's first 16 bytes; it is a resource when they start with
`RSC8` and byte +4 is not 0:

| Offset | Size | Value |
|---|---|---|
| 0x00 | 4 | `RSC8` |
| 0x04 | 1 | version: (u32[0] & 0xF) << 4 \| (u32[1] & 0xF) of the resource location |
| 0x05 | 1 | 0x1F |
| 0x06 | 2 | 0 |
| 0x08 | 4 | u32[0] of the resource location (virtual block size and flags) |
| 0x0C | 4 | u32[1] of the resource location (physical block size and flags) |

The decoded entry follows, virtual block first: no chunk table and no compression. The size is
`(u32@+8 & 0x7FFFFFF0) + (u32@+0xC & 0xFFFFFFF0)` (0x142A899F0), as for the resource location. The
archive device's resource info (0x1428CED60) builds the same 16 bytes from the location's first two
words, in the place of the 16 zero lead bytes an archive keeps. For example mint_sign_biohazard_01a.zdr
(u32[0] 0x000013AB, u32[1] 0x00000B01) gets `52 53 43 38 B1 1F 00 00 AB 13 00 00 01 0B 00 00`.
`vicerpf cat --loose` and `mod pack --loose` write this form (`write::loose_resource`).

### Placement of entries

In all 1,255,039 entries an entry is 4 KiB aligned or lies wholly inside one 4 KiB page, and every entry
with stored > 4096 is 4 KiB aligned.

## The cipher

AES-256 (14 rounds) in table form: `0x145642C50` decrypts, `0x1456437C0` encrypts. Static input-byte
tables (16 x 256) and T-tables (16 x 1 KB) are at 0x146036F30 / 0x146037F30 (decrypt) and
0x146040F30 / 0x146041F30 (encrypt). Each key is a 4340-byte blob: u32 magic (0x4E3B9B8E decrypt,
0x2718CE5D encrypt), 60 round-key words, 16 x 256 last-round output tables. Key table: 24 entries
of { u64 id << 32 | flags << 24, u64 blob, u64 length } at 0x1466E5900 (filled by 0x1456C9600).

## Platforms

Two builds have been seen: Xbox Series 1.0.2.1 and PS5 01.002.001 (2026-12-18, from the owner's dump). No PC
file was on hand. vicerpf keeps what may differ in one value per platform (`vicerpf_core::platform`); Xbox
Series and PS5 are filled in, and an executable or an archive of another platform is refused with what was
found.

PS5, as found in its files:

- The executable is `eboot.bin`. In the dump it is a signed one (SELF, magic 0x5414F5EE; the PS4's is
  0x4F153D1D) whose segments are stored as they are: none of its 12 has flag 0x2 (encrypted) or 0x8 (deflated).
  The SELF holds its segment table (0x20 bytes a segment from +0x20, the count at +0x18), then the ELF's header
  and program headers (at 0x1A0 here), and each program header's bytes in the segment whose flags name it (bits
  20 and up, with 0x800 set). vicerpf reads the ELF that way (core/src/exe.rs `ps5_image`), and a decrypted
  ELF as it is; it does not decrypt one.
- The keys are the Xbox build's kind: key records `{ id << 32 | 0x02000000, blob, 0x10F4 }` (21 of them: 0x1,
  0x3, 0x10000005, 0x10000006, 0x10000008, 0x1000000E to 0x10000014, 0x10000021 to 0x10000028, 0xC3), the
  blobs' pointers filled by R_X86_64_RELATIVE relocations (the dynamic segment's DT_RELA and DT_RELASZ), and the
  white-box input tables and T-tables as in `.rdata` on Xbox. ViceViewerVI's notes (MIT) say the same.
- An archive's header byte +0x19 is `p` (all 40 archives), and its TOC cipher type (+0x2E >> 1) is 3, whose
  key is 0x10000005; the Xbox build's is 4 with 0x10000001. The Xbox executable has no key 0x10000005.
- Big archives are split: `x.rpf` and `x_concat.rpf` (and `audio_concat.rpf`, `script_concat.rpf` with no `x.rpf`
  beside them), each an archive of its own.
- An entry stored as one deflate stream (no chunk table, its size more than its stored bytes) starts with 16 zero
  bytes on PS5 (598,184 of them, nearly all in the `_bvh4` and `_bvh8` packs), and the stream and the cipher's
  counter start after them, as they do after the zeros ahead of a chunked entry. The Xbox build's 161 have none.
- common.rpf has the same 418 entries as the Xbox build's, every one the same bytes.
- An entry stored as it is (no chunk table, not deflated) leads with the same 16 zero bytes: its stored bytes
  pass its size by 16 or more, where padding to 16 leaves less. None of the Xbox build's 1,255,039 entries do.
  Skipping them, a texture dictionary reads as the Xbox build's do.
- Texture dictionaries (`.ptd`) are the Xbox layout: the same header, format codes (DXGI) and levels. Tile mode
  5 (header +0x40) is the Xbox build's 4 KiB tiling bit for bit; mode 9 is 64 KiB tiles, the 4 KiB pattern then
  address bits 12 to 15 from y, x, y and x (KytyPS5's tile.cpp, MIT). The 1,236 textures of global_defaults,
  weathermaps and ui_hud decode to the same pixels as the Xbox build's; all are mode 5, so mode 9 is untried.
- A texture store (`.ttpf`) starts with its index, the one an Xbox store holds inside it (`ETPF`, then `p` where
  the Xbox's has `z`): the same descriptors and hashes, the same tile modes. Each texture lies at the 4 KiB page
  its descriptor names, laid out as in the Xbox store's virtual space, with nothing compressed and zeros up to
  the next texture. So the file is the store's virtual space, and up to 6.9 GB. Tile mode 0 is the PS5's 64 KiB
  tiling (as for dictionaries' mode 9), 1 to 3 the 4 KiB one. ttdb_ui (43 textures, modes 0 and 1) and ttdb_vfx
  (17) of core_restofworld decode to the same pixels as the Xbox build's. `data/ttdb/ui/platform.ttpf` holds each
  console's own controller pictures, so its textures differ.
- With no chunks, a PS5 store's cube maps (tile modes 9 to 12) don't name the chunk their faces start in. The bytes
  are the Xbox build's, so the faces start after the snapshots streamed first: the whole cube from level n down to
  level 1 (n the tile mode less 9), each with 2 more 4 KiB pages a face from 128 px up (as ViceViewerVI's notes
  say). All 375 cube maps of lighting.ttpf read the same as the Xbox build's this way, and the arrays of
  ttdb_graphics too. The R16 array that fills twice the room its tiles give is refused on both builds. Two 32 px
  cube maps of lighting.ttpf (11e785aa936fb140, 7dc01c4ec84af00c) come out of bcpack-rs as zeros on Xbox; vicerpf's
  own reader gets their pixels on both builds.

What the value holds, and where the Xbox Series facts come from:

- The executable's name: `game_scarlett_master.exe`, the file of this build.
- How the keys and cipher tables are found: by their shapes in `.rdata` (The cipher). The extension
  table is found first; the first letter of its type 1 names the platform.
- The first letter of the resource extensions: `z`, row 0 of both extension tables (below). Header +0x18
  is 0x7A00 in all 4,373 archives, so byte +0x19 is `z`; vicerpf reads that byte as the archive's
  platform and refuses an archive whose byte +0x18 is not 0. That is vicerpf's reading, not a check the
  game was seen to make: a search of `.text` for a compare of a byte at +0x19 with 0x7A, or of a u16 at
  +0x18 with 0x7A00, written as one instruction found none; a byte loaded first and compared later
  would not be found by it.
- The texture tile layout: tile mode 5 (Texture dictionaries), with its tile patterns and mip chain. All
  6,738 dictionary textures have mode 5. A texture of another mode is refused.
- The texture format codes: the byte at +0x3F of a texture header is a DXGI number, which gives the size
  of an element and whether it is a 4x4 block (Texture dictionaries).

What the executable shows of other platforms:

- Both extension tables have three rows: 0x1462FCD30 has 3 rows of 19 `char*` (0x98 bytes a row),
  0x14618D9E0 3 rows of 52 (0x1A0 bytes a row); the next `char*` after each is not an extension. Row 1 is
  row 0 with `i` in place of every leading `z` (`rpf imf idr ift idd itd ibn ibd ipd ibs isd imt isc ics
  idatb ibdr ibdd ibft ivert`), row 2 with `#` (`rpf #mf #dr #ft #dd #td ...`). The extensions without
  a `z` are the same in every row (`rpf`; `mrf cut gfx iasf rdb`). The executable names no platform
  beside the rows, so which platforms `i` and `#` stand for is not known. Neither is PS5: its letter is `p`.
- How the row is chosen: the readers take it as an argument and multiply it by the row size (0x144EBBC60:
  `row * 0x98`; 0x144EBBCF0: `row * 0x1A0`), both reached through 0x144EBBC30, which returns nothing
  for type 0xFF or row 0xFFFF (0x144EBBC36 to 0x144EBBC44) and passes the row unchanged to the handler
  of the higher types (list 0x1478F68C8, 0x144EBBCF0 registered by 0x145813FA0). 37 of the 38 calls of
  0x144EBBC30 set the row to 0 just before the call. The 38th (0x1409ED5BE in 0x1409ED530) passes
  0x1409ED530's fifth argument, which is a flag and the row in one: with 0 the entry's stored name is
  returned as it is (0x1409ED577), else the extension after the `.` is read back to a type (0x14056EE50)
  and replaced by that row's (0x1409ED5BA to 0x1409ED5F1). So this path never asks for row 0. 0x1409ED530
  and 0x1409ED4D0, which passes its fifth argument on, are slots +0x2D0 and +0x2C8 of the vtable
  0x14631CDD0 (the slots 0x14631D080 to 0x14631D0A0; its only code reference is the constructor
  0x141DD1AE7 in 0x141DD1AD0), whose object is a 0x27C0-byte singleton kept at 0x147BC7FC0
  (0x145BD6A30 to 0x145BD6A62); the build has no RTTI, so no class name. Of the calls through +0x2C8
  (105) and +0x2D0 (31) in `.text` (`call [reg + disp32]`, `mov reg, [reg + disp32]` then `call reg` or
  `jmp reg`, `jmp [reg + disp32]`), two have this method's arguments (a 0x100-byte stack buffer):
  0x1402B8158 and 0x14544345E, and both pass 0. The others pass pointers or other sizes, so they call
  other classes' methods at those offsets. Not searched: calls through the second vtable 0x14631D1E0
  (written at +8 by the constructor) or with an adjusted `this`, SIB forms, and a fifth argument set more
  than 45 instructions before the call.
- The tables are read by four functions only (each RIP-relative reference decoded): the two readers
  above, and 0x14056EE50 (0x1462FCD30) and 0x1455AA770 (0x14618D9E0), which turn an extension back into
  a type by trying rows 0, 1 and 2 in turn (0x14056EFF4 to 0x14056F00F; 0x1455AA783, 0x1455AA7A8,
  0x1455AA7C7) and return the type, not the row. So a name with an `i` or `#` extension parses to the
  same type as its `z` one. No row 1 or row 2 string is referenced from code, and nothing outside the
  tables points at one. Nothing was found that picks a row at run time.
- The executable names no other platform: `.rdata` has no `prospero`, `orbis`, `durango`, `win64` or
  `ps5` string. Its platform strings are Xbox ones (`:xbsx` 0x146778A40, `:scarlett` 0x146779B78,
  `:xbox` 0x146778A51), tried in turn when a name is looked up (0x141A42F00, 0x14580F960), away from the
  extension code. Which platforms `i` and `#` stand for is still not known; a PC executable would show
  its own row 0.
- The tile mode: the game accepts any value at +0x40 of a texture header and checks none. The 14 bytes
  from +0x38 are a block (its fields named by 0x14501F4A0, which builds one: width +0, height +2, depth
  +4, kind +6, format +7, tile mode +8, sample count +9, levels +0xA) that two builders of a D3D12
  resource description read, 0x144ECC940 (also through 0x144ECC7F0) and 0x140C4B030 (also through
  0x140C4B010). They write the description's layout (+0x2C) as `0x100 | mode` (0x144ECCB32 to
  0x144ECCB3C); only 0 (0x100) and 0xFF have code of their own. 0xFF calls 0x145F3FF50, the import
  thunk of `xg_xs.dll!XGSuggestSwizzleMode` (slot 0x146793F68), to choose a mode; a set bit 4 of +0x44
  forces 0x10A. There is no table and no range check, and 0x144E9B660, which looks at the result, only
  acts on device errors. A dictionary texture takes this path: the constructor 0x140325090 calls
  0x14193DE10, which with the values every file has (+0x0E = 8, +0x10 & 0x18 = 0) only keeps the pixel
  pointer and returns (0x14193E01A), so the copy at 0x14193E33F is a buffer path the dictionaries never
  take; then 0x14501F530 (called at 0x1403251DA) builds the view with 0x144ECC940 (apply 1, the flags from
  +0x0E; 0x14501F6E8) and 0x144ECC800 hands it to method 0x230 of the device at 0x148759D00. So the 5 of
  every dictionary texture becomes layout 0x105. Stores feed the same field (5 or 9, 0x1451FB879). That
  the numbers are Gfx10 swizzle modes (5 = 4 KiB S, 9 = 64 KiB S, as AMD's AddrLib numbers them) is
  that library's numbering, agreeing with the tiling in the data; the executable does not name them.
  What the driver does with a mode it cannot use is in the system's D3D12, not in this executable. Byte
  +0x41 is a sample count: the builders look `byte - 1` up in the table at 0x1461EDB14 (0x144ECC961). All
  6,738 dictionary textures have +0x0E = 8, +0x12 = 0, +0x40 = 5, +0x41 = 0 and +0x44 = 0.
- Texture stores (`.ttpf`) carry their own tile mode (Texture stores): the game gives mode 0 Gfx10's
  64 KiB S swizzle and the others the 4 KiB one of the dictionaries (0x1451FB801 to 0x1451FB879);
  vicerpf reads them with `GFX10_64K` and the dictionaries' 4 KiB tiling (src/ttpf.rs).
- The PS5 build's textures: tile modes 5 and 9 in dictionaries, 0 to 3 in stores (above, PS5).
  vicerpf reads them with `PS5_64K` and the 4 KiB tiling (core/src/platform.rs).

## Which archives the game mounts

The archives at the package's top (common.rpf, data.rpf, packs.rpf and the rest) share one root, which the data
files call `$(target)`: `$(target)/models/weapons.rpf` is `data.rpf/models/weapons.rpf`, and
`$(target)/packs/base/data/weapons/weapon_metadata.rpf` is in packs.rpf. Nested archives are mounted because a
change set names them:

- `common.rpf/content.xml` (`CDataFileMgr__ContentDef`) lists the change sets to load, each as
  `<loadPath>$(root)/changesets/ccs_core_weapon.meta</loadPath>` with `<changesetIncludeFlags>kDefault</...>`.
  `$(root)` is common.rpf's own root.
- A change set (`CDataFileMgr__ContentChangeSetDef`, `common.rpf/changesets/ccs_*.meta`, XML text) has an `id`
  and a `fileList` of `<Item><filename>$(target)/...rpf</filename><flags>Persistent</flags></Item>`. There are
  29 of them in common.rpf, and 117 change set files in the whole package.
- The folders under `pack\` (core_restofworld, story000, story000_restofworld, shared_minigame000 and the rest)
  each hold `<name>.rpf` and sometimes a `data\` folder of texture stores. A pack's archive has a `setup2.xml`
  (`SSetupData`: `deviceName`, `datFile` content.xml, `contentChangeSetGroups` by group such as GROUP_DEFAULT
  and GROUP_AUDIO, `type` EXTRACONTENT_LEVEL_PACK, `order`) and change sets of its own. The mount table names the
  packs (below). The executable builds archive names at run time
  (`%s.rpf`, and `%s%s/config/chunklist.txt`); its other strings are stored encoded and decoded where used.
- Not every nested archive is in a change set: `textures.rpf/textures/ui/ui_pausemenu.rpf` is in none of them.

The mount table is `appdata0.rpf/install.dat`, PSO data. A pack has three pairs in its map, each under a key of its own.
The texts are 16 bytes: the text, zeros, and 0x80 plus the length in the last byte. In the game's file that holds up to 14
characters. A longer text is in a block of characters, and the 16 bytes point to it.

- Type `_0x6D94E06E`, the folder: `_0xDC79CE51` is the device (`v_GC:/`), `_0x5B183DDC` the path (`%ROOT%/pack/v/`).
- Type `_0x80AA47E6`, the archive: device `v:/`, path `v_GC:/v.rpf`.
- Type `_0x82E51B81`, the pack: `_0xC3A2F469` is the joaat of its name, `_0xDDE5F5FB` its device, `_0x2E556633` the joaat
  of the change set group to run, or 0.

The pairs have more fields, and some of them aren't 0. For a new pack copy the three pairs of a stock one and change
these.

An install set (type `_0x720F3999`) lists such keys in `_0xB0A4DA95`, and the game mounts a set at a time: 0xC1FA30C2 when it
starts (0x141DAC680), 0xAEE74B7D when a session starts (0x1421B7716). A failed mount in the first one stops the game
(`int3` at 0x141DAC734). After one in the second the game takes the whole set back, its own packs too, and that can stop
it as well. In the second set the group is 0, as in `core_restofworld`, and
the GROUP_DEFAULT change set runs all the same. Seen in the game: a pack of our own in each of the two sets, each with an
archive of its own named in its change set, and a prop from it. Adding an archive inside one of the game's top archives and
naming it in a change set there (a `.patch.json` that adds an `<Item>`) has not been seen to draw.

**Careful with a pack of your own in the second set:** one person's game stopped when the session started, on VODKA 0.9.2
on Linux with vicerpf 0.16.0. We don't know the cause yet ([#19](https://github.com/0x000NULL/vicerpf/issues/19)). To undo
it, take your `appdata0.rpf/install.dat` change out of the mods folder.

## Weapons (found in the game's files)

packs.rpf's `packs/base/data/weapons/weapon_metadata.rpf` holds a folder for each of 112 weapons (and `_common`),
each with one `weaponinfo.zmt`: PSIN data whose field names are not known. Three were found from the data:

- `0xACEC22BE`: an item's id; the weapon's own item has the joaat of the folder's name (weapon_pistol_service:
  0x62FDA717).
- `0xBA466B50`: the display label, a key of the text table `idb_weapon` (data.rpf's
  `data/lang/american_final.rpf/idb_weapon.zldbmt`, 362 labels): 0x63701876 is "Duke 1922". Attachments' labels are
  in `idb_weapon_mod` (field `0x285CCECA`), ammunition's in `idb_ammo` (field `0x4E0CA903`).
- `0x873EF899`: the joaat of a model's name: the weapon's base model (w_pi_duke_01) and its parts (grips, barrels,
  magazines: w_pi_duke_01_mag_01). They are `.zdr` and `.zft` entries of data.rpf's `models/weapons.rpf`, named
  with `_hi` or `_mid` after the name the metadata gives.

73 of the 112 have a label (`vicerpf catalog weapons`), 64 of those a base model; melee weapons and tools name
none in that field. The 39 without a label are vehicle weapons, animals and kinds of damage (weapon_drowning).

## Writing (vicerpf's choices, not the game's format)

- The TOC is written in the clear: header +0x2E = 0, and chunk 1 dropped, since the game decrypts the
  rest of a TOC whenever chunk 1 is there (0x1408EC210 -> 0x1406BD050). Chunk 9 is rewritten to list the types of
  the entries written. Each chunk is padded to 8 and the section B to 16. Header +0x30 is kept as it was
  even when it no longer matches; only decryption (0x140A34890) reads it, and a clear TOC is not
  decrypted. Chunk 4 is copied as it is unless a model's texture list is written (below). An added
  entry's name is not put in it, which is what the game needs: chunk 4 holds no entry names. Its hashes are the archive's texture hashes, the 64-bit keys of
  the textures its models' shaders name (of 294,990 distinct ones, 288,408 are keys of the 57 `.ttpf`
  stores and 6,545 more of the `globalduplicates.ztdup` tables; in 156 models sampled, all 8,239 their
  indices give are in the model's bytes, 8,233 as a shader texture parameter). It is in exactly the
  1,398 archives with column 0x97C27D, sorted, every hash used. Its u32 at +4 is the width of an index
  (1 in 647 archives, 2 in 751), as `[value+4] >> 29` of the column. The game never
  keeps or searches it: chunks are found by id when needed (0x144E6F740, a linear search of A, through
  the archive's slot +0x3E8 = 0x145568B00 of vtable 0x1462FD480), and of the 44 calls through that slot
  only 0x1404657D9 asks for 4 (none of the 21 through has-chunk, +0x3E0). 0x1404657A0 copies
  `chunk4[index]` for each index of the entry's 0x97C27D array (no bounds check; a width other than 1, 2
  or 4 stops on `int3` at 0x1404658A7), for its one caller 0x14528F2E0, which passes the list (sorted,
  duplicates dropped, 0x143E429C0) to 0x14528F760; what that does was not followed. An entry with
  no 0x97C27D value has no list: the count is 0 (0x14518C4C0) and the list is skipped (0x14528F378); that is what an
  added entry gets when no list is written for it.
- A model's texture list (0x97C27D974803FFEC) is the 64-bit hashes of textures, as rising indices into chunk 4, which
  is sorted: one byte each when chunk 4 has 256 hashes or fewer, else two (all 241,209 lists of 1.0.2.1). A seventh of
  the package's models was checked. In those the list is every texture the model's shaders name, less the one under parameter 0x2C8D7182 (the
  model's own, in no store), sometimes with a few more that are nowhere in the model's file. A new hash moves the places
  of those after it, so vicerpf then writes chunk 4 and every list of the archive anew.
- Header +0x0C is written as 0: the block it sizes is not written (Chunk 5 and the trailing block).
  +0x28 is kept as it was. It stays right while the archive holds the same types. With a new type it may not match,
  and the game then walks the table, which finds every entry.
- Entries are written in the order the game searches: by joaat, those without one first and by their 64-bit name
  (Names and types). The types without a joaat get none. Up to 0.9.9, vicerpf put a new entry after the last one, left
  a renamed one in its old place and gave a new nested archive a joaat. Writing such an archive again with a
  later version puts it in order. The name of an entry added by its hash alone isn't known. `repack` takes the joaat
  of another entry with the same hash, when there is one. `mod pack` gives it none.
  An archive without the joaat column (audio.rpf, script.rpf, story000_script.rpf and many nested ones) doesn't get
  one, so the game can't find a new file there whose type it looks up by joaat. vicerpf doesn't warn about it yet.
- Columns keep the archive's own set and order (sorted by hash, trailer columns last, flagged 1 in the
  descriptor's u16). A replaced entry keeps every column it had except three: the cipher (the new
  contents are not encrypted), the chunk table (rebuilt) and the digest (a hash of the stored bytes,
  Columns; the game never reads it). Column 0x90456C0FBC4D5746 is kept.
- Values are dictionaries: equal values share a row, except locations and chunk values (each points at
  its own chunk table, written after the main column values). Index width: the smallest of 1, 2 or 4
  bytes whose all-ones value is above the number of rows.
- The six array columns are carried: each column's run (Array columns) is copied as it is to its new
  place, at an address with the same alignment modulo 16, and one delta per column is added to every
  row's offset. No element size is needed. A value is held as the place of its array, so equal values
  still share a row. An ignored test does this to every TOC of the package (next item).
- The three columns of the map metadata archives (0xEA2E64902A50E4B8, 0x5A9C2ED48D5E0959 and
  0x2B551F38BCA38F34, Array columns) are carried the same way, and each 0x5A9C2E element's block
  offset gets the delta of its value's offset, since the game adds it to the value's address. When an
  entry is taken out, the 0x5A9C2E arrays and blocks of the others are written anew instead, each block with its list, and a
  block of a kind other than the two in Blocks of a map is refused. The
  columns 0x658E1E and 0x938FA7, which the game does not read, are copied as they are. With these
  the ignored test (`the_games_arrays_come_out_as_they_went_in`) takes every TOC of the package (none
  refused): the 867,929 arrays and blocks of the 1,926 archives with such columns come out the same,
  found as the game finds them, with no change and with one entry replaced by its own contents. One map metadata
  archive (6 entries, a map file and a type file of one name among them) was rebuilt with an integer
  of a map file edited from XML: `verify --data` finds no problem, the edited entry differs in that
  byte alone, the other five are their own bytes, and every 0x5A9C2E block, 0x2B551F and 0xEA2E64
  array reads as before. A map metadata archive rebuilt with an added entity loaded in the sixth
  launch (below).
- An archive is refused when it has a column outside the known ones (the first eight of the table, the
  six array columns, the three above, 0x90456C0FBC4D5746, 0x354D34A2F99040D1, 0xEACDFB5A68C99445,
  0x658E1EF6E7B629CA and 0x938FA71DA04CF30D), since what such a column points at cannot be moved, or
  when it holds table data after its rows that no known column points at. No archive of 1.0.2.1 is;
  the message says which column.
- A change replaces the entry of its name and type. Two entries of an archive may share a name hash:
  6,705 entries in 310 archives share one with an earlier entry, none also its type (a `.ztd` and an
  untyped file of one name, for example). A change without a type (a name without one of the
  extensions vicerpf reads from the executable's two tables; Entry types) also replaces the entry of
  that name whose type has no extension there, which keeps its type; when two such entries share the
  name, the change is refused, since which one is meant is not known.
- New contents take the form of the entry they replace (Storage forms):
  - resource: 16 zero bytes, then the chunks of the virtual block and of the physical block, each cut
    as in Memory map of a resource, in the entry's own format; each chunk is zlib when that is smaller,
    else stored. The new virtual size goes into the location's u32[0]; its flag bits are kept (a
    replacement keeps the type). A resource with a physical block must keep its length: the file does
    not say where the virtual block ends, so another length cannot be split, and the change is
    refused, unless the change itself gives the new virtual size and the physical block keeps its
    length (a converted form: items added to a PSO resource grow its virtual block only). The new
    virtual block must be a nonzero multiple of 16 bytes (the low 4 bits of the size field are flags);
    other lengths are refused. Texture edits keep a resource's length; PSIN, PSO and text edits keep
    or only grow the virtual block. So nothing vicerpf produces itself is refused.
  - file with a chunk table: chunks of 64 KiB, the format-3 offset field set. Under format 4 only one
    chunk of at most 64 KiB is written; a larger file is refused.
  - file without a table: the bytes as they are.
  - raw deflate: one deflate stream, flag byte 1 kept, which must come out smaller than the contents.
- An added entry never takes the deflate form: it gets the archive's chunk form. A type whose entries
  are files and resources takes the first file form; the add is refused only when every entry of that
  type in the archive is a resource, and the message names the archive and why. An added nested archive
  (type 0), or an added file in an archive without a chunk column, is stored as it is.
- A resource in an archive without a chunk column, as the PS5's `.pkit` entries are, is 16 zero bytes and
  then its contents, virtual block first: added and replaced ones are written so. A file stored without a
  chunk table (as it is, or as a deflate stream) gets the zeros the entry it replaces starts with, and an
  added one those of the entry it is like, or of the archive's first such entry of its type. A write in
  place keeps the zeros an entry starts with. Nobody has tried any of this on a PS5.
- Layout: each entry keeps its own old alignment (up to 64 KiB); a new one is aligned to 4 KiB. After
  that, an entry that does not fit in what is left of its 4 KiB page is aligned to 4096 (Placement of
  entries).
- `write::check` runs everything `rebuild` does up to writing data (forms, new entries, layout, TOC),
  so the refusals show without copying the archive. An error from a change names the entry's name hash
  and the archive.

In the game so far: on 2026-12-01 a rebuilt archive with one changed ordinary file (data\version.txt)
loaded. On 2026-12-02 two launches crashed on resources written by the old writer (Memory map of a
resource); a later launch that day ran for about 13 minutes on a rebuilt data.rpf,
audio.rpf (28.5 GB) and textures.rpf, made by two installed mods and one `mod live` pack, with ViceHook
loaded as well, and was closed normally. VIctory's request log (`--set VICTORY_DSTORAGE_LOG=<file>`)
shows 813,549 DirectStorage requests, none failed. The archives were written by the writer as it is now
but for one thing: a label that two mods changed still had the losing text in the table, with nothing
pointing at it (a later edit of a label now replaces an earlier one). What that run showed, and what it
did not:

- Text table (JSON): the game read the rebuilt `global` of american_final.rpf (one zlib chunk, 1,435,717
  stored bytes for 3,932,160), and a scan of the emulator process's memory found the mods' edited texts
  in the decompressed string page. No edited label was seen on screen.
- PSIN (XML): the game read the rebuilt `main_colortable.zmt` whole, and the scan found its edited
  bytes in memory.
- Textures (PNG): the game read three rebuilt texture dictionaries stored in uncompressed chunks by
  `mod live`, their pixels unchanged until the live edit.
- Live edit: the PNGs of two pause menu dictionaries were painted while the game ran, and `mod live`
  wrote both into the open archive. When the menu was opened again the game read pausemenu_textures.ztd
  again (its three chunk requests, 74 seconds after the first read and 27 seconds after the edit) and
  drew the painted icons of the menu's first page, without a restart. The other one,
  pausemenu_map.ztd, was read once, after the edit, and the map screen still showed its filter icons
  unpainted: the game draws those icons from a texture store, `data\ttdb\ui\ttdb_ui.ttpf` (Texture
  stores), not from that dictionary.
- Two mods: both were installed together, the install named the text table both change and said that
  the later mod wins where they change the same label, and the scan found the texts of both. Which text
  the shared label has in the game was not read back there (the rebuilt table decodes to the later
  mod's). After `mod uninstall` of both, and with the `mod live` pack's archive and the loader taken out
  by hand, the mods folder listed as before (names and sizes).
- Not shown: the replaced sound and the replaced loading spinner texture, which the game did not ask
  for in that session (its requests fell in 383 other sound packs of the rebuilt audio.rpf, 324 of them
  read whole, none failed); and a texture
  stored in zlib chunks by `mod pack`, since the textures drawn were `mod live`'s.

A fourth launch that day (16:52 to 17:05) ran on a data.rpf, audio.rpf and textures.rpf rebuilt by
`mod install` of two mods (labels of the text table, one of them changed by both; the colour table; two
pause menu dictionaries, 110 textures stored in zlib chunks; one sound). The screen was locked, so no key
reached the game and it stayed on its start screen until it was closed: 9,767 DirectStorage requests,
none failed. On that screen the game had read the rebuilt `global` (one zlib chunk, 1,435,708 stored
bytes for 3,932,160) and the rebuilt colour table whole. A scan of the process found the label texts of
both mods in the string page, with the later mod's text for the label both change and not the earlier
mod's, and the edited colours inside the game's own colour table, between its other groups and not behind
the file's header: the PSIN file was parsed, not only read. The textures and the sound were not asked for
on that screen, and no edited label was on screen. `mod uninstall` of both mods then removed everything
vicerpf had put into the mods folder: its listing (names, sizes, times) was the one taken before.

A fifth launch (2026-12-02 23:01 to 23:12) ran on a data.rpf, audio.rpf and textures.rpf rebuilt by
`mod install` of two mods: 132,873 DirectStorage requests, none failed. On screen, in the pause menu: two
edited labels of the text table (JSON), the one both mods change with the later mod's text, and every
icon carrying the square painted into its PNG, from the pack `mod install` made (zlib chunks). The
rebuilt colour table (XML to PSIN) was read whole and its four edited values were found in the process's
memory. The map's filter icons stayed unpainted (the store, above). Uninstalling both mods left the mods
folder as it was. Not shown in the game: a replaced sound (the one chosen is in a pack the game did not
read), a texture made from a DDS, an edit of a texture store, an edit of an RBF0 layout, a mod made in the
desktop window.

A sixth launch (2026-12-11 08:32 to 08:45, VIctory in a home of its own, the loader of the v0.3.0 release)
ran on five files rebuilt by `mod install` of six mods: 443,973 DirectStorage requests, none failed. On
screen: an added map entity (a copy of a portable cabin 25 m above the original, on the metro track; the
map file was read from the rebuilt map metadata archive, one request of its 11,820 stored bytes; the copy
of a building whose entity has a low-detail parent was not seen, the camera could not be turned to it),
the map screen's filter icons from a rebuilt texture store, a DDS icon, an icon from a mod made through
the desktop window's server, and edited labels. The replaced music stream was read (33 requests, 16.8 MB)
with no decoder error, but not heard: VIctory's sound recorder is only in its diagnostics build.
Uninstalling all six left the mods folder as it was. Not shown: an edit of an RBF0 layout.

## Looking at a TOC

`vicerpf toc archive.rpf > toc.bin` writes the header, TOC and trailer decrypted; `docs/rpf9.hexpat`
is an ImHex pattern for such a dump (header, chunk directory, the known chunks, column descriptors,
indices, and the name, joaat, location, chunk and cipher values). Checked with ImHex 1.38.1's
pattern-language runner on common.rpf's dump (`imhex --pl format -i toc.bin -p docs/rpf9.hexpat -o
out.json -I <ImHex>/includes`): its 418 names and joaats are the ones `vicerpf ls` reads, and its
first location is `data/glass/0x0_crack_0.txt` (offset 0x81430, stored 48, size 92). Chunks an archive
lacks (chunk 1 in a rebuilt one) come out as empty arrays.

## Entry types

The type byte of an entry's location (Columns) names the handler the game gives the entry to. A
handler is called a store here. Each has a name string in the executable; this document gives the
stores by their addresses, not by those names.

- A store object: +0x00 vtable (the base class's is 0x14658FE50), +0x08 the number of its first slot,
  +0x0C its place in the store array, +0x10 how many slots it has, +0x18 its name, +0x2C a second number
  (3 for the store of type 5, 0xB1 for those of types 2 and 4; not decoded), +0x30 its type. The base
  constructor 0x1419CA0B0 writes +0x10, the name, +0x2C and +0x30 from its arguments; other
  constructors have the same writes inlined.
- Registration (0x1419C2430) appends the store to the array at `[0x14ABCD210]` (its count is the u16 at
  0x14ABCD218) and files it under its type in a table of 256 pointers at 0x14764AA10, unless the type is
  0xFF. 0x1455AEC90 returns the store of a type from that table; 0x1455AECB0 returns the store of a
  request from the array (bits 5 to 10 of the request word).
- 0x142593560 takes the request's store (0x1455AECB0, called at 0x142593584). When the chunks are in
  memory it calls the store's vtable slot +0x18, the place function (at 0x142593E8E), and then slot
  +0x20, the used size (at 0x142593EA7; Text tables and other PSO resources). The base class's slot
  +0x20 is 0x14503F490, which returns 0: nothing is trimmed. Of the stores below only the PSO ones
  replace it. This is not the loader 0x142593450 of File data and Memory map, which is the function
  before it (it ends with the `ret` at 0x14259355A): that one takes the request's store too, at
  0x1425934C4, and calls neither slot.
- A place function gets a pointer to the memory map as its third argument; the root object, the start
  of the virtual block, is `[[argument] + 8]`. The ones read here call 0x1450F7620, then the root
  object's constructor, then 0x1450F75C0 and 0x1450F7570. A root's constructor starts with the base
  constructor 0x144DA6330 (it fills the page map the root's +0x08 points at), writes the object's vtable
  to +0x00 (0 in the file) and passes the address of each pointer field to a fix-up (0x144DA62A0,
  0x140038160; 0x144DA62D0 gives the distance a pointer moves). So a root constructor lists the root's
  pointer fields.

The 19 types of the first extension table (0x1462FCD30; Names and types), with the entries of
1.0.2.1 (1,255,039 in all, counted from the tables of contents). The store column gives the store's
constructor and its handler vtable; the function named in brackets calls the constructor (which writes
the base vtable 0x14658FE50, itself or through 0x1419CA0B0) and then writes the handler vtable over it:

| Type | Extension | Holds | Entries, stored as | Store: constructor, handler vtable | Place function (slot +0x18) | vicerpf |
|---|---|---|---|---|---|---|
| 0 | rpf | a nested archive (RPF9, this document) | 4,351 files, no chunk table | 0x145B55850, 0x1461CF360, written by the constructor (0x145B55890) | 0x1423D8E70 | opens it in place; writes it |
| 1 | zmf | not known: no entry has the type | none | none: only the table 0x1462FCD30 refers to the extension | | lists |
| 2 | zdr | a drawable: four lists of models (Models) | 167,897 resources | 0x141DC40C0, 0x1461CE820 (0x145BBD880) | 0x14054BB90, through the pointer at 0x147528AF8 to 0x14054BCA0; root constructor 0x1452FC3F0 | converts to glTF |
| 3 | zft | a fragment: it holds drawables, which vicerpf finds by their shape (Models), and the pieces the object is made of (Type 3 below) | 55,488 resources | 0x141DC87D0, 0x1461CEB40 (0x145BC52E0) | 0x1407945C0, through 0x147528B18 to 0x140794690; root constructor 0x1407946F0 | converts to glTF, the pieces to JSON, and back from either (src/fragment.rs) |
| 4 | zdd | a dictionary of drawables | 48,584 resources | 0x141DC41A0, 0x1461CE930 (0x145BBD8B0) | 0x1423CC5C0, through 0x147528B08 to 0x1450EA770 | converts to glTF |
| 5 | ztd | a dictionary of textures | 2,612 resources | 0x141DC8660, 0x1461CF7C0 (0x145BC3FC0) | 0x1423C5540 | converts to PNG or DDS, and back from either |
| 6 | zbn | a tree of shapes: a root that holds child shapes, each a mesh of polygons (below) | 92,199 resources | 0x141E0D790, 0x1461CF5A0 (0x145C1CFE0) | 0x1423C6A90; root placed by 0x145034C90, which jumps to 0x14017DF60 | converts the triangles to glTF |
| 7, 8, 9, 10 | zbd, zpd, zbs, zsd | not known: no entry has the types | none | none: only the table 0x1462FCD30 refers to the extensions | | lists |
| 11 | zmt | data described by a schema: a PSO resource, or a PSIN or RBF0 file | 28,328 resources, 20,284 files (156 of them raw deflate, in data.rpf's credits archive) | constructed by the call at 0x145C0B5BA (0x141CA01B0, 0x142221C50), 0x1461CF6B0, written by 0x141CA01B0 (0x141CA01C1) | 0x142221460: a resource is placed by 0x140465A70; a file goes to 0x1409DF920, which reads it as PSIN when it starts with `PSIN` | PSIN and RBF0 files and the resources to XML and back |
| 12, 13 | zsc, zcs | not known: no entry has the types | none | none: only the table 0x1462FCD30 refers to the extensions | | lists |
| 14 | zdatb | a file the store keeps as it is: nothing is placed (below) | 2 files | 0x145C7C920, 0x146554B30 (0x145C7C8C0, the second of its two writes, at 0x145C7C907) | 0x143E3F880 | to JSON and back (src/tables.rs) |
| 15 | zbdr | the ray tracing trees of a drawable, one for each model, named like it (below) | 250,434 resources | 0x145BA61F0, 0x1461CF8D0 (0x145BA61C0) | 0x1404B2140, through 0x147528D30 to 0x1404B2160; root constructor 0x1404B21C0 | to JSON (src/raytrace.rs) |
| 16 | zbdd | a dictionary with the hashes of a drawable dictionary, whose elements name type-15 entries (below) | 22,382 resources | 0x145B92BD0, 0x1461CF9F0 (0x145B92BB0) | 0x140935880, through 0x147528D40 to 0x1409358A0 | to JSON (src/raytrace.rs) |
| 17 | zbft | the same as type 15 for a fragment (below) | 22,440 resources | 0x145BA62D0, 0x1461CFB10 (0x145BA62A0) | 0x141F6DC90, through 0x147528D50 to 0x1404B2160, the function of type 15 | to JSON (src/raytrace.rs) |
| 18 | zvert | a dictionary of vertex buffers | 611 resources | 0x145978780, 0x1461CFC30 (0x141C88F90) | 0x1423C5010; root constructor 0x1443C70F0 | converts to glTF points |

- The six pointers 0x147528AF8 to 0x147528D50 are set together by 0x141D65F10.
- Types 1, 7, 8, 9, 10, 12 and 13 have an extension and nothing else: no entry of the package has one of
  them, no store constructor sets one of them as its type (a store constructor writes the base vtable
  0x14658FE50; the 48 stores found that way have the types 0, 2 to 6, 11, 14 to 18, 0xFF and 33 of the
  types 64 to 115), and their extension strings are referenced by the table alone.
- What the types vicerpf does not convert hold is in Inside the other types below.

Types 64 to 115 have a second extension table: 52 `char*` a platform at 0x14618D9E0, read by
0x144EBBCF0, which 0x145813FA0 puts in the list of lookups (0x1478F68C8, count at 0x1478F68C4) that
0x144EBBC60 tries for a type past 0x12. vicerpf reads it as well, found by its shape (core/src/exe.rs):
three rows of 52 pointers to strings start with `mrf` (0x14618D9E0, 0x14618DB80, 0x14618DD20), and it
takes the one whose type-73 extension starts with the letter of type 1's (`z`: row 0). So these
entries have their extension (`<name>.zmap`), and two of one name and different types are two names:
in 1.0.2.1, 1,742 names are each held by a type-73 and a type-74 entry (levels.rpf 1,676, the archives
under `pack` 66) and 518 by a type-95 and a type-114 entry, which earlier builds showed, extracted and
converted under one name. Row 0 (Xbox Series), with the entries of 1.0.2.1 (462,585
resources and 3,774 files, counted from the tables of contents). The store column gives the store's
constructor and its handler vtable; the caller named in brackets is the function that calls the
constructor and then writes that vtable over the one the constructor wrote. The place function is the
vtable's slot +0x18. What the entries hold is from N entries read with `vicerpf cat`, N spread evenly
over all entries of the type (20, or all of a type with fewer), and from the place function and the root
constructor, which Inside the other types below gives for each type. `cat <archive>/<hash>` reads the
first entry of that hash, and some entries share their name hash with an entry of another type in the
same archive: 75 of the 87 of type 66 (with a texture dictionary), 1,647 of the 6,762 of type 103 (with a
drawable dictionary), every entry of types 95 and 114 (with one of the other type), and 3,068 of type 73
and 1,742 of type 74. For types 66, 95, 103 and 114 the entries read are ones that come first among those
of their hash, each checked by its length against the table of contents, and 8 more of type 66 were
taken by name with `extract`. No entry read of types 64, 66, 69, 70, 72, 77, 78, 86, 89, 95, 96, 99 to
105, 109, 110 and 114 has `0DRP` at +0x10: they are not PSO resources, the PSO reader (Text tables and
other PSO resources) does not apply to them, and vicerpf lists them:

| Type | Extension | Holds | Entries | Store: constructor, handler vtable | Place function (slot +0x18) | vicerpf |
|---|---|---|---|---|---|---|
| 64 | mrf | files: `MoVE`, version 19 and a header of eight u32; the store reads them from memory (Types 64, 104 and 105, and Animation network, below) | 443 files | 0x145BBBC60, 0x1461CF240 (0x145BBBC00) | 0x1423C74A0 | JSON, both ways (src/movenet.rs) |
| 65 | cut | no entry | none | none | | |
| 66 | gfx | files: menus, Flash movies with another first word (Type 66 and Menus below) | 87 files | 0x145C6C4C0, 0x1465689A0 (0x145C6C480) | 0x144033BD0 | SWF, both ways (src/menu.rs) |
| 67 | zcd | a resource (Type 67 and Clips below) | 62,384 resources | 0x145BADF30, 0x1461CE500 (0x145BADE10) | 0x14023C3F0 | JSON (src/animdict.rs); takes an edited glTF back |
| 68 | zld | no entry | none | none | | |
| 69 | zpmd | a resource: a named dictionary of nodes, as type 78 (Types 78, 69, 109, 67, 70 and 102, and Motion matchers and pose sets, below) | 1 resource | 0x145B92B00, 0x1461CF460 (0x145B92AE0) | 0x145AEB550 | to JSON (src/matcher.rs) |
| 70 | zpm | a resource: a named dictionary of the shape of type 67 (Types 78, 69, 109, 67, 70 and 102, and Motions, below) | 8,443 resources | 0x145B54EA0, 0x1461D1130 (0x145B54D80) | 0x14088ABA0 | JSON (src/motion.rs) |
| 71 | zed | no entry | none | none | | |
| 72 | zpt | a resource: four objects and two tables of chains (Type 72, and Particle effects, below) | 226 resources, 223 with a physical block | 0x145C37770, 0x146306520 (0x145C37660) | 0x1429816E0 | to JSON, and an edited one back (src/particles.rs) |
| 73 | zmap | a PSO resource (Type 73 below) | 166,072 resources, 138,827 with a physical block | 0x145BECA30, 0x1461CED80 (0x145BEC8B0) | 0x1404659B0 | to XML and back |
| 74 | ztyp | a PSO resource: `0DRP` at +0x10 in 20 of 20, root structure ids from 1 to 32; the place function places the root with 0x140465A70, as type 73's does | 6,308 resources | 0x145BB1EE0, 0x1461CEEA0 (0x145BB1EA0) | 0x144E8B270 | to XML and back |
| 75, 76 | zch, zldb | no entry | none | none | | |
| 77 | zjd | a resource: a dictionary of hashes and elements (Types 77 and 86 below) | 3 resources | 0x145CA7860, 0x1461D05C0 (0x1423C2D20, at 0x1423C3863) | 0x145966D60 | to JSON (src/jointlimit.rs) |
| 78 | zad | a resource: a named dictionary of nodes, each node an animation as a clip has it (Types 78, 69, 109, 67, 70 and 102, and Clips, below) | 25,608 resources | 0x145BAE100, 0x1461CE610 (0x145BADFE0) | 0x1423CD670 | JSON (src/animdict.rs); takes an edited glTF back |
| 79 | znv | a resource (Type 79 below) | 27,644 resources | 0x142575FD0, called at 0x143A8DE01; 0x1461FD2B0, written by the constructor | 0x14157C800 | to JSON and glTF, and the JSON back (src/navmesh.rs) |
| 80 to 85 | znvs, zpl, znd, zvr, zwr, znh | no entry | none | none | | |
| 86 | zfd | a resource: a dictionary of hashes and elements (Types 77 and 86 below) | 11 resources | 0x145CA77B0, 0x1461D0160 (0x1423C2D20, at 0x1423C372E) | 0x14583ECE0 | to JSON and back (src/framefilter.rs) |
| 87 | zas | a PSO resource: `0DRP` at +0x10 in 20 of 20, root structure ids from 1 to 36 | 15,067 resources | 0x141CA01B0, called at 0x142B8FE37; 0x1461CF6B0, written by 0x141CA01B0 | 0x142221460 | to XML and back |
| 88 | zsm | a resource (Type 88, and Moving cloth and hair, below) | 40,019 resources, 20,046 with a physical block | 0x141DB51A0, 0x14633DA60 (0x145BAC0B0) | 0x142BAEC50 | to JSON and glTF (src/cloth.rs) |
| 89 | zscript | a resource: a root with arrays of records (Type 89 below) | 746 resources | 0x145CD9BA0, 0x146309050 (0x1429918F0) | 0x142994AA0 | lists |
| 90, 91, 92 | zascript, zsma, iasf | no entry | none | none | | |
| 93 | zfc | PSIN files (20 of 20) | 211 files | 0x141CA01B0, called at 0x1459A86BE; 0x1461CF6B0, written by 0x141CA01B0 | 0x142221460 | PSIN to XML and back |
| 94 | zlfc | PSIN files (20 of 20) | 80 files | 0x141CA01B0, jumped to at 0x1459A86DB; 0x1461CF6B0, written by 0x141CA01B0 | 0x142221460 | PSIN to XML and back |
| 95 | zcg | a resource: a compute graph, a list of matrix commands (Types 95 and 114 below) | 518 resources | 0x145B8CFA0, 0x14633C920 (0x145B8CF70) | 0x141FCA920 | to JSON (src/graph.rs) |
| 96 | zasd | a file: an object at its start with a table of 30,683 offsets the store turns into pointers (Type 96 below) | 1 file | 0x145CEFEC0, 0x14633C800 (0x142B8FB20) | 0x145AD02B0 | to JSON (src/zasd.rs) |
| 97, 98 | rdb, zfbs | no entry | none | none | | |
| 99 | zcps | a resource: two records of array pointers (Type 99 below) | 98 resources | 0x145CF1850, 0x14633D7E0 (0x142B94140) | 0x141855600 | to JSON (src/graph.rs) |
| 100 | zsp | a resource: an octree of free space (Free space (type 100) below) | 27,482 resources | 0x14257B340, 0x1461FD4E0, written by the constructor | 0x1412E82B0 | JSON (src/freespace.rs) |
| 101 | ztsl | a resource: how the normals of a face follow from its vertices (Face normals (type 101) below) | 5 resources, 5 with a physical block | 0x145B92CD0, 0x14633A6C0 (0x145B92CB0) | 0x14582EA60 | JSON (src/faceshape.rs) |
| 102 | zmmd | a resource: a named dictionary of the shape of type 67 and one more level (Types 78, 69, 109, 67, 70 and 102, and Motion matchers and pose sets, below) | 142 resources | 0x145B40DF0, 0x1461D1380 (0x145B40CD0) | 0x141697CC0 | to JSON (src/matcher.rs) |
| 103 | zfid | a resource: an offset for each vertex of a head (Face shapes (type 103) below) | 6,762 resources, 6,762 with a physical block | 0x145BA6990, 0x14633A570 (0x145BA6960) | 0x140CDF750 | JSON (src/faceshape.rs) |
| 104 | zmsk | files: the kinds of deep surface on a tile of the map; the store reads them from memory (Types 64, 104 and 105, and Surface mask (type 104), below) | 1,476 files | 0x145BBBB50, 0x1461CEC60 (0x145BBBAF0) | 0x1423CBA60 | PNG and JSON (src/surfacemask.rs) |
| 105 | zhdat | files: `PAMH`, a 64 x 64 grid over a box and its data; the store reads them from memory (Types 64, 104 and 105 below) | 1,476 files | 0x145BBBD70, 0x146206990 (0x145BBBD10) | 0x14264E210 | converts the highest heights to PNG |
| 106, 107 | znmd, zsmm | no entry | none | none | | |
| 108 | zascd | a PSO resource (Type 108 below) | 32,878 resources | 0x142227710, 0x14633C5E0 (0x142227670) | 0x142221460 | to XML and back |
| 109 | zrd | a resource: a named dictionary of nodes, as type 78 (Types 78, 69, 109, 67, 70 and 102, and Type 109, below) | 4 resources | 0x145CA7910, 0x1461D1FA0 (0x1423C2D20, at 0x1423C3A12) | 0x14591ACA0 | to JSON (src/rig.rs) |
| 110 | zsmam | a resource: five hash maps (Type 110 below) | 5 resources | 0x145BAC0F0, 0x14633D950 (0x145BAC0B0) | 0x1458C1AA0 | to JSON (src/cloth.rs) |
| 111 | zldbmt | a text table, a PSO resource (Type 111 below) | 30,511 resources | 0x141CA01B0, called at 0x145BBDB18; 0x1461CF6B0, written by 0x141CA01B0 | 0x142221460 | to JSON and back |
| 112 | znmd | no entry | none | none | | |
| 113 | zkit | a PSO resource: `0DRP` at +0x10 in 20 of 20, root structure id 9 in 18 | 2,715 resources | 0x141CA01B0, called at 0x141ED3AF1; 0x1461CF6B0, written by 0x141CA01B0 | 0x142221460 | to XML and back |
| 114 | zcgc | a resource: the constants of a compute graph, in the physical or the virtual block (Types 95 and 114, and 101, 103 and 114 below) | 518 resources, 490 with a physical block | 0x145B8D050, 0x14633D6B0 (0x145B8CF70) | 0x141621400 | with its graph (src/graph.rs) |
| 115 | zcov | a PSO resource: `0DRP` at +0x10 in 20 of 20, root structure id 3 in 17 and 2 in 3 | 8,415 resources | 0x141CA01B0, called at 0x1459215EA; 0x1461CF6B0, written by 0x141CA01B0 | 0x142221460 | to XML and back |

- The 19 types without a store (65, 68, 71, 75, 76, 80 to 85, 90, 91, 92, 97, 98, 106, 107, 112; 106 and
  112 share one string) have no entry in the package, no store sets them as its type (neither a store
  constructor that writes the base vtable 0x14658FE50, as above, nor one of the seven calls of the PSO
  store maker 0x141CA01B0, which pass the type in r8d: 0xB, 0x57, 0x5D, 0x5E, 0x6F, 0x71 and 0x73), and
  nothing but the table refers to their extension strings. So the table at 0x14618D9E0 is their only
  address.
- The stores given by a call (six here, and the one of type 11) are PSO stores built by 0x141CA01B0,
  which writes the handler vtable 0x1461CF6B0 itself (0x141CA01C1). Its place function 0x142221460 is
  also the one of type 108's vtable 0x14633C5E0.
- 0x1423C2D20 constructs the stores of types 77, 86 and 109 one after the other; the address after
  each name is where it loads the vtable.
- Text tables are type 111: one language archive holds 1,114 resources of type 111 and one file of type
  11, and its chunk 9 is `02 0b 6f`. Type 89 (zscript) has a store and type 12 (zsc) has none.
- Of these types vicerpf converts the text tables (to JSON), and the PSIN files of types 93 and 94 and
  the other PSO resources (73, 74, 87, 108, 113 and 115) to XML, and takes all back: `convert` and the
  way back know PSIN and RBF0 files, text tables and PSO resources by their first bytes, whatever the
  entry's type.

Entries without a type (0xFF) keep their own extension, and the table of stores has none for them
(0x1455AEC90 returns no store for 0xFF). `convert` reads one kind of them: AWC sounds (below).

### Inside the other types

What the entries vicerpf lists without converting hold: the five types of the first table that had no
description, and every type of the second that has entries and is not PSIN. Each part gives the store's
place function and the root's constructor, which lists the root's pointer fields, and then what real
entries (`vicerpf cat`) showed, with the entries looked at and how many agreed. A pointer is a u64 into
the virtual (V+) or the physical (P+) block (Resources). "Not decoded" means the bytes were seen and not
understood. The parts of types 6, 15 and 17, 67, 79 and 88 end with what of them is decoded and what is
not.

#### Type 3 (zft): the pieces (src/fragment.rs)

A fragment holds one or more drawables (Models, below) and says which pieces the object is made of, what it takes to break
them off and how they move on each other. All 55,488 fragments read. 45,390 have pieces, 10,098 are only drawables.

| offset | in the root (0x100 bytes) |
|---|---|
| +0x10 | pointer to the physics object |
| +0x18 | pointer to the drawables, 0x110 bytes each, u16 count at +0x30. The first is the model. The second is the damaged model: its name (drawable +0xC0) is `damaged` in 728 of 736 files. In the other 8, all vehicles, it has no name |
| +0x20 | pointer to the groups, 0x70 bytes each, i16 count at +0x34. The u16 at +0x32 is how many of them have no parent. Those come first |
| +0x28 | pointer to the parts, 0x50 bytes each, u16 count at +0x36 |
| +0x38 | pointer to {pointer, u16 count at +0x10}: shapes on a bone, 0x40 bytes each. 269,524 shapes. What they are for is not known |
| +0x40 | the joints, made when the object is created (0x1453E13A0) |
| +0x50 | pointer to {pointer, u16 count at +8}: links between two groups, 0x18 bytes each. 1,160 in 61 files |
| +0x58 | pointer to {u32, u32 count, pointer} of pairs of u16, in 223 files. Not known |
| +0x90 | pointer to a 3x4 matrix for each bone, no turn and no move in 54,864 of 54,941 |
| +0x98 | pointer to the glass panes, 0x1A0 bytes each, u8 count at +0xDA |
| +0xA0 | pointer to the vehicle cage, below. In 21,541 files |
| +0xA8 | pointer to the name, the file's own in 55,488 of 55,488 |
| +0xB8 | u32 flags, partly worked out again at load (0x1455B1870) |
| +0xBC | f32 the strength of a part without a group (0x1457C4B80) |
| +0xF0 | pointer to the vehicle windows, below. In 740 files |

**A group** is what comes off in one piece. There are 183,003.

| offset | in a group |
|---|---|
| +0x00 | u64 flags: bit 1 it has a glass pane. With bit 0 or 19 it takes damage even if +0x2E is 0 |
| +0x08, +0x10 | u32 joaat of its bone's name, i16 number of the bone |
| +0x14, +0x18 | i16 first child group or -1, u16 number of child groups |
| +0x16 | i16 parent group or -1. Always a lower number than its own |
| +0x1A to +0x20 | four u16, where its parts start and end: normal ones from +0x1A to +0x1C, those of state 1 to +0x1E, those of state 2 to +0x20. 6,290 parts are of state 1 and none of state 2. When the game uses state 1 is not known |
| +0x28 | half, the strength: what it takes to break it off. Below 0 it never breaks (42,454). The unit is not known |
| +0x2A, +0x2C | half, the share of a force that goes on to its parent, and from the parent to it (0x145168770) |
| +0x2E | half, above 0 it takes damage |
| +0x30 | half, the least damage that counts (0x140295EA0) |
| +0x32 | half, its health when whole (0x140295980) |
| +0x40 | half, a second strength, below 0 when there is none. 2,450 groups have it |
| +0x62 | u16 number of its glass pane. The pane's own group number at +0x170 is old data in 4 of 1,135 |
| +0x66, +0x68 | half and u16, worked out by the game's tools: the least force on this group that breaks something, and the group that breaks. vicerpf works both out again as 0x145168770 does and gets the file's own in 183,003 of 183,003 |

**A part** has the weight and the shape. There are 479,937.

| offset | in a part |
|---|---|
| +0x00, +0x10 | quaternion and position |
| +0x20 | 3 f32 inertia |
| +0x2C | f32 mass. The normal parts add up to the total mass in 45,390 of 45,390. In kg by the look of it: a car has 1,565, a door 113, a road sign 14 |
| +0x30 | pointer to its shape (Type 6, below) |
| +0x48 | u16 group |
| +0x4A | u16 number of its shape in the physics object, 0xFFFF for a part of state 1 |

The physics object (0xD0 bytes) has the name at +0x18, the shape that holds the parts' shapes at +0x20, the inertia at +0x40, the
total mass at +0x4C, and 1 over each of the four at +0x50.

**The joints** hang off the first drawable, at +0x90. The game looks them up by the bone's hash (0x14269C160).

| offset | in the joint data |
|---|---|
| +0x1C, +0x20 | u32 count and pointer: swing limits, 0x90 bytes each, laid out as a limit of type 77 (below). 4,726 |
| +0x2C, +0x30 | the same: turn limits, 0x30 bytes each. 4 f32 least, 4 f32 most, in radians, the u32 bone at +0x20 |
| +0x3C, +0x40 | the same: slide limits, 0x30 bytes each, in metres |

The bone says which axes are free: at +0x40 of the bone, 1, 2 and 4 to turn round x, y and z, and 0x10, 0x20 and 0x40 to slide along them.
8 is set on a bone with a turn limit and 0x80 on one with a slide limit (55,202 of 55,202 bones). A group with a parent and no
limit is fixed to it until it breaks off (0x1453E13A0).

A link has two group numbers, u16 at +0x10 and +0x12. The half at +0x14 looks like a strength, not shown. 608 of the 1,160 tie two groups
that are not parent and child.

A shape on a bone has a quaternion, a position at +0x10, the pointer to its shape at +0x20 and the bone's hash at +0x38.

**The vehicle windows** start with `HWGV`, a u16 count at +6 and from +0x0C a pair for each: u32 part and u32 offset from the start. There, after
a 4x4 matrix, is `CWGV`, with a u16 width at +0x48 and height at +0x4A. How the rows after it are packed is not known.

**The vehicle cage** (0x150 bytes) has points (3 f32 each, at +0x40), cells of 8 points and 6 neighbours (16 u16, at +0x60) and sections
of cells (0x16 bytes, at +0x30). It covers the body, so it could be what bends it. That is not shown, and vicerpf does not write it out.

Not known: the root's +0x60 to +0x88 and +0xC0 to +0xE8, a group's +0x34 to +0x3E and +0x46 to +0x5E, most of a glass pane, and a part's flags at +0x38 to +0x44.

#### Type 6 (zbn): shapes

The root placement 0x14017DF60 (reached from the place function 0x1423C6A90 through 0x145034C90) first
passes the u32s at +0x4C and +0x5C, as one u64, to slot +0x20 of the object at `[0x14A9B33C0]` and writes
back what it returns. Then the byte at +0x10, a kind from 0 to 14, chooses a constructor through the
table at 0x14676D700: 0 0x142116F20, 1 0x14559F970, 2 0x1447CAE30, 3 0x144EED1C0, 4 0x140834C60,
5 0x140834BA0, 6 0x1447CAAA0, 8 0x142116F40, 9 0x14007A940 followed by the vtable 0x14667C1B0,
10 0x1447CAE10, 11 0x1447CADC0, 13 0x1447CAE90, 14 0x142116F60. 7, 12 and a byte above 14 go to
0x14017E018: when `[0x149E4EC78] | [0x149E4EC68]` is not 0 it jumps to the function at `[0x149E4EC80]`
with rcx = 0x149E4EC68 and the shape in rdx, and when it is 0 nothing is built.

Every kind starts with 0x14007A940: the base constructor 0x144DA6330, and a float at +0x2C below 0 is
set to 0.04 (0x3D23D70A). The fields all kinds share:

| Offset | Type | Meaning |
|---|---|---|
| 0x10 | u8 | the kind |
| 0x11 | u8 | flags; the kind 4 constructor sets bit 0 after it has passed the +0xF0 values through slot +0x78 (below) |
| 0x14 | float | the radius of a sphere around +0x40 that holds the shape |
| 0x20 | 3 floats | the box's maximum; +0x2C is a margin, 0.005 in 44 of 44 shapes looked at |
| 0x30 | 3 floats | the box's minimum (no larger than the maximum on any axis in 44 of 44) |
| 0x40 | 3 floats | the middle of that sphere; often not the middle of the box |
| 0x4C, 0x5C | u32 | the low and high half of the shape's own material, passed through `[0x14A9B33C0]` as above; 0 in the roots and meshes looked at |

The kind 5 constructor adds the margin to +0x20 and takes it from +0x30 (0x140834BED to 0x140834C19).
In the 326 entries of three archives of levels.rpf (a sample of the 92,199) every root is kind 6 and each of its 855 children is kind 5.

The game doesn't open a `.zbn` to learn where it is. It walks the entries of an archive it mounts (0x143E5BA20)
and takes each one's box from the archive's table (0x354D34A2F99040D1 above). The box there is the root's own, +0x30
then +0x20, each number rounded to 6 decimals (written as text and read back). That gives all 92,199 boxes bit for bit. The kind after it picks how far away the collision is streamed in (0x145B21F60):

| Kind | Rows | Which | Distance |
|---|---|---|---|
| 0 | 70,951 | the rest | 150 |
| 1 | 20,977 | every `hi@` file, and 63 whose names aren't known | 80 |
| 2 | 271 | the low poly area code files | 2,000 |

vicerpf writes this box for each `.zbn` it adds or replaces. A replaced one keeps its kind. For an
added one it goes by the children's type flags (kind 6 below): 1 when each child has 2, 2 when each has
0x800000000000, else 0. That gives the right kind for all 92,199.
Every `.zbn` is a resource (0xBA180AFB232D1B4B) with the flags 2 and 0xF and no physical block, and an added one
is stored the same way. An archive without the columns for the box, the resource location and the chunks is refused.

Kind 6 (0x1447CAAA0) holds other shapes:

- +0x70: the children's pointers, count u16 +0x98 (+0x9A has the same value in 17 of 17 entries). Each
  child is placed by 0x145034B60, which fixes the pointer and passes the child to 0x145034C90: the same
  function as the root, so a child can be of any kind.
- +0x78 and +0x80: 64-byte matrices, one a child. The constructor makes the 3x3 part of each orthonormal
  (the loop at 0x1447CAC2F, stride 0x40). The two pointers are equal in 17 of 17 entries.
- +0x88: 16 bytes a child: u64 what the child is, u64 what it meets, as flags. When it is not null the
  constructor sets bit 0 of the byte +0x9C.
- +0xA0: a tree over the children (below), only in a root of more than 5.
- +0x90: set up by 0x1447B67F0; null in 17 of 17.

Kind 5 (0x140834BA0, which first runs the kind 4 constructor 0x140834C60, which first runs 0x14559F990)
is a mesh of polygons:

- 0x14559F990 fixes the pointers +0x78, +0x88, +0xB0 and +0xB8 and, when +0xC0 is not null, +0xC0, +0xC8
  and the eight pointers +0xC8 points at.
- 0x140834C60: +0xF0 points at u64 values, count u8 +0x120. Unless bit 0 of the byte +0x100 is set, it
  passes the array and the count to slot +0x28 of `[0x14A9B33C0]` (0x140834CE0); then, unless bit 0 of
  +0x11 is set, it replaces each value by what slot +0x78 of the same object returns for it. The values
  are materials (below). +0xF8 is placed by 0x1447CAEB0 when the byte +0xDA is not 0, else set to
  null. +0x118 points at a byte a polygon (count u32 +0xD4), which of the materials it has; a byte that is not below what the object's
  slot +0x58 returns is set to 0 (0x140834D70).
- 0x140834BA0: +0x138 a pointer, +0x148 fixed by 0x144EC5700, +0x130 set up by 0x1453F5CD0.
- From the data: u32 +0xD0 is the number of vertices and u32 +0xD4 the number of polygons. +0xB0 points
  at the vertices, three i16 each; `i16 * scale + offset`, with three floats of scale at +0x90 and of
  offset at +0xA0, lies inside the shape's box for every vertex of 27 of 27 children (17 entries of
  levels.rpf and story000.rpf). +0x88 points at the primitives, 16 bytes each: World data on a tile,
  Collision, below.

A material is a u64. Its low 16 bits are `elf(name) % 0x7FED + 0x12`, with the ELF hash of the name in upper case
(`ROAD_TARMAC`). Bits 16 to 20 are the room, in an interior:
they are 0 in the 352 outdoor files looked at, and in the interiors they run from 1 up.

The tree of a mesh (+0x130) and of a root (+0xA0) has a header of 0x70 bytes and nodes of 16: three i16 lowest, three i16
highest, u16 a, u16 b. With b 0 the node holds others, and a is how many nodes it and everything under it take. Else it
is a leaf: b primitives (1 to 4) from number a on, or one child in a root's.

Decoded: the fields all kinds share, which kind a byte builds, kind 6's children, matrices, flags and tree, and kind
5's vertices, primitives, materials and tree (the placement 0x14017DF60, the table 0x14676D700, the constructors 0x1447CAAA0, 0x140834C60
and 0x140834BA0, and the data). Not decoded: the kinds other than 5 and 6 beyond their constructors'
addresses, what most of the flags mean, and a material's bits above the room's.

#### Type 14 (zdatb): a file kept as it is

No object is built. The place function 0x143E3F880 calls the store's slot +0x110 with the start of the
data; for this store (handler vtable 0x146554B30) that is 0x145EFEB70, `mov rax, r8; ret`, which returns
the start itself. 0x145DC0D50 then files that address under the entry's slot in a table at store +0xC8.
The code that reads the contents was not found.

Both entries are files, one in data.rpf (1,280 bytes) and one in story000_script.rpf (672,576 bytes). What they hold:
Small tables, below.

#### Ray tracing trees (types 15 and 17) (zbdr, zbft; src/raytrace.rs)

What the ray tracing hardware searches to find the triangle a ray hits: boxes in boxes, with triangles in the lowest ones. A file has
one tree for each model of a drawable (type 15) or a fragment (type 17). It has the triangles' numbers and no positions. The game takes
those from the model when it loads the tree. All 272,874 files of build 1.0.2.1 read, and every byte that is not 0 belongs to a part the reader
knows. They hold 277,067 models with 2,050,678,466 triangles in 427,837,458 boxes. No triangle is there twice.

**A model with no file works, by the game's code.** I have not seen it in the game. The game then builds the tree itself from the model's
buffers (0x143266060, 0x140291A00, 0x144EE12F0). It does the same when the file does not fit: 0x140037B90 compares the hash
at +0x40 with one of the drawable's geometries. So a new or changed model needs no file, and no file is safer than a wrong one. Some of the
game's own do not fit either: 14 of 30 terrain files (`*_hd`) that I compared.

The entries are in core_bvh4.rpf (249,207 of type 15, 22,430 of type 17) and shared_minigame000_bvh4.rpf
(1,227 and 10), in archives named like those of levels.rpf with `_bvh` added, and each is named like a
drawable (type 15) or a fragment (type 17) there: `core_bvh4.rpf/levels/americas/vehicles/
vehicles_cars_pickup_bvh.rpf/picador_hi.zbft` beside `levels.rpf/levels/americas/vehicles/
vehicles_cars_pickup.rpf/picador_hi.zft`.

The root, 0x50 bytes (0x1404B21C0):

| Offset | Type | Meaning |
|---|---|---|
| 0x08 | pointer | the page map |
| 0x10 | u16 | N, the number of models (counts below) |
| 0x18 | pointer | N records of 8 bytes, below |
| 0x20 | pointer | the start of the physical block, where the trees are, one after another |
| 0x28, 0x30 | pointer | N u64 each, all 0 in the file |
| 0x38 | pointer | N matrices of three rows of four floats, at V+0x50: the rotation the tree is built under, with 0 in the fourth column. The bounds are in the turned space. 93,647 are not the identity |
| 0x40 | u64 | the hash of the drawable's geometries (0x1408655B0) plus 6 |

A record is a u64:

| Bits | Meaning |
|---|---|
| 0 to 37 | the tree's size in bytes, a multiple of 256. 0 in 19 models, which have no tree |
| 38, 39 | 0, 1 or 2. Not known |
| 40 to 49 | the number of geometries |
| 50 to 53 | the model's place in its level of detail |
| 54, 55 | the level of detail |
| 56 to 63 | not known. It looks like what the tree costs to search, a guess |

A tree starts with 0x100 bytes: u64 at +0x20 its size, u64 at +0x28 that size without these 0x100, the rest 0. Then comes this, from which all offsets below count:

| Offset | Type | Meaning |
|---|---|---|
| 0x00 | u32 | 0x81020006. Bit 18 says the tree can be updated, and no file has it |
| 0x04 | u32 | E, the size of the tree in 64 bytes. 64 bytes with the levels come after it |
| 0x08 | u32 | a CRC-32 of what the tree was built from |
| 0x0C | u32 | the number of leaves |
| 0x10, 0x1C | 3 f32 each | the lowest and the highest corner |
| 0x28 | u32 | where the boxes are: after the leaves, at a multiple of 128 |
| 0x30 | u32 | a pointer to the root |
| 0x34 | u32 | where the leaves are |
| 0x38 | i32 | where the game writes each node's parent. 0 in the file. It can be before the tree |
| 0x3C | u32 | 0x7F7F7F, or bit 31 and a scale for each axis |

- A pointer to a node is its offset / 64 << 3, plus its kind: 0 a leaf, 4 a box with half floats (64 bytes), 5 a box with whole ones (128 bytes).
- Leaves have 64 bytes each once loaded. In the file every 2,048 of them are packed at the start of their 128 KiB, field by field: u24 geometry, u8 flags (0x80 two triangles,
  1 opaque), u24 first triangle, u24 second triangle (0xFFFFFF none), u8 order of the corners. In each byte of the order,
  the low 4 bits are for the first triangle: two bits each say where corners 0 and 1 go. The high 4 are for the second.
- All triangles of a geometry are opaque or none are. Compared with the drawables, 2,546 of 2,546 solid geometries are opaque and 85 of 85 cut-out ones are not.
  See-through and decal ones are left out.
- Boxes come level by level, the lowest first, and in a level those with whole floats first. Every 64 of them are packed at the start of
  their place: a u32 each with the number of children (1 to 4) << 24 and six bits for each child, then the pointers to all children, then the bounds
  whose bit is set. The game works out the other bounds from the triangles. When a bound has to be given is not known.
- The levels end the 64 bytes after the tree: L at E * 64 + 0x3C, and before it L pairs of u32, where the boxes with whole floats and those with half
  ones end, counted from the first box. The highest level has one box, the root.
- A tree of one leaf has no boxes and L is 0. The root is the leaf. 16 files are like that.

`vicerpf convert` writes what a tree covers, not its boxes: the hash, and for each model its bounds, rotation, and its geometries with their number of triangles.

The virtual block is `0x50 + 48 N + 3 * (8 N rounded up to 16) + 32` bytes, so the listing gives N for every entry:

| N | Virtual size | Type 15 | Type 17 |
|---|---|---|---|
| 1 | 208 | 249,787 | 20,552 |
| 2 | 256 | 581 | 1,395 |
| 3 | 352 | 19 | 244 |
| 4 | 400 | 30 | 2 |
| 5 | 496 | 8 | 0 |
| 6 | 544 | 4 | 245 |
| 7 | 640 | 1 | 0 |
| 13 | 1072 | 2 | 0 |
| 25 | 1936 | 0 | 1 |
| 89 | 6544 | 2 | 1 |

#### Type 16 (zbdd): which type-15 entry goes with which drawable

0x1409358A0 (where the place function leads, in the table above) writes the object vtable 0x14619BB68
and fixes +0x20 (hashes, u32 each, count u16 +0x28) and +0x30 (element pointers, count u16 +0x38): the
shape of a texture dictionary. Each element is placed by 0x140935950, which fixes the pointer and passes
the element to 0x140935A80: the object vtable 0x1465F6488 (that of type 15's root), then 0x140935AC0 on
the element's +0x18, which fixes that pointer and passes what it points at to 0x1404B21C0, type 15's
root constructor.

All 22,382 files read, with 130,496 drawables: the hashes at +0x20 are sorted, u64 +0x18 is 1, and an element is 0 but for the name64 at +0x10.

From the first 120 of the 285 type-16 entries of core_bvh4.rpf's terrain archive n05_w09_n08_w12_bvh.rpf:
no physical block in any; the two counts are equal; the elements are 32 bytes, one after another; +0x08
and +0x18 are 0 in 564 of 564 elements, so no type-15 root is inside; +0x10 is the name64 of a type-15
entry of the same archive in 548 of 564 (the other 16 name no entry of that archive). The hashes equal,
in the same order, those of the drawable dictionary of the same name in levels.rpf (6 of 6 dictionaries
compared). That the i-th element goes with the i-th drawable is read from that shared order and count
alone: the i-th hash is not the joaat of the name of the type-15 entry the i-th element names (0 of 84
pairs in 15 dictionaries of that archive), so the names do not confirm it.

#### Type 73 (zmap)

The caller 0x145BEC8B0 of the store's constructor sets the handler vtable 0x1461CED80, whose place
function 0x1404659B0 places the root with 0x140465A70, the function that places type 11's PSO
resources, and then passes the root to 0x140465C20 (0x140465A34). After that it calls 0x140465AD0 with a
structure on its stack and the u32 at the stack address it had just passed to 0x144D9EDB0, not with the
root (0x140465A3C to 0x140465A53). It is a PSO resource (Text tables and other PSO resources).
levels.rpf's metadata archive ss_metadata.rpf holds 5,419 type-73 resources; its listing shows a
physical block in 4,053 of them, which holds regions of the resource (pointers 0x60000000 + offset).
Of the 5,346 read (an `extract` of the archive by a build that did not yet tell a map file from a type
file of the same name; the other 73 share their name with such an entry), all have `0DRP` at +0x10,
and the root structure's id (+0x20) is 1 in 4,351, 2 in 430, 3 in 348, 4 in 157, 5 in 45, 6 in 8, 7 in 4,
10 in 2 and 11 in 1. vicerpf converts them to XML and back (Text tables and other PSO resources), and
writes the archives that hold them (Array columns, Writing).

#### Type 67 (zcd)

The caller 0x145BADE10 sets the handler vtable 0x1461CE500; the place function 0x14023C3F0 calls the root
constructor 0x14023C450 (object vtables 0x146560770, then 0x146560760, then 0x14655F370):

| Offset | Type | Meaning |
|---|---|---|
| 0x38 | pointer | the name, length u16 +0x40 (u16 +0x42 is the length + 1); when the byte +0x47 is negative the text is inline from +0x38 (0x14023C51F) |
| 0x48 | pointer | buckets, u32 +0x50 of them (counts below), each a chain of nodes linked through their +0x10; not decoded |
| 0x68 | u32 | the joaat of the name; the constructor computes it (0x144FC21D0) when it is 0 |
| 0x70 | pointer | items of 16 bytes, count u16 +0x78: a pointer, a u32 not decoded and a byte at +0xC. When the byte is 1 the pointer is placed by 0x140008D30, which goes to 0x144DB8180: an object of the root's first class (vtable 0x146560770, a name at +0x38, buckets at +0x48) |
| 0x80 | pointer | a second set of buckets, u32 +0x88 of them, nodes linked through +0x08 |
| 0xA0 | pointer | with a u32 at +0xA8; 0x1440AED90 clears the pointer when the u32 is 0. Not decoded |

From a sample of the 62,384, in archives of anim.rpf: the first 40 type-67 resources of each of five
clip archives and the 6 of a sixth (206 in all), and in a first pass the first 60 of the first of
those five and 6 of a seventh archive. In all of them the name is the entry's own name and +0x68 its joaat,
each has one item with the byte 1, and none has a physical block. In the 206, u32 +0x50 is 11 in 139,
29 in 47, 53 in 11, 103 in 5, 211 in 3 and 409 in 1, and u32 +0x88 is 11 in 195, 29 in 9 and 53 in 2;
so the bucket counts are not fixed.

Decoded: the name, its joaat, the two sets of buckets and the items (the root constructor 0x14023C450),
and that an item with the byte 1 is an object of type 78's root class (0x140008D30 to 0x144DB8180; Types
78, 69, 109 and 67, 70, 102 below). Not decoded: what the item's object holds beyond that layout, what
the nodes' objects of the root hold (0x144F56780 places them), the u32 of an item, and the structure at
+0xA0.

#### Type 88 (zsm)

The caller 0x145BAC0B0 sets the handler vtable 0x14633DA60; the place function 0x142BAEC50 calls
0x140B58C40. Every layout starts with 0x140B59310 (the base constructor, the vtable 0x146209118, and a
pointer at +0x10 fixed by 0x140B59340). The byte +0x1A then chooses one of five layouts:

- 3 (vtable 0x1465C3738): +0x70 fixed by 0x140B59410, which passes the object to 0x144EC5390, and the
  pointers +0xA0 and +0xB0.
- 1, 2, 4 and 5 through the table at 0x146765C88: 1 at 0x140B59070 (vtable 0x1465C3410), 2 at
  0x140B58CF4 (vtable 0x1465C3730: 0x140B59550 on +0x28 and on +0x2C8, 0x140B596F0 on +0x588, 0x140B596D0
  on +0x6A8, and the pointers +0x570, +0x580, +0x6D0, +0x6E0, +0x6F0, +0x700, +0x710, +0x728, +0x738 and
  more), 4 at 0x140B592A1 (vtable 0x1465C3740), 5 at 0x140B58E05 (vtable 0x1465C3748).

In 150 resources of each of the two largest archives of packs.rpf's secondary motion folder (all of
type 88) the byte +0x1A is 3 in 136, 2 in 110, 5 in 52 and 1 in 2.

Its fields are in Moving cloth and hair (type 88) below.

#### Type 108 (zascd)

The caller 0x142227670 sets the handler vtable 0x14633C5E0, whose place function is 0x142221460, the
PSO place function of type 11. story000.rpf's gesture archive gesture.rpf holds 16,384 resources, all of
type 108, read whole (an `extract` of the archive): `0DRP` at +0x10 in all; the root structure's id is
2 in 9,831, 3 in 5,694, 4 in 627, 1 in 219 and 5 in 13; none has a physical block.

#### Type 111 (zldbmt)

The text tables (Text tables and other PSO resources): 30,433 of the 30,511 are in the 26 language
archives, 13 under data.rpf with 1,114 each and 13 under story000.rpf with 1,227 each. Where the other 78
are was not looked at.

#### Type 79 (znv)

The constructor 0x142575FD0 writes the handler vtable 0x1461FD2B0; the place function 0x14157C800 places
the root through 0x14157C990 with the constructor 0x14157C9F0 (object vtable 0x1461FD2A8). It passes
+0x70, +0x88 and +0x98 to 0x141F896D0, +0x80 to 0x141F89850 and +0xA0 to 0x141F899D0 (which ends in
0x1404414E0); it fixes +0x78, +0xA8 and +0xB8 (0x140038160) and +0xB0 (0x144EC5700) when they are not
null, and gives +0xE0 a new 0x30-byte object.

From 41 resources (1 of navmeshes1.rpf, 40 of navmeshes4.rpf; no physical block in any):

- +0x20 to +0x5F: four rows of four floats, in the one looked at closer (1,0,0,0), (0,1,0,0), (0,0,1,0)
  and (0,0,0,0); +0x60: two floats, 128 and 128 there.
- +0x70, +0x80, +0x88 and +0x98 each point at a 48-byte paged array: u32 +0x08 the number of elements,
  +0x10 a table of 16 bytes a page `{ u64 pointer, u32 elements in the page }`, +0x18 the index of each
  page's first element (u32 each), u32 +0x20 the number of pages. The first-index table agrees with the
  page counts in 40 of 40 for all four.
- The elements: +0x70 6 bytes each, as many as u32 +0xC0 of the root; +0x80 2 bytes each; +0x88 12 bytes each, as many as
  +0x80; +0x98 44 bytes each, as many as u32 +0xC4. A page is 0x4000 bytes and an element never crosses one. What the
  elements hold: World data on a tile, Navmesh, below.
- +0xA0 points at a search tree of the polygons. Its first node starts with the navmesh's box. A node is 0x60 bytes: its box
  as two vec4 (minimum +0x00, maximum +0x10), the same box as six i16 in metres (+0x20), a leaf (+0x2C) or up to four
  children (+0x34). A leaf is 0x20 bytes: +0x08 a pointer to u16 polygon numbers, +0x18 u32 how many.
- +0xA8 points at u32 +0xD4 links of 32 bytes, +0xB8 at u32 +0xDC movable objects of 96 bytes, +0xB0 at u32 +0xD8 link
  numbers (u16), which the polygons point into. +0x78 has the vertices as vec4 when bit 0 of the flags is off.
- u32 +0x10 is flags: bit 0 the vertices are packed, bit 1 it has links, bit 2 it is a vehicle's, bit 3 it has water.

Not known: +0xE0, u32 +0x14 (0x10015 in every file) and u32 +0xE8.

#### Types 78, 69, 109 and 67, 70, 102 (zad, zpmd, zrd, zcd, zpm, zmmd): named dictionaries

Six types share one root layout, built in levels. The first level is the class of 0x144DB8180 (type
78's root: the place function 0x1423CD670 calls it through 0x140008D30), of 0x141D3E5D0 (type 69's,
from 0x145AEB550 through 0x145AEB570 and 0x145AEB5D0) and of 0x141C2EED0 (type 109's, from 0x14591ACA0
through 0x14591ACC0 and 0x14591AD30). Each writes the object vtable 0x146560770 and:

| Offset | Type | Meaning |
|---|---|---|
| 0x38 | pointer | the name, length u16 +0x40 (u16 +0x42 is the length + 1); when the byte +0x47 is negative the text is inline from +0x38 (0x140008D40), and its length is that byte's low 7 bits (`sb_01_clip` with 0x8A in 413eb950de8e98fa.zcd) |
| 0x48 | pointer | buckets, u32 +0x50 of them, each a chain of nodes `{ u32 key, u32, pointer, pointer to the next }`; the constructor passes each node's +0x08 to a function of its type: 0x144DB8290 (78), 0x145B67620 (69), 0x140FB7530 (109) |
| 0x54 | u32 | set to 0 by the constructor |
| 0x58 | u32 | the number of nodes (25 of 25 entries read of the three types); the byte +0x5F is 1 in all |
| 0x60 | pointer | passed to 0x144E774F0; null in all |
| 0x68 | u32 | the joaat of the name, which the constructor computes (0x144FC21D0) when it is 0; it is the name's joaat in 25 of 25 |
| 0x6C | u8 | the constructor sets bit 2 |

Type 78's root then gets the object vtable 0x1465603A8 (0x144DB826A), and so does type 69's
(0x145AEB5ED). In the 20 of type 78 (25,341 of the 25,608 are in story000.rpf, the rest in
story000_restofworld.rpf) the buckets are 11 and the nodes 1 to 4; each node's object has 0 at +0x00
and +0x08, a pointer back to the root at +0x18 and at +0x30 a text that ends `.anim`, whose file name
without the extension has the node's key as its joaat (29 of 29 nodes). The text ends at a zero byte, and
+0x38 holds no length. The object is an animation as a clip has it, 0x10 bytes in: its frames are at
+0x24, its sequences at +0x50 and its tracks at +0x60 (Clips, below). Type 69 (its one entry): 11 buckets, one node. Type 109 (all 4): 29 to
2,591 buckets, 22 to 2,076 nodes. All of types 69 and 109 are in anim.rpf.

The second level is type 67's root (0x14023C450; Type 67 above): the fields above (its node function
0x144F56780), then the object vtable 0x146560760 and +0x70 items of 16 bytes (count u16 +0x78: a pointer,
a u32, a byte at +0x0C), where an item whose byte is 1 points at a first-level object (placed by
0x140008D30, 0x144DB8180), a second set of buckets at +0x80 (u32 +0x88 of them, chained through +0x08),
the object vtable 0x14655F370 and +0xA0 passed to 0x1440AED90.

Type 70's root is the same layout with its own functions: the constructor 0x14088AC10 (from the place
function 0x14088ABA0 through 0x14088AC00), the object vtables 0x14667FA38, 0x14667FA28 and 0x14667ECF8,
the node function 0x14037C640, and an item whose byte is 1 points at a type-67 object (0x14023C450,
called at 0x14088AD25). In the 20 read (8,440 of the 8,443 are in anim.rpf): the name's joaat at +0x68
and the node count at +0x58 in 20 of 20; 11 or 29 buckets of each set; the items are as many as the
nodes of the second set (20 of 20) and the byte of every item (58) is 0; each node object of the first
set (48) has the root at +0x18, the node's key at +0x28 and the root's joaat at +0x2C.

Type 102's root is the third level: 0x141697D30 (from the place function 0x141697CC0 through
0x141697D20) builds type 70's first level (vtable 0x14667FA38, node function 0x14155A0B0), then the
object vtable 0x1466801C8, items +0x70 that point at type-67 objects (0x141697E45), buckets +0x80, and
items +0xA0 (count u16 +0xA8) whose byte +0x0C of 1 makes them point at type-70 objects (0x14088AC00,
called at 0x141697F01), with a last set of buckets at +0xB0 (u32 +0xB8, chained through +0x08). In the
20 read (all 142 are in anim.rpf): the name's joaat at +0x68 in 20 of 20, 11 buckets in each of the first two sets, items
at +0x70 in 5 (u16 +0x78 is 0 in 15, 1 in 1, 2 in 2 and 4 in 2; over all 142 it is 0 in 114, 1 in 4, 2
in 16 and 4 in 8), each item with the byte 0, and no item at +0xA0 (u16 +0xA8 is 0 in 20 of 20). Type
70's motions are in Motions, below, the objects of types 69 and 102 in Motion matchers and pose sets, and those of type 109 in Type 109.

#### Type 109 (zrd; src/rig.rs)

A rig is a small program. It takes named signals, like how far a joint has turned, and works out others. By their paths they shape
the sleeves and collars of clothes, move a car's suspension and roll up a roller door. The 4 files (canonical@legacy, canonical@source, generated@source and pipelined@source in
anim.rpf) hold 3,897 of them: 2,320 for vehicles, 1,410 for peds, 97 for weapons and 70 for props.

The root is the first level of Types 78, 69, 109 and 67, 70, 102 above. A node's key is the joaat of the rig's path, like
`anim/rig/canonical/...`. Its object is 0x30 bytes (0x140FB7680) with a pointer to the rig at +0x20.

A rig is `RIG` and the byte 2, u32 its size, zeros up to +0x100 that the game fills in, and then from +0x100:

| Offset | Meaning |
|---|---|
| 0x00 | `RIG0`, the bytes 00 0C 01 4C, u32 size, u32 0 |
| 0x10 | u32 the number of chunks, then the u32 offset of each, from here |

A chunk is u32 a hash, u32 its size with these 8 bytes, and its data. They follow each other without a gap. A rig has the first or
the second hash of a pair below, always from the same side:

| Chunk | Data |
|---|---|
| 74D00508 | u32 5, then 5 of { u32 hash, u16 offset, u16 size }: where each value lies in the next chunk |
| 6257C371 | the values: 868FEE9A the joaat of the path, C9E2BFA4 the path, A0C37548 the joaat of the category (`vehicle`), ACBBB725 the lowest level of detail, C686F467 the highest |
| 99613BEB or E636C3E9 | the program: u32 the number of words after this one, u32 the number of registers, then a word an instruction: the operand's offset in 24 bits and the op in 8. The last word is 0xFF000000. |
| B688B77E or 2316833F | the inputs: u32 n, n of { u16 type, u16 register, u32 joaat of the name } |
| 2D5FB8D6 or 7224F987 | the outputs, the same |
| 10E0742F or B00F0959 | the operands, each filled up with zeros to less than 16 more bytes |
| 89239217, B42E477D, 7E82B3FE | links: u32 n, n of { u32 type, u32 name, u32 type, u32 name }. The types are the joaats of `float`, `scalar`, `position` and `orientation`. |
| 5E25D3BF, 588A9E59, 087F2B23 | only in 173 rigs. `convert` leaves them out. |

An operand starts with the register the result goes to. Every number in it is a u16, a register or a count, but for the floats of ops 20 to 22:

| Op | Operand |
|---|---|
| 20, 21, 22 | the result and 1, 3 or 4 floats |
| 23, 24, 25, 4C | the result and one register |
| 40, 41, 44 to 48, 4B, 50, 51, 53, 54, 57, 60, 61, 63 | the result and two registers |
| 42, 43, 52, 55, 56, 62 | the result and three registers |
| 68 | nine registers |
| 70, 71 | 11 numbers and 9 more for each of the count at +18 |
| 81, 82, 83 | 6 numbers and 3 more for each of the count at +8 |
| 84 | 2 numbers and 154 more for each of the count at +0 |
| 85 | 2 numbers and 2 more for each of the count at +2 |
| 86 | 4 counts a, b, c, d, then 9 (a + b) + 11 c + 5 d numbers |
| 80 | 122 or 312 bytes in its 3 uses. What sets its length is not known. |

What each op does is not known: the code that runs them was not found. All 506,397 words of the programs read this way.

#### Free space (type 100) (zsp; src/freespace.rs)

Where there is free space over one 128 m square of the navmesh: air, water and the ground's surface, as an
octree of which only the nodes that hold something are stored. All 27,482 entries of build 1.0.2.1 are in 11
archives of navmeshes.rpf, of 2,656 to 649,440 bytes, none with a physical block, and all read. The place function
0x1412E82B0 calls the root constructor 0x1412E8310 (0x1412E8320 for a root that is not null): the base
constructor, the object vtable 0x1461FD410, +0x18 fixed, the u32 +0x38 set to 0, and +0x20 fixed when it is not
null.

| Offset | Type | Meaning |
|---|---|---|
| 0x10 | u32 | G, the map's groups: a power of 2, 8 to 2,048 |
| 0x14 | u32 | N, the nodes; the u32 at +0x50 is N again |
| 0x18 | pointer | the map, at V+0x60: G groups of 272 bytes, each 16 control bytes and 16 slots `{ u64 key, u64 index }` |
| 0x20 | pointer | N u32, the value of each node |
| 0x28, 0x2C, 0x30 | u32 | the side of the cube the tree splits, in metres, three times: 128, 256, 512 or 1,024, and 4,096 in one entry |
| 0x34 | u32 | the navmesh it belongs to: row * 512 + column. The entry's name is `navmesh[column][row]` |
| 0x40 | 3 floats | the cube's lowest corner: column * 128 - 32768, row * 128 - 32768, and a multiple of 128 |

The map (0x143A720A0): a slot's hash is the 64-bit finalizer of MurmurHash3 over its key. Its control byte is the
hash's low 7 bits, 0x80 for an empty slot. The group is `(hash >> 7) & (G - 1)`, or the next one that has room. The
indices are 0 to N - 1, each once.

A key (0x142579510) is 1 for the root and `parent * 8 + c` for a child. Bit 0 of c set is the half with the lower
y, bit 1 the lower x and bit 2 the lower z. The finest node is 4 m. The cube can be larger than the square, but
only nodes inside the square are stored. A child that is not stored has no free space, or no data.

24,480 entries are the squares of the map. The other 3,002 are in spatial_swaps.rpf, named `<place>_navmesh[column][row]`:
a square again, for when that place has changed (a race track set up, a building destroyed).

A value is 0xFF00 for a node split in eight, else a leaf:

| Bits | Meaning |
|---|---|
| 0 | 1, a leaf (0x143A72192) |
| 1, 8 | 1 the ground's surface, 8 water, both the ground under water, none air (0x142579DDC, 0x14257A2F3) |
| 9-10 | in water, a class of depth, 3 the deepest. The limits between them are not known |
| 11-14 | a height in sixteenths of the node, up from its floor: the ground, or in water its top, 0 for none (0x143A721A6, 0x1425794A0) |
| 17-18 | in air and water, how far solid things are at least: 0, 4, 8 or 16 m (0x143A71C3A, 0x143A708C2) |

The others are 0. The entries hold 53,835,068 nodes: 10,408,449 split, 18,731,172 of air, 9,771,338 of ground, 6,995,707
of ground under water, and 7,928,402 of water, 2,745,825 of them with a top.

Checked against the navmeshes (`.znv`) of the same squares, a sample of them: 420,341 of 434,042 points of the
ground lie in a leaf of ground. What the game uses the tree for is not known, and none of it was tried in the game.

#### Type 110 (zsmam): five hash maps

The root constructor 0x1458C1B30 (from the place function 0x1458C1AA0 through 0x1458C1AC0) writes the
object vtable 0x1465C3408 and passes +0x10 to 0x141BD83A0, and +0x20, +0x30, +0x40 and +0x50 to
0x140B597D0. Each is a map `{ u32 groups, u32 entries, u64 pointer }` of type 100's kind: 0x141BD83A0
fixes the pointer and walks groups of 0x210 bytes, 16 control bytes and 16 slots of 32 bytes, passing
+0x08 of each used slot to 0x140F30AE0 (0x141BD8405 to 0x141BD8433: the group's pointer plus 8, 0x10
and 32 a slot), which calls 0x140F30D20, 0x140F30BF0 and 0x140F30B10 on the slot's +0x08, +0x10 and
+0x18; 0x140B597D0 walks slots of 24 bytes
(0x140B59849) and fixes a pointer at +0x10 of each used slot. In the 5 entries (all; in five archives)
the used control bytes are the entries of every map there, with those slot sizes; the map +0x10 has 2
to 512 groups, and one entry has three of the other four.

A slot of the map +0x10 is a u64 name64 of a model and three pointers. The third one leads to a u32 and then a list of name64s: the
low 3 bits of the u32 say how many of cloth (type 88 with the layout 2), and the rest of it, shifted down by 3, how many of
hair, shapes and rigs come after them. The 5 entries (src/cloth.rs) hold 9,523 models and 27,516 names of entries of type 88. 9,017 of the
models are the name of a drawable, a drawable dictionary or a fragment, and 22 of the names have no entry. They name 25,150 of the
40,019 entries. 14,279 more are the lower levels of hair that `characters_secondary_motion_generated.zmt` lists. No list was found for 590.
Not decoded: what the first two pointers lead to, and the slots of the other four maps. Only the entry of the characters uses them.

#### Moving cloth and hair (type 88) (zsm; src/cloth.rs)

What moves on a model by itself. All 40,019 files of build 1.0.2.1 read, and every byte that is not zero lies in a part whose place and
size the reader knows. That does not mean every field has a known meaning. The layout is from the game's constructors and from the files.
Nothing here was tried in the game. A file goes with a model by the lists of type 110 above, not by its own name.

The byte +0x1A says which of five kinds it is, and u32 +0x1C is a tag that is not known. 40,017 of them share these parts:

- An array is u32 room, u32 count and a pointer. It takes room times the size of an element.
- A map is u32 groups, u32 count and a pointer to groups: 16 control bytes, where 0x80 and up is an empty slot, then 16 slots. A slot is
  a u32 key and a u32, or a u32 key, u32 0 and an array of u16.
- An array of points is a pointer to 16 bytes for each, u16 room, u16 count and u32 0.
- Z is up. The places are in the space of the model for a ped and for the map (27 of 28 that I compared). For a vehicle they are not.

**Kind 2, cloth** (13,095 files). The root has 0x7A0 bytes: a mesh at +0x28, a coarser one at +0x2C8, 32 bytes for each vertex that tie one mesh to the
other at +0x568 and +0x578 (three weights and three vertices), and ropes at +0x588. A mesh has 0x2A0 bytes:

| Offset | Meaning |
|---|---|
| +0x00 | array of points: x, y, z and 1 / mass. 0 is a point that is held |
| +0x10 | an array laid out the same, of links of 16 bytes: u16 and u16 two points, f32 the length at rest, 8 bytes not known. In batches of 8 with no point twice, filled up with 0, 0, 1.0 |
| +0x130 | 22 bytes a vertex: steps to the nearest held point, which one it is, and neighbours |
| +0x180, +0x1B8, +0x1F0 | bones of each vertex: 8 u32 hashes and 8 weights that add up to 255 |
| +0x228 | named values, 0x18 bytes each: u32 name, u32 0, an array with a byte for each vertex. `E4DF46D5` is 0 at the held points in 97% of the meshes that have it, so it may be how far a point can move, a guess |
| +0x238 | faces, four u16. A triangle has one corner twice |
| +0x258 | nine rows of f32: x, y, z, a rotation, 1 / mass and the area of each vertex |
| +0x268 | map of a name to a list of vertices |
| +0x290 | four u16: how many links are edges, diagonals and bends, and one not known |

Ropes are in 1,302 files, 1,555 of them. They have an array of points and links like a mesh, the next and previous point at the root's +0x6C8 and +0x6D8, and at
+0x720 the points that are tied to a vertex of the cloth.

**Kind 3, hair and fur** (20,046 files). The root has 0x140 bytes and the rest is in the physical block. The root has the bounds of the strands' roots at
+0x30 and +0x40, up to three textures by name64 at +0x78, +0x80 and +0x88, the hashes of the bones at +0x98 and the parts at
+0xA8, 12 bytes each: u16 triangles, u16 strands, u24, u8 number, u32. The physical block starts with 0xC0 bytes. u16 +0x58 is how many strands (N), u16
+0x5A how many triangles (G) and u32 +0x5C how many points a strand has (P). The rest are offsets from its start, 0 for none:

| Offset at | Size | Meaning |
|---|---|---|
| +0x44 | N x P x 8 | the points, strand after strand from the root: half x, y, z and one not known |
| +0x40 | G x 6 | triangles of three strands. The game fills in the hair between them, a guess |
| +0x04 | N x 4 | a triangle that has the strand |
| +0x08 | N x 4 | half u, v |
| +0x10, +0x14 | N x 8 | 8 numbers of bones and 8 weights that add up to about 255 |
| +0x18, +0x1C | N x 12, N x 8 | two triangles of the head that the root sits on, and the weights in them |
| +0x30 | N x 2 | half: the length of the strand |
| +0x38 | N x P x 2 | half: the length of the strand, then of each piece |
| +0xAC | K x 12 | the last K strands follow three others: u16 strand and half weight. With 0x400 in u32 +0x50 it is the last K points: u24 point and u8 weight |

The vertices at +0x18 are not those of the head's drawable. They look like the numbers it had before its vertices were split for the
texture. A mesh solved from half of the female files puts the roots of the others within 1.4 mm (median). For the male ones that failed, 12.6 mm.
Bytes for each strand at +0x00, +0x0C, +0x24, +0x28, +0xB0, +0xB8 and +0xBC, for each point at +0x34 and +0x3C, and for each triangle at +0x48 and +0x4C
are not known.

**Kind 5, the shapes that cloth bumps into** (6,396 files, 21,206 shapes). An array of shapes at +0x28 and a map of a name to the numbers of shapes at
+0x38. A shape has 0x90 bytes: the centre, a rotation at +0x10, up to four bones with a weight at +0x28, three sizes at +0x50, flags and kind at
+0x5C (the low 5 bits), the half box at +0x60 and +0x70, and the kind that the game uses at +0x80. 18,302 are boxes, 90 spheres, 681 capsules along Y and 1,115
capsules with two radii. For the other kinds the box is right and the shape is a guess or not known.

**Kind 1, small rigs** (480 files, 3,484 bodies): tails, ears, mudguards and cables. The bodies are an array of points at the root's +0x28,
and +0x158 has 64 bytes for each with the hash of its bone at +0x24. Joints are at +0x178, 0x70 bytes: the least and the most
angle in radians at +0x00 and +0x10, the two bodies at +0x5C. The other ten tables are placed and not worked out.

**Kind 4, one solid box** (2 files, `gun_box` and `gun_box_l`): at +0x28 a record of 64 bytes with the centre, the rotation and 1 / mass, and at +0x38 its half
sizes. These two files are the other way round: u16 count, then u16 room.

Not known in any kind: which numbers say how stiff or how damped it is.

#### Types 101, 103 and 114 (ztsl, zfid, zcgc): a buffer

Type 103's root constructor 0x140CDF7B0 (from the place function 0x140CDF750) writes the object vtable
0x14633A540, passes +0x10 to 0x140CDF810, which fixes a pointer, and fixes +0x20, +0x30, +0x40 and +0x50.
Type 101's 0x14582EAE0 (from 0x14582EA60 through 0x14582EA80) writes 0x14633A6B0 and passes +0x10 to
0x140CDF810 alone. Type 114's 0x141621460 (from 0x141621400) writes 0x14655FCC8, fixes +0x10 and passes
the object there to 0x144EC5390, and fixes +0x18 when it is not null.

+0x10 points at an object laid out as the first fields of a texture header (Texture dictionaries): u32
+0x08 the number of elements, the low 12 bits of u16 +0x0C the bytes of an element, +0x18 a pointer to
the physical block, +0x28 a pointer. 0x144EC5390 reads it so (+0x08 and +0x0C at 0x144EC53CA to
0x144EC53D9, +0x28 at 0x144EC53A7) and writes the object vtable 0x1461E0360. From the data:

- type 103 (20 read; 6,758 of the 6,762 are in packs.rpf): the virtual block is 240 bytes
  (all 6,762), the object is at V+0x70, an element is 4 bytes, +0x18 points at P+0 and the elements'
  bytes rounded up to 16 are the physical block (20 of 20); +0x20 to +0x50 are null;
- type 101 (all 5, one archive of packs.rpf): the virtual block is 160 bytes, the object at V+0x20, and
  the same rule (5 of 5);
- type 114 (20 read; all 518 in two archives of packs.rpf): 18 have the object at V+0x30, 4 bytes an
  element, +0x18 at P+0 and the u64 +0x28 of the root equal to the elements' bytes; 2 have no physical
  block, +0x10 null and +0x18 pointing at V+0x30, where the u64 +0x28 of the root counts bytes that end
  before the page map (490 of the 518 have a physical block).

What the elements of type 114 are is in Types 95 and 114 below, and types 101 and 103 have parts of their own.

#### Face shapes (type 103) (zfid; src/faceshape.rs)

The shape of a face: an offset for each vertex of the head model that all faces share. All 6,762 entries of build
1.0.2.1 read. The buffer is the one above, with u32 +0x08 = 8 + 2 * vertices elements of 4 bytes. Its data:

| Offset | Type | Meaning |
|---|---|---|
| 0x00 | u32 | 1 in all: packed as below. The shader takes 0 for three floats an offset, which no file has |
| 0x04 | 3 floats | the lowest offset on each axis |
| 0x10 | 3 floats | the size of a step on each axis |
| 0x1C | u32 | 0 in all |
| 0x20 | u64 each | an offset: the first axis in bits 8 to 31, the second in bits 32 to 47 above bits 0 to 7, the third in bits 48 to 63 |

An offset is the lowest one plus the number times the step, in metres by its size: the largest of all is 0.181. The
axes are x, y and z of the model: the shader adds them to the position in that order. A name that ends in `_lod`, `_lod2` or
`_lod3` is a lower level of detail:

| Vertices | Entries |
|---|---|
| 8,983 | 1,597 |
| 8,988 | 283 |
| 7,934 | 1 |
| 2,958 (`_lod`) | 1,627 |
| 1,680 (`_lod2`) | 1,627 |
| 599 (`_lod3`) | 1,627 |

The offsets are not in the order of a head's vertices. The game hands the buffer to the shader of the faces' blend
shapes (0x144E3E410), and that shader takes the row from vertex stream 20 of the head it moves. There the stream has 16
bytes a vertex (format 0x03), eight u16:

| Offset | Meaning |
|---|---|
| +0x00, +0x04, +0x08, +0x0C | the bone numbers |
| +0x02 | the point of the head's graph that moves the vertex, from 1, or 0xFFFF for none ("The graph of a head" below) |
| +0x06 | the vertex's place from 1, one for all vertices at the same spot (6,686 places, 1,707 on `_lod`); 0xFFFF on the two lowest levels. Face normals (type 101) counts in it |
| +0x0A | the row of the `.zfid`, from 1 |
| +0x0E | 0xB600 |

201 of the most detailed heads (`+hi`) have such a stream, and in each of them the rows are 1 to the number of vertices, once each. The
other heads have 4 bytes in stream 20 and no row. Their order follows from the texture coordinates, which are the same in
all heads: vertices with the same streams 28, 29 and 30 have the same offset (7,154 different ones among 8,983 vertices), so
a head without rows takes them from a head that has them.

A head's position less its offset is a base face. Eight base faces serve all heads: grown men, grown women, old men, old
women, big men, big women, children and infants. With the order above, every head compared gives one of the eight, within
0.00002 m at each vertex: 1,577 of 1,577 with 8,983 vertices, 50 of 50 with 8,988, and 1,627 of 1,627 at each of the three
lower levels. Not compared: three heads whose model has another number of vertices than the rest (7,223 and 8,487), and the
faces without a head of the same name, about 250, most of them in `facial_identity.rpf`.

So a head with a changed shape no longer fits its `.zfid`: the offset of a vertex has to change by as much as the vertex
moved. Not tested in the game.

#### Face normals (type 101) (ztsl; src/faceshape.rs)

How the game makes the normals of a face again after it moved the vertices. All five entries of build 1.0.2.1 read. The
data of the buffer above is a row of 8 bytes for each place of the face, four u16 a, b, c and d. They are places too,
counted from 0 (u16 +0x06 of stream 20 above, less 1). The normal at the row's own place is the direction of
(b - a) x (d - c). Four entries have 6,686 rows, for the most detailed face, and `a_rig_1_lod1` has 1,707.

The normals made this way match the ones stored in the two player heads: the median cosine is 0.993 to 0.998, and it is over 0.9 at 90 to 95%
of the places. At about 1% the two point away from each other; why is not known.

#### Types 95 and 114 (zcg, zcgc)

A `.zcg` is a compute graph: a flat list of matrix commands. The `.zcgc` of the same name holds the numbers they use. Each
of the 518 entries of either type shares its name hash with an entry of the other type in its archive. For people the graphs
turn face animation into how far each point of the head moves. For animals they move joints that follow other joints.

| graphs | files | in | out |
|---|---|---|---|
| `a_rig_N`, `a_rig_N_lod1` | 35 | the controls of a face | the 128 strongest expressions, each a u32: weight 0 to 255 << 16, plus its number |
| `a_rig_N_expressions` | 30 | the same | the weight of every expression |
| all of facial_compute_graphs.rpf | 421 | the weights of the expressions, 0 to 1 | x, y and z of each point, in metres |
| four with no known name | 4 | the controls | as many values as the graph of a head gives |
| `crm_*` | 16 | joints and tracks of an animal | joints and tracks |
| `face_styles_*` | 12 | tracks and parameters | tracks and parameters |

Type 95's place function 0x141FCA920 places the root itself: the base constructor, the object vtable 0x14633CB40, +0x18
fixed, 16 bytes at +0x20 cleared.

| offset | in a `.zcg` (518 of 518) |
|---|---|
| +0x10, +0x14 | u32 bytes of the commands, twice |
| +0x18 | pointer to them, always V+0x60 |
| +0x20 | 16 bytes of 0 |
| +0x30 | u32 bytes the graph keeps from one frame to the next. 0, but for face_styles_damage and face_styles_personality |
| +0x34 | u32 bytes of scratch memory |
| +0x38, +0x3C | u32 bytes of input, and that rounded up to 16 |
| +0x40, +0x44 | u32 bytes of output, and that rounded up to 16 (11 have 16 or more on top; why is not known) |
| +0x48 | u64 hash, the same as in the `.zcgc`. What it is a hash of is not known |
| +0x50, +0x52 | u16 type of the input and the output: 7 half float, 8 u32 (the output of the 35 `a_rig_N`) |

| offset | in a `.zcgc` (518 of 518) |
|---|---|
| +0x10 | pointer to the buffer object (above), whose constants start the physical block, in 490; else 0 |
| +0x18 | pointer to the constants in the virtual block, in the other 28; else 0 |
| +0x20 | u64 hash, the same as in the `.zcg` |
| +0x28 | u32 bytes of the constants |

The constants have no table. Only the commands say what lies where. Most are matrices of half floats, and the rest are lists of
u32 and formula programs.

A command is u8 operation, u8 batch, u16 0 and then u32 words, w1 the first. The batch never goes down, and commands of one
batch do not wait for each other. The list ends with `00 FF 00 00`. A place is a u32: the low 3 bits pick the buffer (0 and 1 input, 2
constants, 3 scratch, 4 kept, 5 output) and the rest is a byte offset in it. w1 is always where the result goes. The files use
these operations, and the game knows more. The names are vicerpf's:

| number | name | bytes | words |
|---|---|---|---|
| 0x01 | zero | 0x10 | w3 count |
| 0x06, 0x08, 0x0A, 0x39 | sigmoid, relu, silu, copy | 0x10 | w2 from, w3 count |
| 0x0B | clamp | 0x18 | w2 from, w3 count, w4 low and w5 high (f32) |
| 0x0C | to_bytes | 0x18 | as clamp; what lies between low and high becomes a u8 |
| 0x0E | largest | 0x18 | w2 from (u8), w3 0x200 bytes to count in, w4 the count and, in the high 16 bits, how many to keep, w5 the smallest value taken |
| 0x11, 0x12, 0x13, 0x5D, 0x5F | add, subtract, multiply, add, multiply | 0x14 | w2 a, w3 b, w4 count |
| 0x19 to 0x1C | add, subtract, multiply, divide with one side repeated | 0x3C | w2 a, w3 b, w4 to w7 strides of a, w8 to w11 strides of b, five u16 sizes at +0x30, u8 +0x3A: 1 a has one value a row, 2 b has |
| 0x20 | sum | 0x1C | w2 from, w3 how many are summed, w4 outer count, w5 its stride, w6 inner count |
| 0x2E | matrix | 0x60 | w2 x [rows, inner], w3 matrix [inner, columns], w4 rows, w5 inner, w6 columns |
| 0x2F | matrix_turned | 0x9C | the same, with the matrix stored as [columns, inner] |
| 0x30 | matrix_plus | 0x64 | w2 what is added, w3 x, w4 matrix, w5 rows, w6 inner, w7 columns |
| 0x35 | join | 0x18 + 4 * (2 * m + rank) | w2 m (low 8 bits), w3 rank (low 4 bits) and axis, then from w6 m places, the sizes of the result, and the m sizes along the axis |
| 0x36 | cut | 0xA0 | w2 from, w24 rank, w25 sizes, w30 sizes of the cut, w35 where it starts |
| 0x3C | gather | 0x64 | w2 from, w3 list of u32, w4 rank, w5 sizes, w10 and w11 the same of the list, w16 and w17 of the result, w22 axis |
| 0x3D | scatter | 0x50 | w2 base, w3 list of u32, w4 values, w5 rank, w6 sizes, w11 and w12 the same of the values, w17 axis, w18 count, w19 total |
| 0x43, 0x44 | place, place_add | 0x18 | w2 from, w3 first value of the result, w4 first value taken, w5 count; 0x44 adds |
| 0x45, 0x46 | weighted_sum, weighted_sum_add | 0x10 + 4 * m | w2 m (low 8 bits), w3 count, m places, the last one the weights; 0x46 takes its first with weight 1 |
| 0x4E | formula | 0x18 | w2 inputs, w3 numbers, w4 program, w5 memory |
| 0x5A | range_sum | 0x2C | w3 x, w4 its start, w5 low, w6 its start, w7 high, w8 its start, w9 lengths, w10 count: each result is the sum of the x that lie between a low and a high |
| 0x5B, 0x5C | segment_gather, segment_product | 0x24 | w2 value of the result, w3 from, w5 index, w6 start, w7 length, w8 count |

**The graph of a head.** All 421 use nine of these: zero, clamp, matrix, matrix_turned, join, cut, gather, place and place_add. After the clamp to
0 to 1 they are all sums, so the result is one fixed shape for each expression, times its weight. With nothing put in
nothing moves (421 of 421). 205 graphs move 5,154 points, 204 (`_lod1`) 1,287, 11 4,675 and one 6,266. src/graph.rs works them out.
The commands work on 16 bytes at a time: a graph with 407 inputs clamps 408, so each buffer goes on to the next whole 16 bytes.

A head finds its graph through its setup, the `.zfc` of the same name in face_engine.rpf (type 93, a PSIN). Field 0xA280E9BD
is the joaat of the graph's name: the first one is for the most detailed level (`+hi`), the second, under 0x7329392D, for the
next one. All 421 of these in the 211 setups name a graph the game has. A vertex takes the point its stream 20 gives at +0x02,
less one. The offset is in metres in the head's own axes. 201 heads have a setup and such numbers, one of
them (`u_m_m_clint_head_mr1_cau_000_m_full`) only for `+hi`. On all 401 levels every number is a point of the graph. The lowest level (`+lo`) has none. Clothes and badges can have 16 bytes in stream 20
too, but they have no setup and there the numbers mean something else. `convert --face` writes the shapes as shape keys (src/face.rs).

#### Types 77 and 86 (zjd, zfd): dictionaries

The root constructors 0x141C84AC0 (type 77, from the place function 0x145966D60 through 0x145966D80) and
0x141B14380 (type 86, from 0x14583ECE0 through 0x14583ED00) write the object vtables 0x1461D07E0 and
0x1461D0380, fix +0x20, pass +0x30 to 0x145CA7AC0 and each of the u16 +0x38 pointers there to 0x14546A680
(77) or 0x14157D2A0 (86): the shape of a texture dictionary (Type 16 above). In all 3 and all 11
(anim.rpf): the u64 +0x18 is 1, +0x20 points at u16 +0x28 hashes in ascending order, as many as the
pointers, and every pointer leads into the virtual block.

**Type 77, joint limits.** A set says how far joints of a ped may turn and swing. The 3 files hold 14 sets (`default`,
`defaultanklehighheel` and so on for people, `dog` and `horse`) with 180 limits. A name hash is the joaat of the set's name (14 of 14).

| offset | in a set (0x70 bytes) |
|---|---|
| +0x10 | u32 1 |
| +0x18 | swing and twist limits: u32 room, u32 count, pointer |
| +0x28, +0x38, +0x48 | the same for angle, translation and scale limits. Empty in every file |
| +0x58 | the name: 16 bytes as in type 86 below |
| +0x68 | u32 checksum of the limits. Two sets with the same limits have the same one. How it is worked out is not known, so vicerpf does not write these files |

| offset | in a limit (0x90 bytes) |
|---|---|
| +0x00 | quaternion the limit is measured from. No turn (0, 0, 0, 1) in all 180 |
| +0x10, +0x14 | f32 least and most twist, in radians |
| +0x18 | room for 8 points of 3 f32: least twist, most twist, most swing. The ones not in use are 0 |
| +0x78 | u32 points in use: 1 in 92, 4 in 76, 8 in 8 and none in 4. Which direction each is for is not known |
| +0x7C | u8 mode, 4 in 176 and 0 in 4. Not known |
| +0x7D | u8 axis of the twist: 0 x, 1 y, 2 z |
| +0x7E | bool, 0 in all |
| +0x80 | u32 bone |

**Type 86, frame filters.** A filter says how much each bone counts when the game blends one animation into
another. The 11 files hold 311 filters with 16,443 entries. A name hash is the joaat of the filter's name, without the
`pack:/` before it and the `.iff` after it (311 of 311).

| offset | in a filter (0x40 bytes) |
|---|---|
| +0x08 | u32 1 |
| +0x0C | u32 signature |
| +0x10 | u32 14, the type |
| +0x18 | the name, `pack:/<name>.iff`: a pointer, u16 length, u16 length + 1 |
| +0x28 | pointer to the entries, 0 if there are none; u16 count at +0x30, repeated at +0x32 |

| offset | in an entry (0x30 bytes) |
|---|---|
| +0x00 | u32 bone (joaat of the lowercase name), 0xFFFFFFFF for any |
| +0x04 | f32 weight |
| +0x08 | a text: the bones by name, with `*` at its end for any end |
| +0x18 | a text of the same form: which of the bones below count. Empty in every file |
| +0x28 | u32 kind of track (Clips, below), 0 for any |
| +0x2C | flags: 1 the bones are picked by the text at +0x08, 2 the bones below them count too, 4 they themselves do not (in no file) |

A text is 16 bytes: a pointer and u16 length, or up to 15 letters in place with 0x80 + the length in the last byte. An
empty one is all zero. Only two entries have one, both `SKEL_*` in one filter of player.zfd.

What no entry takes has weight 0. If every entry has a bone, a kind and no flags, the game searches by halves, so the entries
are in order of kind and then bone (256 of 256 such filters). In the other 55 the first entry that fits wins, and
they are in an order of their own. The weights are from 0 to 1, but for 4, 6 and 1000.

The signature is a CRC32 (the zlib one) over all entries in file order, each as its two texts, the weight, the bone, the flags
byte and the kind. This gives the stored number for all 311.

#### Type 99 (zcps)

The place function 0x141855600 places the root itself: the base constructor, the object vtable
0x1465602F0, and two records of 0xD0 bytes, at +0x18 and +0xE8, each passed to 0x141855690, which fixes
its pointers +0x08, +0x18, +0x28 and every 16 bytes from +0x48 to +0xC8. In the 20 read (all 98 are in
one archive of packs.rpf) the u32s +0x10 and +0x14 hold one value (20 of 20), each of the 24 pointers is
null or points into the virtual block (480 of 480), and the first record's +0x08, +0x18 and +0x28 are
set in all 20.

A scheme says which track, joint or parameter goes into which value of a compute graph (Types 95 and 114 above). +0x10 is the joaat
of its own name. The record at +0x18 is for the graph's inputs and the one at +0xE8 for its outputs, which is empty in 71 files.
An array is u32 count, the same count again and a pointer:

| offset | in a record |
|---|---|
| +0x00 | tracks: u32 joaat of the name, u32 kind |
| +0x10 | u16 the graph's values for them, all in one list |
| +0x20 | u8 how many of those a track has, 1 to 3 |
| +0x30 | four u32: 0, then how many tracks have 1, 2 and 3 values |
| +0x40 | joints: u32 joaat of the name, u32 kind, the joaat of `bonerotation`, `bonetranslation` or `bonescale` |
| +0x50 | u16 the graph's values for them |
| +0x60 | u16 where a joint's values start in that list |
| +0x70 | u8 axes of a joint: 1 x, 2 y, 4 z. With 0x80 the value is added to the pose the ped stands in |
| +0x80 | parameters: u32 joaat of the name, u32 kind |
| +0x90, +0xA0 | u16 the graph's value for each, and u8 its type, 5 (one float) in all |
| +0xB0, +0xC0 | u16 the graph's value and u8 which special value goes in it: 0 is the time of a frame |

Every value of the graph is there once (98 of 98). The names of the controls and of the expressions are not known.

#### Type 72 (zpt)

The place function 0x1429816E0 jumps to 0x141038990, which calls the root constructor 0x1410389F0
(0x141038A00): the object vtable 0x1466D1698; +0x10 passed to 0x144E774D0; +0x20, +0x28, +0x30 and +0x38
to 0x141038B20, 0x141038CC0, 0x1410390A0 and 0x141039470; buckets at +0x40 and +0x58 (u32 +0x48 and
+0x60 of them), each a chain of nodes linked through +0x10. Of the 226 entries 147 are in data.rpf, 77 in
story000.rpf and 2 elsewhere. In the 20 read +0x10 to +0x38 point into the virtual block (20 of 20), and
u32 +0x48 is 0 in 14, 29 in 5 and 11 in 1, and u32 +0x60 is 0 in 14 and 11 in 6. Over all 226, +0x48
is 0 in 154, 11 in 43, 29 in 22, 53 in 4, 103 in 2 and 211 in 1, and +0x60 is 0 in 180, 11 in 43 and 29
in 3, so the bucket counts are not fixed. The four objects and the physical block (223
of the 226 have one) are not decoded.

#### Vehicle stickers and liveries

vehicle_metadata.rpf's `_common/stickers.zmt` (8,424 records on Xbox 1.0.2.1) and `_common/liverys.zmt` (5,141) are
PSO data. A sticker record (`_0xED9CF5DF`) has a `name` (a 32-bit hash: no string of the package and no text label
gives it) and three 64-bit fields that are texture store keys (`_0x3950A760`, `_0xAA79DF8A`, `_0xB35F9888`: 8,164,
616 and 218 of them are textures of the vehicle stores). `convert`'s XML writes such a field as its bytes in file
order, low first, so `2118404f0f579598` is the key 0x9895570F4F401821. Every other file of the archive names the
records it uses by their 32-bit name: a vehicle's folder (`jet/vehicleinfostr.zmt`) or a category file of `_common`
(`rims_stickers_centercaps.zmt`); `common_vehicle.zmt` and `lights_and_vehicleinfo.zmt` name those of every vehicle.
Of the 10,390 textures of the two loose vehicle stores, models name few (9 in vehicles_flyers.rpf), and the sticker
records 6,770. `vicerpf names textures` labels a texture by the owners that name its record (src/texlabels.rs).

#### Type 89 (zscript)

The place function 0x142994AA0 calls 0x143E091C0: the base constructor 0x14209E200, the object vtable
0x14654FD08, then +0x30 (u32 +0x2C records of 0x88 bytes, each passed to 0x14558EA70), +0x40 (u32 +0x3C
records of 16 bytes, the first u64 of each a pointer), the pointers +0x50, +0x60, +0x70, +0x80, +0x90,
+0x98, +0xA0, +0xA8, +0xB0, +0xE8, +0xF0, +0x100, +0x148 and +0x170, +0x108 through 0x143E09340; it
clears bit 6 of the byte +0x110 and calls 0x143E09470. In the 20 read (745 of the 746 are in
story000_script.rpf, 1 in script.rpf): the u32s +0x14 = 1, +0x18 = 0x6F, +0x1C = 0xEADBCE67 and +0x20 =
0x5936CAB2 (20 of 20), and before each count a u32 equal to it (+0x28 and +0x2C, +0x38 and +0x3C, +0x48
and +0x4C, +0x58 and +0x5C: 20 of 20). The records are not decoded.

The code (src/script.rs; `convert` writes `<entry>.asm`, a listing):

- +0x10 the program's hash, +0xE8 a pointer to the code, +0xF8 its size, +0xF0 a pointer to the data
  (switch tables, string objects), +0x144 and +0x148 the imported programs, 24 bytes each with the
  program's hash at +8 (the first is the program itself). Pointers are 0x50000000 + the file offset.
- An instruction is a u16 opcode and its operands. When bit 0 of +0x111 is set (coded), the opcode is the
  u16 times 0x3315 (the interpreter 0x143DE2550 at its dispatch 0x143DE2671; its jump table 0x146553900
  has 530 cases), and operand byte i is `(b ^ key[i]) * 0x6D`. The 16 keys are at 0x146178EE0 (85 94 A7
  B6 C1 D0 E3 F2 0D 1C 2F 3E 49 58 6B 7A), the multiplier at 0x14615957C.
- Lengths: the package uses 438 opcodes. For 381 the files fix the length: the walk of the 745 story
  programs with any other length hits an opcode past 529 or runs past the code. The other 57 come from the
  interpreter's cases: each case moves the code pointer past its operands (`inc rsi` is a length of 3,
  `add rsi, 5` of 7, a branch not taken adds 4). 63 more lengths come from their cases. 29 opcodes are
  not known; none is in the package.
- A branch goes to its own offset + 2 + an i32 (an i8 for opcodes 157, 160 and 163). A switch (158) has a
  count and a data offset: an i32 per case there, from the switch's offset + 2. A call (133) names a
  module (0 itself, else an import) and a code offset. A native call (139) gives the handler's address
  in the executable (an RVA) and two u8s.
- All 746 programs list: 32,703,447 instructions and 1,310,990 native calls, every one named from
  ViceHook's native table (`VICERPF_NATIVES`), in 16 seconds (`script::tests::every_script_program_lists`).
- Where these came from: ScriptHook VI (GPL-3.0) first gave the codec and a length table to this
  project's own research. Every value vicerpf uses was then taken again from the executable or the
  files, as above. The opcode names are this project's, from what each case does.

The decompiled text (src/decompile.rs; `convert` writes `<entry>.c`, `vicerpf script` one program):

- More of the header: +0x2C the count of type records and +0x30 a pointer to them (0x88 bytes each); an
  import's +16 is its first type token and +20 the token after its last (a program's own types are tokens 0
  to the count). A token with bit 31 set is a builtin type.
- A type record: +0x10 its 64-bit hash, +0x20 the token of its base type (0xFFFFFFFF none), +0x58 a pointer
  to its vtable and +0x7E (u16) its count, +0x60 a pointer to its interface map and +0x80 (u16) its count,
  +0x70 (u16) its instance size. A vtable entry is two u32s: a code offset and where it is (0 this program,
  n import n, 0xFF a builtin, 0xFFFFFFFF abstract). An interface map entry is the interface's token and the
  first vtable slot of its methods.
- The VM's stack is 8-byte cells. Each opcode's stack effect was read from its interpreter case (the change
  of the stack top, the u64 at [rbp+0x90], on every path of the case): a number, or one in its operands
  (`ldlocs b0, b1` pushes b1 cells). Five take their type's size (+0x70): store a struct through an address,
  load one, box, unbox, and a conversion. `newstruct T, n` makes an object and puts two references to it under
  the top n-1 cells (one goes to its constructor); `reserve b0, b1` puts a zeroed temporary of b0 cells and a
  pointer to it under the top b1-1 cells. Field loads and stores of an object (`ldfld`, `stfld`, `ldthis`) add 8
  to their offset (the object's header), loads and stores through a pointer (`ldind`, `stind`) don't.
- A function starts at an `enter` (its argument count is the high nibble of its first operand byte, for
  398 the byte), where it is called, taken by `ldftn` or put in a vtable, or after a return that no branch of
  its function reaches (no args and no locals: a type's initializer). `enter` doesn't move the stack: the
  arguments stay on the caller's, and a return puts the top back where they began, so a call is its result
  cells less its argument cells.
- A virtual call (135-137) takes the result count every method it can reach agrees on: the type's slot,
  the same slot of every type derived from it, and for an interface each implementing type's slot at its map's
  first slot plus the call's. What no instruction states is solved over the package: the result cells of a
  slot no code fills (the engine's), a builtin method's whole effect (138, the method and type bytes), the
  default value of a builtin type (98, one cell for type 1), and an element of an array of structs (387, per
  site). In a function with one such shape open, two paths that meet fix it, and a return votes for it; then
  the next round sees more functions. 7,029 shapes are solved this way, in 4 seconds.
- Compares 201-232: `==` (201-204), `>` (205-210), `<` (211-216), `!=` (217-220), `>=` (221-226), `<=`
  (227-232), each for i32, unsigned, i64, unsigned i64, float and double (`==` and `!=` without unsigned).
  The 2-cell forms (a 16-byte vector) 473-503 load, store, add, subtract, multiply, dot, lerp, normalize and
  build vectors. Float math: 310 x*x, 314 sin, 316 cos (a rotation matrix's `m[1][1] = cos`, `m[1][2] = sin`,
  `m[2][1] = -sin`), 331 round, 332 floor, 333 ceil, 336 clamp, 337 lerp, 340 sign.
- Structure: blocks from the branches and switch tables; dominators for loops (a back edge goes to a block
  that dominates its source), post-dominators for where an `if` or a `switch` joins; a switch's own range
  check is folded into it, `a && b` and `a || b` are merged, and a short block that ends the function is
  repeated where a jump would go to it. What doesn't nest is a `goto`. Every block reached from the entry
  is placed, or the function stays a listing.

#### Effect databases (fxdb)

Two plain files in shaders.rpf: shaders/v2/fxdb/sga_xbsx_final.fxdb (271,048,467 bytes) and
sga_xbsx_final_init.fxdb (3,086,891 bytes). They start with `SGD5`. The reader is 0x142499630; it also
takes `SGD4`, which has no stamp. All numbers are little endian. [guess] marks what the files and the
reader do not settle. The code is src/fxdb.rs; `convert` writes `<entry>.json`.

- File: `SGD5`, a u64 stamp (not checked), u32 n shared descriptor groups (u32 size and bytes each),
  the shared parameter table (u32 size, bytes), six shader arrays (u32 count, shaders), u32 n effects,
  then 5 bytes the game does not read (`01 00 00 00 00` in both files).
- The arrays are VS (final also keeps "MS" names there), PS, GS (by its names only), two empty ones
  (hull and domain [guess]) and CS. The order is that of the six reader calls.
- Shader (0x14247F590): u8 name length with the NUL, the name, u8 version (50 to 66, shader model
  times 10 [guess]), u32 size and the payload, u64 hash (the key of the game's dedup table), 0x90 bytes
  of reflection, u32 n and n bytes. The payload is u32 0xDDCE7, u32 its size, u32 the inflated size and
  a raw deflate stream: a DXBC container (SFI0 ISG1 OSG1 PSV0 HASH DXIL PRIV). Its PSV0 chunk lists the
  bindings: type (1 sampler, 2 CBV, 3 SRV, 4 raw SRV, 5 structured SRV, 6 UAV, 7 raw UAV, 8 structured
  UAV), space, lower and upper register, and the DXIL resource kind. Resource names are stripped.
- Effect (0x14247B6C0, read from 0x14247B760): u8 name length and the name, u32 memory size (not the
  bytes in the file), six stage lists (u32 n, n u32 indexes into that stage's array), 0x48 and 8 bytes,
  four state tables of 16, 24, 68 and 36-byte records (u32 n each), u32 n techniques, u32 n passes of 24
  bytes, u32 n pass binding words, u32 X (0 or 0x80000000 in both files, else X bytes follow), the
  parameter table (u32 size, bytes), a block (u32 size, bytes), u32 W, W & 0xFFFFFF descriptor groups
  (u32 size and a group, or 0x80000000 and the u32 key of a shared group), and the names block (u32
  size, NUL-separated technique and pass names).
- Technique (u32): bits 0-14 the name's offset in the names block, bits 15-23 the first pass, bits 24-31 the
  pass count. Read so, the techniques' passes follow each other from the first to the last in every effect of
  both files (`fxdb::tests::both_fxdb_entries_read`).
- Pass (24 bytes): bytes 0-5 the 1-based place in the effect's stage list for VS, PS, GS, the two empty
  stages and CS (0 none); 6-8 indexes into state tables 1-3, used when byte 10 has bit 0, 1 or 2; 14-15
  the name's offset; 18-21 up to four descriptor groups (0xFF none). State tables 1-3 are rasterizer,
  depth-stencil and blend [guess]; passes do not use table 4.
- Parameter table: u16 resources, u16 variables, u16 0, u16 the table size & 0xFFFF, then 24-byte
  records, then a pool of sampler names that starts with a NUL. A record: u8 type, u8 sub, u16 index,
  u16 count, u16 var offset, u32 name offset, u32 size, u32 joaat of the lower-case name, u32 a second
  hash (equal to the first in 118,568 of 121,285 records).
  - Type 0x23 is a sampler: the name offset counts from the record, the index is the static sampler
    slot. All 46,462 sampler names hash to their record's hash.
  - Type 0x30 is a constant buffer: the index is the register, the size is in bytes, count & 0x3FFF
    is the number of variables, and they start var offset bytes after the record.
  - Others are textures and buffers, the index their register. Type/sub to kind, from the PSV0
    bindings of each effect's shaders: 02/0 Texture1D, 02/1 Texture2D, 02/3 Texture3D, 42/1
    Texture2DArray, 01/4 typed buffer, 05/4 structured buffer, 07/4 byte-address buffer, 14/4 RW typed
    buffer, 16/4 RW structured buffer, 18/4 RW byte-address buffer, 1C/1 RWTexture2D, 1C/3
    RWTexture3D, 5C/1 RWTexture2DArray, 02/2 Texture2DMS [guess]. Bit 7 of the type is a flag ("bound
    in space 0" [guess]); the JSON shows it as `(hi)`.
  - A variable: u8 type, u16 array count at +2 (0 not an array), u32 byte offset at +4, the hash at
    +16. Types 9 float, 10 float2, 11 float3, 12 float4 and 14 float4x4 fit the gaps to the next
    variable exactly; 1, 5 (4 bytes) and 6 (8 bytes) are guesses, and the JSON marks them with `?`.
- Descriptor group: u64 id, u8 n, 7 flag bytes, a u32 at +16 (a shared group's key), then n records of
  u32 hash, u8 class, u8 sub, u16 slot. The hash names a parameter record. `convert` does not write
  the groups.
- Counts: init has 22 effects, 1,699 shaders, 1,099 techniques, 1,262 passes and 947 parameter records
  of its own; final has 910, 24,804, 23,938, 27,536 and 120,786. Both read in 0.9 s
  (`fxdb::tests::both_fxdb_entries_read`), every shader payload inflated.

Not known: the shader's 0x90 bytes and its extra bytes, the effect's 0x48 and 8-byte blocks and the
block after its parameter table, the state table fields, the pass binding words, pass bytes 9, 11 and
16-17, the second hash where it differs, the group flag bytes, the stamp and the footer. The names of
textures, buffers and constant buffer variables are not in the file; `convert` names those the
executable's strings hash to (454 of 18,991 texture and buffer records in final) and writes the rest
as 0x and the hash.

#### Type 96 (zasd; src/zasd.rs)

One file, 2,702,384 bytes, in script.rpf. The place function 0x145AD02B0 builds the object in place at
the file's start (0x145AD0330: 0x145AD0360 writes the object vtable 0x14655E520), then 0x141D2D910: when
the u32 +0x10 is 0 (else `int3`, 0x141D2D9B0) it adds the object's address to each of u32 +0x14 u64
values from +0x28, so that offsets become pointers. In the file +0x10 is 0 and +0x14 is 30,683, and the
offsets ascend from 0x3BF00, where their table ends, to 0x293C00.

The file holds saved script objects. Each offset is an element, and the elements follow each other to the end of the file,
each filled up with zeros to 16 bytes:

| Offset | Meaning |
|---|---|
| 0x00 | u32 the joaat of its name for a root, 0 for the rest |
| 0x04 | u16 0 |
| 0x06 | u16 0 to 8 or 0xFFFF on roots, 0 on the rest. Not known. |
| 0x08 | u32 the hash of its type, or 0x14 for an array |
| 0x0C | u32 0 |
| 0x10 | an object: its fields |
| 0x10 | an array: u32 count, u32 the same count, u32 the bytes of an item, u32 0x10000 when the items are references, u64 0, u32 the type of an item, u32 0, then the items |

A reference is a u32, the offset of an element plus 8, and the u32 0x71717171. It lies on 8 bytes. The file has 30,200 of them,
each to another element, and none to one of the 483 roots. So each root is a tree of its own.

375 roots have the type 0xC48AB516 and are the vehicles' sets. 294 of their names are known, like `sedna` and `airbus`. The first field
is the name of a parent set. Below it are the drivers, like how far a door is open, and the joints each one moves, with keys of
type 0xB066759F: f32 the driver's value from 0 to 1, then 4 floats.

The file has no names or types for the fields. `convert` writes a field as a number when all its values in the file fit one.
Not known: the u16 at +6 and what the other 22 types of root are for.

#### Types 64, 104 and 105 (mrf, zmsk, zhdat): files the store reads from memory

The three place functions (0x1423C74A0, 0x1423CBA60, 0x14264E210; one shape) call the store's slot
+0x110, which for these stores is 0x1414E7E60: it makes a name for the data in memory (0x1414E7EB0, from
its address and size) and passes it to the store's slot +0x118 (0x1414E7FA0, 0x1414E8130, 0x1414E7F30),
which allocates an object and reads it from that name (0x1414E8550, 0x1414E82A0, 0x1414E8030). The place
function then files the object under the entry's slot (the low 22 bits of the request word) in an
open-addressed table at store +0xC8 (its size at +0xC8, its count at +0xCC, 16-byte records from
`[store + 0xD0]`, the slot in a record's low 22 bits and the object at +0x08), the place found by
MurmurHash3's 32-bit finalizer of the slot (0x1423C75D6 to 0x1423C75F3); type 14's store files its
entries at +0xC8 too (Type 14 above).

- Type 64 (all 443: 324 in anim.rpf, 119 in story000.rpf; 114 to 71,099 bytes): 0x1414E8550 reads eight
  u32 (0x142111C10) and wants `MoVE`, 19, and 0 at +0x08 and at +0x10 (0x1414E859C to 0x1414E85C3); it
  keeps +0x14 and allocates +0x18 + +0x1C - 12 bytes, then reads counts and arrays of u32 from +0x20. The
  20 read have the four values. What is in it: Animation network (type 64), below.
- Type 104 (all 1,476 in one archive of levels.rpf; 32 to 32,766 bytes): 0x1414E8340 reads 8 bytes; the
  byte +0x02 is the number of parts (1 to 4), and bit 0 of the byte +0x00 picks the part reader
  (0x1414E8470, else 0x142985B40). 0x1414E8470 reads 24 bytes, then (u16 +0x0A - u16 +0x08) records of
  16 bytes and u32 +0x14 u16 values. The 20 read begin `01 00 01 02 80 00 80 00` (one part, read by
  0x1414E8470) and their parts end where the file ends (20 of 20); 15 have an empty part (32 bytes in
  all). What they hold: Surface mask (type 104), below.
- Type 105 (all 1,476 in one archive of levels.rpf, 8,748 bytes each): 0x1414E81A0 reads a header of
  0x2C bytes, then u32 +0x28 bytes: u16 +0x0C and +0x0E a grid's width and height, the floats +0x10 to
  +0x18 a box's minimum and +0x1C to +0x24 its maximum, from which it computes a cell's size; when bit 0
  of the u32 +0x08 is set it splits the data into u16 +0x0E records of 8 bytes and two halves of the rest.
  In the 20 read: `PAMH` at +0x00 (the reader does not test it), a 64 x 64 grid, a box 512 by 512 (8 a
  cell) from -302 to 404 in height, +0x28 = 8,704 = 64 x 8 + 2 x 4,096, bit 0 set; +0x04 to +0x0B hold
  a byte 1 and characters. The records and the two halves: World data on a tile, Height map, below.

#### Animation network (type 64) (mrf; src/movenet.rs)

Which clips a ped plays, how they blend and what makes it go from one to the next. All 443 files of build 1.0.2.1 (18,995
nodes) go to JSON and back to the same bytes. The layout is from the game's readers (the file 0x1414E8550, the nodes 0x140D01E60 with
a table by type at 0x149E470F8) and from the files. What a part is for is from the files alone where it says so,
and no edited one was tried in the game. The exact order of every record is in src/movenet.rs. All of it is little endian with no padding.

- File: `MoVE`, u32 19, three u32 0, u32 name (joaat of the file's name without extension, in all 391 whose name is
  known), u32 A, u32 0. A count and that many request hashes, a count and that many flag hashes, one u32 not known.
  A count and {u32 hash, u8 kind} for each dictionary it uses (0 clip dictionary, 1 clip set, 2 filter dictionary, 3 and 4
  the first two again for a node 0C, 7 not known). u8, u8, u32, u32 (0 in 435 files). The nodes, A - 12 - 4 x (requests +
  flags) bytes, to the end of the file.
- Node: u16 type, u16 id, u32 name hash, then what its type has. A link to another node is an i32 counted from the link itself.
  Each one ends at the start of a node, no node has two that lead to it, and the first node is the root.
- An optional field has two bits in the node's flags: 0 not there, 1 its value, 2 one u32, the hash of the parameter that
  gives the value while the game runs. 3 is in no file.
- 01 (817) is a state machine: a link to its first state, its states {u32 name hash, link}, its transitions and its edges, which seem to
  pick the state it begins in. 03 (777) is the same for motion, with links to nodes that feed it and no transitions.
  16 (4,716) is a state: a link to its top node, its own transitions, and a wiring record for each node in it that takes
  parameters, gives them or raises events. It also has a count of its nodes: the ones its top node leads to, without the states of
  a machine among them. A 02 is not counted and its id is 0. The others have the ids 0, 1, 2 and so on in the order of the file, and the
  wiring names a node by that id. That holds in all 4,716. A state's own id is its place in its machine's list, in all 4,655 that are in one. The offset to the transitions of a 01 that has none is right in 271 files' nodes
  and 0 in 435, with no rule found.
- Transition, 0x4C bytes and its conditions: flags (bits 6 to 9 the number of conditions), name at +0x0C, its size at +0x10,
  the length of the blend at +0x1C (0.25 in 1,900 of 3,966, so it looks like seconds), a parameter for that at +0x20, a filter at +0x24, a link to
  the state it goes to at +0x48. Edge: u16 size, u8 number of conditions, u8, link, conditions.
- Condition: u16 type, u16, then 1 to 4 words. 2 a request (all 1,238 are in the file's list), 3 a flag (all 2,355 are), 4
  an event, 5 to 8 a parameter against a number (which is less and which is more is not known), 0 and 1 a parameter and a range,
  12 a parameter that is on or off, 14 a parameter that is a name.
- 0B (4,335) plays a clip: where it comes from (1 a clip dictionary, 2 a clip set, 0 the default), the hashes of the
  dictionary and the clip, its phase, its rate and five fields not known. 0C (221) plays a set of clips.
- 04 (870) blends two nodes and 0A (620) many, with a weight and a filter. 05 (235) seems to add one to the other. 06 (924) filters,
  13 (402) merges two, 02 (2,186) is an input, 10 (404) names another node of the file, 19 (86) and 1B (46) run another network.
- 09 (562) and 1C (216) are nodes of a class, 27 and 42 of them. A class has a list of parameter types in the
  executable, which says how many words each one takes: the tables in src/movenet.rs.

#### Particle effects (type 72) (zpt; src/particles.rs)

Smoke, sparks, splashes and the rest. All 226 files of build 1.0.2.1 read, and every byte that is not zero belongs to an object the
reader knows. They hold 3,487 effects with 13,747 events, 11,314 emitters and 10,521 particles. The layout is from
the game's constructors and from the files. No edited one was tried in the game. What a curve is for is a guess from
its values wherever it says so. An array is a pointer, u16 count, u16 room and u32 0. A text is a pointer to a string that ends with 0.

- Root, 0x70 bytes (0x141038A00): name at +0x10, a table at +0x20 that is the same in all files (the order of the baked
  curves, below), dictionaries of effects at +0x28, emitters at +0x30 and particles at +0x38, and two hash maps at +0x40 and +0x58,
  whose hashes are not known. A dictionary is 0x40 bytes: at +0x20 the sorted joaat of each name, at +0x30 the pointers in that order.
- Effect, 0x240 bytes (0x141038F90): name +0x20, events +0x38, evolutions +0x48, loops +0x50 (-1 for ever), five curves
  from +0xC0, 0x40 bytes apart. +0x78 and +0x7C look like the least and the most seconds it lasts, a guess.
- Event, 0x88 bytes (0x140986450): one emitter and one particle that work together. Start and end at +0x10 and +0x14, as a
  part of the effect's time, the names at +0x40 and +0x48, the two objects at +0x50 and +0x58, evolutions at +0x30. +0x60 has data for evolutions and
  a texture, `evoTexture`, at its +0x80 (below).
- Emitter, 0x300 bytes (0x141039370): name +0x20, up to three domains at +0x30, ten curves from +0x48. Guesses from their
  values: 0x61C50318 how many a second, 0xE00E5025 how many for a distance, 0x9FC4652B seconds each one lives, 0xC9FE6ABB
  speed, 0x4AF0FFA1 size in percent.
- Domain, 0x1B0 bytes (0x1409CD4E0): a shape that particles start in or go to, with six curves from +0x08, u32 slot at
  +0x188 and u32 kind 0 to 4 at +0x18C. Kind 4 is a mesh and has 0x18 bytes more, with the mesh's name at +0x1B0.
- Curve, 0x40 bytes (0x140AEB560): keys at +0x08, u32 id at +0x28, u32 at +0x2C, flags at +0x30. Key, 0x20 bytes: f32 time from 0 to 1, f32 1 / (time
  since the key before), u64 0, four f32. The game has no string for any id, so they stay hashes.
- Evolutions, 0x38 bytes (0x1405DED00): names that the game's code gives a number for, such as a speed, and for each one curves that
  take part in the curve with the same id. How the two are put together is not known.
- Particle, 0x430 bytes (0x141039740): name +0x178, a bit for each of its behaviours at +0x180 and the behaviours in that
  order at +0x188, three places for an effect that it starts at +0x18, +0x88 and +0xF8 (406 are used), its shader at +0x1E0,
  its models at +0x3B0 and a chance for each at +0x3D0, and at +0x411 what it draws: 0 a sprite, 1 a model, 2 a trail.
- Behaviour: one of 30 classes, `ptxu_Age` to `ptxd_Model`, each with its size and fields in the table in src/particles.rs. The fields are
  from the game's own description of each class. 68 of them have a name whose joaat, with capitals as written, is the
  field's hash. Guesses from values: in `ptxu_Size` 0x1F641348 is the least size, 0x3DC78098 the most and 0xA67A1155 the size over its
  life, and in `ptxu_Colour` 0xE7851995 and 0xC1444D14 are the two ends of the colour.
- Shader, 0x1D0 bytes (0x144ADCE80): 26 f32 constants, seven curves of up to 16 points from +0x68 (u16 times, half or f32 values), 14 textures by name64 at
  +0x110 (419 of the 425 are in `vfx/ttdb_vfx.ttpf`), pairs of hashes at +0x190 that are its options, its variant at +0x1C8.
- The curves are there twice. The behaviours' (texture at the particle's +0x1B8) and the shader's (at the shader's +0x1A8) are also baked
  into two small textures of four halves a pixel, and the constants are in a buffer too. In the behaviours' one the first two
  rows have a pixel for each of 29 curves: the value, or NaN and the row that holds the curve at 16 times. Which copy the game draws from is not tested,
  so an edit changes both.
- Baked row: 256 bytes, 16 pixels of four halves and 128 zero bytes. Pixel i is the curve at the time f32(i) * (1 / 15), all in f32: before the first
  key the first value, after the last key the last one, and between two keys the value on the line, with the second key's 1 / (time since
  the key before). The half is the f32 with its last bits cut off, not rounded. A curve with one key is only a pixel in the first
  two rows, at its place in the order of the 29. The ones with more keys have rows from 2 on, in that order.
- The evolutions' texture has eight rows of index and then a row for each evolved curve that is one of the 29, in the order of the curve and
  then of the evolution. The index has four pixels for each of the 29, a half for each evolution: (row + 0.5) / height, or 0 for none.
- The shader's texture is 16 x 4. Row and channel of the seven curves: 0 and 0, 0 and 1, 1 and 2 (two values), 1 and 0, 0 and 2, 3 and 0, 3 and 1. A time is
  u16 / 65535. vicerpf makes each baked row of all 226 files again from its keys with the same bytes, but for the last
  bit in 27 of the shaders' curves.

#### Surface mask (type 104) (zmsk; src/surfacemask.rs)

Which kinds of deep surface one 512 m tile of the map has, for each 4 m cell: the game counts each bit over a
region, and a bit's number is a place in its list of surface kinds (0x1401EFA40). Which kind each bit is, is not known. All
1,476 entries of build 1.0.2.1 read. The file starts with 8 bytes:

| Offset | Type | Meaning |
|---|---|---|
| 0x00 | u16 | bit 0 set: the values are u16, else u8. Set in all; vicerpf does not read the other |
| 0x02 | u8 | the number of parts, 1 to 4. 1 in all |
| 0x03 | u8 | 2 in all, not known |
| 0x04, 0x06 | u16 | height and width in cells, 128 in all |

A part is a grid stored by its lines, and a line has two runs of values (the sampler 0x144FB5720):

| Offset | Type | Meaning |
|---|---|---|
| 0x00 | u32 | bit 0 set: a line is a column, else a row. Bit 1: +0x0C is larger than +0x10 |
| 0x04, 0x06 | u16 | 128 and 128 |
| 0x08, 0x0A | u16 | the first line stored, and the one after the last |
| 0x0C, 0x10 | float | A, the value outside the two runs, and B, the value between them |
| 0x14 | u32 | the number of values |

Then 16 bytes for each line, twice `{ u16 start, u16 end, i32 base }`, and after the lines the u16 values. The
value of a cell in a run is the one at `cell + base`. Before the first run and after the second a cell is A, between
them B, and a line of zeros is A all over, like a line not stored. A value q gives `A + (B - A) * q / 65535`, and that
times 65535 is the cell's bits.

`tile_A_B` has its lowest x at `-13312 + (A - 1) * 512` and its lowest y at `-9728 + (41 - B) * 512`. The first row is
the north one and the first column the west one. That fits the coast of the height maps, where the best match is with no shift. Of all cells 23,372,883 are 0. The
others use bits 1 to 7 and 9: bit 1 in 17,134, bit 2 in 345,526, bit 3 in 114,701, bit 4 in 359,105, bit 5 in
159,922, bit 6 in 28,665, bit 7 in 30,494, bit 9 in 1,895 cells.

#### Type 66 (gfx)

The place function 0x144033BD0 finds the entry's record in the store (0x14003B530), writes a name for
the data in memory at the record's +0x14 (0x1414E7EB0, as for type 64) and passes it to 0x145A99D30
(0x144033C89); what that returns goes to the record's +0x08 (0x144033C98). All 87 entries are in 7
archives of data.rpf, 75 of them with a texture dictionary of the same name.

#### Menus (type 66) (gfx; src/menu.rs)

A Flash movie, uncompressed, that begins `GFX` where a `.swf` has `FWS`. All 87 entries of build 1.0.2.1 read
to their last byte:

| Offset | Type | Meaning |
|---|---|---|
| 0x00 | 3 bytes | `GFX` |
| 0x03 | u8 | the Flash version, 42 in all |
| 0x04 | u32 | the file's length |
| 0x08 | bits | the stage: 5 bits that say how many bits a number has, then four numbers (x from, x to, y from, y to) in twentieths of a pixel, then zeros to a whole byte |
| then | u16, u16 | frames a second in 256ths, and the number of frames, which is the number of tags of kind 1 in all 87 |

Then come the tags to the end of the file. A tag is a u16, its kind times 64 plus its length. A length of 63 means a u32 with
the length follows. The last tag is of kind 0. A sprite (39) holds a u16 id, a u16 frame count and tags of its own up to
a tag of kind 0. The kinds are those of a `.swf`, among them 87 scripts (82), 122 fonts (75) and 1,305 sprites, but for two:

- 1000, the first tag of all 87: u16 0x0401, then a few numbers not known, then the menu's name with its length in a
  byte before it.
- 1009, a picture, 880 in all: u16 id, u16 0, u16 0x0E, u16 width, u16 height, u8 0, then the texture's file name
  (`<menu>_I<id in hex>.dds`) with its length in a byte before it. The pixels are in the texture dictionary beside the menu.

The game's own reader of the tags was not found, so this is from the files and from how a `.swf` is laid out. All 87 go to a
`.swf` and back to the same bytes. An edited one was not tried in the
game.

## Entry formats `convert` reads

These are the formats inside the entries, not RPF9 itself. Each part ends with what it was checked
against: an address of the executable where the game's own code was read, or the source it came from.
The sources other than the executable:

- forge9 by nineforge0 (https://github.com/nineforge0/forge9, `src/rpf9/psin.rs`, MIT): the PSIN section
  chain and the reader of the binary-XML kind; vicerpf's src/psin.rs is adapted from it. Its node layout
  is, by its own comment, from the rage9-re format notes.
- bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler/bcpack-rs, `src/ttpf.rs`, MIT OR
  Apache-2.0): the RDS5 store, BCPack, the BCn decoders, and the Gfx10 mip chain and tile order. Its own
  sources, by its header: the SixNG format notes and paryzius' ttpf-viewer.
- vgmstream's reader of GTA V's AWC files (https://github.com/vgmstream/vgmstream, `src/meta/awc.c`):
  the header without flag 0x10000, the tag word and the codec numbers 0x00 and 0x05.
- CodeWalker (https://github.com/dexyfex/CodeWalker, `CodeWalker.Core/GameFiles/MetaTypes/Rbf.cs`):
  GTA V's `RBF0`, compared with this game's in RBF0 below.
- Microsoft's DirectDraw Surface documentation (learn.microsoft.com, "DDS", `DDS_HEADER`,
  `DDS_PIXELFORMAT`, `DDS_HEADER_DXT10`): the DDS files `convert --dds` writes. The game holds no DDS.
- RFC 6716 (Opus) and RFC 1950 (zlib): the Opus packets of AWC files and the zlib chunks.
- ViceViewerVI's notes on the PS5 build (github.com/rpfexplorer/ViceViewerVI, MIT): a texture dictionary is a
  dictionary of texture headers whose pixels are in the physical block, and a store is its index then its
  textures, stored as they are.
- KytyPS5's src/graphics/guest_gpu/tile.cpp (MIT): the PS5's 4 KiB and 64 KiB tile swizzles.
- "From the data" means found by trying layouts on the game's files until they fit, with the count or
  the check that says they fit.

### Resources

A resource's decoded bytes are its virtual block, then its physical block. The virtual block is
`u32[0] & 0x7FFFFFF0` bytes of the resource location (Columns). A pointer is a u64: 0x50000000 + an
offset into the virtual block, or 0x60000000 + an offset into the physical block; 0 is null (the source
bases of Memory map of a resource). The root object is at offset 0: +0x00 is 0 (the game writes the
vtable there), +0x08 points at the page map block.

Checked against: the map builder 0x144EFC910 and the root constructors of Entry types.

### Texture dictionaries (`.ztd`, type 5; src/texture.rs)

The root is a dictionary: +0x20 a pointer to the hashes (u32 each, count u16 +0x28), +0x30 a pointer to
the texture pointers, +0x38 their count (u16; the two counts are equal). A texture header, in the
virtual block:

| Offset | Type | Meaning |
|---|---|---|
| 0x08 | u32 | elements stored, over all levels |
| 0x0C | u16 | low 12 bits: bytes an element |
| 0x18 | pointer | the pixels, in the physical block |
| 0x28 | pointer | an object the game fills at load |
| 0x30 | pointer | the name record. In a dictionary its +8 is the name, text ending in 0; in a model's texture reference its +8 is a 64-bit hash (Models) |
| 0x38 | u16 | width |
| 0x3A | u16 | height |
| 0x3C | u16 | depth or array size |
| 0x3E | u8 | kind: 1 a texture or an array, 2 cube maps (+0x3C counts the faces, six a cube), 3 a volume. 3: each level is multiplied by its own depth, +0x3C shifted right by the level's number, at least 1. Any other: the whole size is multiplied by +0x3C, the slices one after another, each with its whole chain (`texture::tests::slice_order_of_dictionary_arrays`). A volume of 8-byte pixels and one level is in 4 KiB tiles of 8 x 8 x 8, the tile's address bits x, z, y in turn from the lowest (3D Morton), the tiles in x, then y, then z: all 112 such volumes read smoothest that way (`texture::tests::volume_tile_pattern`) |
| 0x3F | u8 | format, a DXGI number |
| 0x40 | u8 | tile mode: 5 on every Xbox dictionary texture seen |
| 0x42 | u8 | levels (the top 3 bits are 0 in all 6,738 dictionary textures) |

A texture's stored bytes are `elements * bytes an element`, both from the header. The formats vicerpf
decodes have an element of a 4x4 block (8 bytes: DXGI 70 to 72 and 79 to 81; 16 bytes: 73 to 78, 82 to
84, 94 to 99) or one pixel (8 bytes: 10; 4 bytes: 24, 27 to 32, 34, 41, 87 to 93; 2 bytes: 49, 53 to
57; 1 byte: 61, 65), and +0x0C gives those sizes in every texture of them (all 6,738). The 132
textures of DXGI 10, 24, 34, 41, 49, 61 and 65 (9 dictionaries) were left out by earlier builds: 14 of
them are plain textures and 118 are volumes. There are 120 volumes in all, and vicerpf reads the 112
with one level and 8-byte pixels. A texture without a name is named by its hash.

What a dictionary written from nothing needs (src/ytd.rs), read from 13 dictionaries of the Xbox build with 321
textures:

- Root, 0x40 bytes: +0x08 a pointer to the page map, +0x18 a u64 of 1, and after each count its capacity (u16, the same
  number, at +0x2A and +0x3A). A hash is the joaat of the lowercase name. The hashes go up, and the texture pointers
  are in the same order.
- The page map's +8 and +9 are the number of virtual and physical memory blocks (Memory map of a resource): one for
  the size's whole 64 KiB part and one for the rest. This held in 1,439 of 1,440 dictionaries; `water.ztd` is the
  exception.
- Nothing may lie across two memory blocks, so vicerpf pads a block to a whole 64 KiB when a header, name, array or
  texture would.
- A texture header is 0x70 bytes: +0x0E a u16 of 8, +0x10 a u64 of 0x980 in most (0x982 in 34 of 6,738, those of
  `rope_light_anim`, `water` and `graphics` among them), and +0x28 points at the header's own +0x50, 16 bytes of zeros.
  The 13 bytes from +0x43 are `00 00 00 01 00 00 00 00 00 02 00 00 00`. Only two of them ever differ: +0x43 in 62 of the
  6,738 textures, and +0x45, which is 0x20 in 85. The 8 bytes from +0x60 are `41 02 FF FF FF FF FF FF`, and only the
  first ever differs, in 177. What they mean isn't known.
- A name record starts with 8 bytes of zeros.
- Each texture's pixels start at a multiple of 4 KiB.
- The mip levels often stop when the smaller side is 4, but those in `graphics.ztd` go down to 1 x 1.

Tile mode 5 is Gfx10 with 4 KiB tiles. Inside a tile the element number's bits, lowest first, go to x
or y by a pattern: 16-byte blocks `yyxxyxyx`, 8-byte blocks and pixels `xyyxxyxyx`, 4-byte pixels
`xxyyyxyxyx`, 2-byte pixels `xxxyyyxyxyx`, 1-byte pixels `xxxxyyyyyxyx` (so a tile is 16 x 16, 32 x 16,
32 x 32, 64 x 32 or 64 x 64 elements). The tiles of a level are stored row by row.

The levels (sizes in elements; a level is the texture's size shifted right by its number, at least 1,
divided by 4 and rounded up for block formats):

- The tail is the first level that is at most half a tile wide and one tile high with at most 8 levels
  from it on. It and every level after it share one tile, which is stored first. A texture of one level
  has no tail.
- In the tail tile, level `tail + k` has slot `7 - k`. A slot's byte offset is `slot << 8` for slots 0
  to 6 and `16 << 7` for slot 7. The offset divided by 256 is a Morton number whose even bits are y and
  odd bits x, in units of a 256-byte micro block, shaped as the pattern's bits below 256 bytes give it:
  16 x 16 elements of 1 byte, 16 x 8 of 2, 8 x 8 of 4, 8 x 4 of 8, 4 x 4 of 16. Once the tile's
  elements are put in order, the level is the rectangle that starts at that x and y. (Earlier builds of
  vicerpf took bcpack-rs's `64 / bytes an element` x 4, the same for blocks; for 1- and 4-byte pixels
  it put tail levels outside the tile and refused such textures, e.g. a 256 x 256 R8G8B8A8 of 9 levels.)
- The levels before the tail follow the tail tile, smallest first, level 0 last, each as whole tiles.
- The layout must account for exactly the stored bytes; vicerpf refuses a texture where it does not.

PNG (vicerpf's form of a level, chosen to keep every stored bit; the way back is its exact inverse):
BC1/3/4/5/7, R8G8B8A8 (27 to 32) and B8G8R8A8 (87 to 93) as 8-bit RGBA; R16 (53 to 57, R16_FLOAT's
bits) as 16-bit grey; R8 (61) and A8 (65, the alpha as the grey) as 8-bit grey; R8G8 (49) as 8-bit RGB;
R10G10B10A2 (24) as 16-bit RGBA, each sample widened by repeating its top bits (`v << 6 | v >> 4`,
alpha `a * 0x5555`) and taken back by its top 10 (2) bits; R16G16_FLOAT (34, its bits) as 16-bit RGB
with blue 0. BC2, BC6H, R16G16B16A16_FLOAT (10) and R32_FLOAT (41) have no PNG form.

DDS: `convert --dds` writes a texture with every level it has; the layout and the header forms read back
are in the part DDS below.

Writing back (vicerpf): a PNG's pixels are encoded to the texture's own format and put in every level,
each made from the one before by a box filter; the padding and the other levels of a shared tile keep
their bytes; the resource keeps its length. A PNG that is already level 0's pixels changes nothing. A
DDS of the texture's own size and format is taken without decoding: each of its levels' elements is put
where the level lies, so an unedited DDS gives the entry's own bytes (all 2,612 dictionaries of 1.0.2.1,
the ignored test `unconvert::tests::dictionaries_come_back_from_their_dds_files`). Levels a DDS lacks are
made from its last one as a PNG's are, for a format vicerpf decodes and encodes.

Checked against:
- the root: the place function 0x1423C5540 (base constructor, object vtable 0x146623780, fix-ups at
  +0x20 and +0x30, a loop over the u16 at +0x38 that places each texture pointer with 0x140324F20);
- the header: the texture constructor 0x140325090, reached from 0x140324F20 through 0x140325060. It
  multiplies the u32 at +0x08 by the low 12 bits of the u16 at +0x0C, reads the pixel pointer at +0x18
  and the object at +0x28, and passes +0x38 to 0x140979820, which sums over the u8 at +0x42 levels
  (0x140979850) a level's size (0x140979890): from the u16s at +0x38 and +0x3A and the format byte at
  +0x3F, times the level's depth, which is 1 unless the byte at +0x3E is 3 and then the u16 at +0x3C
  shifted right by the level's number, at least 1 (0x140979900, a jump to 0x145151EF0). Unless that
  byte is 3, 0x140979820 multiplies the sum by the u16 at +0x3C. The constructor lowers the level count
  while that sum is more than the stored bytes, down to 1. vicerpf reads +0x08, +0x0C and +0x42 as it does
  but does not lower the count: such a texture is refused ("mip layout ... does not match"); whether any
  texture of the package needs the lower count was not measured. The
  ignored test `texture::tests::the_games_level_counts_and_element_sizes_agree_with_the_ones_read`
  checks them on every dictionary texture of the package;
- the name record at +0x30 (a dictionary's name text, a model's 64-bit hash): from the data, not
  checked against the executable;
- the tile mode byte: passed on as the GPU resource's layout, `0x100 | mode`, unchecked (Platforms);
- the tile patterns and the level order: not found in the executable. The 8- and
  16-byte patterns and the mip chain are bcpack-rs's; the 1-, 2- and 4-byte patterns are from the data (of
  every way to give the tile's bits to x and y they are the ones that give smooth images, and their
  sizes match the stored ones; for 1 byte the smoothest of every way that fits the stored size, for
  level 0 of a 512 x 512 and a 1024 x 256 A8 texture of data.rpf and a 256 x 256 R8 one of textures.rpf). 8-byte
  pixels take the 8-byte blocks' pattern: it is the smoothest for a 256 x 16 R16G16B16A16_FLOAT texture
  of textures.rpf, the only one of one level and one slice. The micro block's shape in the tail: with
  it, each tail level of four textures (R8 256 x 256 of 9 levels, A8 512 x 512 of 8, R8G8B8A8 256 x 256
  of 9 in 4 KiB tiles, A8 1024 x 1024 of 9 in a store's 64 KiB tiles) is level 0 made smaller (mean
  difference 0.1 to 21 of 255); with `64 / bytes` x 4 they fall outside the tile or read zeros. The
  pointer layout is the one ViceViewerVI documents.

### Texture stores (`.ttpf`, loose files under `data/ttdb`; src/ttpf.rs)

A store is a file beside the archives, not an entry: 57 in the 1.0.2.1 package (46 under `data/ttdb`, 11
under `pack/*/data/ttdb`), 357,115 textures. The models' textures are in the stores, keyed by the 64-bit
hash of a texture's name record (name64 of the name: the map screen's filter icons are in
`data/ttdb/ui/ttdb_ui.ttpf` under name64 of their names). One store name can be in several places
(`ttdb_ui.ttpf` is in `data/ttdb/ui`, `pack/core_restofworld/data/ttdb/ui` and
`pack/core_restofworld001/data/ttdb/ui`, three different files).

- Header: `RDS5`, u32 n at +0x04, the virtual size in the low 40 bits of the u64 at +0x08 (byte +0x0F is
  0x16 in every store and not read), then at +0x10 n words of 8 bytes.
- Word 0 points to the index: the file offset of `ETPF` is its low 32 bits times 256.
- Words 1 to n - 2 are the chunks, in file order and in virtual order. Word n - 1 is the end: its offset
  is the file's size and its virtual start the virtual size (all 57 stores). A word w, as the game reads
  it: virtual start `((w >> 30) & 0x3FFFFF) << 12`; file offset `(w & 0xFFFFFF) << 8`, computed in 32
  bits, so a store must stay under 4 GiB (bits 24 and 25, which bcpack-rs takes as part of the offset,
  are 0 in every store); codec `(w >> 26) & 0xF`; pad `w >> 52`. A chunk runs to the next word in both
  spaces, and its last `pad` stored bytes are zeros.
- Codecs: 0 stored, 8 zlib (an RFC 1950 stream, `78 DA`), 1 to 7 BCPack of a block format (1 BC1, 3 BC3,
  4 BC4, 5 BC5, 6 BC6H, 7 BC7, bcpack-rs's table). The package's 1,026,833 chunks: 918,223 zlib, 102,725
  BC1, 5,167 BC7, 333 BC5, 268 codec 6, 77 BC4, 35 BC3, 5 stored. A texture starts a chunk and its
  levels end one. In the textures of several chunks looked at, the cuts fall between levels (the tail
  and the small levels in the first chunk, then one chunk a level); a chunk holds up to 4 MiB.
- Index: `ETPF`, a u32 count t at +0x08, a u32 at +0x0C (the size of what follows the hashes), then t
  descriptors of 16 bytes and t hashes of 8 bytes (ascending in all 57 stores). A descriptor's u32s: d0 = width - 1 in
  bits 0 to 13, height - 1 in bits 14 to 27; d1 = DXGI format in bits 3 to 9, array size - 1 in bits 10
  to 20, tile mode in bits 24 to 27; d2 = the texture's virtual start / 4096 in bits 0 to 20;
  d2's bits 21 to 31 and d3 hold the chunk sizes and two counts (Checked against, below; there d2 and
  d3 are one u64, q = d2 | d3 << 32, as 0x1451FB680 gets them). The levels
  the store holds are d0's bits 28 to 31 plus d1's bits 0 to 2. bcpack-rs reads d0's bits plus 1, which
  differs for 254,029 of the 352,586 textures vicerpf reads (d1's bits 0 to 2 are 3 on 205,749 of them,
  0 on 48,279, 2 on 1, 1 on 98,557). With its count level 0 lies elsewhere for 48,824 of the 353,469
  hashes of textures of one layer, a block format (BC2 and BC6H too) and tile mode 0 to 3 (a texture that
  several stores hold counted once; tile mode 0: 283, 1: 25,223, 2: 22,296, 3: 1,022), and there
  `convert` and the models' textures took it from the wrong place up to d0e58a3: 1,690 of them are 4 x 4,
  whose one level has its block at +0, and bcpack-rs's two levels read it from an empty mip tail slot
  (black); larger ones held a strip of their other levels. vicerpf
  reads a store's tables and textures in one place (src/ttpf.rs), for `convert` of a store and for a
  model's textures alike. A store holds the largest levels: the 2,751 textures of tile mode 1 in
  `data/ttdb/ui/ttdb_ui.ttpf` hold level 0 alone (`filter_story`: 128 x 128 in the store, a 64 x 64 copy
  in `pausemenu_map.ztd`).
- A texture's bytes start at its virtual start: its levels smallest first (the mip tail, then each level
  up to level 0), Gfx10 "S" swizzle, as a dictionary texture's: tile mode 0 in 64 KiB tiles (8-byte
  blocks `xyxxyyxyxyxyx`, 16-byte blocks `xyxyyxyxyxyx`, bcpack-rs's patterns; 1-byte pixels
  `xxxyyyxyyxyxyxyx`, from the data as the 4 KiB ones: with the high 8 bits alternating y and x, the
  smoothest way for the low 8, for level 0 of an A8 texture of one store and an R8 one of another,
  both 1024 x 1024, and with those low 8 the smoothest way for the high 8 for the
  first; 2-byte pixels `xxxyyyxyxyxyxyx` and 4-byte `xxyyxyyxyxyxyx`, the same way for the low 8
  bits, the smoothest for 38 and 39 of 40 textures (`ttpf::tests::pixel_patterns_of_64k_tiles`);
  8-byte pixels as 8-byte blocks; up to 12 levels in the tail), tile modes 1 to 3 in the 4 KiB tiles of the dictionaries (up to 8 in the tail).
  With the game's level count, every one of the 356,413 textures vicerpf lays out (one slice, tile mode
  0 to 3, a format whose pattern is known) ends where a chunk ends, in all 57 stores (the ignored test
  `ttpf::tests::every_store_reads_as_the_game_reads_it`; 352,586 of a block format bcpack-rs decodes
  and 2,681 others), and every 200th of the block ones (1,789: BC1, BC3, BC4, BC5, BC7, tile modes 0 to
  3) reads alike through texture.rs's layout and through bcpack-rs
  (`ttpf::tests::store_textures_read_through_texture_rs_as_bcpack_reads_them`). The pixel formats, BC2
  and BC6H are read through texture.rs; 134 BC6H textures are in BCPack chunks (codec 6), which
  bcpack-rs decodes since 95da8ca. Arrays and cube maps: 697 (of tile modes 0, 1 and 9 to 12), which
  bcpack-rs lays out but for 13 of pixel formats. 12 of those are arrays, and texture.rs lays out 11 as
  bcpack-rs does the block ones: each level holds every slice in turn, a tail tile a slice. Read that way,
  slice 1's level 1 is its level 0 halved (within 700 to 4,500 summed byte differences, against 0.8 to 8.9
  million read slice by slice; `ttpf::tests::pixel_arrays_read_level_major`). Cube maps of DXGI 87 (16 x 16,
  six faces in 0x6000 bytes) are read as bcpack-rs reads cube maps: faces in turn from the chunk the tile mode
  (9 to 12) names, each in tile mode 1's 4 KiB tiles. Not laid out: an R16 array of 8 slices of 256 x 32, each
  taking 32 KiB, twice what the 4 KiB tiles' pattern gives; no pattern of that room stood out of its slices. The 1,146 pixel
  textures in 64 KiB tiles (DXGI 28: 931, 54: 213, 87: 1, 91: 1) and the 5 of DXGI 11 are laid out since 0.5.0.

Checked against:
- the game's reader 0x140F435F0, called from 0x1428C8BE0 and 0x1428C9CD0 after a call with the path
  through slot +0x20 of the object at 0x1478F5E78 (0x1428C8C1E; DirectStorage's `OpenFile` by its slot,
  not traced further): it opens the file with `CreateFileW` (read access), reads the first 4
  KiB, compares the first u32 with `RDS5` (0x140F4369B), keeps the low 40 bits of the u64 at +0x08
  (0x140F436F0) and the u32 at +0x04, copies n words of 8 bytes from +0x10 as one table and the 16
  bytes after them, keeps the file's last-write time (`GetFileTime`, 0x140F43811; what uses it was not
  traced) and closes the file. A file without the magic gets no table;
- the request builder 0x144FFD520, which turns a read of the store's virtual bytes into DirectStorage
  requests: it finds the chunk by a binary search on words 1 to n - 1 by `(w >> 30) & 0x3FFFFF`
  (0x144FFD5A8 to 0x144FFD5CB), so virtual starts must ascend; it stops on `int3` for a read that starts
  at the end word (0x144FFD5FE), before its chunk (0x144FFD623), or, for a compressed chunk (codec bits,
  `w & 0x3C000000`, 0x144FFD64C), anywhere but the chunk's start (0x144FFD65A) or for less than the
  whole chunk (0x144FFD66C). A request per chunk: virtual length = the next word's page less this one's,
  times 4096 (0x144FFD629 to 0x144FFD63E); file offset `(low 32 bits << 8)` in 32 bits plus the place
  in the chunk (0x144FFD6F6 to 0x144FFD700); stored bytes = (the next word's low 32 bits less this one's)
  << 8, in 32 bits, less the pad (0x144FFD6DC to 0x144FFD6FB), or for a stored chunk the bytes asked
  (0x144FFD712); options `0x200000 | bit 29 | (codec < 8 ? 2 * codec : 0)` (0x144FFD71A to 0x144FFD739):
  zlib 0x200001, BC1 0x200002, BC7 0x20000E; codecs 9 to 13 add flags through the jump table at
  0x146751520 (none is in the package). VIctory's request log of the fifth launch has 292 requests on
  `data/ttdb/ui/ttdb_ui.ttpf` that fit this: each a whole chunk, stored bytes = the gap to the next word
  less the pad, destination = the virtual length; 283 zlib (0x200001), 8 BC1 (0x200002), 1 BC7
  (0x20000E), none failed;
- the game's index reader 0x143BDD340: it reads 16 bytes, compares them with `ETPF` (0x143BDD4E4) and
  wants bit 1 of the byte at +0x05 (0x143BDD4EE), then reads count * 16 bytes (0x143BDD574) and count *
  8 bytes (0x143BDD5C3), the count being the u32 at +0x08; it adds the u32 at +0x0C to the file position
  after the hashes (0x143BDD5F4). From the file's name it takes a trailing `_i_n` (`ttdb_maps_3_7`: i = 3,
  n = 7; n + 1 must be a power of two, else `int3` at 0x143BDD6C6) and counts the textures whose hash &
  n is not i (0x143BDD7F7 to 0x143BDD82C). For 2,049 to 65,535 textures it builds a table of 1,024 u16 by the top 10
  bits of the hashes taken in order (0x143BDD932 to 0x143BDD985); more than 65,535 stops on `int3`
  (0x143BDD92B);
- the descriptor, decoded by 0x1451FB680 (called at 0x143BDD7B5 with d0 and d1, d2 and d3): width at
  0x1451FB82E, height at 0x1451FB829, array size (11 bits from bit 10 of d1) at 0x1451FB824, DXGI format
  at 0x1451FB847, the level count `(d0 >> 28) + (d1 & 7)` at 0x1451FB838 to 0x1451FB84B, and the swizzle
  mode 9 (Gfx10 64 KiB S) when d1's bits 24 to 26 and d3's bits 19 and 20 are 0, else 5 (4 KiB S)
  (0x1451FB801 to 0x1451FB879); all of it goes to 0x14501F4A0. The index reader keeps the virtual page
  (`d2 & 0x1FFFFF`, 0x143BDD7DF);
- q's bits 21 to 40 (d2's bits 21 to 31, d3's bits 0 to 8): four 5-bit fields F1 to F4 at bits 21, 26,
  31 and 36, each an index into the 29 sizes at 0x1465352F0 (0, 0x1000 to 0x8000 by 0x1000, 0xB000,
  0xC000, 0x10000, 0x18000, 0x20000, 0x30000, 0x40000, 0x80000, 0x100000, 0x200000, 0x400000, 0x16000,
  0x12000, 0x50000, 0x60000, 0x90000, 0xC0000, 0x110000, 0x180000, 0x210000), read when any of q's bits
  21 to 50 is set (0x1451FB993; the fields at 0x1451FB9B0 to 0x1451FB9F9). Fk is the virtual length of
  the texture's k-th chunk from its start, for k = 1 to its levels' chunk count n = (d1 & 7) +
  (d0 >> 28 != 0), and 0 past n (in all 267,867 textures with a field set). The game keeps them as
  page offsets (+0x18) and counts (+0x20) in the texture's 0x38-byte record (at 0x149C3E1D0;
  0x1451FBA61, 0x1451FBA76), which size its reads (0x140122EC3, 0x14012300C). The 89,248 others (all
  39,283 of tile mode 0, and those of tile mode 1 in one chunk) have all four 0, and the game takes one
  chunk of the size it computes (0x1451FBA80 to 0x1451FBA8C);
- d3's bits 19 and 20 (b): the number of the first chunks, each under 64 KiB, that share the texture's
  first 64 KiB. The game reads them only in the swizzle test at 0x1451FB818 (mask 0x18000000000000): 9
  only for a texture of tile mode 0 with b = 0, else 5 (0x1451FB858 to 0x1451FB879). b is set in 178,260
  textures, none of tile mode 0, so in 1.0.2.1 the tile mode alone gives the layout. For tile modes 1 to
  3, b is set exactly when the chunks add up to more than 0x18000 (no exception), the size above which
  the game rounds the texture up to 64 KiB (0x1451FB96B). The 567 cube maps have b = 0, 453 of them
  above 0x18000; why is not known;
- d3's bits 21 to 24 (c): 4 KiB pages of padding before the texture. 0x1451FB8C0 keeps c << 12 at record
  +0x30, and the game puts the texture that far into its allocation (0x140122F4E, 0x140122E6E,
  0x1443C4C85). In all 178,260 textures with b set, the first b chunks and c pages make exactly
  0x10000 bytes, so the larger levels start on 64 KiB; c is 0 where b is 0. d3's bits 9 to 18 and 25 to 31
  are 0 in all 357,115 textures;
- the record is cached (0x1451FB6BE to 0x1451FB7C1) by d0, d1 and q's bits 37 to 63 only: two textures
  that differ only in F1 to F3 would share the first one's chunk sizes. In 1.0.2.1 no two do (809 keys,
  one set of fields each). vicerpf's added textures copy a donor's descriptor whole but for the page, so
  their chunks are the donor's;
- bcpack-rs for the BCPack codecs, the tile patterns and the mip chain.

Writing (vicerpf, `<store>.ttpf/<texture>.png` or `.dds` in a mod folder): the textures named are decoded from
their chunks, their pixels replaced (every level made from the image and encoded in the texture's own
format, or a DDS's levels taken as they are, as in a dictionary), and their chunks written again with the same virtual bounds, as zlib (codec
8, best compression) or, for `mod live`, stored. Unless a texture is added, the header, the index and
everything before the first chunk stay as they were; every other chunk keeps its stored bytes, codec and pad, and its place within
a 4 KiB page (a replaced chunk's pad makes up the difference, up to 4,095 bytes); the chunk words get
the new offsets and the end word the new size. A PNG that is already the texture's level 0 changes
nothing: an unedited round trip of `ttdb_ui.ttpf` gives the store's own bytes. A store written is read
back before it replaces the old one: its tables as above, and each replaced texture's level 0 as
written (through bcpack-rs too, for a format it decodes). Of the 2,547 textures read through texture.rs,
each one's own DDS, and its PNG where it has one, changes nothing (the ignored test
`ttpf::tests::store_textures_bcpack_does_not_decode_come_back_from_their_dds_and_png`). Refused: a
texture vicerpf does not read (above), an image or DDS of another size or format, a store that
would reach 4 GiB, more than 65,535 textures (0x143BDD92B), a virtual space that would reach 8 GiB (a
descriptor's page has 21 bits); `mod check` reports these too. A PNG named for a texture the store does not have (its name, or 16 hex digits) adds one:
it takes the form (DXGI format, tile mode, levels, chunk cuts, descriptor) of a texture of the store of the
same size that vicerpf reads: the first DXGI format among them of BC7 sRGB, BC7, BC3 sRGB and BC3, else
any, and of that format the form most of them have, and its chunks go after the last chunk, in the virtual space after the old end. The head is written
again: the table with the new words before the end word, the index (moved to after the table, on 256
bytes, past the 16 bytes the reader copies after the table) with the new descriptors and hashes put in
hash order and its count raised, then the bytes after the hashes and up to the first chunk as they were
(the reader skips the first; what the rest is, is not known); the head grows by whole 4 KiB, so every
chunk keeps its place in a page. The header's count and virtual size follow. A store named `_i_n` takes
only a texture whose hash & n is i (the index reader, above); one of another is refused, naming the
store it belongs in. `mod pack` and `mod check` warn of each texture added (a misspelt name adds one). Seen in game: three
textures added to `data/ttdb/ui/ttdb_ui.ttpf` (10,013 to 10,016; 512 x 512 and two 128 x 128, BC7) drew
in a phone screen by their names, each declared in the screen's flow as a tiled texture resource. In the game: the sixth launch drew the map screen's filter icons from `ttdb_ui.ttpf`
written this way (2,384 requests on it, none failed).

### DDS (written and read by vicerpf; src/texture.rs `dds`, `read_dds`)

Not a format of the game: `convert --dds` writes a texture of a dictionary or a store as a DDS file
instead of a PNG, and a texture with no PNG form (BC2, BC6H, DXGI 10 and 41) is always written so. The
layout is Microsoft's (the DDS documentation named above), little-endian:

- `DDS `, then the 124-byte header: size 124; flags 0x1 | 0x2 | 0x4 | 0x1000 | 0x20000 (CAPS, HEIGHT,
  WIDTH, PIXELFORMAT, MIPMAPCOUNT) and 0x80000 for a block format (the size of level 0 follows) or 0x8
  for a pixel format (the bytes of a row of level 0 follow); height; width; that size; depth 0; the
  texture's level count; 11 reserved u32 of 0.
- The pixel format, 32 bytes: size 32, flags 0x4 (a FourCC), FourCC `DX10`, five u32 of 0. Then caps
  0x1000 (a texture), with 0x8 | 0x400000 (COMPLEX, MIPMAP) for more than one level, and four u32 of 0.
- The DX10 header, 20 bytes: the texture's DXGI format, dimension 3 (2D), 0, array size 1, 0.
- Every level, level 0 first, each its elements untiled, row by row without padding (of 4x4 blocks for a
  block format: `ceil(w / 4) * ceil(h / 4)` of them).

Read back: the DX10 header, or a legacy header whose FourCC names the format (`DXT1` 71, `DXT3` 74,
`DXT5` 77, `ATI1`/`BC4U` 80, `BC4S` 81, `ATI2`/`BC5U` 83, `BC5S` 84, and the D3DFMT numbers 111, 112,
113, 114 for DXGI 54, 34, 10, 41); a format's sRGB and UNORM forms are taken for each other; no cube
map, volume or array, and no pixel format given by masks. How a dictionary and a store take a DDS: their
parts above.

### Text tables and other PSO resources (types 111, 11, 73, 108 and more; src/texttable.rs, src/pso/resource.rs)

A PSO resource holds structures laid out by schemas it carries. It is the object the game makes from a
PSIN file when it reads one (0x1420ACB90, PSIN below), and the same structure-walking functions read
it. Its root object at offset 0:

| Offset | Type | Meaning |
|---|---|---|
| 0x08 | pointer | the page map block: 0x10 bytes + 8 for each memory block. Byte +8 is the number of virtual blocks, byte +9 the number of physical ones (all 34 different car files looked at, 26 `.zft` and 8 `_batchlod.zdr`). The base constructor 0x144DA6330 fills one 8-byte entry a block at load, so a rebuilt table must not have more blocks than the original |
| 0x10 | char[4], u8 | `0DRP`, 0x7A |
| 0x20 | u64 | the root's reference, as PSIN's: region number (from 1) in the low 20 bits, offset in the next 36 (region 2 in a text table) |
| 0x28 | pointer | structure schemas, count u16 +0x48: 32 bytes each, `{ u32 name, u32 signature, 8 bytes, pointer to the members, u32 size, u16, u16 member count }`, the members 16 bytes each as in PSIN's `LSCH` |
| 0x30 | pointer | enum schemas, count u16 +0x4A: 24 bytes each, `{ u32 name, u32, pointer to the values, u32 count, 4 bytes }`, the values 16 bytes each `{ s64 value, u64 name }` as in `LENM` |
| 0x38 | pointer | the structure arrays vicerpf calls regions (PSIN's blocks), count u16 +0x4C: 16 bytes each, `{ u32 kind, u32 size, u64 pointer }`; the kind is a structure's name or, below 0x100, a member type |
| 0x40 | pointer | 8 zero bytes after the schemas |
| 0x4E | u16 | the used size in 4 KiB pages, 0 when all pages are in use |

The regions of a text table (`data/lang`):

- 0x10: a page of strings, UTF-8, each ending in 0. One page a MiB of text, in order (american_final's
  `global` has three).
- 0xA8478889: the values, 16 bytes each. The second u64 is `string offset << 20 | (region index + 1)`:
  a string is found through the region list, which is the only place a string page's address is held.
  vicerpf reads the low bits as 4 + the page's number: the string pages are regions 3 and up in the
  tables seen. The game's own tables put regions past the +0x40 target (japanese and russian `global`:
  a region in the remainder block).
- 0x0101: a hash map in groups of 16, a power of two of them (4,096 in `global`): 16 control bytes
  (0x80 empty, else the label hash's low 7 bits), then 16 slots `{ u32 label hash, u32 0, u64 value index
  << 24 | 1 }`. A label's home group is `(hash >> 7) & (groups - 1)`; it sits in the first group from its
  home (one group on at a time) that had an empty slot, which is where a lookup stops. In `global`
  36,819 of 36,888 labels are in their home group, 66 one group on and 3 two groups on, each past full
  groups only. A slot ending in 5 rather than 1 (`index << 24 | 5`; 50 of the 362 slots of one table)
  does not point at a string value. The ignored test
  `texttable::tests::every_table_s_map_is_laid_out_as_this_module_writes_it` checks all of this on
  every text table of the package: 61,022 tables (every language), 15,066,894 slots, each table then
  taking three new labels that the lookup finds.
- 0x99331089: the root, `{ u32 groups, u32 slots in use, u32 string pages, u32 0 }` (`global`: 4,096,
  36,888, 3).

Timing in a text (`~sl:0.41:0.7~`): 90 of the 323,901 American texts have it, 198 tags. A tag stands before a piece
of the text. It reads as `~sl:wait~` or `~sl:wait:show~`, both in seconds: wait this long, then show the piece this long.
That comes from the texts only and was not checked in the game or against a sound:
- The second number (121 tags) fits the time it takes to say the piece: 17.2 letters a second in the middle,
  10.2 to 21.4 in the middle 80%. In 4 tags it is smaller than the first, so it is not an end time.
- The first number is 0 in 94 tags, 0.04 in the middle and 2.36 at most. In 17 of the 59 texts with several pieces it falls
  from one piece to a later one, so it does not count from the start of the line.
- The last piece has no second number in 77 of the 90 texts, and every earlier piece has one.
- Whether the tags and a sound's 0xBD markers belong together is not known.

Writing (vicerpf's choice): a label the table does not have is added. Its text goes at the end of the
last string page (as an edited text's), a value `{ 0, string word }` at the end of the values, which
move to the end of the resource, its hash into the map's first empty slot from its home group, and the
root's count goes up. A map is not filled past 7/8 (the table refuses more). Not yet shown in the game:
whether it finds an added label.

Repacking (vicerpf's choice, issue #10): when changed text does not fit in the last page's 1 MiB, every
text of the table is written again into its pages, in the order the strings lay, the old texts nothing
points at dropped and equal texts shared; the pages before the last keep their place and size, the last
moves to the end of the resource. Only a table whose every map slot is a text's is repacked. In the game,
English `global` given 5 pages crashed at boot (an access violation reading string bytes as a pointer,
2026-12-19), and Russian `global` ships 4, so a new page is a last resort.

New string pages: text that does not fit the pages a table has starts a new page after the last. A string's word names its page as 4 + the page's number, which in every table of the
package is also its record's place + 1: the pages are records 3, 4, 5, ... after the values, the root and
the map. So a new page's record goes right after the last page's, the records that followed move down one
(in the Polish `global`, 0x956A9DF5 and 0x10075946 from 6 and 7), the whole list moves to the end of the
resource (+0x38 and its count at +0x4C updated) and the root's count of pages goes up. A table whose
pages are not those records is refused. The game crashed on a table given 5 pages (above); whether it
reads 4 where it shipped 3 is not tried.

The labels are 32-bit hashes; their text is not stored. vicerpf converts a resource with `0DRP` at +0x10
to JSON when it has these regions, and any other to XML, as a PSIN file (below).

The used size. After placing a resource 0x142593560 (Entry types) asks the store for a used size (vtable
slot +0x20, after the call at 0x142593E8E) and frees what lies past it. For the PSO stores that size is
`u16[root + 0x4E] << 12`, and 0 skips the trim: 0x142221680 for the stores with the handler vtable
0x1461CF6B0 (types 11, 111 and five more) and 0x14633C5E0 (type 108), 0x14089AE90 for 0x1461CED80
(type 73). One virtual block larger than 64 KiB is never trimmed; one of 64 KiB or less is cut to the
used size; with two virtual blocks a used size inside the first drops the second. In 52 of 52 tables
sampled +0x4E is `ceil(end of the region data / 4096)` when that is less than the block's page count,
else 0 (46 of the 52 have 0).

Writing back (vicerpf): changed texts are appended to the last page, which moves to the end of the
resource; its region record gets the new size and pointer, and the values their new offsets; the
resource is zero-padded to a multiple of 64 KiB (its virtual block is then one chunk) and must stay
under 32 MiB; +0x4E is written as 0, so nothing is trimmed (a nonzero +0x4E on a small padded table
would free the moved page). Labels must be the table's own: a new one would mean rehashing the map.

Checked against:
- the root: the constructor 0x140788530 of an empty object of this kind writes `0DRP` to +0x10 and 0x7A
  to +0x14; the base constructor 0x144DA6330 fills the page map; the fields +0x20 to +0x4C are from the
  data (52 tables), and the PSIN reader fills the same slots of an object of this kind (PSIN below:
  0x1420ACB90 puts the structure schemas at +0x28, the enum schemas at +0x30 and the blocks, which are
  the regions here, at +0x38, with their counts at +0x48, +0x4A and +0x4C, and 0x1409DFCCA reads the
  root's reference at +0x20); +0x4E is read by the used-size functions below;
- the stores: the one of type 0x6F is built by the call at 0x145BBDB18, the one of type 0xB by the call
  at 0x145C0B5BA; their place function is 0x142221460;
- the used size: 0x142221680 and 0x14089AE90, which end in `movzx eax, word [root + 0x4E]` and a shift
  by 12;
- the region kinds 0xA8478889 and 0x99331089: they are structure names, and the executable has a
  parser record for each, of the shape of the recipe structure's (A vehicle's colour and wheels): the
  name at 0x146BA8808 and 0x146BA8AB0, each followed by the size 0x10, the 16 bytes of an element
  above. What their fields mean is from the data;
- the region kinds 0x10 and 0x0101, the value word and the hash map: from the data, not checked
  against the executable. Every label of every table reads back, and an edited table read by the game
  showed its texts in memory (Writing).

Other PSO resources (vicerpf, src/pso/resource.rs). A resource that is not a text table is converted as
a PSIN file's data (PSIN, below): the schemas at +0x28 and +0x30, the regions at +0x38 as the blocks,
the root at +0x20, the same member types, XML and writing back (values in place; no checksum). The
pointers of the root and of the schema and region tables point into the virtual block (0x50000000 +
an offset) or the physical block (0x60000000 + an offset, which needs the entry's virtual size): the
map files of type 73 keep regions there.

Items added (vicerpf's choice). XML may add items to an array (types 82 and 92) or a map (113),
anywhere in it: each new item is a copy of the array's last item of its shape (the same types and
array sizes), and the XML's values then go in by place (a map file's entities are added so). A reference is a region and an
offset in it, so the region of the array is copied to the end of the virtual block (at a multiple of
16), the array's elements and the new ones after the copy, and the region's record gets the new size
and pointer and the array its new count, capacity and reference; nothing else moves, and the
physical block keeps its length. Whatever the copied item points at is copied too: the struct a
reference points at (a map file's entities are an array of references to the entity structs), the
items of its arrays and maps, and what those point at in turn. Each copy goes at the end of its own
region, so the new item shares nothing with the one it copies, with one exception: an array whose
items have no known size is hex in the XML, reference and all, so the copy keeps pointing at the
same items. A hash map (type 117) is copied with its whole table, so each key keeps its slot; one that does not decode is refused. After the last item or pair of the edit the virtual block is padded, once, to a whole 64 KiB when it
would otherwise take one memory block more than before (the page map has a slot for each) or when one of the moved
regions would lie across two memory blocks (Memory map of a resource). A block that was whole 64 KiB is padded again
by the next edit, which adds after the padding. Then the used size (+0x4E) is
written as 0, since a nonzero one would free the moved regions (Text tables, the used size). An
item marked `<Item delete="1">` is taken out: the items after it move down in place, the freed end is
zeroed and the count goes down. Not taken: items for an empty array. An item put in before the end, or
taken out, moves the items after it, and nothing renumbers what points at them by index, as a parent
entity may: the mod's author must.
Unmarked new items are the last ones of the XML's array. An item marked `<Item new="1">` goes in at
its place instead, and the other items are paired with the entry's around it, so items that hold
arrays of their own can go in the middle too. Both of story000's item tables in `catalog_sp.zmt`
(27,114 and 22,412 items) are sorted by key, so a new item goes at its sorted place: a copy of the
pistol's two items under a new key, each in at its place, rebuilt the 11.4 MB entry as 15.3 MB
(each table moves whole to the end of its block), and that converted back to the XML given. One map
file (ss_09_slod1_24_1026_1529.zmap of suburbs_south's ss_metadata.rpf) was rebuilt with a second
entity, a copy of its first 25 m away with its own ID: `verify --deep` finds no problem in the
rebuilt archive, the map file converts back to the XML given, and the other 5,760 entries are their
own bytes. In the game (the sixth launch): copies of four entities of `ss_07_hd_11_104_154.zmap`, 25 m
above their originals, were added the same way; the copy of a portable cabin was drawn on the metro track
above the original, and the copy of a building with a low-detail parent (`_0xD89231BD` 9) was not seen,
the camera could not be turned to it.

A hash map (type 117) takes a new pair, `<Item new="1" key="...">`, wherever it is put among the others. The key's group is
(h >> 7) modulo the groups, where h is the key's hash (type 117, below), or the next one with room when that is full, and the slot is the group's first free one. That
holds for all 419,983 pairs of the 18,719 maps in every 23rd entry of the package, and none of those maps is more than 7/8
full. A pair that would pass that puts the map in a new table of twice the groups at the end of its block, where every
pair is placed again by its key, and the old table stays as an empty one. The game ran with the mount table grown that way: 59 pairs,
and the props, map and peds of its three added packs were there.

The PSO resources of the package (`pso_resource_survey` in src/pso/resource.rs; every resource of the
types below read whole, and the first 20 of each archive of every other resource type, 85,992 in all,
none of which has `0DRP` at +0x10):

| Type | Resources | Text tables | Converted | No value as hex | Back byte for byte |
|---|---|---|---|---|---|
| 11 (zmt) | 28,328 (data.rpf 1,286) | 0 | 28,328 | 12,137 | 28,328 |
| 73 (zmap) | 166,072 | 0 | 166,072 | 0 | 166,072 |
| 74 (ztyp) | 6,308 | 0 | 6,308 | 0 | 6,308 |
| 87 (zas) | 15,067 | 0 | 15,067 | 0 | 15,067 |
| 108 (zascd) | 32,878 | 0 | 32,878 | 0 | 32,878 |
| 111 (zldbmt) | 30,511 | 30,511 | (JSON) | | |
| 113 (zkit) | 2,715 | 0 | 2,715 | 0 | 2,715 |
| 115 (zcov) | 8,415 | 0 | 8,415 | 1 | 8,415 |

No resource of types 93 and 94 was found. The values shown as hex, by member type (PSIN, below):
99: 62,736,235; 79: 16,364,909; 77: 10,350,117; 8: 5,827,725; 101: 3,109,642; 103: 926,301; 0:
852,947; 117: 783,279; 68: 704,144; 90: 45,120; 115: 33,889; 100: 19,618; 66: 1,308; 86: 785; 83:
696; 84: 133. These counts are from before the hash maps of numbers and of values in place were decoded. In every 23rd of these
resources since then, no map is left as hex, and all go back byte for byte. Where a container of a type not decoded (115,
90) holds most of a file, most of it does not reach the XML.

The parser records. The executable also describes the structures it reads, in `.data`, one record after
another and not aligned (found by their shape and by the name hashes of resources' schemas): a
structure record `{ u64 pointer to its member list, u32 name, u32 size, u16 (not known; 0x0080, 0x0100,
0x0180, 0x0200, 0x0580 or 0x0600 in 98 records found for three resources), u32 offset of each member
}`; its member list `{ u8, u16 count, u16 offset of each member's record from the list }`; a member
record of 0x28 bytes or more with the name at +0x18, the type at +0x1C and the subtype at +0x1D in the
older PSIN form's numbering (the parser's own), +0x00 to +0x17 zero in the file. A member's offset in
the structure is the structure record's offset of the same index. Examples: the structure of a
vehicle's recipe: record 0x146AF2C00, member list 0x146AF285E, 17 members, the first record at
0x146AF2883; another: record 0x146AF2828, member list 0x146AF25E2, 9 members. Checked against the
schemas the resources carry, mapping each record's type through 0x1402948A0: the first in picador's
vehicle metadata (17 of 17 members agree in name, offset and type), the second in a vehicle metadata
file of data.rpf (9 of 9), and the 13 structures of a map file of levels.rpf (11 records found, all
agree). Over all 182 structures of that data.rpf file, 71 records are found by this shape (a record of
the structure's name and size whose member count is the schema's, members named 0x100 not counted), 65
agree member for member and 6 do not: a bitset of subtype 2 that 0x1402948A0 makes 99 is 101 in the
resource, two strings of subtype 14 (79) are 77 in the resource, and in 3 the record's offsets and types
are those of the resource's members shifted by one (not explained). So a resource's own schema is not
always the executable's, and vicerpf reads a resource by its own schema. What reaches these records (a
table of structures, the code that reads them) was not found: the executable holds no 8-byte pointer to
the two structure records above and no rip-relative instruction addresses them. Converting does not need
it: each resource carries its schemas.

A new resource (src/pso/build.rs). `build` makes a resource from XML with nothing in it but what the XML says, on the
schemas of a file of the game (the donor). It keeps the donor's header, schemas, name tables (+0x40) and the list
of 16-byte IDs (+0x50), and lays the regions out anew. These rules are from the game's own files:

- One region for each type of thing, and a second one of a type only when the first would pass 1 MiB. The kind of a region is the
  structure's name, or the type code of the member for plain values (7 for references).
- The capacity of an array is its count. An empty array is a null reference.
- A structure is aligned to 1 << the high byte of the u16 at +28 of its schema.
- The fourth number of a type 51 value is its x again. Bytes no member covers are 0.
- The head of a type 113 map starts with the bytes 01 00.
- A text of type 68 is in place up to 14 bytes. A longer one, and every text of type 66, goes in a region of type 0x10
  with a zero after it.
- No region lies across two memory blocks. The page map has 8 bytes for each block after its first 0x10, with the
  number of virtual blocks at +8 and of physical ones at +9.

Checked by building files of the game again from their own XML, with themselves as the donor: 1,370 hold the same
values after it, and 574 were refused with a reason, such as a member type it can't write.

### PSIN (`.zmt` stored as a file, type 11; src/psin.rs, src/pso.rs)

Not every `.zmt` file is PSIN. Of data.rpf's 5,321 `.zmt` entries, 2,573 are PSIN files (they start
with `PSIN`), 1,462 start with `RBF0` and 1,286 are resources (`0DRP` at +0x10); vicerpf converts the
PSIN files, the RBF0 files (RBF0, below) and the resources (PSO resources, above).

A file of sections, each a 4-byte tag, a u32 length in big-endian order that includes these 8 bytes,
and the body. 2,517 of data.rpf's 2,573 PSIN files have, in this order: `PSIN` (the data), `LSCH`
(structure schemas), `LENM` (enum schemas), `LSNS`, `LGID`, `LRSC` (the root) and `CHKS`. Numbers
inside their bodies are little-endian. The other 56 are of an older form, `PSIN`, `PMAP`, `PSCH`,
`PSIG`, `STNS`, `CHKS` (52 files; 3 have `STDN` and 1 `STFN` before `STNS`), whose numbers are
big-endian (The older form, below; 62 files of the package: data.rpf 56, anim.rpf 3, packs.rpf 3).

- `LSCH`: first a header of 32 bytes for each structure: u32 name hash, u32 signature, 8 bytes, 8 bytes
  of 0xAA, u32 size at +0x18, u16 at +0x1C, u16 member count at +0x1E. Then every structure's members
  back to back, in header order, 16 bytes each: u32 name hash, u32 offset, u8 type, u8 sub, u16 ref,
  u32 extra. A member named 0x100 describes the element of the container member whose `ref` is its
  index.
- `LENM`: first a header of 24 bytes for each enum: u32 name hash, 4 bytes, 8 bytes of 0xEE, u32 count
  at +0x10. Then the values, 16 bytes each: s64 value, u64 name.
- `PSIN`: a table of blocks, 16 bytes each `{ u32 type hash, u32 size, 0xAA x 8 }`, then the blocks, each
  starting at a file offset that is a multiple of 16. A block's type is the structure (or, for a type
  below 0x100, the member type) of the records it holds. A reference is a u64: block number (from 1) in
  the low 20 bits, byte offset in the block in the next 36 bits; it is null when its low 56 bits are 0.
- `LRSC`: a `0DRP` resource header of 0x50 bytes (in all 2,517 files): `0DRP`, u32 0x7A, 8 bytes, the
  root's reference at +0x10, five 8-byte slots of 0xBB (+0x18 to +0x37, and +0x40), then u16 counts at
  +0x38 (structures in `LSCH`), +0x3A (enums in `LENM`) and +0x3C (blocks), which match the sections in
  all 2,517 files.
- The root is the structure the `LRSC` reference points to, of its block's type. It is not the first
  block in 1,404 of the 2,517 files (main_colortable.zmt: block 3 of 3). A root of type 0xDE396FE2 is
  the binary-XML kind below (1,025 files of the package: all 1,012 of script.rpf's and 13 in the
  archives under `pack`).
- `CHKS`: `{ u32 BE file length, u32 BE checksum, 0x7A707070 }`. The checksum is joaat over signed bytes
  (movsx), seeded 0x3FAC7125, of the whole file with those two fields zeroed.

Member types (sizes from 57,105 structures and from the game's byte swap, below; values checked against
the data):

| Type | Value |
|---|---|
| 1 | bool |
| 16 to 23 | s8, u8, s16, u16, s32, u32, s64, u64 |
| 32, 33 | f16, f32 |
| 48, 49, 50, 51, 52 | 2, 3, 3, 4 and 4 floats (8, 16, 12, 16 and 16 bytes) |
| 53, 54 | 3x4 and 4x4 floats |
| 74, 75 | 32-bit name hash (joaat) |
| 96, 97, 98 | enum of 1, 2, 4 bytes; extra = the enum's hash (`LENM`) |
| 5 | a structure inside this one; extra = its hash |
| 7 | a reference to a structure (the block's type says which) |
| 80 | a fixed array of `extra` elements |
| 82 | array `{ u64 reference, u16 count, u16 capacity }` |
| 92 | array `{ u32 count, u32 capacity, u64 reference }` |
| 113 | map `{ u8, 7 bytes, u64 reference, u16 count, u16 capacity }` (24 bytes): `count` pairs, each a structure of the type of the block the reference points into |
| 117 | hash map `{ u32 groups, u32 count, u64 reference }` (16 bytes): see below |

Type 117 holds `extra` as two member numbers, the key's (low 16 bits) and the value's (high 16 bits). Its
reference points at `groups` groups (a power of two), each 16 control bytes then 16 slots. A slot is a key and
a value, and its size is in the schema: the block's structure holds a fixed array 0x93C495AF of 16 at +16, whose
structure has the key (0x6098A50E) at 0 and the value (0x063FA3F2) after it. The value can be of any type: a
number, a structure in the slot itself, a reference or another map. A u32 key with a reference takes 16 bytes,
so a group of those is 0x110. A control byte is 0x80 for an empty slot, else h & 0x7F, and `count` is the
number of full slots. h is the key itself for a hash (74, 75, 77, 79). For a number it is the last step of
MurmurHash3, in 32 bits for the types 17, 19, 20, 21, 96 and 98 and in 64 bits for 22 and 23. A key is in the
group (h >> 7) modulo the groups, or in the next one with room, and the first group comes after the last. An
empty map is 16 zero bytes. An anim scene (`.zas`) has three at its root, keyed by joaat:
`scripted@activities@gym@curl_bar` has 21 pairs in 2 groups (`ped`, four props of one structure type and 16
others), 6 and 7. The structures of the second and third hold maps of their own keyed by `ped` and the four
props, and two of the props' keys are models of `am_gym.ztyp`. In a sample of every 20th PSO resource, the 437
anim scenes now convert with no value as hex, and every resource converts back byte for byte. vicerpf shows each pair as `<Item key="...">` with the structure in its
`<value>`. The key is not a value: changing it would leave its control byte and group wrong, so a changed key is
refused. An empty map is shown as `n="0"` and cannot get a pair yet. A map stays hex when a key is not where the
game would look for it, and so does every map of the older form. XML that vicerpf 0.9.9 or before wrote shows more
maps as hex, and it still applies. XML that 0.8.0 or before wrote shows them all as hex: it is refused with
"convert the entry again" rather than applied.

Types 48 and 50: the game swaps a value of type 48 as two u32 (0x14407C9F0) and one of type 50 as
three (0x14407CA10, the u32s at +0, +4 and +8) when it reads the older form (0x145B4C5B0). In the
schemas of data.rpf's PSIN and resource files and of the 8,359 resources of three archives
(`cine.rpf` of anim.rpf, `vehicle_metadata.rpf` of packs.rpf, `ss_metadata.rpf` of levels.rpf), the
member after one of type 50 starts 12 bytes on in 9,196 of 9,196 cases and the member after one of
type 48 8 bytes on in 4,503 of 4,504 (16 in the other). A map file's positions of type 50 read as
three floats end in a height, and type-48 values read as two floats are pairs such as (-6.28, -6.28)
where an f64 gives -12779.53 or a denormal. Builds before this one read 48 as an f64
and 50 as two floats (8 bytes); their XML still applies where such a value is unedited, and an edited
one is refused with that reason.

A map's first byte is 1 in all 23,986 maps of data.rpf's files. In every non-empty map there (5,649)
the pairs are structures named 0x100 to 0xCFF that hold a key and a value, of the types of the members
at the map member's `extra & 0xFFFF` and `extra >> 16`. In 5,623 maps the pair structure has just
those two members; in the other 26 the value is an array (13) or a map (13), and the pair structure
also has the members named 0x100 that describe that container's elements (3, 4 or 6 members in all).
In all 4,472 maps of more than one pair the keys are in ascending order, but not strictly: of 4,087
maps with hash or u32 keys, 16 have two equal keys next to each other; of 56 with 8-byte keys, 5; of
327 with 4-byte enum keys, 38, and 4 are in order only when read as signed numbers (the other two
have a 1-byte enum key and a type-77 key, in strict order). Whether the game needs the
order (a binary search, say) is not known; vicerpf writes an edited key as given, unchecked.

Type 68 is a text of UTF-8 bytes, in 16 bytes (42,110 values in the package). The byte at +0xF says which form it is in:

- **Top bit set:** the text is in place from +0, zeros follow it, and the low 7 bits of +0xF are its length.
- **Top bit clear:** +0 is a u64 reference to the characters, +8 a u16 length and +0xA a u16 capacity, the length
  plus 1. +0xC is a u32, 1 in all but 2 of 12,589 such values. The characters are in a block of type 0x10,
  one text after another with a zero after each and no padding.

An empty text is 16 zero bytes, or a length of 0 in place. In 14,919 different PSIN files, 401 have a type 68 and
62,219 values in all. The longest text in place has 14 bytes there. A text of 15 bytes would fit but is always a
reference. 0x145B4C5B0 swaps the u32 at +0 and the two u16 at +8 only when the top bit is clear, and 0x140C0F8E0
lists the reference (kind 0xA).

vicerpf shows a text as text, one on its own and in a list. A new text of up to 14 bytes goes in place. A longer
one goes at the end of the block its old text is in, or of the first block of type 0x10. Only the changed value
points at it, so values that shared the old text keep it. Two values that get the same new text get one each. The old characters stay in the file. A file with no block
of type 0x10 takes texts of up to 14 bytes, and a longer one is refused. A text that XML can't hold or that isn't
UTF-8 is shown with `hex="1"`, and so is every text of the older form (type 200), whose layout is not known. XML
from 0.9.9 shows every text, and a list of them, as hex, with the digits of all the bytes up to the next member. It
still applies, and so does a patch that sets or expects that hex. The changed file has to read back. Hex with a bad
length, with 15 bytes in place, or with a reference that is outside the file's blocks, is refused. Hex of characters that aren't UTF-8 or that
XML can't hold goes in as it is, and stays hex.

Type 66 is a u64 reference to a text of UTF-8 bytes in a block of type 0x10, with a zero after it. The low 20 bits
are the number of the block from 1, and the next 36 bits are the offset in it, as in the other references. No length
is stored. A car's model name is one, for example. An empty text is a reference to a zero.
All 783 different PSIN files with a member of this type in a set of 28,054, and the 1,940 resources of `vm0.rpf`,
come back byte for byte.

vicerpf shows it as text when the reference points at the start of a text: at the start of the block, or right after a
zero. The text has to be UTF-8 that XML can hold, with a zero after it in the block. Any other value is shown with
`hex="1"`, and so is a null reference and every one of the older form. A new text can have any length. It goes at the
end of the block its old text is in, or of the first block of type 0x10, with a zero after it. Only the changed
value points at it, so values that shared the old text keep it. The old text stays in the file. A new text is refused
when the file has no block of type 0x10. XML from 0.9.9 shows every one as hex. It still applies, and so does a patch
that sets or expects that hex. 16 hex digits always mean the reference, also without `hex="1"`, unless the value has that
text already. A changed reference has to be null or point into a block of type 0x10, or it is refused. An unchanged one
goes through as it is.

Many values can point at one text. When the texts shown add up to more than eight times the file's size, vicerpf shows
the values that go over it with `hex="1"`. They can still be changed to text.

Other types are not decoded; vicerpf shows their bytes as hex. What the game does with them, from the
structure-walking functions named below (values: the members of these types in the XML of every PSIN
file of the package, from the survey `psin_survey` in src/pso.rs):

| Type | Bytes 0x145B4C5B0 swaps | Reference in 0x140C0F8E0's list | Values |
|---|---|---|---|
| 8, 79 | one u64 | no | 276,238; 935,867 |
| 12 | one u32 | yes (kind 4) | 47,464 |
| 13, 34 | four u32 | no | 14,156; 1,346 |
| 64, 99 | none | no | 7,296; 121,896 |
| 66, 90 | one u32, as type 7 | yes, at +0 (kind 2, as type 7) | 371,686, shown as text (above); 81 |
| 77 | one u32 | no | 0, shown as a hash (above) |
| 83 | its elements, then a u32 count after them | an array in place (kind 0xC, with `extra` and the element size), as type 80 | 9,654 |
| 84 | a u32 count at +4, its elements from +8 | the same, as type 80 | 1,540 |
| 100, 101, 104 | `ref` bits, in u16, u32 or u64 words | no | 41,908; 1,075,062; 13,205 |
| 115, 117, 118, 119 | two u32 at +0, a u32 at +8 | yes (kind 9) | 12,677; 1 (a map that is not where it should be); 251; 721 |

A reference or array that leads to a type outside the schema is hex as well, and so is a member of
the older form that has no type (130,511 values).

The older form (`PMAP` and `PSCH` instead of `LSCH`, `LENM` and `LRSC`; 62 files of the package).
CodeWalker's PSO reader for GTA V's files of this form (Pso.cs, MetaXml.cs;
github.com/dexyfex/CodeWalker) gives the sections and records; what differs here is said. Numbers are
big-endian.

- `PMAP`: u32 root block at +8, u16 0 at +0xC (all 56 of data.rpf), u16 block count at +0x10, 6 bytes
  of 0x70, then 16 bytes a block from +0x18: `{ u32 type, u32 offset from the start of the PSIN
  section, u32 0, u32 size }`. A type below 0x100 is a member type of the table below (0x145B926C0: 11
  and 13 to 16 give none, 12 gives 66, the others what 0x1402948A0 gives with subtype 0).
- `PSCH`: u32 count, then `{ u32 name, u32 offset from the section start }` an element. A structure
  (first byte 0): u16 member count at +2, u32 size at +4, 4 bytes, then 12 bytes a member: `{ u32 name,
  u8 type, u8 subtype, u16 offset, u32 reference }`. The subtype's top 2 bits are bits 16 and 17 of the
  offset (0x145B60E90; CodeWalker has 16-bit offsets). The reference is a structure's or an enum's hash
  for types 12 and 14, else two u16: for a container, the high one is a count (a fixed array's length)
  and the low one's 12 low bits the index of the member named 0x100 that describes the element. An enum
  (first byte 1): u16 count at +2, then 16 bytes a value from +4: `{ u32 name, 4 bytes, s64 value }`
  (CodeWalker: 8 bytes, `{ name, s32 value }`).
- A reference is a u32 `block | offset << 20` and 4 zero bytes. CodeWalker reads the block from the low
  12 bits and the offset from bit 12; here all 920 references of data.rpf's 56 files that are not null
  land inside their block when read with 20 bits, 160 when read with 12.
- The member types: the game gives each member the type of the form above from its (type, subtype &
  0x3F) with 0x1402948A0 (jump tables at 0x146763808 and 0x1467638AC, byte tables at 0x1465A1E80 for
  strings and 0x1465A1E90 for arrays). A subtype past the end of its list, and types 8, 9 and 10
  (vectors to CodeWalker; 19 members in data.rpf's files), give none.

| Type | Subtype: member type |
|---|---|
| 0 to 7 | 1, 16, 17, 18, 19, 20, 21, 33 (bool, s8 to u32, f32) |
| 11 | 0: 64; 1, 2: 66; 3: 68; 4: 69; 5: 71; 6: 73; 7, 8, 9: 74; 10: 75; 11, 12: 77; 13: 78; 14, 15: 79 |
| 12 | 0: 5; 1 to 4: 7; 5: 12; 6: 10 |
| 13 | 0: 82; 1: 83; 2: 80; 3: 88; 4: 80; 5: 86; 6, 7, 8: 90; 10: 92; 11: 84; 12: 94 |
| 14 | 0: 105; 1: 98; 2: 97; 3: 96 |
| 15 | 0: 101; 1: 100; 2: 99; 3: 103; 4: 104 |
| 16 | 1: 113; 2: 115; 3: 117 |
| 17 to 40 | 54, 56, 49, 51, 52, 53, 54, 56, 34, 2, 3, 22, 23, 32, 22, 23, 35, 8, 48, 52, 57, (38) 0: 118, 1: 119; 13, 50 |
| 200 to 206 | 68, 73, 92, 82, 115, 117, 113 |

The game reads such a file so (0x14407E700, from 0x14407ECDB, when there is no `LRSC`): it swaps `PMAP`
(0x145F029B0) and `PSCH` (0x14407C850: the reference of types 12 and 14 as a u32, else as two u16) in
place, makes the same 0x60-byte resource as for `LRSC` (0x140788530) with the 8 bytes at `PMAP` +8 as
the root's reference (0x14407ED70), its structures and enums from `PSCH` (0x145B60AB0; a structure
0x145B60BA0, a member 0x145B60E90, which fills `ref` and `extra` by the type's high nibble), its
regions from `PMAP` (0x145DE2500), and swaps each block's values by that schema (0x145B925D0, through
0x145B4C5B0). vicerpf reads the file the same way but does not swap: it reads the numbers big-endian,
by the widths 0x145B4C5B0 swaps (u16, u32, u64; vectors and matrices as u32s, types 48 and 50 among
them). data.rpf's 56 files use, as (type, subtype): bool, u8, s32, u32
(0 and 1), f32 (0 and 2), the vectors 8, 9, 10, 19, 20 and 36, strings 2, 3, 7, 8 and 14, structures
0, 3 and 4, arrays 0, 1, 4 and 10, enums 1, bitsets 0 and 1, maps 1.

The binary-XML kind (forge9's reader; script.rpf's placement files). When the schemas have a structure
named 0xDE396FE2 and a block of that type, that block is a document. It holds five arrays, each
`{ u32 count, 4 bytes, u64 reference }`: attributes at +0x00, strings at +0x10 (not read), vectors of
three floats at +0x20, u64s at +0x30 and nodes at +0x40. An attribute is 16 bytes: u32 name hash, u32
value hash, u32 raw value, u8 type (0 string, 1 vector, 2 float, 3 integer, 4 bool, 5 64-bit hash). A
node is 16 bytes: u32 name hash, then u16 parent, first child, next sibling, previous sibling and first
attribute, and a u8 attribute count.

Writing back (vicerpf): the XML starts at the root (its root element's `block` attribute names the
root's block) and holds one element a value, in order; converting back walks the same order and writes
only the values whose text changed, in place, then the checksum. References cannot change. Items may
be added to an array (82, 92) or a map (113), anywhere in it (a sorted map's new key at its place):
the array is written again, the old items and the new ones, at the end of its own block, which grows
in place. In a block of a structure the new records start a whole record on, and the block's size
stays a whole number of records: the game steps through such a block one record at a time (all 22
typed blocks of stock `catalog_sp.zmt` are whole records). A copy 8 bytes off had the bytes before it
read as a record, which set its array's capacity over its reference, and the game stopped on that
reference. Every later block and section moves on by what the block gained, padded to 16 (after
the section's last block, that and its padding to 16), the block's size in the
table and the `PSIN` section's length follow, and the count, capacity and reference are set. A
reference is a block number and an offset in its block, so none other changes. The old items stay in
the block, unused. Not for the older form. What is not taken, and what an item put in before the end
means for indices and for items that hold arrays, is as for a resource (Resources, Items added). Seen in game: the colour table (`main_colortable.zmt`,
data.rpf `aeedada88c420773.zmt`) grown from 1,010 to 1,018 colours, all 1,010 stock ones kept; the
eight new names drew in a phone screen. An unedited file gives the same bytes. XML from earlier builds has no `block`: it
started at the first block and showed maps as hex, and it is applied that way, so the values it holds
go where they went before. A `block` that is not the root's block is refused, and so is XML without
`block` for a file of the older form (earlier builds wrote its schema only) or a resource.

Checked against:
- the reader 0x14407E700 (the only caller is 0x1409DFC30, from 0x1409DF9D0, from 0x1409DF920, which
  compares the first four bytes with `PSIN`): it compares each section tag, read big-endian, with 23
  constants: PSIN, PSIM, PSIG, PSCH, PSCG, PMAP, LSCH, LENM, LENL, LSNS, LSNR, LGID, LRSC, LRSB, GUID,
  CHKS, STRD, STRE, STRF, STFM, STFN, STNS, STDN. Only those of the two forms above were seen in the
  files;
- the older form: the functions named in The older form; the type table is 0x1402948A0 read whole;
- the checksum: the seed 0x3FAC7125 is loaded at 0x14407EB92 and the hash 0x144DD1900 called at
  0x14407EC47, in that reader, which checks it when its caller asks;
- the root: when the file has `LRSC`, that reader calls 0x1420ACB90, which makes a 0x60-byte resource
  (0x140788530 writes `0DRP` at +0x10 and 0x7A at +0x14), copies the `LRSC` body but its last 8 bytes
  to its +0x10, and fills the slots: +0x28 the `LSCH` body, +0x30 `LENM`, +0x38 the block table (each
  entry's 0xAA bytes become its block's address), +0x40 `LSNS`, +0x50 `LGID`, with the counts at +0x48,
  +0x4A and +0x4C. Then
  0x1409DFCCA reads the root's reference at +0x20 (the body's +0x10), takes the block `r & 0xFFFFF`
  and that block's type from the table (0x1409DFCF2), and passes the type to 0x144E95640; for a
  reference whose low 56 bits are 0 it takes a fixed value instead (0x1409DFCDF, 0x1409DFD1D);
- the reference form: 0x145161330 (an array's elements) tests `r << 8` for null, takes the block
  `r & 0xFFFFF` and adds bits 20 to 55 (`bextr` 0x2414) to the block's address; it reads an array's
  reference at +0 for types 82, 86, 88 and 90 and at +8 for 92 and 94, and takes the elements in place
  for 80 and 83;
- the map (113): 0x140C0F8E0 lists the members that hold references, as `offset << 8 | kind`; for 113
  it lists +8 with kind 5 (0x140C0FB90), the kind of an array 82's reference at +0 (0x140C0F955).
  0x145B4C5B0 swaps a member's bytes by its type; for 113 it swaps the u32 at +8 and the u16 at +0x10
  and +0x12 (0x14407CAF0), and leaves the first byte. The pairs' type and order are from the data,
  above;
- the sizes of the decoded types: 0x145B4C5B0 swaps a member's bytes by its type through the jump
  table at 0x1467635F0 (entry `type - 2`; types 0 and 1 take the branch at 0x145B4C5D1 that swaps
  nothing): 16, 17 and 96 nothing; 18, 19, 32 and 97 a u16 (0x14407C9C0); 20, 21, 33, 74, 75 and 98 a
  u32 (0x14407C9D0); 22 and 23 a u64 (0x14407C9E0); 48 two u32 (0x14407C9F0); 50 three u32
  (0x14407CA10); 49, 51 and 52 four u32 (0x14407CA30); 53 twelve u32 (0x14407CA50); 54 sixteen u32
  (0x14407CA80). So 48 is two 32-bit words, not one f64, and 50 is three. The data agrees: in the
  2,517 files of data.rpf the room up to the next member is 8 bytes for 853 of the 854 members of type
  48 and 12 bytes for 7 of the 8 of type 50 (16 for the other); the 34,510 values of type 48 in their
  blocks all read as two floats that are 0 or of a size from 1e-6 to 1e7, and 1,465 of them read as an
  f64 that is neither. vicerpf reads 48 as two floats and 50 as three, as the game swaps them (Types 48
  and 50, above);
- the other types: forge9 for the section chain, the schema records and the document; the meaning of
  each decoded type from the data. Every PSIN file of the package comes back byte for byte (17,766
  files of both forms; not the 1,012 binary-XML documents of script.rpf, which are not written back;
  `psin_survey`).

### RBF0 (`.zmt` stored as a file, type 11; src/rbf.rs)

The game's binary XML: a tree of named elements with attributes, values and text. 1,493 entries of the
package begin with the four bytes `RBF0` (a survey of the zmt entries of every archive and of every
other entry stored as it is; 1,462 in data.rpf: 1,168 in the UI content archive, 156 in the credits
archive, 125 in a third, 1 in a fourth and 12 in data.rpf itself; 31 elsewhere: 11 in packs.rpf, 9 in
a levels.rpf archive, 6 and 3 in the story and rest-of-world pack archives, 1 each in anim.rpf and
textures.rpf). They are the menus, HUD layouts, credits and tuning files; the other .zmt of
data.rpf are PSIN files (above) and resources. All numbers are little-endian. The file is:

```
"RBF0"
[ u16 0xFFFB, u16 version ]     the version word is missing in 3 of the 1,462 files of data.rpf
element                         exactly one; the file ends with its last byte
```

A token is a u16 `type << 12 | id`; when the u16 is 0xFFFE a u32 `type << 28 | id` follows. `id` is an
index into the file's name table, which grows as the file is read: the first use of a name is the next
free index and is followed by `{ u16 length, bytes }` (no terminator); later uses are the token alone.
Element names, attribute names and value names share the table. The writer gives indexes in order of
first use. A token with type 0xF is one of these:

| Token | What follows |
|---|---|
| 0xFFFB | u16 version. 1: integers and floats below are 8 bytes (an s64 and a double). Without the token, or any other version: 4 bytes (an s32 and a float). |
| 0xFFFC | u32 length, bytes: a comment. The game's reader skips it. Not in any file seen; vicerpf refuses it. |
| 0xFFFD | u32 length, bytes: text of the element it is in. |
| 0xFFFF | the end of the element. |

Any other token is a named node, by its type:

| Type | Node |
|---|---|
| 0 | element: u16, u16 (0 in every file; the reader drops them), u16 attribute count, the attributes, then nodes up to its 0xFFFF |
| 1 | integer, as many bytes as above |
| 2, 3 | true, false (no bytes) |
| 4 | float, as many bytes as above |
| 5 | three f32 (not in any file seen) |

An attribute is a token and a value: type 1 and 4 as above, 2 and 3 with no bytes, 6 a string `{ u16
length, bytes }`. Types 1 to 5 as a node stand for an element with the attribute `value` (x, y and z for
type 5), which is how the game's reader builds them: the writer stores an element with no children whose
only attribute is a `value` of type 1, 2, 3 or 4, or only x, y and z, as one token.

In data.rpf: 536,374 elements; attributes: 109,607 strings, 1,111 integers and 474 floats, none of the
other kinds; nodes: 29,351 integers, 3,623 true, 3,738 false, 38,794 floats, none of type 5; 287,145
texts, each the only child of its element, 287,115 of them a UTF-8 string with its NUL (the length
counts the NUL). The other 30 are binary: the element has an attribute named `content` and its value is
arrays of floats (64 to 288 bytes). The game compares an attribute's name with `content` when it reads
and when it writes and keeps a code made from its value (0x14080e45b to 0x14080e475, 0x144065c17 to
0x144065c3c), which the text writer uses to cut the data to a multiple of its element size (0x1440660e0);
the function that makes the code (0x1411cc510) compares the value with 24 names, strings of the
executable, and returns 1 to 23 (two names give 1, the others 2 to 0x17 in the order of the compares;
the first twelve pairs read one by one, the others by the order of the jump targets), so the code
selects the kind of the text (a string encoding or an array of a given element type). The files of
data.rpf hold two values there: one of the 24 names, an array of two-float vectors (30 elements), and
one that is not among them (29), so what code the second gets was not read; vicerpf keeps such text as
bytes. 1,459 files have the version
word (1), 3 do not. Negative integers occur (1,038). Names are ASCII letters, digits and `_`, but for a colon in an
attribute name of one file, and a file has up to 204 names.

vicerpf writes the XML `<rbf version="1">` around the root element (no `version` for a file without
the word). Names are the file's; a character that is not a letter, digit or `_` in a name is written
`_xHHHH_` (its code point in hex), as is a leading digit or a `_` that begins such an escape. An
attribute value is text; other kinds carry a prefix, `int:12`, `float:0.5` and `bool:true` (a float
whose text would not read back to the same bits is written as its bits, `float:0x7FF8000000000000`); a
string that itself begins `int:`, `float:`, `bool:` or `str:` is written with `str:` before it. A node
of type 1 to 4 is `<name value="int:5"/>`, of type 5 `<name x="float:1.0" y="float:2.0" z="float:3.0"/>`.
Text is the element's content when it is the only child and is a UTF-8 string with its NUL and no
other NUL; any other text is `<rbf-text>` (the same) or `<rbf-bytes>` (hex pairs) among the children.
Back, the file is written whole from the XML: names in order of first use, an element's attribute count
and a string's length from what is there. Edits taken: any value, an attribute's string up to 65,535
bytes (its u16 length), text of any length (its u32 length: the loop's 0xFFFD case, 0x14128bf0d, reads
the u32 into +0xA8 and hands the text on in pieces of the reader's buffer, the size at +0x78, until it
is used up), elements and attributes added, removed or renamed, the version word 1 or none (the game's
files; another is refused, as what it would mean is not known). Elements nested more than 256 deep are
refused both ways (the deepest of the game's files has 37), so a damaged file or a hand-made XML is an
error, not a stack overflow. Refused, with the element and line
or the offset: an integer of another kind than its prefix (above 9,223,372,036,854,775,807, or beyond 4 bytes in a file without version
1), text beside child elements outside `<rbf-text>`, an element with words other than 0 where the game
has them, a comment token or a version token inside an element (the game's loop takes 0xFFFB anywhere and sets the
width flag; no file has one, so vicerpf does not guess where it would belong), a second root. `to_xml` reads its own XML back and writes it again, and
refuses a file that would not give the same bytes; none of the 1,493 is refused.

Checked against:
- the registration of the format: 0x145a7de40 registers the document kinds xml, json, rbf and pso (kinds
  1 to 4). For `rbf` (string 0x1467816a7) it gives the test 0x14135a290 (`cmp ecx, 0x30464252`), two
  makers of a reader (0x1416b31c0, 0x144065860) and two of a writer (0x1440658c0, 0x144065900);
- the writer (vtable 0x1465a0790): header 0x144065a10 (`RBF0`, 0xFFFB, 1), comment 0x144065a80, element
  0x144065af0 (the two zero words, the count and the attributes by type), leaf or element 0x144065cf0 (the
  one-token forms), text 0x144065ee0 (0xFFFD, u32 length, patched afterwards when the text comes in
  pieces), end 0x144066040 (0xFFFF), names 0x144066130 (the table, `type << 12 | id` up to 0x1FFF, else
  0xFFFE and the u32). The writer's short form for ids 0x1000 to 0x1FFF overlaps the type bits, so the
  reader would take another type and id; vicerpf writes the long form from 0x1000;
- the reader (vtable 0x1465a0740): the token 0x1451d2070 (0xFFFE, `>> 12`, `& 0xFFF`, a new name when the
  id equals the count), the loop 0x14128be20 (jump table 0x146762ed0: 0xFFFB sets the width flag at +0xB0,
  0xFFFC is skipped by 0x144066720, 0xFFFD is delivered as text, 0xFFFF ends an element), an element's
  words and attributes 0x14080e220 (table 0x146762f54), the one-token nodes 0x1453eb1d0 (table
  0x146762f3c). Integers and floats are 8 bytes when the flag is 1 (0x14080e35b, 0x14080e3c9);
- the layout is also, for the first byte pair of a token, CodeWalker's (https://github.com/dexyfex/CodeWalker,
  `CodeWalker.Core/GameFiles/MetaTypes/Rbf.cs`, by Neodymium, MIT), which reads GTA V's `RBF0`: a byte for
  the name index and a byte for the type (0x00 element, 0x10 u32, 0x20 true, 0x30 false, 0x40 f32, 0x50
  three f32, 0x60 string), a name defined at its first use as `{ u16 length, bytes }`, 0xFD 0xFF and a
  s32 length for bytes, 0xFF 0xFF as the end, and an element's two dropped words and attribute count. For
  ids below 256 those two bytes are this game's u16 token. What differs here: ids up to 0xFFF and the long
  token, the header word and with it 8-byte numbers (signed integers, doubles), the comment token, and
  that the same name is used with several types (a name's type is the token's, not fixed at its first
  use). That source was read for the layout; no code was taken;
- all 1,493 entries parse to their last byte and come back byte for byte from their XML (the surveys in
  src/rbf.rs).

### Models (`.zdr`, `.zdd`, `.zft`, types 2, 4, 3; src/model.rs) and `.zvert` (type 18)

Resources (Resources above). vicerpf finds drawables by their shape, at any multiple of 16 in the
virtual block: a model list at +0x50 whose models have geometries of the shape below. So it reads a
dictionary's or a fragment's drawables without their own roots.

- Drawable: +0x10 shader group, +0x30 and +0x40 bounds, +0x50, +0x58, +0x60 and +0x68 four model lists
  `{ pointer to model pointers, u16 count at +8 }`; +0x50 is the high-detail one, the one vicerpf converts.
  The other three are 0, or a value that is no address, where a drawable has fewer levels.
  A drawable without a shader group (a fragment's child) uses the first one's.
- Dictionary of drawables (type 4 root): hash array +0x20, pointer array +0x30, count u16 +0x38, as a
  texture dictionary.
- Shader group: +0x10 shader pointers, +0x18 u16 count. Shader: +0x00 name hash, +0x08 parameter values,
  +0x10 texture pointers, +0x20 parameter table `{ u8, u8 texture count, ... }` then 8-byte `{ joaat of
  the name, u32 }`: for a texture, the second word / 4 is its place among the texture pointers
  (0xC8E8C282 `DiffuseTex`, 0x1E77BF4C `BumpTex`, 0xC6F46E79 `SpecularTex`). A texture object's +0x30
  points to its name record, whose +8 is the hash the texture stores are keyed by; 0x5D7A3A87CC19967D
  stands for no texture.
- A normal map's red points to its right and its green down the picture (+v), the other way up from glTF's. The clothes' pixel shader
  `PS_DeferredPedTexturedNC` makes n = normalize(T (2 red - 1) + B (2 green - 1) + N sqrt(max(0.0001, 1 - x^2 - y^2))), B the way v grows. The
  pictures say the same: read as slopes, those of a surface have no curl, and in the 24 of 27 normal maps of a man, a dog, a
  deer, an alligator, a chair, a barrel, a bench grinder and a helmet where that tells the two ways apart, green is down. vicerpf turns it over for glTF.
- A shader's render group is the low 7 bits of its byte +0x39: 0 solid, 1 see-through, 2 decal, 3 cut-out. The byte
  +0x3C is 1 << group and +0x3D is 0xFF. It is so in all 3,470 shaders of 2,118 prop files from 16 archives (2,790
  solid, 73 see-through, 264 decal, 341 cut-out, and 2 of a group 6 whose use is not known). The names come from what
  those props are, not from the executable. A stock shader of group 1 was seen in game (2026-12-23): a wall shows
  through the panes of a door and a window. The high bit of +0x39 is set in 2,021 of the 3,470, and what it does is not
  known.
- The parameter table, as far as vicerpf reads it (from the vehicle and ped shaders, not from the
  executable): byte +1 is the number of texture entries and byte +4 the number of all entries (a shader
  with 23 texture entries and 75 others has 0x62 there, one with 7 and 59 has 0x42). The other entries
  follow the texture ones, `{ joaat of the name, u32 }` with the u32 = 3 (floats), the offset in bytes
  into the values at bit 8 (9 bits) and the number of floats, 1 to 4, at bit 22 (3 bits). The values are
  in the block shader +0x08 points to, whose first 8 bytes are a pointer to its byte 8, where they start.
  The paint shaders of the five vehicles looked at hold 75 of them: single floats, and two vectors,
  (1, 1, 1, 0) and (0, 0, 24, 24); none is a colour.
- Where a model's textures are (all 48 vehicle archives: 38,335 models, 115,309 materials, one per
  shader of a drawable): the texture objects of the shaders are references, 0 of 113,362 diffuse slots
  hold a size or pixels, and the vehicle archives hold no texture dictionary. 94,641 materials (82%)
  name 0x5D7A3A87CC19967D as their DiffuseTex, 862 (0.7%) have no DiffuseTex (shaders without any
  parameter), 17,189 (15%) name a texture that the stores hold and vicerpf decodes, 2,617 (2.3%) one the
  stores hold in DXGI format 65 (8-bit alpha, 893 materials) or 29 (sRGB RGBA, 1,724) that earlier
  builds of vicerpf did not decode; it decodes both now (Texture dictionaries, PNG), which was not counted
  again over the 115,309. 1,002 named a hash no store holds before the duplicates tables below were read, 0
  after. Of 94,056 of those no-texture materials (a count that leaves out a fragment's children without
  shader group), 83,767 leave the slot 0x2C8D7182 (`TintPaletteTex`) empty and 10,289 put a texture in it.
  Of the 341 materials the duplicates tables gave an image, 319 name a 4 x 4 texture, a placeholder
  rather than a picture (227 one texture and 83 another, each a single colour; 9 two more), and 22 a
  texture of 512 x 256 or larger.
- Duplicates tables, `ttdb/globalduplicates.ztdup` (a file without a type, in textures.rpf and in the
  packs' archives): `EDUP`, a u32 count n, then n pairs `{ u64 hash a model names, u64 hash the stores
  hold }`, sorted by the first. The game's reader 0x141ACD830 loads them: it keeps the two columns as
  arrays and, for n from 0x401 to 0xFFFF, a table of 1,024 u16 indexed by the top 10 bits of the first
  hash. In textures.rpf n = 17,431: all 17,431 second hashes are in a texture store and no first one is;
  core_restofworld.rpf has n = 33, shared_minigame000.rpf 4, story000.rpf and core_restofworld001.rpf 0,
  and the same holds. More data follows the pairs (687,060 bytes in textures.rpf), which that reader
  does not use; its layout is not known, and where the game asks the table was not followed. The 10
  hashes that vehicle shaders name and no store holds are all first hashes of textures.rpf's table.
- Model: +0x08 geometry pointers, +0x10 u16 count, +0x18 bounds, +0x20 a pointer to a u16 shader index
  for each geometry, +0x36 u16 the geometry count the game takes (the same as +0x10 in every model of
  the package).
- Geometry: +0x08 vertex buffer, +0x40 a pointer to the meshlet object `{ pointer to a buffer, u16
  meshlets, u16 triangles, ... }`.
- Buffer (vertex data, meshlets): +0x08 u32 length in units, +0x0C u16 whose low 12 bits are the bytes
  of a unit (4), +0x18 the data (physical block). A vertex buffer adds +0x40, a pointer to its
  declaration.
- Declaration: 52 slots: u32 offsets into the vertex data at +0x00, u8 sizes at +0xD0, u8 formats (DXGI
  numbers) at +0x104; 0x138 bytes. The vertex data is a header, then one stream a slot (structure of
  arrays). Slots seen: 0 position, 4 normal (Normals below), 9 or 11 tangent, 16, 17, 20
  and 21 skinning, 24 to 26 colours (R8G8B8A8), 28 to 35 texture coordinates (size 4, format 0x26: two
  signed 16-bit integers, 8192 a texture; size 8, format 0x10: two floats). In some models the two
  floats of slot 33 (UV set 5) are packed bits and no coordinates: some read as NaN (0x7F8B8000), so copy
  them as bits.
- On a car the 8 bytes of slot 33 are four u16: the vertex's place in the crash cage of the far file. Without bit 15 the
  first one is a cell, and the others over 65535 say how far along the cell's third, second and first axis the vertex is.
  With bit 15 it is the number of the vertex's bone, for a part that is in no cell. The others are then the vertex's place
  on the car, each axis as `(c / 8 + 0.5) * 65535`. All vertices of a part are in one group of cells, but for 24 in the
  five stock cars checked. A vertex just outside its cells has the closest place in them, up to 5 cm off on the doors,
  bonnet and boot.
- Position, size 8, format 0x10: one 64-bit word, fields A = bits 8 to 31, B = bits 32 to 47 above bits
  0 to 7, C = bits 48 to 63; a value is `field * scale + offset`, with three float offsets at +0x60 of
  the vertex data and three scales at +0x70. The u32 at +0x6C says which axis the 16-bit field C is:
  0: (A, B, C) = (z, y, x); 1: (z, x, y); 2: (x, y, z). Size 12, format 6: three floats, after a header
  of 0x60 bytes.
- Normals, slot 4 (src/model.rs `normals`). In a sample of 261,295 declarations (every 15th model of
  every archive, under 8 MB) slot 4 is format 0x29 in 253,282, format 0x18 in 5,237, format 6 in 2,634
  and absent in 142 (no normal is written for those). All are in the model's own space with the axes
  of the positions; the u32 at +0x6C of the vertex data, which turns the position fields, does not
  turn the normal. The forms:
  - format 0x29, size 4: an octahedral map in the u32. With bit 31 set, x and y are the 10-bit fields
    at bits 0 and 10, `v / 1023 * 2 - 1`; with bit 31 clear, the 8-bit fields at bits 0 and 8,
    `v / 255 * 2 - 1`. Then z = 1 - |x| - |y|, and where z < 0, x and y become `x - sign(x) * (-z)`
    and `y - sign(y) * (-z)`; the vector is made unit length. With bit 31 set, the bits above the
    fields are the tangent in the two props and the ped's parts checked, which have no tangent stream (slot 9). Bits 20 to 29 are the way
    rising U of the first texture set runs, as an angle around the normal, 1024 steps a turn. With the
    decoded normal (x, y, z), s = 1 where z >= 0 and -1 elsewhere, a = -1 / (s + z) and b = x * y * a, the
    angle 0 is (1 + s * x * x * a, s * b, -s * x), a quarter turn is (b, s + y * y * a, -y), and the field
    counts the other way: `-angle * 1024`, modulo 1024. Bit 30 is 1 where V runs along normal x tangent.
    In the first level of two stock gangways (1,893 and 1,863 vertices) the field is within 1 step of the
    angle from the texture coordinates in 95.6% and 91.6%, within 16 steps in 100% and 99.8%, and bit 30
    is right in all but one. Bits 16 to 30 with bit 31 clear are not decoded, nor are bits 20 to 30 of a
    geometry that has slot 9;
  - format 0x18, size 4: three 10-bit fields at bits 0, 10 and 20, `v / 1023 * 2 - 1`, are x, y, z
    (seen in map archives). Their length is 1 within 2% in 99.91% of 6,769 vertices of 14 models;
  - format 6, size 12: three floats, of length 1 within 2% in 66 of 66 vertices of 6 models.
  The game's code says slot 4 is the normal: 0x144EC6860, called for each declaration from 0x144EC6580,
  turns every slot that has a format byte into one 32-bit vertex attribute word. It takes the byte at
  +0x104 + slot (a DXGI format number; the table at 0x1461ED5B8 gives its size in bits, 32 for 0x29
  and 0x18, 96 for 6) and gives the slot a group code in bits 0 to 2 of the word: slot 0: 0, slot 4: 1,
  slots 8 to 10: 2, 12 to 14: 3, 16 and 17: 4, 20 and 21: 5, 24 to 26: 6, 28 to 35: 7, which is the
  order of the semantics POSITION, NORMAL, TANGENT, BINORMAL, BLENDWEIGHT, BLENDINDICES, COLOR,
  TEXCOORD (the executable holds those words). How the 32 bits of format 0x29 are packed is not in
  the executable (a shader unpacks them): it was found from the data, in 45 models of 7 archives
  (a vehicle's parts, a ped's parts, props, flags, map models). With bit 31 set (211,988 vertices) the
  10-bit map has the vertex normal within 26 degrees of the sum of its faces' normals (cosine above
  0.9) in 96.9% and the 8-bit map in 7.3%; with it clear (17,959 vertices) the 8-bit map in 92.9% and
  the 10-bit one in 6.2%. No split of the word into three fields, in any order or sign, fits more than
  36% of 8,773 vertices of three models with bit 31 clear. The ignored test
  `model::tests::normals_agree_with_the_faces` reads two models of every archive: of 28,070,230
  vertices of format 0x29, 99.8% point to the same side as the sum of the area-weighted normals of
  the faces around them (the faces run the way `cross(b - a, c - a)` takes them) and 96.0% are
  within 26 degrees of it; of 437,072 of format 0x18, 99.9% and 96.5%; of 56,675 of format 6, 100.0%
  and 99.9%. The same side holds in 99.2% to 100.0% of the vertices of each of 18 models (a vehicle's
  parts, a ped's parts, props, flags, map models: three of each of six archives).
- Meshlets (physical block): `{ u16 count, u16 flags, u32 triangles, u32 vertex references }`, then 16 bytes
  a meshlet `{ u16, u16, u16 first reference, u16 first triangle, u32, u16, u16 }` (the two firsts wrap
  at 65,536; bit 14 of the first u16 is bit 16 of the first reference), then the triangles (u32: three 7-bit indices into the meshlet's references, the meshlet's
  number above them), then the references (u16 vertex numbers; a meshlet has up to 128). vicerpf reads
  the references as u32 when the layout with u16 does not fit the buffer's stated length.
- What a meshlet record holds (`modeledit::tests::moved_vertices_read_back_at_their_new_positions`, every
  40th model of the package under 8 MB: 6,780 models, 1,216 `.zdd`, 4,167 `.zdr`, 1,397 `.zft`, 606,872
  meshlets). Bits 0 to 13 of the first u16 are `(triangles - 1) << 7 | (vertices - 1)` in all 606,872, so a meshlet holds
  up to 128 triangles and up to 128 vertices. The second u16 is a half-float, the radius of a sphere round
  the meshlet's vertices: in 602,661 of the meshlets that have values it is at least 0.49 of the longest side
  of the box of their vertices, in all but 1. The last 8 bytes start with
  the sphere's centre, see "Writing a geometry with other counts". The bits after it (a cone, as far as the
  values suggest) are not decoded. 4,211 records hold `FF F7 7F 00 FF 07 00 00` there and the radius 0x2AED
  (0.0541) whatever their vertices are: no culling values. They fill all the meshlets of 694 of 98,903
  geometries and some of 406 others, so a geometry that culls by meshlet also holds records of that kind.
- Bounds (`modeledit::tests::the_bounds_follow_the_vertices`, every 40th model, 10,148 models). A model's
  +0x18 points to 32-byte boxes `{ minimum xyz, a float that is the minimum's x, maximum xyz, a float that
  is the maximum's x }`: one box for a model of one geometry (5,757 models, the box of its vertices), else
  the model's box followed by one box for each geometry (4,391 models; 93,082 of 93,082 geometry boxes are
  their vertices' box, and the model's is their union in all 4,391). The fourth floats follow the x in all
  103,230 boxes. The boxes are those of the vertices as they are stored, quantized. A drawable has a sphere
  at +0x20 (the centre of its box and half its diagonal in 10,061 of 10,072 with bounds) and a box at +0x30
  and +0x40; the box holds its models' boxes within 1 mm in 8,347 of the 10,072. In the others it is in
  another space (the world's, in map tiles such as `minimap_s04e05_3d01_water_std.zdd`). 1 drawable has
  all zeros there. A drawable's fourth model list (+0x60) is also found as the first list of a drawable
  0x10 bytes on, which is not one: writing a sphere at the real one's +0x20 makes the search drop it.
  The root of a `.zft` has a copy of its drawable's sphere at +0x80, the same 16 bytes (26 of 26 car files).
  What reads the copy is not known. `carwrite` writes both when they were equal before.
- Writing vertices back (`modeledit`, `<entry>.glb`). A position field is `round((v - offset) / scale)`;
  where a new value leaves the range of an axis, that axis gets the offset and scale of its new minimum and
  maximum (the other axes keep theirs, and a vertex a program moved by less than half a step, or by 3e-6 of
  the geometry's size, keeps its bytes). A uniform scale of 2 of a barrel (`prop_am_barrel_metal_01a.zft`,
  76,624 bytes) changes 229 bytes: the offsets, the scales, the bounds and the meshlet radii, the fields stay.
  The octahedral normal (format 0x29) is `p = n.xy / (|x| + |y| + |z|)`, and for z < 0
  `p = ((1 - |p.y|) * sign(p.x), (1 - |p.x|) * sign(p.y))`, then each field is `round((p + 1) / 2 * max)`
  (max 1023 with bit 31 set, 255 clear); the bits above the fields stay. In a round trip through Blender 5.1
  (import, no change, export) the triangles of every primitive came back in the same order, the vertices
  not always: one primitive of that barrel had 241 vertices for the entry's 239, and some normals were 0.006 off.
  The extras of a glTF primitive do not survive Blender, a material's name does.
- What a change of topology needs, which `modeledit` does not do (a different number of triangles or
  vertices is refused). (1) The writer keeps the physical block's length, unless the
  file is stored with its own sizes in front (`VRES`): a resource with a physical block
  takes new contents of its old length unless `Change::virt` says the virtual block moved (core/src/write.rs
  `new_item`), and nothing sets the physical size word (u32[1] of the location). (2) Every buffer in the
  physical block is a pointer (`0x60000000 +` offset) in the virtual block: the vertex data at +0x18 of its
  buffer, the meshlet data at +0x18 of the meshlet buffer; the lengths in units at +0x08 of both. (3) The
  vertex data starts with a header, whose first words name the streams by half
  their offset, so they change with the vertex count (next section). (4) The declaration's stream offsets follow it. (5) New
  meshlets: up to 128 vertices and 128 triangles, the first word above, the radius and the centre. (6) Streams the
  file does not hold (tangents, colours, bone weights) would have to be made.
- Writing a geometry with other counts (`carwrite`, used by `gta5 body` and `gta5 prop`). It takes a rigid
  geometry with tilted boxes: of a `.zft`, on one bone as a whole or with bone numbers a vertex, or of a `.zdr` that
  has no bones. Each new vertex is on one bone, also in a geometry with weights. A box added to a geometry on one bone (the body of
  `stanier_hi.zft`) was drawn in the game and moved with the car. A mesh on several bones, and one in the other
  levels, is checked against the files only and not seen in the game yet. The counts
  below come from 26 different files of 8 cars: 742 geometries, 16,695 meshlets, 925 tilted boxes.
  - The vertex data starts with 128 bytes. Words 0 to 22 each stand for one kind of data and hold
    `(offset / 2) << 8 | code`, with the stream's offset from the start of the 128 bytes, or 0 for a kind
    the geometry does not have (7,927 of 7,927 words, and no stream is without one). Word 23 is 0x200. The
    words and their declaration slots: 0 position, 1 slot 24, 2 normal (4), 3 slot 28, 4 slot 29,
    6 weights (16), 8 bone numbers (20), 11 tangent (9), 12 slot 25, 13 slot 26, 14 slot 30, 15 slot 31,
    17 slot 33. The code goes with the stream's size and format, so a writer keeps the donor's.
  - A texture coordinate set is two 16-bit integers (code 0x28) or two floats (code 0x42). In 734 geometries of
    8 cars, 123 sets are floats and each has a value outside -4 to 4, which the integers cannot hold. `carwrite` turns
    a set into floats when a new vertex needs it. That is checked against the files only and not seen in the game yet.
  - The tangent of car paint (slot 9) runs along rising U of the second texture set (slot 29), not the first. The
    top two bits of its word are 3, or 0 where that set is mirrored (about 99.8% of the vertices checked in 6 paint
    geometries of 3 cars). 3 is the side where V runs against normal x tangent. Four stock props that have slot 9
    follow the same rule (all 8,660 vertices). Without slot 9 the tangent is in the word of the normal and follows
    the first set (slot 28), see "Normals" above. `carwrite` and `pedwrite` write both forms.
  - Two stock gangways (`prop_am_gangway_01a` and `_02a`) hold one value in the second set (slot 29) for all of their
    vertices, (0, 1) and (1, 0). What the shader does with it is not known, so `gta5 prop` keeps the donor's
    when it has no slot 9.
  - The u32 at +0x138 of the declaration is `vertices << 10 | 4 * bytes a vertex + 1` (734 of 734).
  - The streams follow in slot order, each on a multiple of 4.
  - The flags of the meshlet block: bit 15 is always set, bit 14 says a bone table follows, bit 13 says the
    whole geometry is on the bone in bits 1 to 12. Without bit 13, bit 1 says the bone numbers of the vertices
    (slot 20) are two bytes (0xC002, format 0x39); else they are one (0xC000, format 0x3E). The numbers are the
    skeleton's.
  - A geometry with weights and a bone table has the flags 0xC000 too. Its weights (slot 16) are four bytes that
    add up to 255, format 0x1C. Its bone numbers (slot 20) are four u16 (format 0x0C, 33 geometries) or four u8
    (format 0x1E, 15), and bit 1 does not tell them apart. A vertex on one bone has the weights 255, 0, 0, 0 and the
    numbers b, 0, 0, 0. `carwrite` writes that for each new vertex. It is checked against the files only and not
    seen in the game yet. The windscreen and the shocks have weights and no bone table (0x8000), `carwrite` refuses
    them.
  - The model's bone rows (+0x28) are 144 bytes a geometry, a bit a bone: every bone the geometry's vertices
    use, and always bone 0.
  - An entry of the bone table is the bone all the meshlet's vertices are on, or 0xFFFF when they are on
    several. A few meshlets of the lower levels name one bone and still have vertices on another (`stanier_mid.zft`
    level 1 and `stanier.zft`), so the game may not need it exact. Three shaders
    (FA9CC069, 389206D1 and 469EBE36) have 0xFFFF for every meshlet of a geometry with bone numbers. `carwrite`
    keeps the triangles of one bone in meshlets of their own, and names no bone when none of the donor's meshlets does.
  - The bone table is a u16 a meshlet, right after the references. The buffer's length is the end of the
    references rounded up to 4, plus the table, rounded up to 16 (700 of 700
    geometries with a table, 15,293 meshlets). Without a table it is the end of the references rounded up
    to 16 (42 of 42).
  - A meshlet's centre is three cells of 12 bits: x and y in the low 24 bits of the u32 at +8, z in the low
    12 bits of the u16 at +12. A cell `c` stands for `(c - 2048 + 0.5) / 16` metres. In 742 geometries,
    1,931,495 of 1,931,600 references lie in the sphere and the other 105 miss it by 1.62 mm at most.
  - A drawable's extension (+0xB0) points at +0x30 to two u16 a geometry, the first of its tilted boxes and
    the one after its last, and at +0x40 to the boxes, 0x50 bytes each: a minimum and a maximum (four floats
    each), then three rows of four floats. The first three floats of a row times a position give the
    coordinate the minimum and the maximum bound. The fourth is filler, 0 or a copy of the row's first
    float, not an offset. 586 geometries have one box, 132 two, 21 three and 3 four. Every vertex and
    triangle lies in at least one box of its geometry. `carwrite` makes each box hold all the vertices.
  - The new buffers go to the end of the physical block. The page map has no slot for one more memory block,
    so a physical block of whole 64 KiB blocks alone is padded to a whole 64 KiB again. The game's own files
    look like that: `bison1800.zft` has 0x30000 physical bytes and one physical slot. A padded file has not
    been loaded in the game yet.
  - The first triangle of a meshlet has 16 bits and no more were seen, and the first reference has 17. So a
    geometry holds up to 65,535 triangles and 131,071 references here.
- Writing a ped's part (`pedwrite`, which `vicerpf gta5 ped` uses). It writes every geometry of a part's `.zdd`
  anew. The game loads and draws a part it wrote (under larp, 2026-12-22). Of 519 stock parts written back, 517 keep
  their meshes. It refuses the other two: one has a vertex stream of 8 bytes in format 0x10, and one has a texture
  coordinate outside -4 to 4. The counts below come from 296 parts with about 760 geometries.
  - A part is one drawable without a skeleton, with level 0 or levels 0 and 1, one model a level and 1 to 45 geometries a
    model. No geometry shares a record or a buffer with another. 5 parts have another pointer into the physical
    block, and `pedwrite` refuses those.
  - A model's bones are the joaats of their names, u32 each, at +0x28. They rise and none is there twice. The u16 at
    +0x14 is their number, the byte at +0x30 is its low 8 bits, and the u32 at +0x2C of each geometry repeats it. A
    vertex's bone number is a place in that list. A longer list goes behind the virtual block.
  - The words of the vertex data's header are `(offset - 64) << 8 | code` here, not `(offset / 2) << 8 | code`. The offset is
    the start of a stream plus a whole number of times the vertices, so some streams have more than one
    word. Word 0 is always 0x4042 and word 23 follows no rule found, so a writer leaves both.
  - The first stream is at 128 and the others follow in slot order without a gap (10,165 of 10,165). The vertex
    buffer's length is the end of the last one. The u32 at +0x138 of the declaration is as in the item above.
  - The 8 bytes at +0x58 of a geometry repeat the vertex buffer's +0x08 (757 of 758).
  - A vertex has one set of four weights (slot 16) or two (16 and 17), most of them in falling order. The bone numbers
    (20 and 21) are four u32 (format 0x03) or four bytes (0x1E) a set. The stock sums are 248 to 255, `pedwrite` makes 255.
    In some `+lo` parts four weights are left of more, and they add up to only about 170.
    Slot 33 has 16 bytes with two sets and 8 with one. What it says is not known, so each new vertex gets the value most
    of the old ones have.
  - Slot 24 has something to do with wear. That is a guess from how it looks. Of 77 geometries of the game's
    clothes 5 have 1A 02 18 FF there and 38 are within 16 of it in each byte. 72 have 0 in slot 25. The body of
    `cs_ricardo_diaz` has FF FF FF FF in both, and dark clothes written with that get light patches in the game. With
    1A 02 18 FF nearly all of them are gone, and 0 in slot 25 too leaves a faint trace at most. Slot 25 alone does
    nothing. `pedwrite` writes both. Which byte does what is not known.
  - The meshlet flags are 0x8000: no bone table and no bone for the whole geometry. No part has more than 2,047
    meshlets in a geometry.
  - The extension at +0xB0 has the tilted boxes at +0x40 and their number, a u16, at +0x48: one a geometry, over all levels.
    `pedwrite` writes plain axes and the box of the vertices.
  - The drawable's box is the box of the vertices 1 m higher (exact in 110 of 296). The boxes of the models are not raised.
    The sphere at +0x20 is the centre of the drawable's box and half its diagonal.
  - The page map stays, so the new physical block has the memory blocks of the old one: whole 64 KiB blocks, a rest, or
    both.
- `.zvert` root: +0x10 a pointer to vertex buffer pointers, +0x18 u16 count. The buffers have the shape
  above and no meshlets; vicerpf writes their positions as points.
- Skeleton: the pointer at +0x18 of a drawable, null when it has none. +0x18 and +0x1C two u32 (0x400
  and 592 with 296 bones, 0x800 and 1,120 with 560: the second is twice the bones), +0x20 a table from
  a bone's name to its number: +0x18 slots of 8 bytes `{ u32 key, u32 bone number }`, of which +0x1C
  are in use and the others have the key 0xFFFFFFFF. A bone is in it twice, under the joaat of its
  name (the bone's +0x1C) and under the u16 at +0x4A of the bone; a key's slot is `key & (slots - 1)`,
  or the next free one after it. +0x28 the bones, 0x50 bytes each, +0x30 a matrix a bone from model space to the bone's (the
  inverse bind matrix), +0x38 a matrix a bone of its place under its parent, +0x40 an i16 a bone, its
  parent, +0x48 and +0x58 pointers (not decoded), +0x50 a pointer to the list of a car's lamps (see
  below; null in a car's far file), +0x60 three u32 (not decoded), +0x6C u16 the
  number of bones. A matrix is 16 floats with the translation in floats 12 to 14; floats 3, 7, 11 and
  15 are not 0, 0, 0, 1 (in the +0x38 matrices the last one is the bone's name hash).
- List of lamps: +0x18 and +0x1C u32 the number of groups (1), +0x20 the place of the group. Every place
  in the list is a u64 counted from where it is written. Group: +0x20 and +0x24 u32 the number of its
  fields (2), +0x28 the place of the fields, 0x20 bytes each. Field: +0x00 u32 hash, +0x04 u8 kind,
  +0x10 and +0x14 u32 the number of values (the top bit is something else), +0x18 the place of the
  values. 0xDB82B1CC (kind 0x18) has the bone numbers of the lamps as u32, in no order, and
  0xFAE1878F (kind 0x17) a float for each: how large the reflectors on that bone are, in m², summed
  over all levels of the file. The body and the boot are in it too when they have reflectors, with only
  those: that fits in the `_hi` files of five cars. In four `_hi` and eight `_mid` files the lamps fit
  their meshes within 5%, except the small side markers of one van (11%). On a bone that has paint too
  that can't be counted in the second level of a `_mid` file, where paint and lamps have one shader.
- Bone: +0x00 rotation, a quaternion (x, y, z, w), +0x10 translation, +0x20 scale (three floats each),
  all three relative to the parent; +0x1C joaat of the name, +0x2C in a ped's part the joaat of the ped's
  bone it hangs on (below), +0x30 a pointer to the name (a string in
  the virtual block), +0x38 a pointer (null in the two skeletons looked at bone by bone), +0x40 u32
  flags (not decoded), +0x44 i16 the next bone of the same parent, +0x46 i16 the parent (-1 for none;
  a parent comes before its children), +0x48 and +0x4C u16 the bone's own number, +0x4A u16 a second
  key of the bone in the skeleton's table (what it is made from is not known), +0x4E u16 the number
  after its last descendant. A skeleton can have several bones without
  a parent (16 of the 560 of one ped skeleton).
- Skin: slots 20 and 21 of the declaration hold a vertex's bone numbers, slots 16 and 17 their weights
  (size 4, format 0x1C: four bytes of 255). Slot 20 of size 1 (format 0x3E) or 2 (0x39) is one number
  and comes without weights: the vertex follows that bone alone. Size 4 (0x1E) is four bytes, size 8
  (0x0C) four u16, size 16 (0x03) four u32 whose low 12 bits are the number; the bits above say more in
  heads (Face shapes (type 103)) and are not decoded in parts of cloth (a canopy, a shirt). With slots 17 and 21 a vertex has eight
  bones. A vertex's weights add up to 255, or to less in some vertices that use all of four bones
  (4,483 of 713,679 vertices of one ped archive, 26 of 5,138,752 of the weapons archive).
- What a bone number means is said by the model: +0x14 u16 the number of bones it uses (each of its
  geometries repeats it as the u32 at +0x2C), +0x28 a pointer, +0x31 a flag byte. With +0x31 = 0x05 or
  0x0D (the parts of peds) the pointer leads to +0x14 joaat hashes of bone names, in rising order, and
  a bone number is a place in that list. A ped's part does not hold the ped's skeleton: it has no
  skeleton, or skeletons of bones of its own (the one at +0x18 of its drawable, and more behind
  +0xA0 of the drawable, which points to an array of pointers to them, u32 +0x9C of them: with that
  count all 1,613 skeletons that 912 parts and the 330 fragments of peds hold are reached; one
  drawable without an array has 0xFFFFFFFF there), and the ped's is in a fragment of its own (next item). In every other
  model seen a bone number is a bone of the drawable's own skeleton; the pointer is null with +0x31 =
  0x21, 0x25, 0x29 and 0x2D (weapons, props), leads to something else (not decoded) with 0x11, 0x31
  and 0x39 (vehicles) and to one zero word with 0x01 (the skeletons of peds). vicerpf reads the list
  when bit 2 of +0x31 is set and bits 4 and 5 are not.
- A ped's skeleton and its parts: the skeleton is the one of a fragment of metaped_fragments.rpf
  (330 fragments, one skeleton each). A part's bone is the skeleton's bone whose name has the same
  joaat: the hashes of a part's list are keys of the skeleton's table. Which fragment a ped has is in
  the ped's definition, not in the part: `packs/base/data/metapeds.zmt` of packs.rpf (a PSIN file) holds
  2,714 definitions, each with the ped's name (the first member, as name64, and the second, as joaat:
  2,495 of them are names the name list has) and, in the member 0x93124EBD, the name64 of a
  fragment's entry name. The 2,714 values are 280 of the 330 fragments; 1,491 definitions name the
  adult male body and 906 the adult female one. The file does not hold the name hash of the one
  part looked for, and the parts of that cutscene ped begin with a name no definition has, so
  vicerpf is told the fragment (`convert --join ... --skeleton <entry>`). The nine other male body
  fragments, compared with the adult male body's bone by bone, hold their bones in the same places
  (552 or 560 bones; one translation differs in one of them); the female body's differ from the
  male's in 318 of 557 bones of the same name, the child's in 360 of 454. A part's own bones (a face
  rig of 43 bones in the eyes and in one kind of head, the garment bones of clothes: 25,485 of the
  26,421 bones of the player archive's 897 part skeletons have no parent) are given in the frame of
  a bone of the ped's skeleton: the one whose name's joaat the bone has at +0x2C. A bone with a parent
  in the part has the value of the top bone it is under, and the bones of a fragment's skeleton have 0.
  In the 13,952 parts of packs.rpf that hold bones, all 570,041 top bones name a bone of the 330 skeletons this
  way, and the 348,347 bones under them hold the value of theirs. The garment bones of a pair of
  trousers hang on `SKEL_Pelvis`, `RB_L_Thigh01`, `RB_L_Thigh03`, `SKEL_L_Calf` and the like, and both
  top bones of the face rig on `BM_Head`, which lies on `SKEL_Head`: the eye bones of two peds lie 0.73 from
  the vertices they carry as the part places them and 0.001 from them when hung there.
- A ped's textures. Most ped parts name no base colour: in 980 part entries of four ped archives
  486 shader instances have no
  DiffuseTex parameter (joaat 0xD5ED50F4 224, 0xEA8D09D0 160, 0x39DDB9CA 96, two more 6), the
  clothes' shaders, whose textures are SpecularTex, BumpTex, 0x739E3D0D and 0x8ADB8480 (a BC4
  material ID map, values 0 to 27 in the one looked at); the skin shader 0x379EFCEF of heads has the
  parameter and nine texture slots, all without a texture in 75 of 99 instances. The game sets a
  part's textures when it builds the ped (from the executable): 0x1403AE7E0 walks the ped's parts
  (a count at +0x1C of the ped's part data, 0x50-byte records at +0x30 with three drawable and
  shader group pairs) and calls 0x140293C10 for each shader group, which sets, by name, DiffuseTex
  from +0x00 of the part's 0x80-byte texture record, 0xD7C38241 from +0x10, 0xC1C01CC4 from +0x18,
  0x0149D3C3 from +0x20, 0x12F4EBEB from +0x28, and 0x0814A7FC and 0x127E25E2 from +0x48. It goes
  through 0x145160E40 to 0x140293E90, which walks the group's shaders (+0x10, count u16 +0x18) and
  sets the texture only on a shader that has a parameter of that hash (looked up by 0x144F29860):
  a clothes' shader gets no DiffuseTex. 0x1435B5170 fills the record from the part's 0x110-byte
  component: +0x00 from the component's texture at +0x60 (0x1452D1B00), +0x10 from +0x68
  (0x1452D1B60), +0x18 to +0x48 from the textures the component lists by role (a count at +0xC4,
  pairs at +0xC8, looked up by 0x1404D3930) under 0x179EB44A, 0x4CF41EF4, 0x7AFAFB01, 0xAEADD0AC,
  0xC849B74A, 0xC8126724, 0x8F64B946 and 0x31364412; a texture not loaded yet is replaced by a
  default. A component with a description at +0x08 whose byte +0x26 is 1 goes to 0x1404D36F0
  instead, which gives seven of these textures to 0x1404D3AF0: that makes one texture at run time
  (kept in a table under a hash of a 0xF00-byte description), stores its number at +0x74 of the
  record and a word of the description at +0x128 + 4 x part of the ped's texture object (0 when
  no texture is made); 0x140293C10 sets nothing on a part whose word there is not 0. Clothes are drawn that way, in colours the game composes; the images
  vicerpf writes are the parts' own (below).
- Where the data names a part's textures:
  - The kits: `packs/base/data/character_kits_streamed.zmt` (PSIN) and the 2,715 resources of
    `character_kits_streamed.rpf` (PSO resources with their schemas inside: `0DRP` at +0x10, +0x20 the
    number of the root's region, +0x28 the structure schemas, count u16 +0x48, 32 bytes each with
    the members behind a pointer at +0x10, +0x38 the regions, count u16 +0x4C, `{ u32 type, u32 size,
    u64 pointer }`). They list a part with its textures in a 56-byte structure 0x147FDAB5 (parser
    record 0x146C565F8, member offsets 0, 8, 0x10, 0x18, 0x20): +0x00 the name64 of the part's
    entry name (without `+hi`/`+lo`), +0x08 a base colour, +0x10 a normal map, +0x18 a key of the
    texture catalogues' map 0x3F87D01A (4,961 of 7,229 non-zero ones), +0x20 a map of role (joaat)
    to a structure of more textures. The .zmt holds 17,741 of them, 7,227 with a part, 2,171
    different parts; a part has several when it comes in several colours (a hand in five skin
    tones). Of 2,756 different (part, base colour, normal map) of parts of the ped archives, the base
    colour is in 1,309 the same black 512 x 512 stand-in (the clothes', whose shaders have no
    DiffuseTex), in 106 the part's set's `_ab` (next), 768 another store texture, and 551 in no
    store; the normal map is the set's `_muv_nm` in 1,160 and `_nm` in 412. Where a part's own
    shader names a DiffuseTex and a kit lists the part (43 parts), 33 name a base colour of the kit.
    That 0x1435B5170's +0x60 is the kit's +0x08 was not traced in the executable.
  - Texture names: a part's textures are named `<set>_c<n>_<nnn>_<kind>`, where the set is the
    part's entry name without its last word (`_full` in 2,789 of the parts where some such texture
    is in a store, two words `_cull_NN` in 345 and `_alt_NN` in 141) and kind is `ab` (base colour),
    `nm` (normal map), `muv_id` and `muv_nm` (the clothes' material ID and normal maps). 61 of the 63
    ped texture names the name list holds have this form; of the 9,146 part names of the ped archives,
    3,477 have a store texture `<set>_c0_000_<kind>`. In the 980 part entries above, of the 1,037
    shader slots (DiffuseTex, BumpTex, 0x8ADB8480) for which the set's texture of that kind is in a
    store, 1,020 hold it; the other 17 are two armour parts that name another set's textures and
    five beards and lashes whose DiffuseTex is a 16 x 16 texture. The executable builds no such name (no format
    string of this form in it): the clothes' `_ab` is a base colour the game does not draw.
  - The texture catalogues, 46 PSIN files of packs.rpf (28 for the model archives, 18 for groups of
    compound textures), root 0x1EDEE47E: five
    hash tables of type 117, here `{ u32 groups, u32 entries, u64 reference to the groups }`, a group
    being 16 tag bytes (below 128: the slot is in use) and 16 slots `{ u64 key, value }` (in the 46
    files, the slots in use are the entries every time). The value 0x28689F25 holds tags (0xE6657B17,
    joaat to joaats), a map 0x53760AF2 of role (joaat) to texture (u64), and 0x8E9261BB, a colour
    0xAABBGGRR near the texture's mean (the player's T-shirt base colour: 0xFF5498E4, its image's
    mean 228, 136, 83). Map 0x4EEB5CCD lists base colours and material ID maps, 0xEBC1D7A8 normal maps, 0x3F87D01A the
    inputs of the made textures by role (0x179EB44A and 0x4CF41EF4: the T-shirt's SpecularTex and
    0x739E3D0D textures), 0xFE2D8293 one more. They name no part.
  - Not a part's base colour: a settings file of packs.rpf (PSIN) gives 1,281 parts two u64, the
    second one of five textures shared by all (region masks: bands of red, green and blue over
    the part's layout; one is an array of three layers); the ped definitions, kit settings and kit
    ped definitions hold no texture a store holds; the untyped 131,312-byte entries beside heads
    (240 bytes virtual; 4 of the player's head, 10 of others) and the 234 entries of the facial
    identity archive hold none either. Where the player's head and the other heads whose skin
    shader names no texture get their base colour from was not found: no kit lists the player's
    head.
- In the glTF a bone is a node under its parent with its translation, rotation and scale. The bones of
  a drawable hang under one node and make one skin, with the inverse bind matrices of the entry. The
  geometries with bone numbers are a second mesh on a node with that skin; the others stay as they
  were. A bone that only a model's hash list names has no place: it is a node at the origin, named by
  the hash in hex unless a string of the executable has that joaat. With `--join` the models a
  pattern names go into one file under one skeleton, the one of the entry `--skeleton` names: a part's
  bones become that skeleton's bones of the same joaat, each part is a mesh of its own on a node with
  the one skin, and a bone the skeleton lacks is added after its bones, with the parent and the place
  a part's own skeleton gives it or none. A top bone of a part is hung on the bone its +0x2C names
  with its place unchanged, and the inverse bind matrices of it and the bones under it are taken
  after that bone's. A `--join`
  pattern `<archive>/<pattern>` (cut at its last `/` or `\`) takes parts of another archive; an
  entry reached by two patterns is taken once, and a pattern that matches no model is an error.
  Under `--join` a shader whose own base colour no store holds gets, when its shader has a
  DiffuseTex parameter, the base colour of the kits' 0x147FDAB5 for the part (the first whose
  normal map the part names as an aligned u64, else the first), else, with or without the
  parameter, the part's set's `<set>_c0_000_ab` when the part names one of the set's `_nm`,
  `_muv_id` or `_muv_nm`. Both are stand-ins: which of a part's skin
  tones a ped has is picked at run time and was not found (the first stands in, so a ped's head,
  hands and feet can differ: a female hand is listed in four tones, the feet in three), and the
  clothes' `_ab` is not drawn by the game (above). A part converted by itself is unchanged.
- The game's axes are Z up; glTF's are Y up.

Not read by vicerpf: tangents, colours, the lower levels of detail. A ped's part is joined to the
ped's skeleton only when `convert` is told the fragment that holds it. The textures the game makes for
a ped at run time (0x1404D3AF0) are not made: a part gets the base colour of its kit or set, not the
composed one; of its other maps only the normal map is written.

Checked against:
- the drawable: its base constructor 0x14054BF10 (under the root constructor 0x1452FC3F0). It tests the
  pointer at +0x10, and walks the four lists at +0x50 to +0x68 with the u16 at +8 as the count and a
  model's geometry pointers at +0x08. It takes the number of a model's geometries from the u16 at
  +0x36 of the model, and so does vicerpf. The u16 at +0x10 is the same in all 494,735 models of the
  drawables found in every `.zdr`, `.zdd` and `.zft` of the package (in the four model lists; the
  ignored test `model::tests::the_games_counts_agree_with_the_ones_read` reads the virtual blocks);
- the dictionary root: 0x1450EA770 (object vtable 0x14619BB68, fix-ups at +0x20 and +0x30, a loop over
  the u16 at +0x38 that places each drawable pointer with 0x140225930);
- the fragment root: 0x1407946F0 and its base 0x1407947A0 (object vtable 0x14618CD18) fix pointers at
  +0x18 (count u16 +0x30), +0x20, +0x28 (count u16 +0x36), +0x98 (count u8 +0xDA) and +0xF0. The
  pointer at +0x18 leads to the fragment's drawable, the one with the skeleton, in 1,482 of 1,482
  fragments of five archives; vicerpf still finds drawables by shape, which also takes a lower model
  list of a drawable (+0x60 looks like the +0x50 of a drawable 16 bytes on) for a drawable without
  shaders and without a skeleton;
- the `.zvert` root: 0x1443C70F0 (object vtable 0x1465F6FA8, a fix-up at +0x10, a loop over the u16 at
  +0x18 that places each pointer with 0x144EC5860; it zeroes +0x20 and +0x28);
- the buffer: the vertex buffer constructor 0x144EC59A0 fixes the pointer at +0x40, and its base
  0x144EC59E0 multiplies the u32 at +0x08 by the low 12 bits of the u16 at +0x0C, and so does vicerpf,
  for the vertex data and for the meshlet buffer. The four bits above are 0 in all 8,675,038 buffers
  of those models and of every `.zvert` (the same test);
- the shader group, shader, model's shader indices, declaration, position packing and meshlets: from
  the data, not from the executable. The checks: Blender's bounds of a converted vehicle equal the
  drawable's own, and vicerpf refuses a meshlet whose indices leave its references;
- the skeleton: the drawable's base constructor 0x14054BF10 passes the address of +0x18 to 0x1452F3810
  (the call at 0x14054BF4A), which moves the pointer and goes on, through 0x1405364E0, to the
  skeleton's constructor 0x1405364F0 (object vtable 0x1465A20B8). That one passes +0x20, +0x28, +0x30,
  +0x38, +0x40, +0x48, +0x50 and +0x58 to pointer fix-ups, then walks the records at the +0x28 pointer
  in steps of 0x50, as many as the u16 at +0x6C, and gives each to 0x144E774A0, which fixes the
  pointers at +0x30 and +0x38 of a record. What the fields hold is from the data. In the 296 bones of
  a vehicle and the 560 of a ped skeleton every name's joaat is the u32 at +0x1C, the +0x38 matrix is
  the bone's translation, rotation and scale (to 0.0000001), the i16 at +0x40 is the bone's +0x46, and
  the +0x30 matrix times the bone's place worked out from the bones' own values is the unit matrix
  (to 0.00001). In 2,162 skeletons of seven archives every parent comes before its children and
  every bone has a name;
- the normals: the slot from 0x144EC6860 as written in Normals; the packing from the data;
- the skin: from the data, not from the executable. In 1,931 models with bone numbers (the same seven
  archives: vehicles, boats, weapons, props, peds) no number reaches the model's +0x14 when read as
  above. The 716 of them with +0x31 = 0x05 or 0x0D have a list in rising order (629 lists) or of one
  word (87; one of those words is 0), and no other model has such a list. The 173 hashes of one ped
  body's list are all names of bones of a ped skeleton fragment, and the body's vertices lie 0.09 (the
  median) from the bone of their heaviest weight, against 0.73 from another bone of the list. In
  Blender the 296 bones of a vehicle lie inside its bounds (the four wheel bones left and right, 1.53
  ahead of and 1.52 behind the middle, 0.18 above the lowest vertex), and turning one bone moves the
  vertices with a weight on it or on a bone under it and no others: 2,431 of 106,975 for a vehicle's
  bonnet, 158 of 775 for the upper arm of the ped body bound to that fragment's skeleton;
- the skeleton's table and the join: from the data, not from the executable (the game's lookup was
  searched for and not found: 83 functions compare the u32 of an 8-byte slot with -1, 12 of them also
  read a u32 at +0x18 and a pointer at +0x20; the one read, 0x14526B060, is not it, the others were
  not read). In the 1,482 skeletons of three ped
  archives (the player's parts, one cutscene archive, the fragments) the slots are a power of two and
  the slots in use equal +0x1C; every one of the 36,498 bones of the 1,152 part skeletons is found
  under the joaat of its name and under its +0x4A by the rule above, and 44,156 and 44,155 of the
  44,166 bones of the 330 fragments (in 5 fragments bones share a name or a +0x4A, and +0x1C is the
  number of different keys). Joined in
  Blender, five parts of a cutscene ped (body, jacket, two heads, eyes) on the adult male body's
  skeleton are one armature of 604 bones, 585 with a parent (560 of the skeleton, 43 of the face rig,
  one hash 0), each mesh within 0.000002 of its raw vertices at rest; the body's vertices lie 0.086
  (the median) from the bone of their heaviest weight on a male skeleton, 0.111 on the female one and
  0.52 on the child's. Turning the left upper arm 45 degrees moves 158 of the body's 775 vertices
  and 979 of the jacket's 4,592, the ones with a weight on it or on a bone under it, and none of the
  heads' or eyes'.
- a ped's textures: the setting of a part's textures and the record they come from, from the
  executable (0x1403AE7E0, 0x140293C10, 0x140293E90, 0x1435B5170, 0x1404D36F0, 0x1404D3AF0, the
  kit's parser record 0x146C565F8); the kits' base colours, the texture names and the catalogues from
  the data, with the counts above. In Blender, the player joined from seven patterns (head, eyes and
  eye cap, hair, T-shirt, jeans, boots, and the arms and hands of metapeds_hand.rpf) shows the
  T-shirt orange, the jeans blue with their belt and pockets, the boots tan, the arms and hands in
  skin from a kit, the eyes from their own shader; the head stays plain. An ambient man of six
  archives as a kit lists his parts (base head and its eyes, T-shirt, chinos, sneakers, hands, feet) shows
  every part with its image, the head's from a kit.

#### A vehicle's colour and wheels (src/vehicle.rs)

The fragment holds neither. Both are named by the vehicle's metadata, packs.rpf's
`packs/base/data/vehicles/vehicle_metadata.rpf` (1,962 entries): a folder a vehicle, named as the
fragment without `_hi` or `_mid` (`picador/` for `picador.zft`, `picador_mid.zft` and
`picador_hi.zft`; 327 vehicles have all three), and `_common/` with 375 files shared by all.
Each is a PSO resource (Text tables and other PSO resources), read as follows:

- Structure schemas (+0x28, count u16 +0x48), 32 bytes each: `{ u64 name, 8 bytes, u64 pointer to the
  members, u32 size, u16, u16 member count }`. Members, 16 bytes each: `{ joaat of the name, u32 offset,
  u8 type, u8, u16, u32 }`, the types and the element member 0x100 as in PSIN (src/pso.rs). Regions
  (+0x38, count u16 +0x4C), `{ u32 kind, u32 bytes, u64 pointer }`: a region whose kind is the low 32
  bits of a structure's name holds objects of that structure one after the other. A reference is a u64:
  the region's number from 1 in the low 12 bits, the offset in it from bit 20. The root (+0x20, a region
  number from 1) is one object whose first array member lists references to every object of the file.
- `<vehicle>/vehicleinfo.zmt` (327 files): among its objects are the vehicle's recipes, objects of a
  structure with a member 0xFB1F80FF (type 74) that holds the joaat of the vehicle's name, a member
  0xE89B8540 (an array of joaat names: the mods the recipe is built of) and the member joaat("colour")
  0x5BDC13E3 (type 21, u32). The 327 files hold 3,879 such objects; 307 files have recipes of their
  own vehicle (3,723 recipes, picador 21), the other 20 (trains, trailers, a few more) have none. In all
  327 the recipes lie in the regions in the order of the root's list.
- The colour's four bytes are red, green, blue and alpha. A file of `_common/` holds 151 objects with
  the same member `colour` and a member 0x79D35E47 whose values are the joaats of twelve colour names;
  the ones named red have their largest value in the first byte (0xFF0606E2: E2 06 06 FF). The recipes' colours are
  dark: the median of a colour's largest channel is 30 of 255, against 123 in that file and 102 in
  another of `_common/` (1,523 colours). 117 of the 3,879 objects are 0xFFFF00FF (magenta), 100 of the
  3,723 recipes of their own vehicle; 22 vehicles have it in their first recipe, 16 of them in every
  recipe (most are aircraft, boats and trailers). What it stands for (a placeholder, a livery) was not
  found.
- vicerpf gives a vehicle fragment (all three levels of detail) the colour of its vehicle's first recipe
  as the base colour factor of every material of the paint shader (name hash 0x4AA38282, its name is not
  known; where no untextured material has it, every untextured material) that names 0x5D7A3A87CC19967D (no texture) as its DiffuseTex: 9 of the 34 materials of
  picador_hi.zft with its wheels, 8 of the 32 of phoenix_hi.zft (every untextured shader was painted
  before: 13 of 35 and 12 of 33). The shader is told by what it carries: 320 of the 324 `_hi`
  fragments of one-word names (the vehicles) have it, and in them it is the untextured shader with most
  vertices (34.8 of the 35.9 million vertices of untextured shaders); in a picture of the phoenix with
  each shader's materials in a colour of its own, the body, doors and bonnet are its, and so is the
  number plate. The other untextured shaders get no colour: 0x03B27476 (255 vehicles), 0x469EBE36 (120),
  0x4D2B05E7 (233: on the phoenix the front lamp panels and a trim strip), 0xBD71BDBF (no parameter,
  the wiper sweep) and six rarer ones; the four vehicles that have only those on untextured materials (rhode, dzy, dzy80,
  dzy200) get every untextured material painted, the lamps too, where they have a colour (dzy80 has). When that colour is 0xFFFF00FF the vehicle is not painted (22 vehicles; the next recipe's
  colour is not taken). The four bytes / 255 are the factor, taken as linear values as glTF's factor
  is. Whether the game draws the body with this colour, and whether it takes the bytes as linear, was
  not followed in the executable. What speaks for linear: read as sRGB, 155 of the 285 first colours
  that vicerpf paints would reflect under 2 % of the light in every channel, nearly black; read as
  linear, 22 would. And the game's own picture of another vehicle (the fifth launch) shows a faded blue
  body; the blue ones among that vehicle's 13 recipe colours are 04 09 0E (three recipes) and 03 08 0E,
  black when read as sRGB (under 0.5 % in every channel), a dark blue when read as linear. Four
  vehicles' bodies come out maroon, orange, brown and taupe in Blender.
- The wheels. A recipe's member 0xE89B8540 lists parts by the joaat of their names. A part (structure
  0x0CAEF606, in the vehicle's own file or in the archive's `common_vehicle.zmt`, 16 MB, which holds
  what the 375 files of `_common/` hold) has a slot (member joaat("slot")), elements and features
  (arrays of names). The part in the slot joaat("rims") is the rim, joaat("tyres") the tyre: 260 of the
  307 first recipes have one of each. An element (0x77F2B89E) holds at member 0x8605BF0E the name64 of
  a model of `levels.rpf/levels/americas/vehicles/vehicles_wheels.rpf` (1,941 models: every rim, tyre,
  caliper and brake has a low, a `_mid` and a `_hi` one). These models are the same for every vehicle:
  a rim is 1 across and up to 0.5 wide, a tyre (one measured) 1.58 across, each skinned to the same
  15 bones. A feature is one of several structures: a set of more names (0xF5E9D7DF, member
  0xBF340AAB), a size feature, an attachment, or another kind that vicerpf passes over.
- An attachment (0xCFFA35BD) holds at member 0xA8F2CFB7 the joaat of a bone of the vehicle (a wheel
  bone) and, 16 bytes on, four floats (a structure 0x73F23C6B of its own: the bone is its member
  0xCA4BA271 at +0, the floats its member 0xAEC34EAC at +0x10; vicerpf reads both offsets from the
  schema); it has a bool member 0x54603423 and a member joaat("flags").
  The floats are a unit axis and an angle of 0 or pi in all 7,723 attachments of the 586 rim parts
  and 61 tyre parts of the common file: (0, 0, 1, 0), (0, 0, 1, pi), a half turn about the upright
  axis, or (1, 0, 0, pi), a half turn about the axle. Bit 0 of the flags is set on every attachment
  of a rim to a left wheel but 9 and clear on every one to a right wheel. At the front right wheel
  502 rims are turned about the axle with the bool clear, 46 about the upright with the bool set and
  14 about the upright with it clear (those 14 are turned about the upright at the left wheels too);
  every tyre is turned about the upright at the right wheels and at no left one, with the bool clear,
  and a tyre's flag bit 0 is set at the left front wheel only (all 261 first recipes with a tyre at
  the four corner wheels: left front set, left rear and both right clear).
- A size feature (0x9A172293, runtime size 0x48) has an axle (0xA12D16C3: 0 front, 1 middle, 2 rear,
  3 all), a rim radius (0xAF61C6DA), the rim's radius as a part of the tyre's (0x3D37E0DF: 0.6 to 0.86
  in the first recipes, 0.7 for the picador), a tyre radius (0x50A76E0E) and a tyre width (`width`),
  both in metres, five more floats (`spacing`, 0x534C819F, 0x9C11C059, 0x851FC0E3, 0x44028028: places
  along the axle, not decoded), two that are 1 in every first recipe, a wheel it is for alone
  (0xBA434B0E, 0 in every first recipe) and a flag (0x0341FF8F): the values are added to what is there
  when it is set, else they replace it. The 307 first recipes hold 534 size features.
- How the game sizes a wheel: the tyre's radius and half width start as those of the wheel's bound in
  the fragment. The fragment's root has groups (0x70 bytes each from the pointer at +0x20, their count
  u16 +0x34, the joaat of the group's bone at +0x08 and the number of its child u16 at +0x1A) and
  children (0x50 bytes each from +0x28, the number of the child's bound u16 at +0x4A); the bounds are
  the pointers at +0x70 of the object at [[root + 0x10] + 0x20], and a wheel's bound has its half width
  at +0x20 and its radius at +0x28 (picador: 0.0975 and 0.3). The rim's radius starts as the vehicle's
  own value: the structure 0xE59AA857 of the vehicle's file has three floats one after the other,
  0x933301BE for the front wheels, 0x76706238 for the rear and 0x3D6B297A for middle ones when it is
  above 0 (picador 0.261 twice and -1). Then every size feature of the axle is applied in turn (in the
  order of an array of the vehicle instance, +0x308 with its count at +0x304, that 0x145331270 walks;
  how that array is filled was not followed, and vicerpf takes the features in the order its walk of
  the recipe meets them, depth first; the order decides only where two features for the same wheel
  replace the same value, in 4 of the 307 first recipes, each with two rim parts 0.01 or 0.02 apart), and at
  the end a part of the tyre, when one was given, becomes the rim's radius: picador 0.7 x (0.3 +
  0.0125) = 0.21875. The rim is kept under 0.99 of the tyre, and then the tyre between 0.05 and 5 m and
  the rim between 0.04 and 4.99 m (0x1405EF6F0). Where the fragment has no bound for the wheel, the
  game takes fixed sizes instead (0x145331216: tyre the larger of the rim and 0.05, rim the larger of
  the tyre less 0.1 and 0.04, width 0.25); vicerpf writes no wheel there. For nine vehicles of six archives this
  gives tyres of 0.30 m (a motorbike's front) to 0.50 m (a bus) and rims of 0.65 to 0.78 of them, and
  every one lies inside the bounds measured on the bodies. Over all 260 vehicles:
  1,084 wheels, tyres of 0.07 to 1.0 m; 15 vehicles have a wheel whose rim is under 0.45 or over 0.93
  of the tyre, aircraft, tractors and a wheelchair among them.
- How the game places and scales the two models: each attachment makes an instance with the bone, the
  four floats and a scale. A rim's scale is (twice the rim's width, r, r) with r = the rim's radius /
  half the height of the model's box; the rim's width is the tyre's unless a per-vehicle override
  gives another (not read). A tyre's scale is (twice the tyre's width, t, t) with t = the tyre's
  radius / half the height of its model's box, and two of the tyre's bones are then scaled by (1, r /
  t, r / t), so that what follows them has the rim's scale across the axle and not the tyre's.
- vicerpf writes, into the vehicle's glTF, the rim and the tyre of the first recipe at every wheel bone
  that both parts attach to, that the executable's table of wheels has and that the fragment has a
  bound for: 260 vehicles, 2 to 18 wheels each (181 have 4). The models are written without bones,
  their vertices scaled as above (a tyre's by their weights on the two sidewall bones), turned by the
  attachment's axis and angle and moved to the wheel bone. A `_hi` or `_mid` fragment gets the `_hi` or
  `_mid` wheel models when the name list has the model's name, else the low ones. What is not from
  the executable: (a) which two bones of a tyre are scaled: the game reads their names from an object
  that was not found (it holds eight bone names; the ninth, 0xE64382B5, is in the code), and vicerpf
  takes the two that carry the sidewalls, 0xE11EB2E5 and 0xEB2B8E36, the two bones of the tyre's four
  whose vertices reach its inner edge, which then sits at 0.99 of the rim's radius (one tyre
  measured); (b) the reading of the four floats as an axis and an angle, and how a right rim comes
  to face out: a rim's face is on its left, a half turn about the axle leaves it there, and the
  game's picture of a vehicle in the fifth launch shows right rims facing out. vicerpf mirrors a rim across the wheel's
  plane where its attachment has flag bit 0 and the bool both clear, and winds a mirrored model's
  triangles the other way so that its faces still point out: with that rule the 502 rims, the
  46 and the 14 each face the same way on both sides (the 14 inwards, as the rear rims of a truck
  with twin wheels do), which no rule without the bool gives. A tyre is never mirrored: its turns
  alone make the four face alike, and the rims' rule would mirror the left rear tyre and not the
  left front one (the tyre model is not symmetric: a third of its vertices match its mirror image).
  How the game builds the instance's matrix, where it would use the two, was not followed. Not applied: the five floats that place a wheel along the axle (in 73 of the 534
  features), a rim's per-vehicle width, the other bones of the rig, the calipers and brakes. The rim
  and the tyre come without a colour: their shaders (0xC5CDBDD2 and 0x99AD6FC9 on the phoenix) name no
  diffuse texture; the rim's has the paint shader's layout (25 texture entries and 73 others, against 23 and 75) and names a
  normal map and a packed material map, an atlas of bolts and treads, in the slots that the paint
  shader's materials hold their own maps in, and none of its values looked like a colour; which colour
  the game gives rims and tyres was not found.
- Glass: the panes of six vehicles of five archives use the shader with the name hash 0xFA9CC069 (18
  textures), whose diffuse texture is dark with an alpha of about a half where the glass is clear (127 of 255
  in the picador's) and 255 at its edge. The first UV set (stream 28) picks the place on it. On the `_hi` files of the
  banshee, zion2, feroci, stanier, boxville and double the spot with the most area is always a clear one. The edge of the
  banshee's windscreen is on the opaque part. The last byte of the second colour (stream 25) is 0 on one half of the banshee's
  glass and 1 on the other half, with the same area, so it looks like the side of the pane. It is 2 and 3 only on small
  triangles at the edge. The last byte of the third colour (stream 26) is 0 on the windscreen and 1 on the side windows.
  vicerpf marks the materials of that shader in a fragment `"alphaMode": "BLEND"`, so that
  the texture's alpha shows. The same windscreens carry a second mesh (184 to 351 vertices, the shape
  of the wipers' sweep) with the shader 0xBD71BDBF, which has no parameter at all: it stays opaque.
- Not decoded: what the other parts do, the 20 files without recipes, a text file of common.rpf's
  `data/vehicles` (per vehicle and combination of recipes, palettes of u16 values).

Checked against:
- the colour member: the executable's parser records of the recipe structure, 40 bytes a member from
  0x146AF28C3 (the same members in the same order as the file's schema; each starts with the joaat of
  its name) and the structure record at 0x146AF2C08 (0x51019114, the low 32 bits of the structure's
  name, and its size 0x90). The record of 0x5BDC13E3 at 0x146AF2A8F has type byte 6 (u32) and the byte
  after it 1. Of the 3,829 records in the executable with type byte 6 followed by `01 00 FF FF`, 195
  have a 1 there, among them the joaats of `colour` and of nine more colour and tint words, and 3,634
  have 0;
- the size feature: its structure record at 0x146AEC120 (size 0x48, the members at +0x10 to +0x44),
  registered by 0x145D485B0 with the factory 0x1432DE490 (the class's type is 0xD56894A0). The getters
  of its members are 0x1405F0B50 (+0x10), 0x1453317A0 (+0x14), 0x1405F0EB0 (+0x18), 0x145331810
  (+0x1C), 0x1405F0ED0 to 0x1405F0FD0 (+0x20 to +0x40) and 0x1453317C0 (+0x44). 0x1405F0BC0 applies
  one feature to a wheel's sizes (14 floats: +0x00 rim radius, +0x04 and +0x08 the rim's part of the
  tyre, replacing and adding, +0x0C tyre radius, +0x10 rim width, +0x14 tyre width, +0x2C the rim's
  new radius over its first); 0x145331270 walks the vehicle's features for a wheel by the feature's
  axle and ends with the rim's radius; 0x145330DD0 sets the sizes a wheel starts with (the vehicle's
  values through 0x1405F0790, which reads the model's +0x1F4 and +0x1F8; the bound's +0x28 and twice
  its +0x20 through the group 0x1453BBAF0 finds for the bone); 0x1405EF6F0 stores the tyre's radius
  and the smaller of the rim's and 0.99 of the tyre's in the wheel (+0x1290, +0x1294), between 0.05
  and 5 and 0.04 and 4.99. The table of wheels is at 0x146C31470: 28 entries of 12 bytes `{ u32
  number, joaat of the bone, u8 front, u8 left, u8 middle, u8 }`, 22 of them with a number. That the
  model's +0x1F4 and +0x1F8 are the file's 0x933301BE and 0x76706238 was not followed: they are the
  two floats before the third in the structure's record, as front and rear are in the code;
- the instances: 0x140275F80 makes one from each attachment (structure record 0x146AE49C8, type
  0x06F3EC1C: the bone and the four floats through 0x145577A70, the bool through 0x145577A90, flag
  bit 0 through 0x145577AB0 and bit 1 through 0x144E96780);
  0x140AFED70 measures a model (its box's width, and half its height); 0x140EEB470 sets a rim's
  scale and 0x140AFEF10 a tyre's; 0x140AFF260 scales the two bones of a tyre (their names at +0x1E4
  and +0x1E8 of the object, the two it leaves at +0x1EC and +0x1F0) by the rim's radius over the rim
  model's radius, times the tyre model's radius over the tyre's; 0x140EEBE30 does the like for a rim
  when its size changes and holds the one bone name in the code;
- the rest of this part (schemas, regions, recipes, the byte order, the linear reading, the parts,
  sets and elements, the slots' names, the attachments' values, the glass shader, the counts): from
  the data, not from the executable.

### Clips (`.zcd`, type 67; src/clip.rs)

Worked out from the data on 2026-12-17, checked on 184 clips (a sprint landing and 183 walks of
clip_male_generic.rpf). Offsets are in the decoded entry; pointers are 0x50000000 plus the offset.

- A clip holds one animation per rig part, each sampled at its own rate over the same time: in the clips
  looked at first, the body (116 to 148 tracks) at 30 fps, neck, head and toes (6 tracks) at 15 fps, the fingers
  (38 tracks) at 10 fps. An animation is 0x70 bytes: u16 frames at +0x14, u16 frames a sequence at +0x16
  (sequence k starts at frame k times it; neighbours share a frame), f32 duration at +0x18 (frames - 1 over
  the rate), its name at +0x20 (`pack:/biped_q5_finger_q3@biped@0@30_0.anim`), the sequence pointers at +0x40
  (u16 count at +0x48, repeated at +0x4A) and the tracks at +0x50 (count at +0x58, repeated at +0x5A).
- A track is 12 bytes: u32 bone (joaat of the lowercase bone name: SKEL_L_Calf is joaat("skel_l_calf"), 0 for
  a track of the whole ped), u32 kind (joaat of a lowercase name: `bonerotation` 0x98E1750C, `bonetranslation`
  0xF791A95F, `bonescale` 0x7AAA9F60, `genericcontrol` 0x2DEEFADD, `generictranslation` 0xF5C3A5B6,
  `cameratranslation` 0x6DDEF121, `footcyclephase` 0xAF65CA97, `camerarotation` 0xD9AD1A74, `genericrotation`
  0xD1E00769, `facialtranslation` 0x364D3BDB, `moverabsolutetranslation` 0x7E58C0A0, `moverabsoluterotation` 0x103CA38A,
  `moverabsolutescale` 0x39D10D6A, `moverdeltatranslation` 0x70977DD5, `moverdeltarotation` 0x70D27729,
  `moverdeltascale` 0x81F6ED4E; others not named), u32 format (0 quaternion,
  2 vector, 4 float). Track i owns slots 4i to 4i+3.
- A sequence: a 0x20-byte header (u32 offset of the frames from +0x20 at +0x0C, u16 frames at +0x16, u16 bytes
  a frame at +0x18, u16 words of type 5 data at +0x1A (5 and the palette's for each channel), u16 quantized bits
  a frame at +0x1C, without the 32 of each type 3 channel), the channel data from +0x20, the frames, then 11 u16
  counts and a list of slots for each channel type, each list padded to a multiple of 4 entries with the
  part's slot count (4 x tracks). An entry is a slot, 4 x track + component.
- Channel data, in type order: 0 static quaternion (3 f32, w = sqrt(1 - x2 - y2 - z2)); 1 static vector
  (3 f32); 2 static float (f32); 3 raw float (no data); 4 quantized float (u32 bits, f32 scale, f32 offset); 5 indirect quantized
  float (u32 index bits, u32 value bits, u32 n, f32 scale, f32 offset, then n words of palette, value bits an
  entry); 9 and 10 linear float (a block each, below). Types 7 and 8 carry no data: 7 rebuilds a quaternion
  from the three values that the track's first three slots got (the entry is 4 x track + the missing component, sqrt(1 -
  the others squared); the three are the other components in order), 8 normalizes four (the entry is 4 x track). The game has no code for type 6: its decoder steps over the list.
- A frame is one little-endian bit string: each type 3 channel's f32 as it is, then each type 4 channel's
  bits in list order (value = n x scale + offset), then each type 5 channel's palette index, padded to a
  32-bit word.
- A linear float block: u32 its length in words, then three bytes (lane offset bits, start bits, rows), f32
  scale, f32 offset, header bits, then 8 lanes of rows words, interleaved word by word. Frames go in chunks of
  64, each with a lane bit offset and a start value; each 8 frames of a chunk have one field width, in unary;
  frame f's field is in lane f mod 8; a field is a zigzag second difference, so the value is a running sum of a
  running sum from the chunk's start. That is type 10. Type 9 is the same with 4 lanes and a field width for
  each 4 frames. The game reads both from the same place, so a sequence has one or the other. When the top bit
  of the u16 at +0x14 is set, type 9 has another form (0x1447AC4D0) that vicerpf refuses.
- The game's decoder is 0x144F3B060, one call for each type: 0 0x144F3BC60, 1 0x144F3B4D0, 2 0x144F3B650,
  3 0x144F3B840, 4 0x144F3B580, 5 0x144F3B730, 7 0x144F3C090, 8 0x144F3B990, 9 0x144F3C590 and 10
  0x144F3C8C0, the last only when the u16 at +0x14 has one of the bits 1 to 11.

Checked: quaternions come out unit length (46,410 in a female walk, `a_walk_clip_decodes_into_its_parts`); a
walk's thighs swing in opposite phase; static rotations are the ped's rest pose once turned to glTF's axes (x,
z, -y, w); 39,413 linear float headers are used to their last bit. Not known: two lists of records each clip has (6 and 47 in the sprint landing) that the tracks
don't need.

The length of a clip is in these places. The numbers are from all 62,384 `.zcd` of the game (479,287 clips), counted on 2026-12-31. 52,923 of the
files are in `anim.rpf`, 9,189 in `story000.rpf`, 170 in `levels.rpf` and 102 in the other `pack` archives.

- There are two kinds of clip object, and the u32 at +0x20 says which: 2 has lists of entries, 1 plays one animation. Only 1,034 clips are of
  kind 1, all in the 9,461 files outside `anim.rpf`. Kind 1 has at +0x68 a pointer to 16 bytes ahead of its animation, at +0x70 the joaat of the
  animation's name, f32 start at +0x90, f32 end at +0x94 and the rate at +0x98. All 1,034 play the whole animation at rate 1. The rest is about
  kind 2.
- The clip object (the node's pointer at +0x08 of the table at +0x48, whose chains the u32 at +0x50 counts; the next node is at +0x10): f32
  seconds at +0x78, its lists at +0x68 (0x18 bytes each, u16 count at +0x70). A list has its entries at +0x00 (u16 count at
  +0x08) and that list's seconds at +0x10. In a clip with one list they are the clip's. 23,088 clips have several lists, up to 1,283, none of them in
  `anim.rpf`. Their seconds add up to the clip's.
- An entry (0x38 bytes) plays one animation: a pointer to 16 bytes ahead of it at +0x00, the joaat of its name at +0x08,
  f32 start at +0x28, f32 end at +0x2C, and at +0x30 the rate, (end - start) over the list's seconds (1 in the 11 entries that don't fit that).
- The pointer is 0 when the animation is in another file, and only the hash says which one it is. 144,504 of the 1,146,067 entries are like that, in
  37,047 clips, none of them in `anim.rpf`. `cin@csc_drt_final_int_p3_t04.zcd` in `story000.rpf` has some, and their 45 hashes are all in the
  `.zad` files beside it (`cin@csc_drt_final_int_p3_t04-5.zad` and so on). So check the pointer before you follow it.
- Most clips play a piece of an animation, and others play the rest: 399,798 of the 479,287. In `anim.rpf` it's 271,511 of 294,836, and in 202,911 of
  those 294,836 the parts (the body, the fingers) start at other seconds of their animations. So an animation's own time says nothing about
  another's. Every start and end is on a frame.
- An animation's rate is a whole number of frames a second (1, 2, 10, 15, 30, 60, 120). Its frames are the seconds times the rate, rounded up,
  plus one, so a part at 10 frames a second can end up to a frame after the clip. The entry's rate makes up for it: at the clip's end each
  part is at its own end.
- An entry whose piece, from its start on, ends after the clip also has a map of the time: a pointer at +0x10, u16 count at +0x18 and u16 capacity at +0x1A
  (3 and 3), 0 at +0x1C. All of it is 0 when the part ends with the clip, or when no whole frame of the part but its first lies in the clip.
  A point is 16 bytes: f32 clip seconds, f32 mapped seconds, 8 zero bytes. The seconds count from the clip's start, also when the piece starts later in its animation. The three are (0, 0), (T, T / rate) and
  (seconds, seconds), where T is the part's last whole frame inside the clip. So the part plays at its own speed up to T, and only its last
  frame is squeezed in to the clip's end. From 256 seconds on, T / rate can be the clip's very end as an f32, and vicerpf takes the frame before
  it as T then. Each map is one entry's. The rule for who has one holds for all entries of `anim.rpf`, and so do the three points of its 257,286 maps.
- Outside `anim.rpf` 638 maps have more than three points, and 343 of them are in entries whose piece ends with the clip. They hold a frame and then
  go on at the next one, for example (6.2, 6.2), (6.267, 6.2), (6.333, 6.4), (6.4, 6.4) in `cine@leadin@css_skymr`. That looks like a camera cut,
  where a pose between the two frames would be wrong. A new length from vicerpf writes the map by the rule above, without such points.
- The frames a sequence are one less than a multiple of 16. An animation in one sequence has its frames rounded up to that. There are
  (frames - 1) over (frames a sequence) sequences, rounded up.
- No sequence is over 0x18000 bytes, header and index counted, and one is exactly that. The longest animations have 70 of them.
- A clip's events and properties (+0x40, +0x48) are placed from 0 to 1, so they go with the length (checked on 2,880 `.zcd`).

The u16 at +0x14 is 2 in all 9,336 sequences read for it (each 40th `.zad` and `.zcd`), with and without linear float
channels, so it does not say which of types 9 and 10 a sequence has. No type 9 is in them.

A clip can hold two animations that move one bone: 520 of 1,562 `.zcd` and 116 of 638 `.zad` do. No animation has a
bone's rotation or translation twice.

Rotations between frames: the game blends each stored value of two frames by itself (0x144F3B580 for type 4) and
only then rebuilds (type 7) or normalizes (type 8) the rotation. q and -q are one rotation, but the middle of them is nothing, so a
rotation must not change sign from one frame to the next in a sequence. The component that type 7 leaves out is
always rebuilt as 0 or more, so it can't be one that crosses 0. In the 1,271 clips of clip_female_generic.rpf no rotation changes sign
inside a sequence. Across the frame that two sequences share it can: 1,525 of 24,970 do, and 1,413 leave out another component there.
Of 315,000 changing rotations in 2,500 `.zcd`, type 7 leaves out w in 258,000, z in 32,000, x in 25,000 and y in 7,000, and 18,000 more
are type 8. vicerpf leaves out the component that stays farthest from 0, and writes all four when none stays above 0.1. Up to 0.18.0 it
gave each frame the sign with w above 0 and always left out w. A rotation that went past half a turn then changed sign, and
the bone snapped to about its zero rotation between those two frames. That was read in the code, not seen in the game.

The root motion index: the tracks `moverabsolutetranslation` and `moverabsoluterotation` have their channels listed once more
after the slot lists. The byte at +0x1F of the sequence
counts them, the translation's in the high 4 bits and the rotation's in the low 4 (0x35 is three and five), and is 0 in
a sequence without those tracks. Each is 6 bytes, the translation's first, each part sorted by type and component:

| Offset | Type | Meaning |
|---|---|---|
| 0x00 | u8 | the channel's type |
| 0x01 | u8 | its component in the track, the slot's low 2 bits |
| 0x02 | u16 | its data, in 32-bit words from the start of the channel data |
| 0x04 | u16 | types 4 and 5: its first bit in a frame. Types 0, 1 and 2: 0 |

Types 7 and 8 have no data: there the two numbers are the end of the data of types 0 to 5 and the end of a frame's bits. Checked on
3,518 sequences of 720 `.zcd` and 965 of 394 `.zad`: every place of types 0, 1, 2, 4 and 5 is the channel's own. No type 3, 9 or 10
is in an index there. What the game does with it was not looked up. vicerpf up to 0.18.0 kept the old index when it wrote a
sequence again, so it pointed at other channels' data.

Writing back (src/clip.rs `replace`): a sequence's u32 at +0x04 is its length after the header, and the u32 at
+0x10 is 0x20 more than the end of its slot lists. They are equal but where the
sequence has root motion, whose index comes after the lists (+0x04 covers it, +0x10 does not). An animation's
u32 at +0x38 is its longest sequence's +0x04 plus 0x20, and the u32 at +0x34 is 0 (all 2,881 animations of 720 `.zcd` and all 547 of
394 `.zad` read for it). vicerpf up to 0.18.0 took +0x34 for the size and wrote it there. The byte at +0x1E is 11, the number of channel types.
The u32 at +0x00 is not known: it is not crc32, adler32, joaat or FNV-1a of the sequence's bytes, and vicerpf
keeps it. An animation that would get a sequence of over 0x18000 bytes is written again in more of them, all of its sequences and not
only that one, and so is one of a new length. vicerpf up to 0.18.0 wrote one sequence whatever its size. Whether the game minds was not looked up. Sequences sit 16-byte aligned. A clip that grows past its memory block, or whose new sequence would lie across two, is padded to a whole 64 KiB: one
block more than its page map has slots for stops the game at an assert when it loads the clip.

A clip added to a file (src/newclip.rs). Read from the 2,880 `.zcd` of the game on 2026-12-30, not tried in the game yet.

What a file has, from its root:

- The clips: the pointer at +0x48 to u32 +0x50 buckets, u32 +0x58 clips in all. A node is `{ u32 key, u32 dictionary, pointer to the clip,
  pointer to the next }`. The key is the joaat of the clip's name, the dictionary the joaat of the file's name. The bucket is
  (dictionary << 32 | key) mod the buckets. The 590 files that start with `mega_` have the clips of several dictionaries, 2,249 in all, none of them a
  file of the game. There a clip's name is `pack:/<dictionary>/<name>.clip`, and two dictionaries can have a clip of one name.
- The animations: the items at +0x70 (16 bytes each, count u16 +0x78). One of them, with a 1 at +0x0C, is the file's own dictionary, in the form of a
  `.zad`. Nothing else has its animations but a second table at +0x80 of u32 +0x88 buckets, u32 +0x90 nodes in all: `{ u32 key, u32
  item, pointer to the next }`, the bucket the key mod the buckets.
- An animation has a count at +0x10 of its object (the 0x70 bytes): the entries of clips that play it, and one. It holds for all 2,873
  animations of each fourth file.
- A clip object is 0x90 bytes: +0x18 the root, +0x28 its name as `pack:/<name>.clip` (u16 length +0x30, the length and one u16 +0x32, u32 1 +0x34), +0x40 its
  events, +0x48 its properties, +0x58 the key, +0x5C the dictionary. The u32 at +0x38 is not the joaat of the name: clips of one scene and length share it.

The events and properties of all clips are in one block, the pointer at +0xA0 of the root and u32 +0xA8 bytes. Offsets in it are i64 and
count from their own place; 1 is none. The part of a clip is its list of properties, its list of events and what they lead to:

- A list is 0x28 bytes: +0x10 the clip, +0x18 u32 count, +0x1C the count again (its top bit says something else), +0x20 the offset of the records. A property is 0x48
  bytes and an event 0x50.
- A record: u32 +0x10 small values, +0x18 their offset; u32 +0x20 large values, +0x28 their offset; +0x30 the pointer to its list.
- A small value is 8 bytes and 4 more, or 16 more for type 0x0E. The type is the u16 at +0x04. No small value has an offset.
- A large value is 0x20 bytes with its type in the byte at +0x04. Types 6, 7, 8, 0x0E and 0x12 are numbers. These have an offset at +0x18:
  4 (text up to a zero byte), 5 (4 bytes), 0x17, 0x18 and 0x21 (u32 +0x10 numbers of 4 bytes), 0x0B (0x30 bytes, with the bytes'
  number at +0x18 and their offset at +0x20) and 0x0D (a record of 0x40 bytes, whose +0x30 is left over from the tool that made it).
- An offset leads to the clip's own part or to one before it, never to a later one: equal values are stored once.
- A few files have one more list, at +0x60 of the root, with no clip.

vicerpf copies the most similar clip of the file: the clip, its list, its entries with their maps, each animation with its sequences and
tracks, and its part of the events. Each entry of the copy has the joaat of its new animation's name at +0x08, and starts at 0: a clip that is a copy of a
piece has animations that are only that long. The game turns the pointers of an object into addresses when it loads the file and stops when it meets one twice, so
a copy shares nothing that has a pointer in it. The events block is written again at the end of the file with the new part last, as
far from a multiple of 16 as the old one, and offsets to earlier parts still lead there.

### Motions (`.zpm`, type 70; src/motion.rs)

A motion is a set of clips and how to blend them: a walk is one clip for each speed and turn, and a parameter
of the game (a speed, a slope) says how much of each to play. All 8,443 entries of build 1.0.2.1 read, with 17,247
motions in the 8,440 of anim.rpf. The root is the one of the named dictionaries above:

| Offset | Type | Meaning |
|---|---|---|
| 0x38 | pointer | the name, as in the table above; its joaat at +0x68 |
| 0x48 | pointer | u32 +0x50 buckets, each a chain of nodes `{ u32 key, u32, pointer to the motion, pointer to the next }`; u32 +0x58 is the number of motions |
| 0x70 | list | the clip dictionaries the motions use: 16 bytes each, the joaat at +0x08 |
| 0xA0 | pointer | a graph of nodes, u32 +0xA8 bytes, not decoded |

A list is a pointer, the count as a u16 and the room for items as a u16. A motion:

| Offset | Type | Meaning |
|---|---|---|
| 0x28 | u32 | the joaat of its file name (`idle.motion`) |
| 0x30 | pointer | its path, up to a zero byte |
| 0x58 | u32 | its kind: 1 has one part, 2 has a list of parts |
| 0x5C | u32 | the number of parameters |
| 0x60 | list | its clips: 16 bytes each, the clip's joaat at +0x08 and its dictionary's at +0x0C |
| 0x70 | list | one record of 0x28 bytes for each clip: +0x00 float seconds, +0x08 a list of pairs of floats, the clip's time curve |
| 0x90 | list | its blend points: each a list of `{ u32 clip, float share, float }`, nearly always of one clip |
| 0x120 | pointer or list | kind 1: a place in the graph. Kind 2: its parts, 0x38 bytes each: +0x10 the time object, +0x18 the weights object, u32 +0x20 the first clip, +0x24 clips, +0x28 the first blend point, +0x2C blend points |
| 0x130 | pointer or list | kind 1: the time object. Kind 2: pointers to its layers, objects with a kind at +0x08 (1, 2 or 4), not decoded |
| 0x138 | pointer | kind 1: the weights object |

The time object turns the motion's phase, 0 to 1, into each clip's time. Its kind is the u32 +0x08 and it has a
list at +0x10 with one item for each clip. Kind 1 (0x14516E9A0): a float, the seconds of the clip that go by in one
phase. Kind 2 (0x14516EBF0): 0x20 bytes, a list of pairs of floats (phase, time), then the floats +0x10 from, +0x14
to and +0x18 seconds.

The weights object says how much each blend point of its part plays. Its kind is the u32 +0x08, and +0x10 is a list
of its parameters, `{ u32 joaat of the name, u16 slot, u16 part of a vector or 0xFFFF }` (0x14512AE40):

| Kind | Parameters | The rest |
|---|---|---|
| 1 | 0 | nothing: one point |
| 3 | 1 | +0x20 a list of `{ u32 point, float place }` in rising order, the floats +0x30 and +0x34 the range. Between two places the two points share the weight (0x14086D7A0) |
| 4 | 2 | +0x30 the cells, +0x40 their grid, u32 +0x90 the number of points, +0x94 the lowest and highest value of each parameter (0x1453FEFB0) |
| 5 | 3 | the same, with a grid that has layers |
| 6 | 4 | +0x20 a list of lists of cells, +0x30 a list of their grids, +0x40 a float for each grid: its place on the fourth parameter. u32 +0x50 the number of points |
| 8 | 5 | +0x20 and +0x30 as kind 6; +0x40 flat cells that name grids, and +0x50 the grid of those, over the last two parameters |

A grid is 0x50 bytes: u32 cells, u32 cells of a layer, then the i32 numbers of the first and the last line in x, y
and z, six floats, the size of a cell as three floats at +0x38 and one over each. A cell has the weights at its
corners, x first, then y, then z; between the corners they blend evenly. A corner is a few u16, each
`point << 7 | weight`, with the weight of 127 parts. A flat cell is 24 bytes, 4 corners of 3. A cell of a grid with
layers is 64 bytes, 8 corners of 4. The lists of these count halves of 32 bytes, and hold one cell more than the grid.
The points are numbered from the first one of the part.

Checked on all 8,440 entries of anim.rpf: a corner's weights sum to 126, 127 or 128, a grid has as many cells as its
sides give, the dictionaries at +0x70 are the ones the clips name, and the parameters are as many as the kind needs.
Read from the code and the files, not tried in the game.

### Motion matchers and pose sets (`.zmmd`, type 102, and `.zpmd`, type 69; src/matcher.rs)

A motion matcher picks the clip a movement goes on with. It has one row of numbers for each moment of its clips: where
some bones are, how they are turned and how fast they move. The game makes the same row from the ped as it is now and
takes the moment whose row is closest. The roots are those of Types 78, 69, 109 and 67, 70, 102 above: the first set of
buckets has the matchers (180 in the 142 files), the items at +0x70 name other files. All pointers are to the virtual
block. An array is `{ u32 count, u32 room, pointer }`, 16 bytes.

Matcher, 0x1C0 bytes (placed by 0x14155A200):

| Offset | Type | Meaning |
|---|---|---|
| 0x18 | pointer | back to the root |
| 0x20 | pointer | the rows and how they are compared, below |
| 0x28 | 16 bytes | an id |
| 0x38 | pointer, u16 length | the name, like `pack:/male.motionmatcher`; the joaat of `male` is the node's key and is at +0x188 too |
| 0x50 | array | the ranges, 0x18 bytes each: f32 start in seconds, f32 rows a second, f32 -1, u32 clip, u64 0 |
| 0x60 | array | u32 for each range and one more: its first row |
| 0x70 | array | u16 for each clip and one more: its first range |
| 0x90 | array | the clips again, 16 bytes: u64 0, u32 joaat of the clip, u32 joaat of the dictionary; in 36 of 180 |
| 0xA0 | hash table | the clips, 16 bytes: u32 joaat of the clip, u32 hash of the dictionary, u32 clip, u32 0 |
| 0xB0 | array | a byte for each clip, not known |
| 0x110 | array | one u32, the number of rows |
| 0x170 | hash table | entries of 8 bytes, not known |
| 0x18C | u32 | the joaat of the root's name |
| 0x190, 0x198 | u32 | not known |

A hash table is `{ u32 groups, u32 entries, pointer }`. A group is 16 bytes, one for each of its places (0x80 is an
empty one, any other the low 7 bits of the entry's hash), and then the 16 places.

The hash of a dictionary is the joaat of its whole name, only started from 0x9DC4309B and not from 0. It gives a name to
498 of the 504 dictionaries. Two more are a plain joaat and four have no known name. All 36 matchers with a list at +0x90
agree.

Row `i` of a range is the moment `round(start * rate) / rate + i / rate` of the clip, in seconds. A half rounds to the even
number. In the game's files the rates go from 2.5 to 40 rows a second.

The rows (built by 0x144823CF0), 0x128 bytes for kind 1 and 0x158 for kind 3:

| Offset | Type | Meaning |
|---|---|---|
| 0x28 | pointer | the skeleton: bones at +0x28, 0x50 bytes each, u16 +0x6C of them (+0x6A when that is 0); a bone has its joaat at +0x1C, its name at +0x30 and its parent at i16 +0x46 |
| 0x30 | pointer | what the rows are measured from, below; null in all 31 of kind 3 |
| 0x38 | array | pointers to the features, below |
| 0x48 | hash table | from a feature's hash to its number |
| 0x68 | array | none or one u32, not known |
| 0x7C | u32 | a hash of the features |
| 0x80, 0x82 | u16 | the bytes of a row's numbers as f32, rounded up to 32 and not |
| 0x90 | array | u32 flags for each row: a search passes over a row that has none of the flags it wants. In the game's files all rows of a range have the same |
| 0xA0 | array | what each row was measured from, 0x30 bytes: rotation, position, scale; empty in kind 3 |
| 0xB0 | array | the weights of the numbers, f32 in steps of 32 bytes; they add up to 1 and the ones left over are 0 |
| 0xC0 | f32 | what the weights added up to before they were scaled to 1: a weight times this is a round number in all 180 |
| 0xC4 | f32 | 1.0, the distance is multiplied by it |
| 0xC8 | u8 | the kind: 1 (149 matchers) or 3 (31) |
| 0xE8 | array | the numbers as half floats, in units of 32 bytes |

How far a row is from the ped is the sum of `weight * (number now - number of the row)^2` (0x141BA8920).

Kind 1 has row after row, each in whole units of 16 numbers. The rows are counted at u32 +0xF8, the numbers of a row at u32
+0xFC and the units of a row at u32 +0x100. 0x14211BFE0 looks at every row.

Kind 3 has units of two numbers of eight rows. The rows are at u32 +0x128, the units for eight rows at u16 +0x12C and the numbers of
a row at u16 +0x12E. The array at +0xF8 is the order the numbers are in, and only decides how soon a box can be passed over. The array at +0x108 has three levels of 0x20
bytes, each an array of the least and an array of the most of every number: a box of 4,096, of 256 and of 16 rows. The
game passes over a box that can't be closer than the best row so far (0x141981AD0). All 31 have the exact least and most of their rows.

What the rows are measured from has its kind at u32 +0x08:

| Kind | Fields |
|---|---|
| 1 (56) | the weighted middle of some bones: +0x40 array of their joaats, +0x50 array of f32 weights, u8 +0x60 flags (1: on the ground, 2: turned about the z axis only); rotation, position and scale at +0x10, +0x20 and +0x30 are not used by the rows |
| 2 (93) | the weighted middle of two bones, turned along the line between them: joaats at +0x10 and +0x14, f32 weights at +0x18 and +0x1C |

A feature has its first number at u32 +0x08, how many at u16 +0x0C and its kind at u16 +0x0E. Its parts are there when
their flag is, in the order of this table:

| Kind | Flag | Part |
|---|---|---|
| 1, a bone (1,842): joaat +0x18, u8 flags +0x1C | 1 | position, 3 numbers |
| | 8 | rotation, 6 numbers: its x and its y axis |
| | 2 | velocity, 3 numbers, metres a second |
| | 4 | angular velocity, 3 numbers; in no file of the game |
| 5, the path of the ped's root (31): u8 flags +0x3C | 1 | position, 3 numbers |
| | 2 | facing, 6 numbers |
| | 4 | direction, 3 numbers |
| | 0x20 | time, 1 number; in no file of the game |

A path feature also has four hashes at +0x18 to +0x24 whose names are not known, the bone at +0x28 (0 is the root), a time
at f32 +0x34 and a step at f32 +0x38. Its flag 8 is the other way round, 0x10 counts the time from the clip's end and 0x40
sets the height to 0. Of the 31, 19 have only the position: how far the clip still goes. 11 have the direction of the
last 0.166 s. All numbers of a part have the same weight.

The rows were worked out again from the clips and compared: 31,415 of 32,645 positions are within 1 cm, 4,334 of 4,633
rotations within 0.03, and all 976 rows of path features tried fit. 23,697 of 29,511 velocities are within 5%. The ones that don't fit
are mostly of the 8 matchers with 40 rows a second and of a few animals, and why is not known.

The pose set (placed by 0x141D82F40) is one, `pack:/male.pmdb`, with 17 poses like sitting, lying and kneeling. It has a
pointer to pointers to its poses at +0x20 (u16 count +0x28), its 14 bones at +0x30 (u16 count +0x38, 16 bytes each: joaat, f32
weight, f32 1 / weight, 0), its name at +0x40 and a skeleton at +0x50. A pose has the plain joaats of its dictionary and its
clip at +0x00 and +0x04 and a pointer to its points at +0x20: `{ pointer to 4 f32 each, u16 count, u16 count, pointer to
the weights, u16 count }`, then the least and the most of the points at +0x20 and +0x30 and the sum of the weights at +0x40. There are 28
points, the 14 of the bones twice, the same both times. A point is `pelvis + (bone - pelvis) / weight` at the start of the
clip (17 of 17 poses).

To compare two poses the game turns one about the z axis and moves it until it fits best (0x1416B4130), and takes the
weighted mean of the squared distances (0x141A03890).

All 143 files read. The weights and the flags of a matcher are written back in place, and all 142 files come back the same when
nothing is changed. The hash at +0x7C does not cover the weights: 3 of its 23 values have more than one set of them. Changed
clips, bones or ranges are not written, because the rows would have to be made again from the clips.

### AWC sounds (untyped entries `.awc`, by the magic `ADAT`; src/awc.rs)

71,676 entries stored as they are (no chunk table, no cipher) begin with `ADAT` (Storage forms; an earlier
count of 69,285 here did not say what it counted).

- Header: `ADAT`, u32 flags, u32 stream count n, u32 end of the header. The low 16 bits of the flags
  are 1; the files have 0xFF in the top byte.
- After the header, each when its flag is set: bit 22 (0x400000) one u32; bit 16 (0x10000) n u16, each
  stream's first tag as an index into the tags; bit 21 (0x200000) one u32 and n u32. Then n u32 for the
  streams, `id (29 bits) | tag count << 29`, then the tags up to the end of the header. vicerpf reads
  it this way (src/awc.rs `tags`); a stream's id is the number in the names of the files `convert`
  writes (`NNN_id.opus`, or `NNN_id.wav` for a PCM sound) and the Ogg stream's serial number. `mod pack` goes by NNN alone.
- The flags of the 71,676 files: 0xFF020001 (65,563), 0xFF210001 (1,406), 0xFF250001 (3,781) and
  0xFF610001 (926). The reader 0x1401107C0 tests no other bit; what bits 17 and 18 mean is not known.
  In every file the stream words' tag counts add up to the number of tags before the header's end, and
  with bit 16 each stream's first tag by those counts is its u16. Two files (in story000.rpf) have
  5,880 and 5,887 streams.
- vicerpf up to d0e58a3 read a header with bit 16 as `(2n + 1)` u32 after the u16s and took a
  stream's number from the first n of them, which are the block of bit 21: 6,111 of the 6,113 files
  with bit 16 got other numbers in their file names (the packets were the same). It refused the two
  files of more than 4,095 streams.
- Tag: u64 = `type << 56 | size << 28 | offset`. 0x55 data, 0x76 sound format, 0x48 music format, 0xA3
  seek table, 0x36 peaks, 0x5C face animation (speech), 0xBD markers (648,937 of them; what they hold is not known).
- Face animation (0x5C): the 16-byte `RSC8` header of a resource (version byte 0x41), then its body as it is, not packed or
  encrypted. Pointers are 0x50000000 + the offset after that header. The body is a dictionary with a name (pointer at
  +0x38 and u16 length at +0x40; up to 14 letters are in place at +0x38 with 0x80 + the length at +0x47), its joaat at
  +0x68, and one animation, laid out like a clip's (see Clips). Its
  tracks are all of the kind `facialtranslation` (0x364D3BDB), 88 or 90 of them. That was so in all 111,836 sounds with
  the tag in 3,972 of the 63,813 speech packs (every player pack and 600 picked at random); 16,812 sounds there have no 0x5C.
  The animation is mostly longer than the sound: the median is 0.4 s, 86,403 are at least 0.3 s longer and 2,375 are
  shorter. 113 cutscene packs and 45 syncscene packs looked at have none; `.zad` files hold face tracks too, in
  the animations named `face_q8...`. vicerpf doesn't write 0x5C out or change it: `mod pack` keeps its bytes when the sound gets
  another length. What the game shows after the animation's end was not looked at.
- Sound format (0x76, 32 bytes): u32 samples over all channels, u32 loop start (-1: none) at +0x04, u16 rate (48000) at
  +0x08, s16 headroom, u32 samples of one channel at +0x0C (the sound's length; 0x02 and 0x05 below have another first count), u16 the first
  peak at +0x1A, u8 codec at +0x1C, u8 channels at +0x1D. In all 1,833,438 Opus sounds
  the first count is the second times that byte, which is the channels its packets have (20,387 are stereo; the ignored test
  `awc::tests::every_opus_sound_counts_as_we_write_it`). The u16 at +0x16 repeats the loop start (0xFFFF for
  none) in the 17 PCM sounds of vehicles.horns.awc (two with a loop start, 7011 and 3937; the others none).
- Codec 0x0B is Opus. The data is pages of 2 KiB: u16 length and an Opus packet, repeated until a zero
  length or a packet that does not fit. Each packet is one 20 ms frame. Of the 237,675,619
  packets 123,236,349 are SILK wideband (config 9 of the packet's first byte), 99,474,202 CELT fullband (31), 5,301,769 CELT
  superwideband (27), 4,740,873 hybrid fullband (15), 4,558,669 SILK mediumband (5), 323,317 hybrid superwideband (13), 39,528
  CELT wideband (23) and 912 SILK narrowband (1). The banks the game loads whole have only 13, 15, 27 and 31. vicerpf's encoder
  picks the kind by the bitrate and the sound: 31 at its own bitrate, 15 or 31 in a sound made to fit a bank loaded whole
  (13,892 sounds made again; the ignored test `awc::tests::the_opus_packets_written_are_of_the_game_s_kinds`). The packets decode to 312
  samples more than the header's count at the start (the encoder's delay) and up to a packet of padding
  at the end. No field of the file holds that delay (an Ogg Opus file's pre-skip): vicerpf writes 312
  in the OpusHead it makes and takes back only an Ogg Opus file whose pre-skip is 312, since another
  (libopus's low-delay mode and 2.5 ms frames give 120) would move the sound against the file given.
  Where the game drops the 312 samples was not found.
- The codec byte of the 71,676 files (one count per stream; the ignored test `awc::tests::every_awc_codec`
  reads the header and the format headers of each): 0x0B Opus, 1,833,438 sounds in 67,699 files and
  3,781 music streams (all of the music); 0x05, 1,818 sounds in 151 files, at 32,000 Hz (1,812; five other
  rates differ by a few Hz); 0x02, 227 sounds in 43 files, all 48,000 Hz; 0x00, 19 sounds in 3 files (18 at
  48,000 Hz, one at 44,100). One file mixes codecs: vehicles.horns.awc has 17 sounds of codec 0x00 (and
  two more streams have no data tag) among 155 Opus ones, so the codec is a property of the sound, not of the file.
  The sample rates of the Opus sounds (11,025 to 48,000) are the header's and do not matter: Opus
  decodes at 48 kHz.
- Codec 0x00 is 16-bit PCM, little-endian, mono: in all 19 sounds the data size is the header's sample
  count times 2, and the little-endian reading is the smoother one (mean step against mean level) in
  all 19. The data is the samples and nothing else (no pages). Tags are 0x55 and 0x76, and 0x36 on 4.
- Codec 0x02 is an impulse response (a reverb: car_interior_generic), mono, stored as blocks of frequencies.
  In all 227 sounds, all of them in core.system.rpf:
  - The data is n blocks of 2,048 little-endian floats, then a table of 8,192 bytes. The header's first
    u32 is the data's size / 4, table included. The u32 at +0x0C is the sound's length in samples.
  - A block is the Fourier transform of 2,048 samples, not scaled. Float 0 is frequency 0, float 1 is 0,
    then come frequencies 1 to 1,023 as real and imaginary part. The inverse, divided by 2,048, gives the
    samples.
  - Block k (from 0) holds the samples (k - 1) x 1,024 to (k + 1) x 1,024. So the first half of block 0 is
    silent, each other first half is the second half of the block before (within 0.001 of the peak), and
    the sound is the second halves in a row. After the length in the header it is silent.
  - n is ceil(length / 1,024) + 2, and at least 19.
  - The s16 at +0x0A is a gain in 1/100 dB. The peaks (+0x1A and tag 0x36) are those of the sound times this
    gain, so they were measured before the sound got its level.
  - The table starts with the u16s 0xACE1 and 0xFFFF, then 15 pairs of u16 (values, block), then 0s. The
    values are from 768, 640, 512, 256, 128, 64, 32 and 16 and never rise; the blocks never fall, and the last is
    n. It fits a list of how many frequencies still matter from which block on: above that many every
    one is at least 31.5 dB below the loudest. What reads the table was not found.
  The tags are 0x55 and 0x76, and 0x36 on 181 of the 227.
  vicerpf writes the sound as a WAV file of 32-bit floats (`awc::tests::every_impulse_response_and_xma2_sound`).
- Codec 0x05 is XMA2, mono. In all 1,818 sounds, all of them in core.vehicles.engines.rpf:
  - The data is packets of 2,048 bytes. A packet starts with a big-endian u32: 6 bits the count of frames
    that begin in it, 15 bits where the first begins (0), 3 bits 1, 8 bits packets to skip (0). So no frame
    crosses from one packet into the next.
  - A frame is 512 samples. The header's first u32 is all frames times 512, and the u32 at +0x0C is the
    sound's length, 384 to 895 less.
  - The seek table (0xA3) is the first sample of each packet: 512 for each frame before it.
  - 6 sounds loop, from sample 0. Their rates are 32,007 to 32,040, the others' 32,000.
  vicerpf copies the packets into an XMA file (RIFF, format 0x0166) and does not decode them. ffmpeg decodes
  all 1,818 of these files with no error. The length it gives is the header's, up to the next multiple of 128.
- Where the numbers come from: vgmstream's AWC reader (src/meta/awc.c) gives 0x00 and 0x01 as 16-bit PCM
  and 0x05 as XMA2, and reads the codec of a 0x76 header at +0x1C and of a 0x48 channel at +0x0C of its
  16-byte entry; it has no 0x02 and no 0x0B (its Opus is 0x0D). Codec 0x0B as Opus, 0x02 as an impulse
  response and 0x05 as XMA2 are from the data above. In the game the header reader 0x1401104C0 copies each music channel's entry
  into a 32-byte record (sample count to +0, the u16 at +0x0A to +0x08, the codec byte of +0x0C to +0x1C,
  the byte of +0x0D to +0x1D, which it sets to 1 when it is 0 or 0x10); where the game then picks a decoder
  by that byte was not found.
- Seek table (0xA3) of a sound: a u32 for each page, the page's first sample, then the last packet's
  first sample, both counted over all channels (twice the sample of one channel in a stereo sound). Peaks (0x36): a u16 for each 4096 samples after the first, `floor(samples / 4096) - 1`
  of them (a sound with none has no 0x36 tag; 4 PCM sounds of three packs have it, with 13 values). For a PCM sound a value is about twice the largest
  absolute sample of the 4,096 after the first block: vicerpf's measure is within 2 of 65,535 of the
  stored 13 (equal in 8); the game's own is not known.
- Where the data of a file lies (the ignored test `awc::tests::every_awc_layout`, all 71,676 files):
  the tags' data follow the header with nothing between (the first at the header's end in 71,674 files;
  two differ), in an order of its own that is not the header's tag order (71,674 files; in one-sound
  files 0x55 0xB2 0x5C 0x36 0xA3 0xBD 0x76 in 21,249 and 0x55 0x5C 0x36 0xA3 0xBD 0x76 0xB2 in 11,854),
  no two at one offset, and the file ends where the last ends (71,676 of 71,676, no padding). Of
  9,280,459 data places, 8,895,373 start where the one before ended or one byte after (an even offset);
  the rest are padded: 322,468 tags 0xBD by 2 (to a multiple of 4), 57,859 tags 0x5C by 8, 4,430 tags 0x55
  by 2 to 14 (and 1 by 11), 194 tags 0x55 by 16 or more (to a multiple of 2,048), 47 tags 0xD9 and 39
  tags 0x5A by 2, and 48 more tags 0x5C by 2 to 14. By kind, the offset is always a multiple of 16 for a
  music stream's data (3,781 of 3,781) and a PCM sound's (19 of 19), of 2,048 for a sound's of codec 0x02
  or 0x05 (2,045 of 2,045), and of 4 for 0xBD (648,915 of 648,937), 0x5A and 0xD9; an Opus sound's data
  starts at any even offset. Given every file's own bytes for each tag, `import` lays 70,843 files (those up to
  8 MiB) out as stored.
- The u32 of bit 22 (0x400000) is where the part the game loads ends: in all 47 flagged files of 400
  sampled it is the end of one tag's data, and more data follows it. In vehicle.speed.wind.awc (98,672
  bytes) it is 48,752. vicerpf moves it with that tag's data when it lays a file out again.
- The bank table. `audio.rpf/core.metadata.rpf/85428c98e5b4a8a6` (`config/audioconfig_common.dat26.rel`; Audio settings, below) lists the size of
  every bank the game loads. A bank is the joaat of `<pack>/<bank>`, as `core.resident/hud` for
  `audio.rpf/sfx/core.resident.rpf/hud.awc`. It has two kinds of record:
  `{ hash, size, loaded, header, slot, 4 }` for 746 banks, and
  `{ header, size, hash, 0, min(size, loaded + header), slot, 0, 0, ?, 0xAAAAAAAA, 0 }` for 234 of them
  (the banks of core.resident.rpf and core.vehicles.rpf). Here size is the file's size, loaded the u32
  of bit 22 (the size when the bit is clear) and header the header's end rounded up to 2 KiB. Every
  record matches its bank in the package. Such a bank must keep its size. In the twelfth launch the game
  read 229 banks of core.resident.rpf, but not the one a sound had been added to (hud.awc, then
  vehicle.speed.wind.awc), with the table as it was. In the thirteenth, with that bank's records set to its
  new sizes, the game read the table and then hung at start. Where the banks' memory is sized was not
  found. So `mod check`, `mod pack` and `mod install` refuse a change that alters the size of a bank the
  table lists (`awc::listed`), and a sound is added to a streamed bank instead (4,379 of the 5,125 banks).
- Music has 0x48 instead of 0x76: `{ u32 blocks, u32 block size, u32 channels }`, then 16 bytes a channel
  `{ u32 hash, u32 length in units, s16 headroom, u16 48000, u8 codec, u8 Opus channels, u16 }`; a unit
  is a sample times the channels of the Opus stream. The data is blocks of the block size (the last cut
  to its pages). A block: 24 bytes a channel `{ -1, pages, skip (units), units, 0, 0 }`, a u32 for each
  page (its first unit, from the stream's start), padding to 2 KiB, then each channel's pages (packets
  stop 2 bytes short of a page's end). Tag 0xA3 holds each block's first unit. The game's files page
  each channel without a break and repeat a page that crosses a block's start (its skip says how far in
  the block starts); a channel's last block does not count its last packet.
  481 of the 582 cutscene banks have such pages. The skip is not always the length of the repeat (65 times it
  isn't), so vicerpf goes by each page's first unit and takes the packets once.

Writing back (vicerpf): a WAV file (mono, 16-bit integer, for codec 0x00) for a PCM sound replaces its
data; the two sample counts and the rate of the format header follow the file, a loop start (+0x04 and
the u16 at +0x16) that the new length does not reach becomes none (0xFFFFFFFF, 0xFFFF), and the peaks
(0x36) are measured again (none left when the length gives none: the tag stays with no bytes, as a
header cannot lose a tag; not tried in the game). A sound of codec 0x02 or 0x05 is not replaced: only its own file, not edited, is taken. An Ogg
Opus file's packets go into new pages with a new seek table; the format's two sample counts are updated
(vicerpf up to 0.17.0 wrote a stereo sound's first count and seek table at half);
the peaks are measured again from the decoded sound. So are the loudness records (0xB2, `{u32 sample, f32
level}`): one for each 400 ms window from every 4,800th sample that fits, `(samples - 19200) / 4800 + 1` of
them (as 401 of 403 speech sounds in issue #14's banks have; one at 0 for a shorter sound). A level is
BS.1770's momentary loudness plus the stream's own offset from it: the median of (old record - the same
measure on the old sound) over windows with sound. The stored levels sit -25 to -2.5 dB from BS.1770 by
stream; measured again from their own sound, 122 of 123 speech sounds land within 3 dB of the stored
records (median per sound; the ignored test `awc::tests::loudness_records_measured_again_land_near_the_games`). A music stream is laid out again block by
block, each block starting on a packet. Then the whole file is laid out again (src/awc.rs `relayout`):
the header, each tag's bytes in the original's order, each after the one before with the smallest of
the paddings 2, 4, 16 and 2,048 that puts the original's offset after the one before it, but no less
than its kind always has (else the original's gap), and nothing after the last, so that no replaced byte remains and a replacement of the
same size gives the original's length (a music stream of 8 channels with every channel replaced by
packets of the same count and size: the original's 66,374,416 bytes, differing only inside the packets;
horns with a sound replaced by 5,000 samples and another by 30,000: 31,984 bytes more, the 32,000 of
the data less 16 of padding, no gap above 12 as in the original).

Checked against:
- the header: the game's reader 0x1401107C0. It takes `ADAT` in either byte order (its compares at
  0x1401107EB and 0x1401107F3; 0x144EE8680, which it calls first, tests the one stored order and the
  flags word is byte-swapped when it fails; 0x144EE8690 is a test of both orders in one function) with
  the low 16 bits of the flags equal to 1, reads the u32 at +0x10 when bit 22 is set (0x144F13680), n
  u16 when bit 16 is (0x144F135A0, n from 0x144F135D0: the u32 at +0x08), one u32 and n u32 when bit 21
  is (0x141F8B8D0), and keeps the address after them as the stream table;
- the stream words: from the data. Every AWC file of the package, read as the game's reader walks
  it, accounts for its tags as above (the ignored test
  `awc::tests::every_awc_header_reads_as_the_games_reader_walks_it` reads the header bytes of each);
- the tag word and the header without bit 16: vgmstream's GTA V layout;
- codec 0x0B, the pages, the format and music headers, the seek table, the peaks and where the tags' data
  lie: from the data, not checked against the executable, but for the music channel's entry, which the
  header reader 0x1401104C0 copies (above). Where the game picks a decoder by the codec byte was not
  found. Each packet's first byte reads as an Opus table-of-contents byte (RFC 6716, 3.1), and the
  packets decode to the header's sample count plus 312 and at most one packet more. A music stream of one
  channel laid out again by vicerpf gives its own data and block table byte for byte;
- codecs 0x00, 0x02 and 0x05: the data, as said above, and vgmstream's table for 0x00 and 0x05; not checked
  against the executable.

### Audio settings (`.dat<number>.rel`; src/audiosettings.rs)

34 files of audio.rpf's `core.metadata.rpf` and the packs' `*.metadata.rpf` say how the game uses its sounds: which one plays
when, how loud, and in what mix. They hold 724,619 items. Most of their entries show as a hash. `config/chunklist.txt` beside them
gives the names, like `config/sounds_common.dat166.rel`. The number in the name is the type, and the first u32 of the file too:

| Number | Type | Items | A file of it |
|---|---|---|---|
| 18 | Speech | 184,362 | speech2_common |
| 20 | ModularSynth | 3,026 | optamp_common |
| 25 | Curves | 6,541 | curves_common |
| 26 | AudioConfig | 4,847 | audioconfig_common |
| 41 | Categories | 168 | categories_common |
| 61 | DynamicMixer | 12,715 | dynamix_common |
| 86 | Music | 108,708 | music_common |
| 166 | Sounds | 282,062 | sounds_common |
| 581 | GameObjects | 122,190 | game_common |

The parts follow one after the other. All numbers are little-endian:

1. u32 the type's number (read at 0x14259FBC0).
2. u32 the size of the items, then the items. The first u32 is 0x045A88EA in every file, and the first item starts at 4.
3. u32 the size of the groups (0x1419CFCB0): u32 n, n of { u32 first, u32 count }, then the hashes the groups are made of.
4. u32 a size and that many bytes. This part is not read.
5. The index (0x141AB24D0): u32 n, n of { u32 joaat of the item's name, u32 its place in the items }. It is sorted by the hash's low
   byte, then by the hash. An item ends where the next one starts.
6. The same index with the u64 name64 of each name, only in types 61 and 581.
7. List A (0x1425A03E0): u32 n, n places in the items that hold a hash of something outside the file. What it names is not known.
8. List B: the places that hold the hash of a sound bank, the same hash as in the bank table (AWC, above).
9. List C (0x145561CF0): the places that hold the number of a group, or -1. Not in type 18.
10. The names from other files (0x1425A0630): u32 n, n of { u32 hash, u32 flags }. Not in types 18 and 25.
11. List D: the places that hold the number of a pair of part 10. Not in types 18 and 25.

A place in a list is counted from the start of the file, so it is the offset in the items and 8. Every list is sorted, and no
place is in two of them. The flags say which type the name is in. How many of the names were found there:

| Flags | Type | Found |
|---|---|---|
| 1 | GameObjects | 100,563 of 100,650 |
| 2 | Sounds | 258,737 of 258,910 |
| 3 | GameObjects or Sounds | 2,280 of 2,281 |
| 4 | Music | 88,543 of 89,358 |
| 0x10 | ModularSynth | 2,443 of 2,445 |
| 0x20 | AudioConfig | 851 of 851 |
| 0x30 | ModularSynth or AudioConfig | 10 of 10 |
| 0x40 | DynamicMixer | 5,962 of 5,966 |
| 0x42 | DynamicMixer or Sounds | 345 of 345 |
| 0x100 | Curves | 4,797 of 4,800 |

The first byte of an item is its kind, and each type has its own kinds. The items of AudioConfig are worked out: u8 the kind,
u24 where its name starts in the name table, u32 flags, and the value at +0x08. Kind 0 is a whole number, 1 one without a sign, 2 a
float (12 bytes each), 3 a text (72 bytes), 7 a list of { u32 hash, u32 value } after its u32 count, 8 a slot for sounds (44 bytes).
Of the other types these are known:

- **A sound bank** (list B). In Speech only kind 2 has one, and 63,911 of its 64,624 places hold a bank of the package. In Sounds
  32,930 of 64,121 do, in kinds 12, 13, 16, 21, 32, 69 and 70. The other hashes fit no bank whose name is in the list. In Sounds the
  u32 after it is the sound: its low 29 bits are the sound's id in that bank (32,891 of the 32,930).
- **One sound of a bank** (Sounds, kind 12, 52,990 items). With a 0 at +1 the bank is at +2. With another byte there, settings come
  first, and how they are laid out is not known. Then: u32 bank, u32 sound, u16 0, u8 n, n of u32 the number of a pair. 11 items have
  -1 as the bank and 0 as the sound, and are not in list B. 3 have a few zero bytes after the end.
- **A set of sounds** (Sounds, kind 49, 12,718 items): u8 49, u32 0xAAAAAAAA, u16 n at +5, then n of { u32 the joaat of a name, u32
  the number of the sound's pair, u32 the number of a group or -1 }. They are sorted by the hash, and 4 sets have a name twice.
  54,760 sounds are in them, 22,418 with a group. It gives each sound of the set its short name, like `reload` or `land`.

What the rest of the fields mean is not known.

The game reads parts 3 and 10 by their counts, so both can grow. It keeps a pair's number in 20 bits. Many items share a pair or a
group: in the biggest GameObjects file 450,138 places use 112,077 pairs, 22,188 of them more than once. So another name for one item
needs a pair of its own.
The hashes of each group are sorted, and no group is empty. The pairs lie in the order of their first use.

The two AudioConfig files have a name table each (the same name and `.nametable`): the names of the items in their order, each with a
0 after it. The joaat of each name is the hash its item has in part 5 (4,543 of 4,543 and 238 of 238).

### Small tables (src/tables.rs)

**Duplicate textures (`ttdb/globalduplicates.ztdup`, `EDUP`)** are under Texture stores above.

**Shader presets (`.spsdb`, `SPS1`)**, one file with 858. After the magic a u32 count, then each preset: its name, the
shader's name and a byte (0 to 7, not known). A text is a u8 length that counts the 0 at its end, then the text. The
game's reader 0x14249A480 looks the shader up by its name and leaves out a preset whose shader is not there.

**Flat plants (`common.rpf/data/imposterextents.dat`)**: how much of its picture a plant fills when it is far away and
drawn flat. A u32 count (801), then 0x510 bytes a model: its name64 twice (the reader 0x1426047C0 uses the second), then
64 views of 5 boxes. A box is 4 bytes: lowest x, highest x, lowest y, highest y. 255 to 0 is an empty box. The first box
of a view is never empty and is the largest. A model that is not in the file gets full boxes.

**Type 14 (`.zdatb`)**, two files with a different header each. Both have their size at +0x04.

The one in data.rpf holds 8 names of car parts: u16 1 at +0x02, the keys as a pool of texts at u16 +0x0E with its length at
u16 +0x0C, and one table at +0x10: u32 +0x08 its rows and u32 +0x0C where they start, from the table. A row is 40
bytes: the joaat of the key, a u16 length and the text, then zeros.

The one in story000_script.rpf lists the places of the story: shops, events, scene switches, secrets, contacts. It has 29
tables with 4,456 rows. The header is 0x1C bytes: u32 +0x04 the size, u16 +0x08 the tables, u16 +0x0A the header's own size,
u32 +0x14 the rows of all tables. The descriptions of the tables follow, one after the other:

| Offset | Type | Meaning |
|---|---|---|
| 0x00 | u16 | size of the description |
| 0x04 | u16 | columns |
| 0x06 | u16 | where the columns start (0x3C) |
| 0x08, 0x0C | u32, u32 | blocks of rows, and where their list starts |
| 0x10, 0x14 | u32, u32 | rows, and where they start, from the description |

A column is 0x190 bytes: u32 the hash of its name, u8 +0x05 the bytes of a cell. The rest is not known. The rows are stored a
column at a time, each column from a multiple of 64. A cell with nothing in it is filled with the column's number and one.

| Column | Bytes | Cell |
|---|---|---|
| 0x1E723101 | 8 | where the game keeps the row: u16 page, u16 slot, two more u16 |
| 0x4348C901 | 8 | a bit for each column the row has a cell in |
| 0xFF431401 | 24 | two u64 ids, the joaat of the name, the joaat of the kind (`shop`, `activity`, `secret`) |
| 0xCE11CB07 | 24 | a place: joaat of the name, i32 index, x, y, z, a byte that is not known |
| 0x9537B4A4 | 8 | the joaat of the script and of a second name |

The other 29 columns are not known and come out as their bytes.

An edited cell or text goes in the place of the old one, so both files keep their size. The bytes that fill a cell stay.

### Interiors (src/interior.rs)

An interior is a definition in a `.ztyp`, a room file (`.zmt`), collision (`.zbn`) and one `.zmap` for each place it
stands. All of this was read from the game's files: 1,381 definitions, 518 placed ones and 69 room files. The meanings are
by comparing with GTA V's interiors, whose design it is. Nothing here is proven in game.

The definition is an item of type `_0x10506455` in the `.ztyp`'s list of models:

| Field | Meaning |
|---|---|
| `_0x8BFB6095` | its name, 64-bit |
| `name`, `_0x66D9CB52`, `_0xD3C717FC` | its name, 32-bit, three times |
| `_0xBF74DFA7` | the distance it is seen from |
| `_0xD9EF8236`, `_0xE78AA618` | its box |
| `_0xAD5D5B4C`, `_0x07D164A8` | always 5 |
| `_0xCCAB9307` | the things in it, items as in a map file |
| `_0xCD20D7A8` | the rooms. The first is always `limbo`, the outside |
| `_0x89F7E992` | the portals |
| `_0x45BCB930` | the entity sets |

A room, `_0x0B1811F1`:

| Field | Meaning |
|---|---|
| `_0xD9EF8236`, `_0xE78AA618` | its box, in the interior's own space. Limbo has the box around the others (1,356 of 1,381) |
| `_0xEA73A60B` | 0 for limbo, 1 for the others |
| `_0xA261E0A9`, `_0xC208509C` | the names of its light settings, from the `tc_mods_*.xml` files. 0 for limbo |
| `flags` | 256 for limbo, mostly 32 for the others |
| `_0x41E225B3` | how many portals touch it |
| `_0x8264E631` | its floor, `floorId` in GTA V |
| `_0x20F3D23E` | always -1 |
| `_0x8E05312C` | the things in it, by number |

A portal, `_0x995072CA`:

| Field | Meaning |
|---|---|
| `_0xF470D2FD`, `_0x9B649621` | the rooms it goes from and to |
| `flags` | mostly 64, 72, 8, 0 or 66 |
| `_0x4F42AEB3` | four corners. The normal (c1 - c0) x (c2 - c0) points from the first room into the second (11,797 of 12,376) |
| `_0x8E05312C` | the things in it, such as a door, by number |
| `_0x7C096C2E`, `_0x91171666`, `_0x96816DDF`, `_0x0854FDEE` | always 1 |
| `_0xEFA8EF56` | 0.75 in all but 17. Not known |

- Each thing is in the list of exactly one room or one portal (401,155 of 401,155).
- An entity set, `_0xD6A799F9`, has a name, its things, and in `_0xDDFC2211` the place of each: the number of a room, or
  0x80000000 plus the number of a portal.
- The rotation of a thing in an interior is stored inverted, as in a map file.

The placed one is an item of type `_0x09CC28BE` in a `.zmap`, one to a file:

| Field | Meaning |
|---|---|
| `_0xC8A7B90A`, `_0xA023A02C` | the definition's name, 64-bit and 32-bit |
| `position`, `rotation` | where it stands. This rotation is not inverted |
| `_0x1F837FB7` | how many portals touch limbo |
| `_0x53DF8649` | the entity sets that are on from the start |
| `flags` | mostly 1572992 |
| `_0xE03B0CAA` | always 2 |

The room file has the interior's name and a root of type `_0xEC238D86`. For each room but limbo it holds a mesh, and a tree over
its triangles that tells whether a point is inside (a winding number tree, from its numbers; the code that reads it was
not looked at):

| Field | Meaning |
|---|---|
| root `_0xDE231D21` | the box around all rooms |
| root `_0xCD20D7A8` | the rooms in order: `_0x138E7D5A` the number from 1, `_0x415DD96E` the mesh |
| `_0xC2515038` | the corners |
| `_0xE4C293EF`, `_0x8B726E20` in it | the triangles, three corner numbers each. They face into the room |
| `_0x1180F0B8` | the box of the mesh |
| `_0x3494302F`, `_0x8BBDC98F` in it | for each node its centre, weighted by area, and 4 x the square of the distance to its farthest corner |
| `_0x4F3FA9F0`, `_0x64F4A49F` in it | for each node the sum of its triangles' normals, each as long as the area |
| `_0x4F3FA9F0`, `_0xBA944FDD` in it | for each node the sum of (triangle centre - node centre) x that normal, 3 x 3, a row for each axis of the centre |
| `_0xC618B2B7` | for each node two numbers, `_0xE492EE45` and `_0xDF8F5D27`. A leaf has its first triangle and how many, 1 to 4. Any other has the number of nodes under it with itself, and 0 |

The nodes are stored depth first, and the triangles in the order of the leaves. Worked out again from the triangles, all
four numbers of each of 15,976 nodes match. The mesh doesn't have to be closed.

The collision is in the interior's own space too, and bits 16 to 20 of a material are the room's number. Neither the
definition nor the placed one names it: a list of names on the `.zmt`'s entry in the archive does (1,358 of 1,381
interiors have one).

### World data on a tile (src/world.rs, src/bound.rs, src/navmesh.rs, src/lights.rs, src/water.rs, src/heightmap.rs)

The native app's World tab draws five kinds of world data over one terrain tile. `/api/glb?p=/world/<tile>/<kind>`
makes each into a glTF model (a colour a part, as a 1x1 texture) and `/api/world` lists the 752 tiles.

A terrain tile is a 512 m square named by row and column: `nNN` is y `(NN - 1) * 512` to `NN * 512`, `sNN` is
y `-NN * 512` to `-(NN - 1) * 512`, and `eNN` and `wNN` do the same on x. So `n05_w12` is x -6,144 to -5,632, y
2,048 to 2,560. Its archive is `levels.rpf/levels/americas/map/terrain/<group>/n05_w12.rpf`, and the entities of
its map files lie inside that box (`n05_w12_hd_0_171_195.zmap`: x -6,112 to -5,664, y 2,080 to 2,528; the same
rule holds for n06_w11's). The sample tile is `s02_w01`.

| Kind | Where | Over the sample tile s02_w01 |
|---|---|---|
| Collision | the tile's own archive: its type-6 entries (`<tile>_<n>.zbn`; the `hi@` ones are the same ground in more detail and are left out when the names are known) | 77 meshes, 310,019 triangles |
| Navmesh | `navmesh[X][Y].znv` in `navmeshes.rpf/levels/americas/navmeshes/navmeshes0.rpf` to `navmeshes9.rpf`; 16 a tile | 16 navmeshes, 437,586 triangles |
| Lights | the distlodlights and lodlights map files whose extents meet the tile | 8,918 lights |
| Water | `watersystemheightmap.rpf/watersystemheightmap-N.ztd`, one a tile | 16,832 triangles of sea |
| Height map | `terrain/heightmap.rpf/minmaxheight/tile_A_B.zhdat`, one a tile | 64 x 64 cells |

#### Collision (type 6)

Type 6 above has the shapes. A kind-5 mesh's primitives are 16 bytes each at +0x88 (count u32 +0xD4), and the
byte +3 gives the primitive's type:

| +3 | Primitive | Fields |
|---|---|---|
| 0 | triangle | u16 +0x04, +0x06 and +0x08 vertex numbers; u16 +0x0A, +0x0C and +0x0E the primitives across the edges first to second, second to third and third to first, 0xFFFF for none; bytes +0x00 to +0x02 the angle at the same edges: 0 for a flat or hollow one, `floor(angle * 255 / pi)` and at least 1 for one that sticks out. 0xFF never has a neighbour, but an edge can have an angle and no neighbour |
| 1 | sphere | u16 +0x00 the centre vertex, f32 +0x04 the radius |
| 2 | capsule | u16 +0x00 and +0x08 the two end vertices, f32 +0x04 the radius |
| 3 | box | u16 +0x04, +0x06, +0x08 and +0x0A four corner vertices, no two of them on one edge |
| 4 | cylinder | u16 +0x00 and +0x08 the two end vertices, f32 +0x04 the radius |

A child's 64-byte matrix (kind 6, +0x78) is four rows of four floats: three axes, then the translation.

Checked against the data:
- The 83 entries of `n05_w12.rpf`: 131 meshes, 345,377 vertices, 627,441 primitives, all triangles. Every
  vertex lies inside its shape's box, and every triangle's numbers are below the vertex count
  (the ignored test `bound::tests::a_tiles_collision_reads`).
- The 38 of `n05_w09_n08_w12_instance_placement.rpf` and the 387 of `tr_abi_merged.rpf`: by the byte +3,
  1,890,984 triangles, 84,410 boxes, 57,910 capsules, 8,838 cylinders and 271 spheres. Every triangle's and
  box's numbers are below the vertex count. Every sphere's, capsule's and cylinder's float +0x04 is a small
  positive number (0.01 to 0.2 in the ones looked at), so those numbers are not vertex numbers. Read as three
  vertex numbers, 67,019 of them were past the vertex count.
- The type numbers' meaning (sphere, capsule, box, cylinder) is GTA V's order (CodeWalker's
  `BoundPolygonType`) and fits the fields. It was not checked against the executable.
- Every child matrix of those 1,133 meshes is the identity, so the order of the matrix's rows is GTA V's and
  was not checked against a turned child.

The view draws triangles only; the other primitives are counted.

#### Navmesh (type 79)

Type 79 above has the root and the arrays. What the elements hold:

| Array | Element |
|---|---|
| +0x70 vertices | three u16 over the box at the start of the structure +0xA0 points at (minimum floats +0x00 to +0x08, maximum +0x10 to +0x18): `min + v / 65535 * (max - min)` |
| +0x80 indices | u16, a vertex number |
| +0x88 adjacency, 12 bytes, one an index | the edge from this corner to the next: u32 +0x00 the navmesh's number, 0xFFFFFFFF when nothing is on the other side; u16 +0x04 the polygon there; u8 +0x06 how far the corner is from the nearest edge with nothing on the other side and u8 +0x07 from the nearest movable object, both in 1/32 m, 255 for 8 m or more (0x1400C08F0); u32 +0x08 flags, not known |
| +0x98 polygons, 44 bytes | u32 +0x00 the navmesh's number; u32 +0x04 the first index times 16 plus the count of corners; six i16 +0x0C the polygon's box in whole metres (minimum x, maximum x, minimum y, maximum y, minimum z, maximum z); flags in the u32 at +0x08, +0x18, +0x20, +0x24 and +0x28 (below) |
| +0xA8 links, 32 bytes | a way to go that is not a step: three u16 +0x00 the start and +0x06 the end; u16 +0x0C the polygon it leaves and +0x0E the one it reaches; u32 +0x10 and +0x14 the numbers of their navmeshes; u32 +0x18 bits 3 to 8 how far to climb in 1/16 m, bits 9 to 14 how far to come down in 1/4 m, bits 20 to 23 the kind; u8 +0x1C the heading, `* 360 / 256` degrees, 0 north and 90 west |
| +0xB8 movable objects, 96 bytes | u64 +0x00 an id; three floats +0x08 its position; u8 +0x14 8 for its true outline, else the outline is larger, to leave room for a ped; u8 +0x15 corners, 4 or 8; i16 pairs from +0x16 the outline from the position, i16 +0x56 how far it goes up and +0x58 down, all in 1/256 m |

`navmesh[X][Y]` has the box x `X * 128 - 32768`, y `Y * 128 - 32768`, 128 m each way, and u32 +0xC8 is
`Y * 512 + X`. A vehicle's navmesh (162 files) has its box in the vehicle's own space and the number 0.

The flags of a polygon that are known:

| Word | Bit | Meaning | From |
|---|---|---|---|
| +0x08 | 0 | smaller than 2 m² | data |
| +0x08 | 3 | shelter: something overhead keeps the rain off | the condition `CAIConditionIsPedInShelter` tests it |
| +0x08 | 7 | water | data |
| +0x18 | 9 | interior | data: other floors above it, few ways out |
| +0x18 | 10 | isolated: no way out of the patch | data |
| +0x18 | 11 | a strip on the edge of the cell | data |
| +0x18 | 13 | road | data |
| +0x18 | 17 to 19 | the depth of the water as a number, 0 for dry, 1 to 4; 4 is deeper than about 1.35 m | data |
| +0x18 | 25 | foliage | `CAIConditionIsPedInFoliage` |
| +0x18 | 27 | pavement | `CAIConditionPedIsOnPavement` |
| +0x24 | 17 | escalator | `CAIConditionIsOnEscalator` |
| +0x28 | 0 | a movable object stands on it | data |
| +0x28 | 17 | main road | data |
| +0x28 | 18 | highway | data |

- No polygon names one of another cell. At the edge of a cell stands a strip instead, a polygon of 2 corners or more seen as a line
  from above. The game joins the strips of two cells when both are there.
- The kinds of links are 1 a ladder up, 2 a ladder down, 3 over something, 4 up, 5 down and 6 a jump. The numbers are in the
  game's code, the names are from the heights and places. The way back is a link of its own. A door is ordinary ground.
- The links that start in the cell come first, then those that end in it, so a link inside the cell is there twice. An end in
  another cell is packed over that cell's box, whose heights are not in this file. A link with the end number 0xFFFFFFFF
  leaves a vehicle: it ends on whatever is there.
- There is no flag for steep ground. Its corners say how steep it is.
- `minigame_bang4yourbuck_03_navmesh[185][237]` has 71,803 polygons, more than a u16 can number, so what its edges name
  can be wrong.

All 27,644 navmeshes read (`every_navmesh`). The box of the 24,480 files named after a cell is that cell's. Every polygon lies inside
its own box, to the metre the box is cut to, and has only corners the file holds. Of the edges between
two polygons of one file, 458,690,848 are named back by the neighbour and 38,021 are not. Of the 12,841,852 links with a height
at both ends, 12,745,417 have the heights of the polygons they join. 137,052 links end outside their cell, 6,170 of them by 1.5 m or more. The
farthest is 9.4 m out, a sloping ladder of 27 m.

An edited JSON goes back in place (`navmesh::apply`): the bits of the kinds, the depth of the water, the two distances of an edge, and
the heights and heading of a link, in both copies of it. In all 27,644 files the unedited JSON changes no byte. With all of these changed,
the new file reads as what was asked for, and the first JSON gives the first file again (`game_navmeshes_write_back`). No
edited navmesh has run in the game yet.

#### Lights (type 73)

The distant lights are map files (PSO, type 73) in pairs, as GTA V had them: `<area>_distlodlights_<size>.zmap`
and `<area>_lodlights_<size>.zmap` in the area's metadata archive. There are 2,766 pairs, 2,718 in
`levels.rpf` and 48 under `pack`. About 2,000 are interiors' (`_milo_`). The lodlights map's parent
(`_0xA99C4651`) is the joaat of its partner's name (4 of 4). In the XML of `pso::to_xml` they are parallel
arrays, a light at the same place in each:

| Map | Structure | Array | Holds |
|---|---|---|---|
| distlodlights | `_0xB0199551` (`_0x793441F4`) | `position` | x `_0x9303A5E5`, y `_0x80950108`, z `_0xB6606C9E` |
| | | `_0x94720DEC` | u32: red bits 16 to 23, green 8 to 15, blue 0 to 7; the top byte not decoded (0xFE, 0xFF, 0x00, 0x80, 0x83 seen) |
| | | `intensity` | f32, 0 to 4,654,228 |
| lodlights | `_0x69C2C0FA` (`_0x87AC4538`) | `direction` | the same three floats |
| | | `_0xCC6806E8` | f32, the range in metres (0.038 and up) |

The maps' extents (`_0x1C75BCF1` the minimum, `_0x6D074437` the maximum) hold all 493,795 lights of the 2,766
files. So a tile's lights come from the maps whose extents meet it. The backend reads all 2,766 once, by name,
to learn the extents, so the lights need the name list.

Checked against the data: the two arrays of a pair have the same count in 4 of 4 pairs looked at (3,602,
2,025, 705 and 522). The three pairs of `lo_rtrk_metadata.rpf` hold 3,252 lights, all inside their extents and
each with a range, and 80 of them on n05_w12 (the ignored test `lights::tests::a_tiles_lights_read`). The
colour's byte order is from the data alone: the common values read as light colours (FFF2D8 warm white,
FFB184 sodium, 95E5FF cool). The range's meaning is a guess from GTA V's layout; the game's reader was not
looked for.

Not decoded: the distlodlights arrays `HASH`, `_0x699DD4D9` (u16, mostly 0x3C00, half-float 1.0),
`_0xA13C79EF`, `_0x5B92FA4B`, `_0x1CBBBE30`, `flags` and `_0x89A1B8C1`, and the lodlights arrays
`_0x2BB342BA`, `_0xB983BBE6`, `_0x455C3938`, `_0xBC76ACC0`, `TANGENT`, `_0x0E852FDA` and `_0x7C5216DF`. The
lights inside drawables were not looked at.

#### Water

`levels.rpf/levels/americas/watersystemheightmap/watersystemheightmap.rpf` holds 739 texture dictionaries.
737 are `watersystemheightmap-N.ztd`, each one texture `watersystemheightmap`: DXGI 56 (R16), 512 x 512, one
level. `watersystemheightmap_gfb` (1,024 x 2,112, 16 m a texel) and `watersystemheightmap-fallback` are the
others. `common.rpf/data/levels/americas/water/watersystemheightmap.meta` gives the grid: origin -5,120,
7,680, 16,384 by 33,792 m, tiles of 512. With the origin at the grid's centre, the north-west corner is x
-13,312, y 24,576, and there are 32 columns and 66 rows. `N = row * 32 + column`, with the column
`(x + 13312) / 512` and the row `(24576 - y) / 512`. Texel (r, c) of a tile is x `-13312 + column * 512 + c`,
y `24576 - row * 512 - r`, a metre a texel. A texel is the ground or the sea bed, `(v - 32768) / 40.96` m. So
the sea is where it is below 0, and the surface is at 0.

Checked against the data: all 737 tiles read (the ignored test `water::tests::every_water_tile_reads`). The
most common value is 20,478, -300.05 m: the open sea bed. 105,573,634 texels are below 0 and 7,796,831 below
-300 m. 150 river and canal entities, whose meshes are flat water about 2 m thick, fit
`z = 0.02434 * v - 798.1` (median error 0.5 m, 90% within 3 m). That fit only holds with the origin at the
grid's centre and the rows running south. The texture's only string in the executable,
`watersystemheightmap` (0x14677E6B2), is used by a static initialiser (0x145D15DD9); the code that reads the
map was not traced.

Not drawn: rivers and canals. They are drawables (`map/environment/water/{rivers,canals}`) placed by map files
in 71 terrain tiles.

#### Height map (type 105)

Types 64, 104 and 105 above have the reader. What the data holds: the rows are `{ u16 first cell, u16 cells,
u32 where the row's cells start }` in each half, and the halves are a byte a cell, the highest height first
and then the lowest: `min z + v / 255 * (max z - min z)`. `minmaxheight/tile_A_B` is the box from x
`A * 512 - 13824`, y `B * 512 - 10240`. All 1,476 have the box from -302 to 404 m, so a step is 2.77 m.
`convert` writes the highest heights as a grey PNG.

Checked against the data: all 1,476 tiles (the ignored test `heightmap::tests::every_height_map_tile_reads`):
the box agrees with the name in all, and every row covers the 64 cells. In 62 of the 6,045,696 cells the
highest is below the lowest. Over s02_w01 the lowest heights agree with the top of the terrain's collision
within 3 m in 88% of 3,654 cells. The highest are about 10 m above it (median), up to 240 m, so they count
the buildings as well.

Three more height maps are plain files. `common.rpf/data/levels/americas/fallback_heightmap.dat` is `PAMH` too: the whole world in 144 x 164
cells of 128 m. `pause_map_heightmap.dat` and `pause_map_heightmap_everything.dat` are `MHIU`, 2,048 x 2,048 cells of 9.77 m
with one height a cell. Their header is u16 +0x04 1, u16 +0x06 and +0x08 the grid's width and height, the box from
+0x0C, u32 +0x24 the bytes after the header and u32 +0x28, not known. A row's start there is an i32 and counts from cell 0, so its
first cell is at start and first cell added up.
