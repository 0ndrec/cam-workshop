# Adapters: supporting another CAM system

Everything CAM-workshop knows about one CAM system is in one crate, its
**adapter**. The rest (discovery, the index, the command line, the application,
the tool sheets) works with the common project model and knows no system by
name.

```
cam-app   cam-cli                    the application, the command line
   │         │
   ├─────────┴──▶ cam-adapters ──▶ cam-solidcam     the list; one crate per system
   │                                cam-files        … and one for any other files
   │                                    │
   └──▶ cam-db ──────────▶ cam-core ◀───┘           the index; model and ports
```

| Crate | Knows |
|---|---|
| `cam-core` | The model (`CamProject`) and the ports (`adapter.rs`): `CamAdapter`, `LiveCam` |
| `cam-solidcam` | SolidCAM: `.prz` archives, project folders, `scautom.dll`, SolidWorks' windows |
| `cam-files` | Files of no CAM system, which the user chooses by extension |
| `cam-adapters` | Which adapters there are (`ADAPTERS`) |

## The ports

**`CamAdapter`**: the system's projects on disk. Required.

| Method | What it answers |
|---|---|
| `id` | Short name stored with each indexed project. **Never change it** |
| `name` | Name to show |
| `file_extensions` | Files that are a project each (`prz`) |
| `is_project_dir` | Whether a folder with these files is a project |
| `takes_any_file` | Whether files of no CAM system are its projects. Only `cam-files` says yes |
| `extractor_version` | Version of the reading rules. Raising it makes indexes read this system's projects again, and no others |
| `read` | Fill a `CamProject` from the files |
| `read_file` | One file of a project, such as the 3D model. The default handles folders and ZIP archives |
| `live` | The running system (below), if the adapter can talk to it |

**`LiveCam`**: the system running on this computer. Optional; without it a
project opens with the program Windows associates with it.

| Method | What it answers |
|---|---|
| `is_running`, `open` | *Test connection*, *CAM system status* and *Open* |
| `seen_open`, `is_open_copy` | Which project it has open: the status bar and the mark in the results |
| `default_connection`, `connection_label` | The adapter's part of *Settings › Opening projects* |

## Adding a system

1. Collect sample projects, saved by several versions of the system. What the
   files hold decides what the adapter can read, so look at them first and write
   the findings down as [file-formats.md](file-formats.md) does for SolidCAM.
   Samples are customer data: keep them in `test_data/`, out of git.
2. Create `crates/cam-<system>` with `cam-core` as a dependency, and implement
   `CamAdapter`. `cam_core::source` opens folders and ZIP archives alike;
   `cam_core::text` decodes code pages and finds readable strings.
3. Add it to `ADAPTERS` in `crates/cam-adapters/src/lib.rs`. Its tests check the
   form of the id and that no two adapters claim one extension.
4. Run `cam-cli extract <project>` for one project, `cam-cli scan` for many.

`crates/cam-db/tests/adapters.rs` has a complete small adapter (a made-up
system whose projects are text files) and shows that nothing else is needed.

## Files of no system

`cam-files` is an adapter whose projects the user chooses: the extensions of
*Settings › Folders › Other files* (`DiscoverOptions::files`). Discovery asks it
last, for a file no other adapter claims and that is not in the folder of a CAM
project. It sets `CamProject::plain_file`: operations, tools, setups and axes
are then *unknown*, which the index stores as `NULL` and the application leaves
out, instead of showing zeros. An adapter that reads these leaves the flag off.

A new CAM system takes its extension over from there: its projects are read by
the new adapter with the next scan.

## What `read` fills

Leave empty what the system does not tell; empty values are not shown.

- `cam_version` (start it with the system's name: `SolidCAM 2024SP3`),
  `machine`, `post_processor`, `material`, `raw_stock_type`, `units`,
  `stock_size`, `part_size`, `model_path`.
- `tools`: only the tools of the project, in the order of their numbers. `uses`
  is `None` when unknown, 0 when the tool is not used.
- `operations`: in the order of the program, by name, with `setup`,
  `tool_number` and `time_total` (`h:mm:ss`) where known.
- `rotary_axes` or `has_5axis`: they give the *Axes* column.
- `target_stl`: path of an STL model inside the project, for the 3D view and the
  picture on the tool sheet.

`ExtractOptions::read` holds what depends on the shop: the extensions of posted
programs, words in tool names, and the letters of text that is not Unicode
(`cam_core::text::Letters` decodes it).

The path, name and customer, a file's size and date, the renames of the settings
and errors are handled outside the adapter.

## Still SolidCAM's own

- `CamProject` and the index keep some raw SolidCAM text (`checkpoint_data`,
  `gem_tooltip_info`, `m_tab_data`, `ja_folders`), which the field rules of
  *Settings* search. Other systems leave it empty.
- Those field rules are applied by the adapters. One that wants them applies
  `ExtractOptions::fields` to its own text, as `cam-files` does to comments.
- The G-code reader (`cam-solidcam/src/project/gcode.rs`) relies on the headers
  SolidCAM's posts write. Move what a second system shares to `cam-core` once
  there is one to compare with.
