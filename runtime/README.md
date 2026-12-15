# adze

When syntax changes, keep the grammar beside the Rust types your application
reads. Adze generates a parser at build time from rules on those types.
This crate runs the generated parser and extracts typed Rust values.

Start with the default pure-Rust path. Call `grammar::parse(source)` for typed
values, or `grammar::parse_document(source)` when your tool needs diagnostics
and a selected syntax tree. The document API is Stabilizing. Check the support
notes in your checkout before relying on optional runtime features or adapters.

The runtime is part of [Adze](https://github.com/effortlessmetrics/adze).
To try it from source, follow the getting-started guide in your checkout and
use the runtime and build-time tool from the same revision.

## Deep input and conversion errors

Use `parse` when you need a typed value. Use `parse_document` followed by
`document.ast::<T>()` when you also need the syntax after a conversion error.
A complete document can still contain a number outside your Rust type's
range or describe a value too deeply nested to construct.

Generated values may have 256 levels below the root. A deeper value returns
`ParseErrorReason::RecursionLimit { depth, limit }` with a zero-width byte
range at the first refused conversion. Lists can have more than 256 siblings.
For syntax-only processing, walk the document directly. For fallible leaf
conversions use `try_transform`. Low-level callers should use
`Extract::try_extract`, since the legacy `extract` method panics on failure.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option.
