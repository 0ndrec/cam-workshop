# CAM-workshop: documentation

For those who use it:

| Document | What it is |
|---|---|
| [user-guide.md](user-guide.md) | Every part of the application, its settings and the command line |
| [tool-sheet-template.md](tool-sheet-template.md) | Tool sheet templates: syntax, page size, every value a template can use |

For those who work on it:

| Document | What it is |
|---|---|
| [development.md](development.md) | Building, layout of the code, code quality, tests, the demo shop |
| [adapters.md](adapters.md) | How CAM systems plug in: the ports, and how to add a system |
| [file-formats.md](file-formats.md) | SolidCAM on-disk formats (`.prz`, project folders, the part file `.PRT`, `.dat.xml`, G-code, `ToolTable.tlp`, `M.TAB`, `.FST`, GEM, TAG). **Read before working on the extractor.** |

Version 0.1 was written in Python. Its code no longer exists; the results it gave
are kept in [`../fixtures/`](../fixtures/README.md) and checked against.
