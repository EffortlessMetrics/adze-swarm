# adze-glr-core

`adze-glr-core` implements the GLR parser generation pipeline used by the core
`adze` toolchain. It provides conflict handling, table construction, and
supporting APIs for deterministic and non-deterministic parse processing.

## Run focused tests

From the root of an Adze source checkout, use `serialization` for the
grammar-to-table round trip and `test-api` for driver properties.

```sh
cargo test -p adze-glr-core --features serialization --test e2e_table_build_v1
cargo test -p adze-glr-core --features test-api --test driver_property_tests
```

The detailed table fixtures exercise internal APIs as well as the byte
format, so enable both features together.

```sh
cargo test -p adze-glr-core --features test-api,serialization --test serialization_roundtrip --test serialization_v2_comprehensive
```

`test-api` is for contributor tests only. Check each test binary's summary
for executed tests before relying on a green exit status.
