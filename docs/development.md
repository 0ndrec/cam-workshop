# Development

## Building

Windows 10 or 11, x64. What is needed:

- Rust, the stable `x86_64-pc-windows-msvc` toolchain (`rust-toolchain.toml` picks it);
- Visual Studio Build Tools 2022 with C++ and the Windows 11 SDK:

```powershell
winget install --id Microsoft.VisualStudio.2022.BuildTools -e --source winget `
  --override "--wait --passive --norestart --add Microsoft.VisualStudio.Workload.VCTools --add Microsoft.VisualStudio.Component.VC.Tools.x86.x64 --add Microsoft.VisualStudio.Component.Windows11SDK.26100 --includeRecommended"
```

Build from PowerShell or a Developer Prompt: in Git Bash its own `link` can take
the place of the linker.

```powershell
cargo test --workspace                 # all tests
cargo run -p cam-cli -- --help         # command-line tool
cargo run -p cam-app                   # desktop application (the first build takes about 10 minutes)
cargo run -p cam-app -- --db my.db     # ... on another index
cargo xtask icon                       # re-render assets/icon.ico from the SVG drawings
cargo xtask tool-icons sheet.png       # draw the tool-type icons at 16 and 48 px
cargo xtask release                    # target\release\cam-workshop.exe and cam-cli.exe
```

`cargo xtask release` is the build to give to others: it keeps the builder's
home folder (`C:\Users\<name>\...`) out of the executables, where a plain
`cargo build --release` writes it over a thousand times, and checks the result.

`RUST_LOG` sets how much goes into `cam-workshop.log`.

## Layout

```
crates/
  cam-core/   project model, adapter ports, discovery, extraction patterns, formatting (no UI, no DB)
  cam-adapters/  the list of CAM systems supported
  cam-solidcam/  the SolidCAM adapter: its project files, its automation (scautom.dll) and open documents
  cam-files/  the adapter for files of no CAM system
  cam-db/     SQLite + FTS5 index: schema migrations, search, settings, indexing pipeline; the plan (machines, setups, jobs)
  cam-mesh/   STL reading and a CPU renderer for the 3D preview
  cam-sheet/  tool sheets: template (MiniJinja) + project data → A4 PDF via Edge
  cam-cli/    command-line tool `cam-cli`; examples/demo: the made-up shop to show the application with
  cam-app/    desktop application (GPUI Kit), binary `cam-workshop`
fixtures/     reference results recorded from the Python version (see fixtures/README.md)
xtask/        development tasks (`cargo xtask icon`, `cargo xtask release`)
assets/       application icon (SVG drawings, generated icon.ico); tools/: tool-type icons
docs/         user guide, development, adapters, file formats
test_data/    sample SolidCAM projects (not in git: customer data)
```

## Code quality

The code follows Microsoft's [Pragmatic Rust Guidelines][guidelines]. The lints
they ask for are in the workspace's `Cargo.toml`, and there are no exceptions
without a written reason (`#[expect(…, reason = "…")]`). Before a change goes in,
these say nothing:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
```

Where the code differs from the guidelines on purpose: messages to people carry
no backtrace; `backtrace()` of the errors has it.

[guidelines]: https://microsoft.github.io/rust-guidelines/

The same checks and the tests run on GitHub for every push to `main` and every
pull request (`.github/workflows/ci.yml`).

## Builds and releases

The same workflow makes the release build and keeps the two programs with the
page of the run, as `cam-workshop-windows-x64`. `THIRD-PARTY-LICENSES.txt` goes
with them: `cargo xtask release` writes it from the licences of the libraries.

To publish a version, set it in `[workspace.package]` of `Cargo.toml`, and in the
workspace's own crates below it, commit, and push a tag of the same number:

```powershell
git tag v0.2.0
git push origin v0.2.0
```

When the checks and the build are fine, the release appears with a zip of the
programs and its SHA-256. A tag that is not the version in `Cargo.toml` stops the
build.

## Tests

Real projects are customer data, so none is in the repository. Tests that need
them look in `test_data/` and `fixtures/local/`, which git ignores, and skip
themselves when these are missing: such a run says `skipped: …` and still passes.
What the files in `fixtures/` are: [fixtures/README.md](../fixtures/README.md).

To test on projects of your own, put them into `test_data/`.

## The demo shop

`crates/cam-cli/examples/demo` writes the files of 28 made-up projects, indexes
them and plans jobs on five machines:

```powershell
cargo run -p cam-cli --example demo -- C:\Users\Public\CAM-demo
cargo run -p cam-app -- --db C:\Users\Public\CAM-demo\demo.db
```

The folder must be new or empty. Due dates and file dates count from the day the
demo is made. The files hold only what CAM-workshop reads
([file-formats.md](file-formats.md)): SolidCAM itself cannot open them.

The pictures in `docs/images` are taken on this demo.
`CAM_WORKSHOP_SMOKE_PICTURES=1` (with `CAM_WORKSHOP_SMOKE=1`, below) takes the
debug build to each of the three places and waits there
`CAM_WORKSHOP_SMOKE_PAUSE` milliseconds.

## UI smoke test

The debug build has a scripted walk through the UI
(`crates/cam-app/src/workspace/smoke.rs`: search, filters, 3D, export,
comparison, settings, clear index, re-scan) with checks. Always run it on a
temporary index:

```powershell
$env:CAM_WORKSHOP_SMOKE = "1"; $env:CAM_WORKSHOP_SMOKE_ROOT = "test_data"
cargo run -p cam-app -- --db $env:TEMP\smoke.db 2>&1 | Select-String smoke
```

It prints `[smoke] ok:` / `[smoke] FAIL:` lines and quits when done.
`CAM_WORKSHOP_SMOKE_MACHINES=1` as well walks through the Machines screen only,
`CAM_WORKSHOP_SMOKE_FILES=1` through files of no CAM system (made up on the
spot, no samples needed).

## Application icon

Drawn in SVG following the Windows icon guidelines: a machined block with a
pocket and its toolpath, and a magnifier; no lettering. Small sizes have
their own drawings instead of a scaled-down large one:

| Drawing | Used for |
|---|---|
| `assets/icon-16.svg` | 16 px (and the title bar), straight-on, pixel-aligned |
| `assets/icon-24.svg` | 20–24 px (taskbar at 100 %), pixel-aligned |
| `assets/icon-32.svg` | 30–48 px, simplified, heavier lines |
| `assets/icon.svg` | 60–256 px |

`cargo xtask icon` renders them into `assets/icon.ico` with every size
Windows 11 requests (16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 80, 96, 256;
32-bit ARGB, PNG only for 256); `--preview <file.png>` also draws all sizes on
light and dark backgrounds. A test fails when `icon.ico` no longer matches the
drawings.
