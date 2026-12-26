# CAM-workshop: user guide

The [README](../README.md) says what the application is and how to try it on a
made-up shop. This is how each part of it works.

- [Projects](#projects): the main window, and what is read of a project
- [Machines](#machines): the machines of the shop and the jobs planned on them
- [Tool sheets](#tool-sheets)
- [Comparing tool lists](#comparing-tool-lists)
- [Adapting to a shop](#adapting-to-a-shop): the settings
- [Command line](#command-line)

The index is one file, `%LOCALAPPDATA%\CAM-Workshop\projects.db`, or
`data\projects.db` next to the executable when that file is there; `--db <file>`
opens another. The application writes `cam-workshop.log` next to it.

## Projects

### What is read of a project

The SolidCAM adapter reads every file that carries useful data
([file-formats.md](file-formats.md)) and merges it:

| Where | What |
|---|---|
| Part file `<project>.PRT` | The CAM tree: every operation, in order, with its setup (`SIDE 2`); the work material of iMachining; the CAD model's original path; units; the machine when nothing else names it |
| Posted programs (`*.TAP`, `*.NC`), operation files (`JA#####`) | Per operation: its type (*Profile*, *Drill*, *Spiral pocket*…), the tool it uses (for operations without a program, from its operation file in archives up to SolidCAM 2019), its lowest Z and its spindle speed; the rotary axes that move |
| `ToolTable.tlp` (folders), `M.TAB` (archives), program headers | Every tool of the project's tool kit, and only those: number, diameter, corner radius, flutes, type, holder, name; cutting length (CL), overall length and outside holder length (OHL); how many operations use each tool (in archives every operation, posted or not) and how deep it goes. Tools `ToolTable.tlp` keeps outside the kit, and tools only old programs name, are left out; unused tools of the table are listed greyed |
| `*.dat.xml` | Operation time, feed length and extent |
| `stock.FST`, `target.FST`/`.FCT`, `target.stl` | Stock and part sizes; the 3D preview |

### Files of no CAM system

*Settings › Folders › Other files* takes extensions (`nc, dxf, pdf`); every
such file is then a project of its own. It is searched, opened, planned on a
machine and exported like the others. Files in the folder of a CAM project stay
part of that project, and without extensions nothing changes.

Only what is certain is shown of them:

| What | Where from |
|---|---|
| Name, folder, customer, size, date | The path and the file, as for every project |
| Kind (*NC file*, in the column *CAM version*, which filters by it) | The extension |
| Comments | An NC program's own, `( … )` and `; …`, word for word: the first 100 of its first 64 KB, and only from lines that are understood to the last character ([nclex](https://docs.rs/nclex)). They are searched, and the rules of *Project details* find the machine or the material in them |
| 3D view | An `.stl` file is its own model. Its size has no unit, because the file has none |

What a program *does* is not read: the same words mean different things on
different controls. So such a project has no operations, tools, axes, tool
sheet or tool comparison, and these are left empty rather than shown as 0. It
opens in the program Windows uses for the file.

### The main window

In the details panel the **Overview** gives material, stock and part sizes,
setups, the cycle time (marked *≥* with a count when some operations have no
time) and the model path; **Tools** adds *Ops*, *Min Z*, *CL* and *OHL*
(tools no operation uses are greyed); **Operations** opens each
setup with a line (operation count and time) and lists *T#*, type, time,
*Min Z* and *RPM*. Right-click an operation for *Show tool T5*, a tool for
*Show operations with T5*; both copy rows as spreadsheet cells.

Right-click a project in the results for *Open*, *Show in Explorer*, *Copy
name*, *Copy path*, *Copy row* (spreadsheet cells), *Tool sheet (PDF)*, *Tool
sheet without operations*, *Add to tool comparison*, *Only machine / customer /
material …* (filters the results), *Projects named …* (its copies) and *Read
the project again* (after it changed, or after new rules).

The 3D view carries everything about the model: *Shaded* / *Wireframe* and
*Reset view* in its top corners with the button that hides it (*Show 3D* in
the project header or *View › 3D view* bring it back), the model's size and
triangle count along its bottom.

One bar above the results holds the search and *Filter* (machine, material,
customer, CAM version; only what the projects have). Each filter set shows next
to it as a label with a cross that takes it away, followed by how many projects
are left and *Show all* (`Esc`). On the right are *Refresh* (`F5`; *Stop* while
it looks for projects) and the settings; everything else is in the menus.
Folders are added under the list of folders on the left, and an empty table says
what to do about it.

The results start with the latest projects (by *Modified*); a click on a header
sorts by that column, a third click goes back.

The main window also marks same-named projects (*newest of 3*, *older
copy*), fits its columns to the content (widths you drag are kept), hides the
folders panel with `Ctrl+B`, and offers
*Set up a rule…* next to a value the extraction did not find. A right click on
a header of the results hides its column or brings others back. Columns of the
results, tools and operations tables move by dragging their headers (the
cells follow, the order is kept; *View › Reset column order* undoes it); the
project name stays pinned on the left.

**The project open in SolidCAM.** While SolidCAM has a CAM-Part open, the
status bar names it (*Open in SolidCAM: S100000001-00*; a click selects it,
clearing a search that hides it; its tooltip gives the path and the machine)
and its row in the results is marked *in SolidCAM*. Every 3 seconds
SolidCAM's own automation, `scautom.dll` (the ProgID of *Settings › Opening
projects*), is asked for the open part's `Type`, `Path` and
`CurrentMachineName` ([reference](https://solidcam.com/wp-content/uploads/2025/07/reference.pdf)):
the path tells the very copy that is open, and a part outside the index is
named *(not in the index)*. Where the automation is not installed, SolidWorks'
window titles (`<project>.SLDASM`) name it instead, and of several indexed
copies the one SolidWorks locked (`~$<project>.SLDASM`) is marked.
*Tools › CAM system status* also says which part is open.

**Refresh when files change.** With *Settings › Folders › Scan when files
change* on, a root folder in which a project is saved, copied, renamed or deleted is scanned again 4 seconds after
the last change (the status bar says *watching the folders*). Reading files
reports no change, and lock and temporary files (`~$…`, `*.tmp`) are ignored.

## Machines

*Projects | Machines* on the left of the bar (`Ctrl+1`, `Ctrl+2`) switches to
the machines of the shop and the work planned on them.

- A **machine** needs a name only. It can have a purpose or kinematics
  (*5-axis mill*, or any other text), the names projects use for it (what a
  project calls its machine is often the name of a post-processor), the number
  of tool pockets, its network addresses and a note.
- A **network address** is an IP address (IPv4 or IPv6, with a port if needed:
  `192.168.1.20:8193`) and the type of connection there: *FTP*, *Shared
  folder*, *FOCAS*, *MTConnect*, *OPC UA* or any other text. A machine can have
  several. They stand under its name, a click copies one, and an address that
  another machine has too is marked. What is not exactly an IP address is not
  saved. CAM-workshop only keeps them: it does not connect to machines and asks
  for no passwords.
- A **setup** is what is clamped on the machine: a pallet, a vise. A machine
  has any number of them, each with a name, a mode (*Parallel*, *Alternating*
  or any other text) and a note, all optional.
- A **job** has no field that must be filled in: project, NC program, where,
  quantity, time per part, setup time, due date, note. It can be in a setup, on
  a machine without a setup, or on no machine yet. Times are typed as `0:18`,
  `1h 30m`, `45s`, or minutes.
- **Pinned** jobs are the ones on the machine now, however many. A job that
  goes to another machine or is done is unpinned.

Right-click a project for *Plan on …* (the machines that go by the name in the
project) or *Plan on a machine…*. Jobs move by dragging: before another job, to
another setup, or to a machine in the list; the menus of machines, setups and
jobs do the same, and a setup moves with its jobs. Deleting a machine or a setup
says first what becomes of its jobs: none of them is deleted.

The time of a job is its setup time and the quantity times the time per part;
without a typed time, the cycle time of the project counts (greyed). What is not
known is not guessed: `≥` marks a sum with a time or a quantity missing, `—`
nothing known. A triangle marks a job whose project uses more tools than the
machine has pockets or was made for another machine.

The plan is kept in the index file, but it is not part of the index: *Clear
index* leaves it, and a job finds its project again by its path after the next
scan (until then: *not in the index*). Working hours and the day a machine
becomes free are not calculated yet.

## Tool sheets

**Project › Tool sheet (PDF)** (`Ctrl+P`, the sheet button in a project's
details, or right-click a project) makes an A4 portrait PDF for the machine
(*Tool sheet without operations*, `Ctrl+Shift+P`, leaves the operation list
out once; *Settings › Tool sheet* can leave it out always):
summary (machine, material, stock and part sizes, cycle time), a picture of
the part, the tools (T#, type with the drawing of its kind, Ø, R, name, CL,
OHL, holder, a box to tick), the operations by setup, lines for
notes and
signature boxes. Microsoft Edge (part of Windows) prints it without a window
in about a second; without Edge or Chrome the page is saved as HTML. *Names of
the setups*, off at first, lists the setups of the CAM tree in the summary
instead of their number. Projects of SolidCAM 2017 and 2019 do not say which
setups they have: there the line is left out. The sheet has no depths, speeds
or work offsets: they come from the posted programs, which can be older than
the operations. *Min Z* and *RPM* are in the details panel only.

**Settings › Tool sheet** sets the shop name, the sections, the tool columns,
the folder (`Documents\CAM-Workshop\Tool sheets` by default) and the
template: *Your own template › Edit a copy…* opens an HTML/Jinja copy to
change freely ([tool-sheet-template.md](tool-sheet-template.md)
lists its values). `cam-cli sheet <project>` makes the same sheet.

## Comparing tool lists

**Tools › Compare tools** opens a separate window. Add projects there with
**Add a project…** (searchable) or **Add selected**, or from the main window:
right-click a project › *Add to tool comparison*, or **Compare** in its details
(the button shows *In comparison* and takes the project out again).

- **By pocket (T#)**: one row per tool number with the tool each project loads
  there; the cell that differs from the other projects is highlighted.
- **By tool**: one row per tool (diameter and name) with the pocket each project
  uses for it — the tools jobs share even when they sit in different pockets.
- Every row has a status (*Same*, *Different*, *In 2 of 3*); **All / Different /
  Same** show the counts and filter the rows; the filter box searches diameters,
  names, pockets and tool kinds (`spot drill`); **Export…** saves the rows shown
  as CSV.
- Each tool has a drawing of its kind (end mill, bull nose, ball nose, face,
  slot and dovetail mills, drill, spot and center drills, chamfer mill, reamer,
  tap, thread mill, boring bar, engraving tool), read from the cutter type or,
  for tools from programs, the tool name. The details tool list shows them too.
- **Right-click** a cell to copy it, its row or the whole table (it pastes into
  Excel as cells), or to jump to the same tool in *By tool* (the same pocket in
  *By pocket*). A project's cell or card also offers *Open*, *Show in main
  window*, *Show in Explorer*, *Copy path*, *Move left/right* and *Remove*.
  In the main window, right-click a tool for *Copy tool*, *Copy tool list* and
  *Show operations with T5*.

## Adapting to a shop

Everything shop-specific is in **Tools › Settings** (`Ctrl+,`), one page for
each question:

| Page | What it sets |
|---|---|
| Folders | The folders to search; `.prz` archives and/or project folders; the extensions of other files that are projects; names to skip (`*backup*`, `~*`, with a count of the projects they match); when to scan: at the start, when files change; whether projects that are gone leave the table (never those on a drive that cannot be reached). Folded away: how deep to search, how many projects to read at once (2 to 4 for a slow network drive) |
| Project details | One detail at a time: customer, machine, material, post-processor, stock type, with how many projects have it. The customer: click the folder of an example path that is named after it. Customers and machines: the names found and what to show for each (`HAAS-4X post` as `Haas VF-2, cell 3`; the same name for two spellings of one customer merges them). Folded away: rules (after/before/between text, regular expression), each with what it finds in an example. *Programs and tools*: the extensions of posted programs (`tap, nc`; add `mpf`, `h`, `min`… for other posts), the shop's own words in tool names, and the letters of names that are not Unicode |
| Appearance | Theme; date format (2024-05-31, 31.05.2024, 05/31/2024); the columns of the table |
| Opening projects | What Windows uses, SolidCAM itself (with a connection test; its automation's ProgID is folded away), or another program with arguments (`{path}`); whether to show which project is open in SolidCAM |
| Tool sheet | The shop name and the title, the boxes to sign, the contents with a small drawing of the page that follows the ticks, the tool columns, the folder; folded away: your own template |
| Machines | What the forms offer as the purpose or kinematics of a machine, as the type of connection of its addresses and as the mode of a setup |

A blue dot marks the pages with changes, and the line next to *Save* says what
saving will do: nothing to the index, rename projects at once, scan the folders,
or read every project again (new rules for the project files, or a machine that
gets its own name back). A click beside the dialog does not close it. The rules
are stored in the same text form as before (`seg:-2`, `after:MACHINE:`), so
`cam-cli` and older indexes use the same settings.

## Command line

`cam-cli` uses the application's index (`%LOCALAPPDATA%\CAM-Workshop\projects.db`,
or `data\projects.db` next to the executable) unless `--db <file>` is given.

```powershell
cam-cli scan D:\jobs --remember        # index a folder and save it as a root folder
cam-cli scan                           # re-index the saved folders (unchanged archives are skipped)
cam-cli search haas --min-axes 5 --sort size --desc
cam-cli search --system solidcam       # the projects of one CAM system
cam-cli show 12                        # details, tools and operations of project 12
cam-cli sheet 12                       # its tool sheet, an A4 PDF
cam-cli extract D:\jobs\part.prz --json
cam-cli db stats
```
