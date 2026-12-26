# Reference data from the former Python implementation

CAM-workshop 0.1 was written in Python (Dear PyGui). Its code and git history
were removed on 2026-11-20; before that, its behaviour was recorded here so the
Rust version can be checked against real results.

| Path | In git | Contents | Used by |
|---|---|---|---|
| `python/patterns.json` | yes | 900 customer-name and 700 field-extraction cases of the pattern DSL | `crates/cam-core/tests/reference_data.rs` |
| `python/fmt.json` | yes | `human_size`, `fmt_diameter`, FTS query escaping | `reference_data.rs`; `crates/cam-db/tests/database.rs` |
| `python/tap_comments.json` | yes | Tool declarations parsed from synthetic G-code comments | `crates/cam-solidcam/tests/tool_comments.rs` |
| `local/extract.json` | **no** | Full extraction result for every project in `test_data/` | `crates/cam-solidcam/tests/real_projects.rs` |
| `local/samples.json` | **no** | What named samples are known to hold (machine, tools, setups, sizes, counts): expectations of tests that must not name a sample | `crates/cam-solidcam/tests/real_projects.rs` |
| `local/tap_comments_local.json` | **no** | Every tool comment found in `test_data/` programs, parsed | spare |
| `local/search_results.json` | **no** | Search result ids for 60 query/filter/sort combinations | `crates/cam-db/tests/python_database.rs` |
| `local/python_scan.db` | **no** | The index database the Python scanner built from `test_data/` | `python_database.rs` (on a temporary copy) |

`local/` is derived from customer data and is git-ignored; tests that need it
skip themselves when it is missing.

**Nothing in git comes from a real project**: no project or customer name, part
number, path, shop machine name, operation, setup or tool name, date. Tests and
documents use made-up values of the same shape, the smoke script and the CLI
test pick their samples by what they are (a 5-axis archive, a folder with two
setups), and expectations of a named sample go to `local/samples.json`. The
part numbers in `python/patterns.json` and `python/fmt.json` were replaced the
same way, in inputs and expected results alike.

Names in letters other than Latin are written in Armenian ones: like the letters
they stand for, these come in pairs of an upper and a lower case, which is what
the cases are about.

Encoding: floats are Python `repr` strings (`"nan"`, `"inf"` for specials);
an `expected` of `{"err": "<Exception>"}` marks a case where Python raised.

## How the data is used

The Rust version is idiomatic Rust, not a port of Python's quirks.
The data pins down *results*:

- display formatting and tool-comment parsing must match exactly;
- extraction patterns must match except in documented categories — exotic
  Unicode case mapping/whitespace, and regex look-around (rejected by the
  linear-time `regex` engine); Python's crashes are not reproduced;
- extracted project values must match, except for the defects the port fixes
  (5-axis detection, size and date of folders, lock files `~$…`).

The capture script ran against the Python code and cannot be re-run now that
the code is gone; treat these files as frozen.
