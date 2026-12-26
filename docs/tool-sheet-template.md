# Tool sheet templates

A tool sheet is an HTML page made from a template and printed to PDF by
Microsoft Edge (or Chrome) without a window; without either, the HTML page is
saved and prints from any browser. The built-in template is
[`crates/cam-sheet/templates/tool-sheet.html`](../crates/cam-sheet/templates/tool-sheet.html):
A4 portrait, with a summary, a picture of the part, the tools, the operations
by setup, lines for notes and signature boxes.

**Settings › Tool sheet › Your own template › Edit a copy…** copies it to
`Documents\CAM-Workshop\tool-sheet-template.html`, uses the copy and opens it in
Notepad. Change it, save it, and make a sheet (`Ctrl+P`); **Back to the built-in
one** goes back.

## Syntax

[MiniJinja](https://docs.rs/minijinja), the Jinja2 syntax:
`{{ project.name }}` prints a value (HTML-escaped), `{% if … %}…{% endif %}`,
`{% for t in tools %}…{% endfor %}`, `{{ value|upper }}`, `{# comment #}`. An
error names its line in the message the application shows.

The page size and margins come from CSS:

```css
@page { size: A4 portrait; margin: 10mm; }   /* or: A4 landscape, Letter, A3 */
```

`thead { display: table-header-group }` repeats a table's heading on every
page; `tr { break-inside: avoid }` keeps a row on one page. A logo can be an
`<img src="file:///C:/Logos/shop.png">` or a `data:` URI.

## Values

| Value | What it is |
|---|---|
| `shop` | Shop name from the settings (may be empty) |
| `title` | What the sheet calls itself, from the settings (`Tool sheet`) |
| `signatures` | What the boxes to sign are for, from the settings: a list of names |
| `generated` | When the sheet was made, `2026-11-21 15:30` |
| `show.summary`, `show.picture`, `show.tools`, `show.operations`, `show.notes`, `show.signatures`, `show.icons`, `show.setups` | The sections ticked in the settings (`icons`: tool drawings; `setups`: the setups by name) |
| `picture` | The part as a PNG `data:` URI (empty without a model); print it with `{{ picture\|safe }}` |
| `project.name`, `project.path`, `project.customer` | |
| `project.machine`, `project.post_processor`, `project.material` | |
| `project.stock` | The stock type a rule found and/or its size, `50 × 40 × 30.5 mm` |
| `project.part_size`, `project.units` | `45 × 35 × 25 mm`, `mm` |
| `project.cam`, `project.axes`, `project.modified`, `project.model_path` | `SolidCAM 2024SP3 HF1 …`, `5 (AB)`, `2024-05-06 07:08`, the CAD model's path |
| `project.solidcam` | The same as `project.cam`, for templates made before it |
| `project.cycle`, `project.cycle_note` | `1:50:25`, or `≥ 0:12:30` with `10 of 141 operations timed` |
| `project.operation_count`, `project.tool_count`, `project.setup_count` | |
| `project.setup_names` | The names of the setups, a list; empty (and `setup_count` 0) when the project does not say, as in older versions of SolidCAM |
| `columns` | The tool columns ticked in the settings, without those no tool has a value for: each has `key`, `label`, `numeric` |
| `tools` | The tools (only those the operations use, if so set). Each has `cells` (the values of `columns`, in order) and `number`, `label` (`T5`), `kind`, `kind_slug` (`bull-nose`), `icon` (its drawing), `diameter`, `radius`, `name`, `holder`, `cut_length` (CL), `stick_out` (OHL), `uses`, `flutes` |
| `setups` | The operations by setup or dividing line of the CAM tree: each has `name` (empty before the first one), `count`, `time` and `operations` |
| `setups[…].operations` | Each has `number` (1, 2, … through the project), `name`, `kind` (`Spiral pocket`), `tool` (`T5`), `icon` (the drawing of its tool, empty when the tool is not listed), `time` |
| `icons` | The drawing of every tool kind, by slug: `icons.drill`, `icons["end-mill"]` |
| `icon_column` | The tool column the built-in template draws the icons in: `type`, or `number` when the type column is off |

Column keys: `number`, `type`, `diameter`, `radius`, `name`, `cut_length`,
`stick_out`, `uses`, `flutes`, `holder`, `check` (an empty box).

There is no lowest Z (`min_z`) and no spindle speed (`spindle`): they come from
the posted programs, which can be older than the operations. A template made
when there was shows nothing in their place; take its columns out.

Values the index does not have are empty strings, so `{% if value %}` hides a
line without them.

## Tool drawings

The drawings are the ones the application shows: side views of 17 tool kinds
as inline SVG (24 × 24, strokes in the text colour, so they print in the colour
of the text around them). They are markup, so print them with `|safe` and
size them with CSS:

```html
<style>
  .icon { display: inline-block; width: 4.2mm; height: 4.2mm; vertical-align: -1.1mm; }
  .icon svg { display: block; width: 100%; height: 100%; }
  .bull-nose { color: #1a5fb4; }            /* a colour per kind, if wanted */
</style>

{% for t in tools %}
  <span class="icon {{ t.kind_slug }}">{{ t.icon|safe }}</span> {{ t.label }} {{ t.name }}
{% endfor %}

{# A legend of the kinds a sheet uses #}
{% for slug in tools|map(attribute="kind_slug")|unique %}
  <span class="icon">{{ icons[slug]|safe }}</span> {{ slug }}
{% endfor %}
```

Slugs: `end-mill`, `bull-nose`, `ball-nose`, `face-mill`, `slot-mill`,
`dovetail`, `taper-mill`, `chamfer-mill`, `drill`, `spot-drill`,
`center-drill`, `reamer`, `tap`, `thread-mill`, `boring`, `engraving`,
`other`. An image of one's own (a logo) goes in as
`<img src="file:///C:/Logos/shop.png">` or a `data:` URI.

## Example: a tool table of one's own

```html
<table class="grid">
  <thead><tr><th>T#</th><th>Tool</th><th class="num">Ø</th><th class="num">Out</th></tr></thead>
  <tbody>
  {% for t in tools %}
    <tr><td>{{ t.label }}</td><td>{{ t.name }}</td>
        <td class="num">{{ t.diameter }}</td><td class="num">{{ t.stick_out }}</td></tr>
  {% endfor %}
  </tbody>
</table>
```

From the command line: `cam-cli sheet <project id or path> [--out <folder>] [--html]`.
