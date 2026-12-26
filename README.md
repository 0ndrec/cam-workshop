# CAM-workshop

[![CI](https://github.com/0ndrec/cam-workshop/actions/workflows/ci.yml/badge.svg)](https://github.com/0ndrec/cam-workshop/actions/workflows/ci.yml)

A desktop application for the CAM projects of a machine shop. It finds them in
the shop's folders, reads what is in them, and answers the everyday questions:
where is that job, which tools does it need, what does the part look like, what
is on which machine next.

![The projects of a shop, one of them open with its 3D model and operations](docs/images/projects.png)

- **Find** a project by name, customer, machine or material, in one table over all
  the folders of the shop.
- **Look inside without the CAM system**: the part in 3D, stock and part sizes,
  setups, operations with their times, tools with diameter, length and holder.
- **Plan the machines**: setups, jobs, quantities and due dates, and how much
  work that is.
- **Compare tool lists** of several projects, to see what stays in the magazine.
- **Print a tool sheet**: an A4 PDF for the machine, from a template the shop can
  change.
- **Fit it to the shop**: where the customer stands in a path, what machines are
  called, which columns are shown. These are settings, with the effect shown
  before saving.

It shows what it is sure of. A value the files do not give, or give in two ways,
stays empty and is never guessed.

![A machine with its setups and the jobs planned on them](docs/images/machines.png)

![The tools of four projects side by side, with the pockets that differ](docs/images/tool-comparison.png)

## What it reads

| | |
|---|---|
| **SolidCAM** | `.prz` archives and project folders ([what is read of them](docs/user-guide.md#projects)) |
| **Any other files** | NC programs, drawings, models: every file of the extensions the shop names is a project of its own ([more](docs/user-guide.md#files-of-no-cam-system)) |

Each CAM system is an adapter, so others can be added without touching the rest:
[docs/adapters.md](docs/adapters.md).

Projects are only read, never changed. The index and the plan are one SQLite file
on your computer.

## Try it

For Windows 10 or 11 (x64). There is no installer: `cam-workshop.exe` is the whole
application. Versions are under
[Releases](https://github.com/0ndrec/cam-workshop/releases). GitHub also builds
every change of `main`: open the latest run under
[Actions](https://github.com/0ndrec/cam-workshop/actions/workflows/ci.yml?query=branch%3Amain)
and take `cam-workshop-windows-x64` at its end (GitHub asks to sign in for these).
The programs are not signed, so Windows may warn before the first start.

Start it and add a folder on the left.

### From source

You need [Rust](https://rustup.rs) and the Visual Studio Build Tools with C++
([details](docs/development.md#building)); the first build takes about ten
minutes. `cargo run -p cam-app` starts the application, `cargo xtask release` makes
the two programs to keep, `cam-workshop.exe` and the command-line tool
`cam-cli.exe`, in `target\release`.

A made-up shop to look around in, 28 projects of six customers and jobs on five
machines:

```powershell
cargo run -p cam-cli --example demo -- C:\Users\Public\CAM-demo
cargo run -p cam-app -- --db C:\Users\Public\CAM-demo\demo.db
```

## State of the project

Version 0.2, in development. The interface is in English. There is no installer
and no code signing yet. Two things are written from SolidCAM's documentation and
have not been tried with an installed SolidCAM: opening a project in SolidCAM
itself (by default it opens with the program Windows uses for the file), and
showing which project is open there.

## Documentation

- [User guide](docs/user-guide.md): every part of the application and its settings
- [Tool sheet templates](docs/tool-sheet-template.md)
- [Development](docs/development.md): building, tests, layout of the code
- [Adapters](docs/adapters.md): adding a CAM system
- [SolidCAM file formats](docs/file-formats.md) the extractor reads
- [Everything else](docs/README.md)

Contributions are welcome: [CONTRIBUTING.md](CONTRIBUTING.md). Please keep
projects of customers out of issues, they are public.

## Licence

None has been chosen yet: until then all rights are reserved.

SolidCAM and SolidWorks are trademarks of their owners. This project is not
connected with them.
