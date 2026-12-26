# SolidCAM file-format reference

The names of projects, machines, operations and tools in this document are made
up; the counts and layouts are those of the real samples (`test_data/`, not in
git).

This is the field guide for the extractor. SolidCAM stores a project in one of
two layouts, and the useful metadata is spread across a dozen file types — some
text, some XML, some binary. **Read this before changing
`crates/cam-solidcam/src/project/`.**

## Two project layouts

### Compressed — a single `.prz` archive

A `.prz` is a plain ZIP archive. Entry names look like:

```
10012-X20034A-00/            (a top-level folder inside the zip)
10012-X20034A-00.PRT
10012-X20034A-00/10012-X20034A-00.ctl
10012-X20034A-00/M.TAB
10012-X20034A-00/1.TAP
10012-X20034A-00/JA00005.dat.xml
...
```

The extractor (`cam-core/src/source.rs`) lists the central directory once and reads
entries by index, so it never looks names up. Entry names normally use `/`;
some archives store `\`, which is normalised to `/`. Names without the UTF-8
flag are CP437. The sample archives only use the *stored* and *deflate* methods.

### Non-compressed — a project folder

The same files unpacked into a directory tree. A folder is recognised as a
project (`scan::is_project_dir`) when it contains **any** of:

- `Version.info`, or
- both `CheckPnt.txt` and `GemTInf.gtg`, or
- both a `.ctl` and a `.set` file.

Non-compressed projects also ship a couple of files the compressed ones don't
(notably `ToolTable.tlp`). Project folders often contain Office/SolidWorks
lock files (`~$part.SLDPRT`); they are ignored.

## File types and what we extract

| File | Format | Contents / what we read |
|------|--------|-------------------------|
| `<project>.PRT` | **binary** | The SolidCAM part file: at the archive root, or **next to** a project folder (`…\S100000001-00.PRT` beside `…\S100000001-00\`). The CAM tree (every operation in order, with its setup), the machine, the model path, the iMachining material, units. See below. |
| `Version.info` | text | SolidWorks + SolidCAM version. We keep the line from `SolidCAM` onward, e.g. `SolidCAM 2024SP3 HF1 Build : 157219`. |
| `*.ctl` | binary/text | Control file. Often mostly null bytes/whitespace in practice; stored raw as `control_file` for the pattern fallback. |
| `*.set` | text | Settings; frequently empty. Stored raw as `settings`. |
| `CheckPnt.txt` | text | Small checkpoint counters (e.g. `5 0 1`). Stored as `checkpoint_data`. |
| `GemTInf.gtg` | text | GEM tooltip info (tiny). Stored as `gem_tooltip_info`. |
| `M.TAB` | **binary** | The tool table of compressed projects: every tool, posted or not, with name, type, holder, D, R, OHL, overall length and CL (see below). Its readable ASCII runs start with a version marker (`CT32.`) and the **machine/post identifier**. |
| `ToolTable.tlp` | **XML** (ISO-8859-1) | The authoritative tool library for non-compressed projects. Root carries `Machine="..."`; one `CompTool` per tool, with lengths and the cutting conditions' `WorkMaterial`. |
| `JA*****.dat.xml` | XML | Per-operation timing/geometry: `JobName`, `Time`, `Length`, `TimeXY`, `LengthXY`, bbox `Bx0..Bz1`. Only some operations have one (those whose time was calculated); a few are left over from deleted operations. |
| `*.TAP`, `*.NC` (others as the settings say) | text (G-code) | Posted NC programs. Header comments declare the whole tool set; each operation opens with a `(NAME - TYPE)` header after its tool change; `M98`/`M97` calls name operations. `A`/`B`/`C` words on motion lines are rotary moves; on `G65`/`G66`/`G10`/`M98`/`M99` lines they are macro or sub-program arguments (e.g. `G65 P9023 A24.`, a probing cycle) and do **not** mean a rotary axis. |
| `stock.FST`, `target.FST`, `target.FCT` | binary | Faceted stock and part. The first 48 bytes are the bounding box in the setup's coordinates: six little-endian `f64`s `x0 y0 z0 x1 y1 z1`. Archives usually have `stock.FST` and `target.FCT` but no `target.FST`. |
| `JA#####` (no extension) | binary | Operation parameters (`CT32.` file; labelled levels such as `Upper level`, `Profile depth`). **Not parsed**: the programs give the tool and depth more reliably. |
| `*.GEM`, `*.PG` | binary | Geometry (contours, drills, stock, target). Classified by file name; the readable strings of the first 20 files feed the field patterns. |
| `*.TAG` | binary | Tag blobs (hundreds of KB). Listed by name and size only; not read. |
| `*.PJ`, `*.ppc`, `*.STF`, `*.tpath` | binary | Per-operation toolpath coordinate blobs. Mostly floats; only the leading operation-name string is human-readable. **Not parsed** for metadata. |
| `*.PPJ` | binary | Post-processor *job* (operation ordering). Contains op names + `JAxxxx.PJ` references, no machine data. **Not parsed.** |
| `target.STL` | STL | The finished-part mesh; used for the 3D preview. Recorded in `CamProject::target_stl`. |
| `*.SLDPRT/.SLDASM/.SLDDRW`, `*.STEP/.STP/.X_T/.PRT/.STL` | CAD | Listed in `solidworks_files` / `cad_files` (a `.PRT` that is the SolidCAM part file is not). |
| `JA#####` folders | — | Operation ID directories; collected into `ja_folders` (regex `JA\d{5}`). |

