# Dynamic Loading

`adze parse --dynamic` is unavailable. The CLI refuses the request before it
reads the grammar or input path, loads a shared library or looks up a symbol.
This page records that boundary. It is not a workflow.

## What happens today

```bash
adze parse --dynamic libexample.so input.txt
```

The command is rejected. It exits with status 1, writes nothing to stdout and
prints this message on stderr:

```text
Dynamic parse mode is unavailable: `adze parse --dynamic` is not implemented and no grammar library was loaded. Parse statically with `adze parse <grammar.rs> <input>` instead.
```

The result is the same when the paths do not exist, when `--symbol` names
another symbol and when the CLI is built with `--features dynamic` or
`--features libloading`. Those Cargo features enable no loader and add no
dependency. They are kept so that an existing build command still works and
shows the same refusal.

`--symbol` is reserved. Static parsing ignores it.

## What to use instead

Parse with a Rust grammar file:

```bash
adze parse src/grammar.rs input.txt
adze parse src/grammar.rs input.txt --format document-json
```

In an application, use the generated parser: `grammar::parse(...)` for typed
values and `grammar::parse_document(...)` for syntax, ranges and diagnostics.

## What a future dynamic mode would have to define

Dynamic parsing needs its own accepted contract before the flag can do
anything. That contract has to answer these questions:

- Which library ABI and version are accepted, and how are they validated
  before any call into the library?
- Which exported symbol names are supported?
- Does the output come from `AdzeDocument` or from a compatibility layer?
- Which output formats and versioned schemas are available?
- How are a missing file, a missing symbol, a null result and malformed
  metadata reported?
- Which platforms and proof commands qualify the mode?

## Not claimed

- Loading Tree-sitter or Adze shared libraries from the CLI.
- A plugin ABI, library validation or sandboxing of native code.
- Any dynamic output format or schema.
- Coverage of dynamic loading by the supported proof lane.
