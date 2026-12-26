# Contributing

Bug reports, ideas and pull requests are welcome.

## No customer data

CAM projects belong to somebody's customer. Nothing from a real one goes into
an issue, a pull request, a test or a document: no project or customer name,
part number, path, machine name of a shop, operation, setup or tool name, date.
Use made-up values of the same shape. Real samples for your own tests go into
`test_data/`, which git ignores; what they are expected to hold goes into
`fixtures/local/`.

## Only what is certain

CAM-workshop shows what it is sure of. A value that is missing in the files, or
that can be read in two ways, is left empty and never guessed. What differs from
one shop to another is a setting, not a constant in the code.

## Before a pull request

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

How to build, the layout of the code and its rules:
[docs/development.md](docs/development.md). How to add a CAM system:
[docs/adapters.md](docs/adapters.md). For a change of the interface, a picture
made on the demo shop helps.