## The part file `<project>.PRT`

A binary `CT32.` file (as `M.TAB` and the `JA#####` files). Strings are
length-prefixed: a little-endian `u32` byte count that includes a terminating
NUL. Parsed by `project/part.rs`:

```
0x00  "CT32." …
0x32  u32 len, project name ("S100000001-00\0")
      20 bytes
      u32 number of CAM-tree items
      items, in tree order:
        operation   name, then its id "JA00001"; 14 bytes of flags (byte 1: type code)
        setup, line name alone; 19 bytes of flags (byte 6: 0x83 setup, 0x7e dividing line)
```

Users type dividing lines into the tree. One right above a setup names it
(`SIDE 2`, then `Setup_1`): the extractor takes it for the setup's name. Any
other groups the operations below it, but is not listed as a setup. SolidCAM
2017 and 2019 files have no setup items at all, only dividing lines: which
setups there are is unknown. The parser finds each
next item by its length prefix within 64 bytes, so the flag sizes may vary.

The rest of the file is a stream of fields, like `M.TAB`: a `u32` key, then
a value; text values are length-prefixed strings. The fields the extractor
reads, each found once in every sample:

| Key | Value | Example |
|---|---|---|
| 22 | machine identifier | `DOOSAN_DNM-4500`, `HAAS_5X_AB_1(5)` |
| 159 | model type | `SLDASM` |
| 106 | the model's path when the project was saved (it often names the customer) | `C:\Solidcam_jobs\ACME\…\S100000001-00.SLDPRT` |
| 10691 | iMachining **work material** (iMachining projects only) | `Alloy Steels_200BHN-93HRB` |
| 10634 | templates folder: `\Metric\` or `\Inch\` gives the units | `…\SolidCAM2024\Tables\Metric\Templates\Default` |

Other keys seen: 2 and 3 (operation name and `JA` id), 57 and 124 (geometry),
123 (drill geometry), 10642 (the project's own path at saving), 10690
(iMachining machine, `Haas_SS`), 10895 (iMachining database folder), 10812
and 10925 (`stock`, `target`), 11202 (setup names), 11132/11133 (properties:
`cadSys_s`, `createDate_s` = `01-02-2020 03:04:05` in ambiguous day/month
order, not read). The part file does not hold the operations' tool numbers:
see *The tool of an operation*.

When several machine fields are found, the one before the model type wins.
Values that are paths or geometry names are skipped. Since extractor version 6
the fields are read by key. Earlier versions read them by position: the
machine as the string before the model type, the model path after it, the
material among the strings up to the iMachining database path. Projects
without iMachining have geometry names in that place (`contour8`), which
versions up to 4 took as the material. A file with neither field 22 nor 106
(another SolidCAM version) is still read by position, and there the material
must state a hardness (`…_200BHN-93HRB`). No field (machine, post-processor,
material, stock type) takes a geometry or tool-path name (`contour8`,
`F_contour12_1`, `drill3`, `HSS_MC_faces5`) from any source
(`text::is_geometry_name`).

## Operations: three sources merged

1. The part file's CAM tree lists every operation in order, with its setup.
2. `*.dat.xml` adds time, length and extent where it exists.
3. The posted programs add the type, the tool, the lowest Z and the spindle
   speed. A SolidCAM post opens each operation like this:

```
N1 T1 M6
(---------------------)
(ROUGH-CONTOUR2 Z-30. - PROFILE)     name upper-case, `_` → `-`; then the type
(---------------------)
G0 X-21. Y-24.7 S2122 M3
```

Names match ignoring case, `_`/`-` and repeated spaces. The tool is the one of
the last `M6` (an `M6` without `T` takes the last `T` word). Programs with
sub-programs call the operation from the main program (`M98 P5006
(FIN-contour20)`, Haas `M97 P1003 (F-contour)`) after its tool change and put
the header and moves in the sub-program; the tool in use at the call wins.
The lowest Z ignores incremental moves (`G91`) and `G28`/`G30`/`G53`/`G10`/
`G52`/`G92`/`G65` lines; it is in the operation's work coordinates. Without a
part file the posted operations are added to the list.

The work offset (`G54`, `G154 P2`) is not read, although the programs have it:
projects keep old programs next to new ones, and a program can be older than
the operations, so it could be a wrong one. For the same reason the lowest Z
and the spindle speed are shown in the application but not printed on the tool
sheet. The setup of an operation comes from
the CAM tree.

Operations that were never posted have no type or tool; it is common for an
archive to hold programs for only some operations.

## `M.TAB`: the tool table of archives

A stream of fields: a little-endian `u32` key, then an `f32` (lengths) or a
`u32` byte count and the bytes (text, NUL included). Each tool opens with the
keys 302 and 303 (`2e 01 00 00 2f 01 00 00`) and its number (`u32`). Parsed by
`project::tables::mtab_tools`:

| Key | Value | Key | Value |
|---|---|---|---|
| 305 | name (`MILL D12 R0.75`) | 321 | diameter |
| 402 | cutter type (`BULL NOSE MILL`) | 322 | corner radius |
| 429 | holder (`BT40 SRK 12x50`) | 327 | outside holder length (OHL) |
| 10702, 435 | holder base (`BT40`) | 432 | overall length |
| 326 | spindle speed | 433 | cutting length (CL) |
| 11001 | machine identifier | 10472 | references (see below) |

Fields with keys from 10000 up carry a byte count (`[key][4][value]`).

**Field 10472 counts the operations that use the tool**, posted or not, in
one of two ways (checked on the 19 sample archives, SolidCAM 2017 and 2019):

- most files add one for a used tool: unused tools have 0, a tool of two
  operations 3, and no tool has 1. The counts less one add up to the number
  of operations (93, 75, 15, 41, 12…), less the operations without a tool;
- `DEF10003A` (same SolidCAM build as files of the first kind)
  writes the operations alone: 8 tools have 1, a program uses T2 9 times and
  the count is 9, and the counts add up to 41 of its 42 operations.

The extractor reads a file the second way when a tool has 1, when the
operations name a tool as often as its count, or when the counts as they are
still fit the number of operations; otherwise the first way. A tool with 0
is a tool of the table no operation uses (the DEF archives carry a machine's
22-tool set, of which a part uses 1 to 15) — extractor version 7 left such
tools out, version 8 lists them again.

Two records may share a number: the DEF tables have two `T20`. Those
operations use are all tools (`DEF10002A` uses `FINISH_16` 3
times and `DRILL_4.2` once, both `T20`); a second record of a number no
operation uses is dropped. An operation names the number only, so its tool
sheet line gets no drawing, and such tools keep the table's count.

The machine field (11001) of `DEF10002A` holds `0`: a value
without a letter is no machine, and the part file's machine field names it
(`MILL-A`).

In the three sample archives every tool the programs name has the same
diameter here, and the table holds the tools no program uses too (18 tools in
`2000138-000_AA`, 6 of them posted). `ToolTable.tlp` has no OHL field: it is
the overall length less the depth the cutter is mounted to
(`<MountingPos z>`).

### Which tools are the project's

`ToolTable.tlp` (`<ToolsItemsManager Istoolkit="1">`) is the project's tool
kit. Its tools are the root's `<Components><CompTool ToolNumber=…>`; the
components nested in a tool are its holder and cutter. A tool of the kit is
loaded on a device of the machine (`LoadedOnDeviceId="1"`) or belongs to one
(`DeviceId="1"`, one tool per file in the samples). The file also keeps tools
on no device (both `0`), which are not the kit's: in the samples, tools no
operation uses and the old copies of renumbered tools (`T13` beside its copy
`T190`, `T313` beside `T31`). `ABC123456_007-REV-C` even has two `T28`: the
one on no device (`UNDERCUT 6`) was taken before extractor version 7,
the kit's is `BALL 8`.

With a tool table (`ToolTable.tlp` or `M.TAB`), it alone lists the tools: a
tool number only the posted programs name (programs posted before the table
changed) adds no tool; its operations keep the number. Without a table, the
programs' tool comments are the tool list. A project folder's own files
(at its root) come before a copy's in a sub-folder named like the project
(`…\S1000\old\S1000\ToolTable.tlp`); until version 8 the copy's won.

### The tool of an operation

The posted program names it. For an operation no program covers, the
operation file `JA#####` (no extension; the part file's CAM tree gives each
operation its id) of SolidCAM 2017 and 2019 holds the tool number in fields
10259, 10263 and 10271 (`[key][4][number]`, all three equal): on the 132
operations of four archives whose programs name the tool, field 10259 agrees
in 130 (two HSS operations of `10012-X20034A-00` lack the field). Counting
the operations of each tool this way gives `M.TAB`'s counts in 17 of 19
archives; the two others have tools sharing a number, or an operation
without the field. SolidCAM 2024 files keep 0 in field 10259 and name the
tool nowhere else found (neither its number, nor the `ID` of the
`ToolTable.tlp` tool); their operations rely on the programs.

