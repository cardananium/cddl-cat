<!-- cargo-sync-readme start -->

`cddl-cat` is a library for validating encoded data against a CDDL
document that describes the expected structure of the data.

CDDL is a text document described by [RFC8610] that describes data
structures.  CDDL is not tied to any specific serialization or encoding
method; it can be used to validate data that is in [CBOR] or JSON format.

The goal of this library is to make CBOR or JSON data easy to validate
against a CDDL schema description.

`cddl-cat` supports Rust 1.81 and later.

# Implementation Details

- Supports CBOR and JSON encodings, controlled by the `ciborium` and
  `serde_json` features.

- An "Intermediate Validation Tree" ([`ivt`](https://docs.rs/cddl-cat/latest/cddl-cat/ivt/)) is constructed
  from the CDDL AST; this removes some of the CDDL syntax detail resulting
  in a simplified tree that can be more easily validated. The IVT is
  constructed almost entirely of [`Node`](https://docs.rs/cddl-cat/latest/cddl-cat/ivt/enum.Node.html) elements,
  allowing recursive validation.

- Validation is performed by first translating the incoming data into
  a generic form, so most of the validation code is completely agnostic
  to the serialization format.

- Validation code uses a [`LookupContext`](https://docs.rs/cddl-cat/latest/cddl-cat/context/trait.LookupContext.html) object
  to perform all rule lookups. This will allow stacking CDDL documents or
  building CDDL libraries that can be used by other CDDL schemas.  In the
  future the validation process itself may be customized by changing the
  `LookupContext` configuration.

- Comprehensive tests (90%+ coverage).

# Examples

This example validates JSON-encoded data against a CDDL schema:

```rust
use cddl_cat::validate_json_str;

let cddl_input = "person = {name: tstr, age: int}";
let json_str = r#"{ "name": "Bob", "age": 43 }"#;

validate_json_str("person", cddl_input, &json_str).unwrap();
```

If the JSON data doesn't have the expected structure, an error will
result:
```rust
use cddl_cat::validate_json_str;

let cddl_input = "person = {name: tstr, age: int}";
let json_str = r#"{ "name": "Bob", "age": "forty three" }"#;

assert!(validate_json_str("person", cddl_input, &json_str).is_err());
```

A similar example, verifying CBOR-encoded data against a CDDL schema:
```rust
use cddl_cat::validate_cbor_bytes;
use serde::Serialize;

#[derive(Serialize)]
struct PersonStruct {
    name: String,
    age: u32,
}

let input = PersonStruct {
    name: "Bob".to_string(),
    age: 43,
};
let mut cbor_bytes = Vec::new();
ciborium::into_writer(&input, &mut cbor_bytes).unwrap();
let cddl_input = "person = {name: tstr, age: int}";
validate_cbor_bytes("person", cddl_input, &cbor_bytes).unwrap();
```
Supported prelude types:
- `any`, `uint`, `nint`, `int`, `bstr`, `bytes`, `tstr`, `text`, `undefined`
- `float`, `float16`, `float32`, `float64`, `float16-32`, `float32-64`

Supported CDDL features:
- Basic prelude types (integers, floats, bool, nil, text strings, byte strings)
- Derived prelude types such as `number`, `integer`, `unsigned`, `tdate`, `biguint`, `time`, `decfrac`, and `bigfloat`
- Literal int, float, bool, UTF-8 text strings
- Hexfloat literals (e.g. `0x1.921fb5p+1`)
- Byte strings in UTF-8, hex, or base64
- Arrays and maps
- Rule lookups by name
- Groups
- Choices (using `/` or `//` syntax)
- Type and group extension (`/=` and `//=`)
- Occurrences (`?`, `*`, `+`, or `m*n`)
- Ranges (e.g. `1..7` or `1...8`)
- Unwrapping (`~`)
- Turn a group into a choice (`&`)
- Generic CBOR data-item selectors such as `#`, `#4`, `#7.23`, and `#7.25`
- Tagged data using `#6`, `#6.n`, and `#6.n(type)`
- Map keys with cut syntax (`^ =>`)
- Generic types
- Type sockets (`$name`) and group sockets (`$$name`), including undefined sockets as empty choices
- All RFC 8610 core control operators: `.size`, `.bits`, `.regexp`, `.cbor`, `.cborseq`, `.within`, `.and`, `.lt`, `.le`, `.gt`, `.ge`, `.eq`, `.ne`, and `.default`

[RFC8610]: https://tools.ietf.org/html/rfc8610
[CBOR]: https://cbor.io/

<!-- cargo-sync-readme end -->