## Machine / post-processor identifier

SolidCAM's machine definition **is** the post-processor selection. The
identifier appears as:

In this order (the first one found wins):

1. `ToolTable.tlp` → `<ToolsItemsManager ... Machine="Haas_3X_SUB_M97">`
2. `M.TAB` → the header's text field 11001 (offset 66 in the samples), e.g.
   `HAAS_5X_AB_1(5)`, `HAAS_UMC500_M97`
3. the part file → its machine field (key 22)
4. an `M.TAB` without field 11001 → a header string that looks like a
   machine (a brand, or `_` and a digit), but only from the header: the tool
   names follow it and often look alike (`ROUGH_12 AL`, `FLY_20`). Until
   extractor version 4 the first such string of the whole file was taken, so
   archives whose machine field was not plain ASCII (a Hebrew name, say) got a
   tool name as their machine and post-processor.

Text in these files is in the code page of the Windows that wrote it. It is
read as UTF-8 when it is valid UTF-8, else in the letters of the settings
(*Settings › Project details › Programs and tools*), by default those of this
Windows. A Western Windows says little about its files, so there words of
Hebrew letters are read as Windows-1255 and the rest as Windows-1252
(`cam_core::text::Letters`).

An archive may hold other projects in sub-folders (an assembly's parts, a
copy), each with its own `M.TAB`, `ToolTable.tlp`, `Version.info`…; the
extractor takes the one in the folder named like the project, else the least
nested one.

`apply_machine_identifier` (`project/mod.rs`) seeds both `post_processor` (the
raw token) and `machine` (a display form: trailing `(5)` stripped, `_` → space).
A `5X` or `(5)` marker in the identifier marks a 5-axis machine
(`CamProject::five_axis_machine`).

## Tool declarations in TAP/NC files

The header of a posted program lists every tool. **Multiple comment
conventions exist** and the extractor handles all of them via
`project::parse_tool_comment`:

```
(* TOOL 20 DIA1.5 END MILL *)
(*TOOL 20 - DIA 1.5 R 0.*)
(---- Tool 17 -- FAST MILL 6 L 30 ER 16 L 100 D6. L30. ----)
(TOOL 41 MILL D12 R0.75 BULL NOSE MILL 12.)
```

Extracted per comment: tool **number** (`TOOL\s*(\d+)`), **diameter** (`DIA n`
or `Dn`), **corner radius** (`R n`), **type** (keyword match: END MILL, BALL,
DRILL, …), and a cleaned **name** (noise tokens like `TOOL 20`, `D6.`, `L30`,
`ER16` stripped, and the shop's own words for dimensions from the settings, such
as `KEGEL 90`). `M98 P#### (op name)` lines contribute operation names.

## `ToolTable.tlp` structure

XML, but the file opens with a bogus `<!--xml version...-->` comment line — parse
from the `<ToolsItemsManager` element onward. Each physical tool is a top-level
`CompTool` with a `ToolNumber` attribute; nested inside are the holder CompTool
and the cutter CompTool (the descendant carrying a `Description`). Geometry is in
the cutter's `<Shape>`:

```xml
<CompTool ToolNumber="20" ...>
  <CompTool Name="BT40 ER 32x100" ...>          <!-- holder -->
    <CompTool Name="BULL NOSE MILL" Description="CORE MILL 12 L 40 ER 32 L 100">  <!-- cutter -->
      <Shape NumFlutes="5" ...>
        <LenParams><D Val="12"/><R Val="0.5"/> ... </LenParams>
      </Shape>
```

Mapped to `ToolData`: `tool_number`, `diameter` (`<D>`), `corner_radius`
(`<R>`), `flutes` (`NumFlutes`), `tool_type` (cutter `Name`), `holder`, and
`name` (the `Description`); `cutting_length` (`<CL>`), `total_length`
(`<TL>`) and `stick_out` = `TL` − the cutter's `<Mounting><MountingPos z>`
(how deep it sits in the holder; e.g. `TL 80`, `z 50` → 30, matching
`FINISH 6 L 30` in the description). Other `LenParams`: `SD` shank diameter,
`SL` shoulder length, `AD` arbor diameter, `A` tip/taper angle (138 for
drills, 90 for spot drills). `CC WorkMaterial` names the work material.
`CutPoint UsedInPart` looks like a use count but is not read (the programs
give the uses).

TAP/NC headers also declare tools as `( TOOL-1 D12. CORE MILL 12 L 40 ER 32 L 100 )`
and `(T21 TOOL-TYPE BULL NOSE MILL)`.

## Merge priority for tools

When both sources exist, tools are merged by tool number:

1. `ToolTable.tlp` (`ToolSource::Tlp`) — richest, wins.
2. TAP/NC comments (`ToolSource::Tap`) — fills numbers the table lacks, enriches
   sparse fields, but never clobbers a value the table already provided; a
   placeholder name `Tool N` is replaced by a real one.

The original database schema persists only `tool_number`, `diameter`, `name`,
`file_name`; migration M3 adds `tool_type`, `holder`, `corner_radius`, `flutes`,
`source` (migration plan, phase 4).
Migration M4 adds `cutting_length`, `total_length`, `stick_out`, `uses` and
`min_z` to tools; `setup`, `kind`, `tool_number`, `min_z` and `spindle` to
operations; `model_path`, `units`, `stock_size` and `part_size` to projects.
