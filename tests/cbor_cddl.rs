#![cfg(feature = "ciborium")]

use cddl_cat::cbor::validate_cbor_bytes;
use cddl_cat::util::{ByteSpan, ErrorMatch};
use cddl_cat::{ValidateError, ValidateResult};
use ciborium::value::Integer;
use ciborium::Value as CborValue;
use serde::{Deserialize, Serialize};

#[rustfmt::skip] // allow arbitrary indents for readability
pub mod cbor {
    // Mostly example values from rfc7049 appendix A
    pub const BOOL_FALSE:   &[u8] = b"\xF4";
    pub const BOOL_TRUE:    &[u8] = b"\xF5";
    pub const NULL:         &[u8] = b"\xF6";
    pub const UNDEFINED:    &[u8] = b"\xF7";

    pub const INT_0:        &[u8] = b"\x00";
    pub const INT_1:        &[u8] = b"\x01";
    pub const INT_9:        &[u8] = b"\x09";
    pub const INT_23:       &[u8] = b"\x17";
    pub const INT_24:       &[u8] = b"\x18\x18";
    pub const INT_65535:    &[u8] = b"\x19\xff\xff";
    pub const INT_65536:    &[u8] = b"\x1a\x00\x01\x00\x00";
    pub const INT_1T:       &[u8] = b"\x1b\x00\x00\x00\xe8\xd4\xa5\x10\x00"; // 1,000,000,000,000
    pub const NINT_1:       &[u8] = b"\x20";  // -1
    pub const NINT_2:       &[u8] = b"\x21";  // -2
    pub const NINT_999:     &[u8] = b"\x39\x03\xe6"; // -999
    pub const NINT_1000:    &[u8] = b"\x39\x03\xe7";  // -1000

    pub const FLOAT_0_0:    &[u8] = b"\xf9\x00\x00";            // #7.25 (f16)
    pub const FLOAT_1_0:    &[u8] = b"\xf9\x3c\x00";            // #7.25 (f16)
    pub const FLOAT_1E5:    &[u8] = b"\xfa\x47\xc3\x50\x00";    // #7.26 (f32)
    pub const FLOAT_1E300:  &[u8] = b"\xfb\x7e\x37\xe4\x3c\x88\x00\x75\x9c"; // #7.27 (f64)

    pub const ARRAY_EMPTY:  &[u8] = b"\x80";              // []
    pub const ARRAY_123:    &[u8] = b"\x83\x01\x02\x03";  // [1,2,3]
    pub const ARRAY_12:     &[u8] = b"\x82\x01\x02";  // [1,2]
    pub const ARRAY_1_23_45:&[u8] = b"\x83\x01\x82\x02\x03\x82\x04\x05";  // [1, [2, 3], [4, 5]]

    pub const TEXT_EMPTY:   &[u8] = b"\x60";
    pub const TEXT_IETF:    &[u8] = b"\x64\x49\x45\x54\x46"; // "IETF"
    pub const TEXT_CJK:     &[u8] = b"\x63\xe6\xb0\xb4";     // "水"

    pub const BYTES_EMPTY:  &[u8] = b"\x40";
    pub const BYTES_123:   &[u8] = b"\x43\x01\x02\x03"; // hex 010203
    pub const BYTES_1234:   &[u8] = b"\x44\x01\x02\x03\x04"; // hex 01020304

    pub const CBOR_INT_23:  &[u8] = b"\x41\x17"; // cbor(23)
}

fn cbor_to_vec(value: &impl Serialize) -> Result<Vec<u8>, ciborium::ser::Error<std::io::Error>> {
    let mut result = Vec::new();
    ciborium::into_writer(value, &mut result)?;
    Ok(result)
}

fn assert_byte_spans(err: &ValidateError, expected: &[(usize, usize)]) {
    let expected: Vec<_> = expected
        .iter()
        .map(|(start, end)| ByteSpan::new(*start, *end))
        .collect();
    assert_eq!(err.byte_spans().unwrap(), expected.as_slice());
}

fn assert_anchor_spans(err: &ValidateError, expected: &[(usize, usize)]) {
    let expected: Vec<_> = expected
        .iter()
        .map(|(start, end)| ByteSpan::new(*start, *end))
        .collect();
    assert_eq!(err.anchor_spans().unwrap(), expected.as_slice());
}

#[test]
fn validate_cbor_null() {
    let cddl_input = r#"thing = nil"#;
    validate_cbor_bytes("thing", cddl_input, cbor::NULL).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap_err();
    let err = validate_cbor_bytes("thing", cddl_input, cbor::BOOL_FALSE).unwrap_err();
    assert_eq!(err.to_string(), "Mismatch(expected nil at bytes 0..1)");
}

#[test]
fn validate_cbor_representation_types() {
    let empty_map = cbor_to_vec(&std::collections::BTreeMap::<String, u8>::new()).unwrap();
    let tenth = cbor_to_vec(&0.1f64).unwrap();
    let huge = cbor_to_vec(&1e40f64).unwrap();

    validate_cbor_bytes("thing", r#"thing = #"#, cbor::UNDEFINED).unwrap();
    validate_cbor_bytes("thing", r#"thing = #4"#, cbor::ARRAY_EMPTY).unwrap();
    validate_cbor_bytes("thing", r#"thing = #5"#, &empty_map).unwrap();
    validate_cbor_bytes("thing", r#"thing = #0"#, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", r#"thing = #1"#, cbor::NINT_1).unwrap();
    validate_cbor_bytes("thing", r#"thing = #7.23"#, cbor::UNDEFINED).unwrap();
    validate_cbor_bytes("thing", r#"thing = undefined"#, cbor::UNDEFINED).unwrap();

    validate_cbor_bytes("thing", r#"thing = #4"#, &empty_map).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = #5"#, cbor::ARRAY_EMPTY).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = #7.23"#, cbor::NULL).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = float16"#, &tenth).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = float32"#, &huge).err_mismatch();
}

#[test]
fn validate_cbor_bool() {
    let cddl_input = r#"thing = true"#;
    validate_cbor_bytes("thing", cddl_input, cbor::BOOL_TRUE).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::BOOL_FALSE).unwrap_err();
    let err = validate_cbor_bytes("thing", cddl_input, cbor::NULL).unwrap_err();
    assert_eq!(err.to_string(), "Mismatch(expected true at bytes 0..1)");
}

#[test]
fn validate_cbor_float() {
    let cddl_input = r#"thing = 0.0"#;
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_0_0).unwrap();
    let err = validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1_0).unwrap_err();
    // FIXME: It's annoying that the rust float syntax can omit the decimal point.
    assert_eq!(err.to_string(), "Mismatch(expected 0 at bytes 0..3)");

    let cddl_input = r#"thing = float"#;
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1E5).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1E300).unwrap();

    let cddl_input = r#"thing = float16"#;
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1_0).unwrap();

    // "Too small" floats should not cause a validation error.
    // "Canonical CBOR" suggests that floats should be shrunk to the smallest
    // size that can represent the value.  So 1.0 can be stored in 16 bits,
    // even if the CDDL specifies float64.
    let cddl_input = r#"thing = float32"#;
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1E5).unwrap();

    let cddl_input = r#"thing = float64"#;
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1E300).unwrap();

    // TODO: check that large floats don't validate against a smaller size.
    // E.g. CBOR #7.27 (64-bit) shouldn't validate against "float16" or "float32".
}

#[test]
fn validate_cbor_choice() {
    let cddl_input = r#"thing = 23 / 24"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_23).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_24).unwrap();

    let cddl_input = r#"thing = (foo // bar) foo = (int / float) bar = tstr"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_23).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_IETF).unwrap();
    let err = validate_cbor_bytes("thing", cddl_input, cbor::BOOL_TRUE).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected choice of 2 at bytes 0..1)"
    );

    let cddl_input = r#"thing = (foo / bar) foo = (int / float) bar = tstr"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_23).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_IETF).unwrap();
    let err = validate_cbor_bytes("thing", cddl_input, cbor::BOOL_TRUE).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected choice of 2 at bytes 0..1)"
    );

    let cddl_input = r#"thing = (int / float // tstr / bstr)"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_23).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_IETF).unwrap();
    let err = validate_cbor_bytes("thing", cddl_input, cbor::BOOL_TRUE).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected choice of 2 at bytes 0..1)"
    );
}

#[test]
fn validate_cbor_integer() {
    let cddl_input = r#"thing = 1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NULL).unwrap_err();
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1_0).unwrap_err();
    validate_cbor_bytes("thing", cddl_input, cbor::BOOL_TRUE).unwrap_err();
    let cddl_input = r#"thing = int"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_24).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1_0).unwrap_err();
    let cddl_input = r#"thing = uint"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_24).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).unwrap_err();
    let cddl_input = r#"thing = nint"#;
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap_err();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_24).unwrap_err();
}

#[test]
fn validate_cbor_ranges() {
    let cddl_input = r#"thing = 1..5"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap();
    let err = validate_cbor_bytes("thing", cddl_input, cbor::INT_24).unwrap_err();
    assert_eq!(err.to_string(), "Mismatch(expected 1..5 at bytes 0..2)");

    let err = validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1_0).unwrap_err();
    assert_eq!(err.to_string(), "Mismatch(expected 1..5 at bytes 0..3)");

    let cddl_input = r#"thing = 1..24"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_24).unwrap();

    let cddl_input = r#"thing = 1...24"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_23).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_24).unwrap_err();

    let cddl_input = r#"thing = 1 .. 5.3"#;
    let err = validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Structural(mismatched types on range operator)"
    );

    let cddl_input = r#"max=5 thing = 1..max"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_24).unwrap_err();

    let cddl_input = r#"thing = 0.9..1.2"#;
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_1_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::FLOAT_0_0).unwrap_err();
    let err = validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap_err();
    assert_eq!(err.to_string(), "Mismatch(expected 0.9..1.2 at bytes 0..1)");

    let cddl_input = r#"thing = 1..uint"#;
    let err = validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap_err();
    assert_eq!(err.to_string(), "Structural(bad type on range operator)");

    let cddl_input = r#"thing = 1..[5]"#;
    let err = validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap_err();
    assert_eq!(err.to_string(), "Structural(bad type on range operator)");
}

#[test]
fn validate_cbor_textstring() {
    // "tstr" and "text" mean the same thing.
    for cddl_input in &[r#"thing = tstr"#, r#"thing = text"#] {
        validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).unwrap();
        validate_cbor_bytes("thing", cddl_input, cbor::TEXT_IETF).unwrap();
        validate_cbor_bytes("thing", cddl_input, cbor::TEXT_CJK).unwrap();
        let err = validate_cbor_bytes("thing", cddl_input, cbor::BYTES_EMPTY).unwrap_err();
        assert_eq!(err.to_string(), "Mismatch(expected tstr at bytes 0..1)");
    }
}

#[test]
fn validate_cbor_bytestring() {
    // "bstr" and "bytes" mean the same thing.
    for cddl_input in &[r#"thing = bstr"#, r#"thing = bytes"#] {
        validate_cbor_bytes("thing", cddl_input, cbor::BYTES_EMPTY).unwrap();
        validate_cbor_bytes("thing", cddl_input, cbor::BYTES_1234).unwrap();
        validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).unwrap_err();
        let err = validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap_err();
        assert_eq!(err.to_string(), "Mismatch(expected bstr at bytes 0..4)");
    }

    let cddl_input = r#"thing = h'01020304'"#;
    validate_cbor_bytes("thing", cddl_input, cbor::BYTES_1234).unwrap();
}

#[test]
fn validate_cbor_tagged_data() {
    let tagged_bytes =
        cbor_to_vec(&CborValue::Tag(24, Box::new(CborValue::Bytes(vec![0x17])))).unwrap();

    validate_cbor_bytes("thing", r#"thing = #6.24(bstr)"#, &tagged_bytes).unwrap();
    validate_cbor_bytes("thing", r#"thing = #6.24"#, &tagged_bytes).unwrap();
    validate_cbor_bytes("thing", r#"thing = #6(bstr)"#, &tagged_bytes).unwrap();

    validate_cbor_bytes("thing", r#"thing = #6.32(tstr)"#, &tagged_bytes).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = #6.24(tstr)"#, &tagged_bytes).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = #6.24(bstr)"#, cbor::BYTES_123).err_mismatch();
}

#[test]
fn validate_cbor_tagged_prelude_types() {
    let tdate = cbor_to_vec(&CborValue::Tag(
        0,
        Box::new(CborValue::Text("2024-01-01T00:00:00Z".into())),
    ))
    .unwrap();
    validate_cbor_bytes("thing", r#"thing = tdate"#, &tdate).unwrap();
    validate_cbor_bytes("thing", r#"thing = uri"#, &tdate).err_mismatch();

    let biguint = cbor_to_vec(&CborValue::Tag(2, Box::new(CborValue::Bytes(vec![0x01])))).unwrap();
    validate_cbor_bytes("thing", r#"thing = biguint"#, &biguint).unwrap();
    validate_cbor_bytes("thing", r#"thing = unsigned"#, &biguint).unwrap();
    validate_cbor_bytes("thing", r#"thing = bstr"#, &biguint).err_mismatch();

    let time = cbor_to_vec(&CborValue::Tag(
        1,
        Box::new(CborValue::Integer(Integer::from(1))),
    ))
    .unwrap();
    validate_cbor_bytes("thing", r#"thing = time"#, &time).unwrap();
}

#[test]
fn validate_cbor_array() {
    let cddl_input = r#"thing = []"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_EMPTY).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NULL).unwrap_err();
    let err = validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected shorter array at $[0] bytes 1..2)"
    );

    let cddl_input = r#"thing = [1, 2, 3]"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();
    let err = validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_EMPTY).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected array element 1 at $[0] near bytes 0..1)"
    );
}

// These data structures exist so that we can serialize some more complex
// beyond the RFC examples.
#[derive(Debug, Serialize, Deserialize)]
struct PersonStruct {
    name: String,
    age: u32,
}

#[derive(Debug, Serialize, Deserialize)]
struct PersonTuple(String, u32);

#[derive(Debug, Serialize, Deserialize)]
struct BackwardsTuple(u32, String);

#[derive(Debug, Serialize, Deserialize)]
struct LongTuple(String, u32, u32);

#[derive(Debug, Serialize, Deserialize)]
struct ShortTuple(String);

#[derive(Debug, Serialize, Deserialize)]
struct KitchenSink(String, u32, f64, bool);

#[test]
fn validate_cbor_homogenous_array() {
    let cddl_input = r#"thing = [* int]"#; // zero or more
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_EMPTY).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();

    let cddl_input = r#"thing = [+ int]"#; // one or more
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();
    let err = validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_EMPTY).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected more array element [+ Int] at bytes 0..1)"
    );

    let cddl_input = r#"thing = [? int]"#; // zero or one
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_EMPTY).unwrap();
    let cbor_bytes = cbor_to_vec(&[42]).unwrap();
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();
    let err = validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected shorter array at $[1] bytes 2..3)"
    );

    let cddl_input = r#"thing = [* tstr]"#;
    let err = validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap_err();
    // FIXME: this error message is confusing.
    // Having consumed 0 tstr, we find that the array still has values.
    assert_eq!(
        err.to_string(),
        "Mismatch(expected shorter array at $[0] bytes 1..2)"
    );

    // Alias type.
    let cddl_input = r#"thing = [* zipcode]  zipcode = int"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_EMPTY).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();
}

#[test]
fn validate_cbor_array_groups() {
    let cddl_input = r#"thing = [int, (int, int)]"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();

    // Naming a group causes it to be inlined.
    let cddl_input = r#"thing = [int, foo] foo = (int, int)"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_EMPTY).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_12).err_mismatch();

    let cddl_input = r#"thing = [(int, int, int)]"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();

    // Consume values in groups of one, an arbitrary number of times.
    let cddl_input = r#"thing = [* (int)]"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_EMPTY).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();

    // Consume values in groups of three, an arbitrary number of times.
    let cddl_input = r#"thing = [* (int, int, int)]"#;
    //validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_EMPTY).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();

    // Consume values in groups of two, an arbitrary number of times.
    let cddl_input = r#"thing = [* (int, int)]"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_EMPTY).unwrap();
    // Shouldn't match because three doesn't go into two evenly.
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).err_mismatch();

    let cddl_input = r#"thing = [a: int, b: int, bar] bar = (c: int)"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();

    let cddl_input = r#"thing = [a: int, (bar)] bar = (b: int, c: int)"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();

    // This is incorrectly constructed, because this is a key-value with
    // a group name where the value should be.
    let cddl_input = r#"thing = [a: int, b: bar] bar = (b: int, c: int)"#;
    let err = validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap_err();
    assert_eq!(err.to_string(), "Unsupported standalone group");

    // This is constructed to require backtracking by the validator:
    // `foo` will consume an int before failing; we need to rewind to
    // a previous state so that `bar` will match.
    let cddl_input = r#"thing = [int, (foo // bar)] foo = (int, tstr) bar = (int, int)"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();

    // Test nested groups with lots of backtracking.
    let cddl_input = r#"thing = [(int, (int, bool // (int, tstr // int, int)))]"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();
}

#[test]
fn validate_cbor_array_unwrap() {
    // unwrap something into the head of an array
    let cddl_input = r#"header = [a: int, b: int] thing = [~header c: int]"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_EMPTY).unwrap_err();

    // unwrap something into the tail of an array
    let cddl_input = r#"footer = [a: int, b: int] thing = [c: int ~footer]"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();

    // unwrap something into the middle of an array
    let cddl_input = r#"middle = [int] thing = [a: int, ~middle, c: int]"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();

    // add an extra rule redirection while unwrapping
    let cddl_input = r#"foo = int middle = [foo] thing = [a: int, ~middle, c: int]"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();

    // Fail if we find too few items.
    let cddl_input = r#"header = [a: int] thing = [~header, c: int]"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap_err();

    let cddl_input = r#"footer = [a: int] thing = [c: int, ~footer]"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap_err();

    // Fail if we don't find enough matching items while unwrapping.
    let cddl_input = r#"footer = [a: int, b: int] thing = [c: int, d: int, ~footer]"#;
    let err = validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected array element Int at $[3] near bytes 0..4)"
    );

    // Fail if the unwrapped name doesn't resolve.
    let cddl_input = r#"thing = [c: int ~footer]"#;
    let err = validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap_err();
    assert_eq!(err.to_string(), "MissingRule(footer)");

    // Unwrapping a map into an array isn't allowed.
    let cddl_input = r#"header = {a: int, b: int} thing = [~header c: int]"#;
    let err = validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected unwrap array at bytes 0..4)"
    );
}

#[test]
fn validate_cbor_array_record() {
    let cddl_input = r#"thing = [a: int, b: int, c: int]"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_EMPTY).unwrap_err();

    let cddl_input = r#"thing = [a: int, b: int, c: foo] foo = int"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();

    let cddl_input = r#"thing = [int, int, int]"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_EMPTY).unwrap_err();

    let cddl_input = r#"thing = [a: tstr, b: int]"#;

    let input = PersonTuple("Alice".to_string(), 42);
    let cbor_bytes = cbor_to_vec(&input).unwrap();
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();

    let input = BackwardsTuple(43, "Carol".to_string());
    let cbor_bytes = cbor_to_vec(&input).unwrap();
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap_err();

    let input = LongTuple("David".to_string(), 44, 45);
    let cbor_bytes = cbor_to_vec(&input).unwrap();
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap_err();

    let input = ShortTuple("Eve".to_string());
    let cbor_bytes = cbor_to_vec(&input).unwrap();
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap_err();

    let cddl_input = r#"thing = [a: tstr, b: uint, c: float, d: bool]"#;

    let input = KitchenSink("xyz".to_string(), 17, 9.9, false);
    let cbor_bytes = cbor_to_vec(&input).unwrap();
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();

    // FIXME: there isn't any way at present to serialize a struct
    // into a CBOR array. See https://github.com/pyfisch/cbor/issues/107
    //let input = PersonStruct{name: "Bob".to_string(), age: 43};
    //let cbor_bytes = cbor_to_vec(&input).unwrap();
    //validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();

    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap_err();
}

#[test]
fn validate_cbor_map_unwrap() {
    let input = PersonStruct {
        name: "Bob".to_string(),
        age: 43,
    };
    let cbor_bytes = cbor_to_vec(&input).unwrap();
    let cddl_input = r#"thing = {name: tstr, ~agroup} agroup = {age: int}"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();

    // Unwrapping an array into a map isn't allowed.
    let cddl_input = r#"thing = {name: tstr, ~agroup} agroup = [age: int]"#;
    let err = validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected unwrap map at bytes 0..16)"
    );
}

#[test]
fn validate_cbor_map_group() {
    let input = PersonStruct {
        name: "Bob".to_string(),
        age: 43,
    };
    let cbor_bytes = cbor_to_vec(&input).unwrap();
    let cddl_input = r#"thing = {name: tstr, agroup} agroup = (age: int)"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();

    let cddl_input = r#"thing = {agroup} agroup = (age: int, name: tstr)"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();

    let cddl_input = r#"thing = {((agroup))} agroup = (age: int, name: tstr)"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();

    let cddl_input = r#"thing = {agroup empty} agroup = (age: int, name: tstr) empty = ()"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();

    let cddl_input =
        r#"thing = {agroup maybe} agroup = (age: int, name: tstr) maybe = (? minor: bool)"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();

    let cddl_input = r#"thing = {name: tstr, agroup} agroup = (wrong: int)"#;
    let err = validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap_err();
    assert_eq!(
        err.to_string(),
        r#"Mismatch(expected map{"wrong"} at $.wrong near bytes 0..16)"#
    );

    let cddl_input = r#"thing = {name: tstr, agroup} agroup = (age: bool)"#;
    let err = validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected bool at $.age bytes 14..16)"
    );

    // This is constructed to require backtracking by the validator:
    // `foo` will consume `age` before failing; we need to rewind to
    // a previous state so that `bar` will match.
    let cddl_input =
        r#"thing = { foo // bar } foo = (name: tstr, age: bool) bar = (name: tstr, age: int)"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();

    // Test nested groups with lots of backtracking.
    let cddl_input = r#"thing = { (name: tstr, photo: bstr //
                                  (name: tstr, fail: bool // name: tstr, age: int)) }"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();

    // Test a group where none of the variants match.
    let cddl_input =
        r#"thing = { foo // bar } foo = (name: tstr, age: bool) bar = (name: tstr, age: float)"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).err_mismatch();
}

#[test]
fn validate_cbor_map() {
    let input = PersonStruct {
        name: "Bob".to_string(),
        age: 43,
    };
    let cbor_bytes = cbor_to_vec(&input).unwrap();
    let cddl_input = r#"thing = {name: tstr, age: int}"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();

    let cddl_input = r#"thing = {name: tstr, ? age: int}"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();

    // Ensure that keys are optional if the occurrence is "?" or "*"
    // and required if the occurrence is "+"
    let cddl_input = r#"thing = {name: tstr, age: int, ? minor: bool}"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();
    let cddl_input = r#"thing = {name: tstr, age: int, * minor: bool}"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();
    let cddl_input = r#"thing = {name: tstr, age: int, + minor: bool}"#;
    let err = validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap_err();
    assert_eq!(
        err.to_string(),
        r#"Mismatch(expected map{+ "minor": Bool}] at $.minor near bytes 0..16)"#
    );

    let cddl_input = r#"thing = {name: tstr, age: tstr}"#;
    let err = validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected tstr at $.age bytes 14..16)"
    );

    let cddl_input = r#"thing = {name: tstr}"#;
    let err = validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected shorter map at $.age bytes 10..16)"
    );

    // "* keytype => valuetype" is the expected syntax for collecting
    // any remaining key/value pairs of the expected type.
    let cddl_input = r#"thing = {* tstr => any}"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();
    let cddl_input = r#"thing = {name: tstr, * tstr => any}"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();
    let cddl_input = r#"thing = {name: tstr, age: int, * tstr => any}"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();
    let cddl_input = r#"thing = {+ tstr => any}"#;
    validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap();

    // Should fail because the CBOR input has two entries that can't be
    // collected because the key type doesn't match.
    let cddl_input = r#"thing = {* int => any}"#;
    let err = validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected shorter map at $.age bytes 10..16)"
    );

    let cddl_input = r#"thing = {name: tstr, age: int, minor: bool}"#;
    let err = validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap_err();
    assert_eq!(
        err.to_string(),
        r#"Mismatch(expected map{"minor"} at $.minor near bytes 0..16)"#
    );

    let cddl_input = r#"thing = {x: int, y: int, z: int}"#;
    validate_cbor_bytes("thing", cddl_input, cbor::ARRAY_123).unwrap_err();
}

#[derive(Debug, Serialize)]
struct StreetNumber {
    street: String,
    number: u32,
    name: String,
    zip_code: u32,
}

#[derive(Debug, Serialize)]
struct POBox {
    po_box: u32,
    name: String,
    zip_code: u32,
}

#[derive(Debug, Serialize)]
struct Pickup {
    per_pickup: bool,
}

#[test]
fn validate_choice_example() {
    // This is an example from RFC8610 2.2.2
    // The only modification from the RFC example is to substitute "_" for "-" in barewords,
    // for compatibility with ciborium.
    let cddl_input = r#"
        address = { delivery }

        delivery = (
        street: tstr, ? number: uint, city //
        po_box: uint, city //
        per_pickup: true )

        city = (
        name: tstr, zip_code: uint
        )"#;

    let input = POBox {
        po_box: 101,
        name: "San Francisco".to_string(),
        zip_code: 94103,
    };
    let cbor_bytes = cbor_to_vec(&input).unwrap();
    validate_cbor_bytes("address", cddl_input, &cbor_bytes).unwrap();

    let input = StreetNumber {
        street: "Eleventh St.".to_string(),
        number: 375,
        name: "San Francisco".to_string(),
        zip_code: 94103,
    };
    let cbor_bytes = cbor_to_vec(&input).unwrap();
    validate_cbor_bytes("address", cddl_input, &cbor_bytes).unwrap();

    let input = Pickup { per_pickup: true };
    let cbor_bytes = cbor_to_vec(&input).unwrap();
    validate_cbor_bytes("address", cddl_input, &cbor_bytes).unwrap();
}

#[test]
fn validate_choiceify_example() {
    // This is an example from RFC8610 2.2.2
    // The only modification from the RFC example is to substitute "_" for "-" in barewords,
    // for compatibility with ciborium.
    let cddl_input = r#"
        terminal-color = &basecolors
        basecolors = (
            black: 0,  red: 1,  green: 2,  yellow: 3,
            blue: 4,  magenta: 5,  cyan: 6,  white: 7,
        )
        extended-color = &(
            basecolors,
            orange: 8,  pink: 9,  purple: 10,  brown: 11,
        )"#;

    // This tests the & operator against a named rule
    validate_cbor_bytes("terminal-color", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("terminal-color", cddl_input, cbor::INT_23).err_mismatch();

    // This tests the & operator against an inline group.
    validate_cbor_bytes("extended-color", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("extended-color", cddl_input, cbor::INT_9).unwrap();
    validate_cbor_bytes("extended-color", cddl_input, cbor::INT_23).err_mismatch();
}

#[test]
fn test_fatal_propagation() {
    // Ensure that standalone choices can't conceal fatal errors.
    let cddl_input = r#"thing = (bad_rule / bool)"#;
    let err = validate_cbor_bytes("thing", cddl_input, cbor::BOOL_TRUE).unwrap_err();
    assert_eq!(err.to_string(), "MissingRule(bad_rule)");

    // Ensure that array choices can't conceal fatal errors.
    let cddl_input = r#"thing = [a: (bad_rule / tstr), b: int]"#;
    let input = PersonTuple("Alice".to_string(), 42);
    let cbor_bytes = cbor_to_vec(&input).unwrap();
    let err = validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap_err();
    assert_eq!(err.to_string(), "MissingRule(bad_rule)");

    // Ensure that map choices can't conceal fatal errors.
    let input = PersonStruct {
        name: "Bob".to_string(),
        age: 43,
    };
    let cbor_bytes = cbor_to_vec(&input).unwrap();
    let cddl_input = r#"thing = {name: (bad_rule / tstr), age: int}"#;
    let err = validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap_err();
    assert_eq!(err.to_string(), "MissingRule(bad_rule)");
}

#[test]
fn cbor_control_size() {
    let cddl_input = r#"thing = bstr .size 3"#;
    validate_cbor_bytes("thing", cddl_input, cbor::BYTES_EMPTY).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::BYTES_123).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::BYTES_1234).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = bstr .size (1..4)"#;
    validate_cbor_bytes("thing", cddl_input, cbor::BYTES_EMPTY).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::BYTES_123).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::BYTES_1234).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = bstr .size (1...4)"#;
    validate_cbor_bytes("thing", cddl_input, cbor::BYTES_EMPTY).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::BYTES_123).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::BYTES_1234).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = tstr .size 3"#;
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_CJK).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_IETF).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::BYTES_EMPTY).err_mismatch();

    let cddl_input = r#"thing = tstr .size (1..4)"#;
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_CJK).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_IETF).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::BYTES_EMPTY).err_mismatch();

    let cddl_input = r#"thing = tstr .size (1...4)"#;
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_CJK).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_IETF).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::BYTES_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .size 3"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_24).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .size (1..3)"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_65535).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_65536).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .size (1...3)"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_65535).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_65536).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .size 5"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();

    let cddl_input = r#"thing = uint .size 16"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();

    let cddl_input = r#"thing = uint .size 999999"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();

    let cddl_input = r#"thing = bstr .size 0.1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::BYTES_EMPTY).unwrap_err();

    let cddl_input = r#"thing = bstr .size -1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::BYTES_EMPTY).unwrap_err();
}

#[test]
fn cbor_control_lt() {
    let cddl_input = r#"thing = uint .lt 1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .lt 0"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .lt -1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .lt 18446744073709551615"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();

    let cddl_input = r#"thing = nint .lt 0"#;
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();

    let cddl_input = r#"thing = nint .lt 1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = nint .lt -999"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = nint .lt -1000"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = int .lt 1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = int .lt -999"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = int .lt -1000"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();
}

#[test]
fn cbor_control_le() {
    let cddl_input = r#"thing = uint .le 1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .le 0"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .le -1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .le 18446744073709551615"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();

    let cddl_input = r#"thing = nint .le 0"#;
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();

    let cddl_input = r#"thing = nint .le 1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = nint .le -999"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = nint .le -1000"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = int .le 1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = int .le -999"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = int .le -1000"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();
}

#[test]
fn cbor_control_gt() {
    let cddl_input = r#"thing = uint .gt 1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .gt 0"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .gt -1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .gt 18446744073709551615"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();

    let cddl_input = r#"thing = nint .gt 0"#;
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();

    let cddl_input = r#"thing = nint .gt 1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = nint .gt -2"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_2).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = nint .gt -999"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_999).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = nint .gt -1000"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_999).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = int .gt 1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = int .gt -999"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_999).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = int .gt -1000"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_999).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();
}

#[test]
fn cbor_control_ge() {
    let cddl_input = r#"thing = uint .ge 1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .ge 0"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .ge -1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = uint .ge 18446744073709551615"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();

    let cddl_input = r#"thing = nint .ge 0"#;
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();

    let cddl_input = r#"thing = nint .ge 1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = nint .ge -2"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_2).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = nint .ge -999"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_999).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = nint .ge -1000"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_999).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = int .ge 1"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = int .ge -999"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_999).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).err_mismatch();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();

    let cddl_input = r#"thing = int .ge -1000"#;
    validate_cbor_bytes("thing", cddl_input, cbor::INT_0).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::INT_1T).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_999).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::NINT_1000).unwrap();
    validate_cbor_bytes("thing", cddl_input, cbor::TEXT_EMPTY).err_mismatch();
}

#[test]
fn cbor_control_cbor() {
    let cddl_input = r#"thing = bytes .cbor uint"#;
    validate_cbor_bytes("thing", cddl_input, cbor::CBOR_INT_23).unwrap();

    let cddl_input = r#"
        thing = bytes .cbor foo
        foo = uint
    "#;
    validate_cbor_bytes("thing", cddl_input, cbor::CBOR_INT_23).unwrap();

    let cddl_input = r#"
        thing = bytes .cbor foo<uint>
        foo<t> = t
    "#;
    validate_cbor_bytes("thing", cddl_input, cbor::CBOR_INT_23).unwrap();
}

#[test]
fn cbor_control_cbor_reports_nested_child_span() {
    use ciborium::value::Value;

    let cddl_input = r#"root = { payload: bytes .cbor { age: int } }"#;
    let nested = cbor_to_vec(&Value::Map(vec![(
        Value::Text("age".into()),
        Value::Text("old".into()),
    )]))
    .unwrap();
    let cbor_bytes = cbor_to_vec(&Value::Map(vec![(
        Value::Text("payload".into()),
        Value::Bytes(nested),
    )]))
    .unwrap();

    let err = validate_cbor_bytes("root", cddl_input, &cbor_bytes).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected int at $.payload.age bytes 15..19)"
    );
    assert_eq!(err.path().as_deref(), Some("$.payload.age"));
    assert_byte_spans(&err, &[(15, 19)]);
}

#[test]
fn cbor_control_cbor_reports_nested_root_span() {
    use ciborium::value::Value;

    let cddl_input = r#"thing = bytes .cbor uint"#;
    let nested = cbor_to_vec(&Value::Text("old".into())).unwrap();
    let cbor_bytes = cbor_to_vec(&Value::Bytes(nested)).unwrap();

    let err = validate_cbor_bytes("thing", cddl_input, &cbor_bytes).unwrap_err();
    assert_eq!(err.to_string(), "Mismatch(expected uint at bytes 1..5)");
    assert_eq!(err.path(), None);
    assert_byte_spans(&err, &[(1, 5)]);
}

#[test]
fn cbor_parse_error_reports_byte_offset() {
    let cddl_input = r#"thing = [int, int]"#;
    let err = validate_cbor_bytes("thing", cddl_input, b"\x82\x01").unwrap_err();
    assert_eq!(
        err.to_string(),
        "InputParse(unexpected end of CBOR input at bytes 2..2)"
    );
    // Structured accessors should work the same way they do for mismatches.
    assert_byte_spans(&err, &[(2, 2)]);
}

#[track_caller]
fn validate_cbor_tstr(name: &str, cddl: &str, input: &str) -> ValidateResult {
    let cbor_bytes = cbor_to_vec(&input).unwrap();
    validate_cbor_bytes(name, cddl, &cbor_bytes)
}

#[test]
fn cbor_control_regexp() {
    // Should match strings that look like integers with no leading zeroes.
    let cddl_input = r#" nolz = tstr .regexp "^(0|[1-9][0-9]*)$" "#;
    validate_cbor_tstr("nolz", cddl_input, "0").unwrap();
    validate_cbor_tstr("nolz", cddl_input, "1").unwrap();
    validate_cbor_tstr("nolz", cddl_input, "20").unwrap();
    validate_cbor_tstr("nolz", cddl_input, "23").unwrap();
    validate_cbor_tstr("nolz", cddl_input, "123").unwrap();
    validate_cbor_tstr("nolz", cddl_input, "01").err_mismatch();
    validate_cbor_tstr("nolz", cddl_input, "0a").err_mismatch();
    validate_cbor_tstr("nolz", cddl_input, "").err_mismatch();

    // Any string that starts with "A"
    let cddl_input = r#" pat = tstr .regexp "^A" "#;
    validate_cbor_tstr("pat", cddl_input, "A").unwrap();
    validate_cbor_tstr("pat", cddl_input, "ABC").unwrap();
    validate_cbor_tstr("pat", cddl_input, "AAA").unwrap();
    validate_cbor_tstr("pat", cddl_input, "ZA").err_mismatch();
    validate_cbor_tstr("pat", cddl_input, "").err_mismatch();

    // A string with "BB" anywhere inside.
    let cddl_input = r#" pat = tstr .regexp "BB" "#;
    validate_cbor_tstr("pat", cddl_input, "BB").unwrap();
    validate_cbor_tstr("pat", cddl_input, "ABCBBA").unwrap();
    validate_cbor_tstr("pat", cddl_input, "ABCBA").err_mismatch();

    // bad target node type (bstr)
    let cddl_input = r#" pat = bstr .regexp "CCC" "#;
    validate_cbor_tstr("pat", cddl_input, "CCC").err_structural();

    // bad argument node type (integer)
    let cddl_input = r#" pat = tstr .regexp 1234 "#;
    validate_cbor_tstr("pat", cddl_input, "1234").err_structural();

    // This is an example from RFC8610 2.2.2
    let cddl_input = r#" nai = tstr .regexp "[A-Za-z0-9]+@[A-Za-z0-9]+(\\.[A-Za-z0-9]+)+" "#;
    validate_cbor_tstr("nai", cddl_input, "N1@CH57HF.4Znqe0.dYJRN.igjf").unwrap();
}

#[test]
fn cbor_control_remaining() {
    validate_cbor_bytes("thing", r#"thing = int .and (1..5)"#, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", r#"thing = int .and (1..5)"#, cbor::INT_24).err_mismatch();

    validate_cbor_bytes(
        "thing",
        r#"thing = $msg .within [0..255, * any]  $msg /= [3, "ok"]"#,
        &cbor_to_vec(&vec![
            CborValue::Integer(Integer::from(3)),
            CborValue::Text("ok".into()),
        ])
        .unwrap(),
    )
    .unwrap();

    validate_cbor_bytes("thing", r#"thing = any .eq [1, 2]"#, cbor::ARRAY_12).unwrap();
    validate_cbor_bytes("thing", r#"thing = any .eq [1, 2]"#, cbor::ARRAY_123).err_mismatch();

    validate_cbor_bytes("thing", r#"thing = int .ne 1"#, cbor::INT_24).unwrap();
    validate_cbor_bytes("thing", r#"thing = int .ne 1"#, cbor::INT_1).err_mismatch();

    validate_cbor_bytes("thing", r#"thing = (int .gt 0) .default 1"#, cbor::INT_24).unwrap();
    validate_cbor_bytes("thing", r#"thing = (int .gt 0) .default 1"#, cbor::INT_1).err_mismatch();

    validate_cbor_bytes(
        "thing",
        r#"thing = uint .bits &(r: 2, w: 1, x: 0)"#,
        b"\x07",
    )
    .unwrap();
    validate_cbor_bytes(
        "thing",
        r#"thing = uint .bits &(r: 2, w: 1, x: 0)"#,
        b"\x08",
    )
    .err_mismatch();

    validate_cbor_bytes("thing", r#"thing = bytes .cborseq [1, 2]"#, b"\x42\x01\x02").unwrap();
    validate_cbor_bytes("thing", r#"thing = bytes .cborseq [1, 2]"#, b"\x42\x01\x03")
        .err_mismatch();
}

#[test]
fn cbor_hexfloat_literal() {
    let three = cbor_to_vec(&3.0f64).unwrap();
    let neg_four = cbor_to_vec(&-4.0f64).unwrap();

    validate_cbor_bytes("thing", r#"thing = 0x1.8p+1"#, &three).unwrap();
    validate_cbor_bytes("thing", r#"thing = -0x1.0p+2"#, &neg_four).unwrap();
    validate_cbor_bytes("thing", r#"thing = 0x1.8p+1"#, cbor::FLOAT_1_0).err_mismatch();
}

#[test]
fn cbor_undefined_sockets_are_empty_choices() {
    let empty_map = cbor_to_vec(&std::collections::BTreeMap::<String, u8>::new()).unwrap();

    validate_cbor_bytes("thing", r#"thing = int / $plug"#, cbor::INT_1).unwrap();
    validate_cbor_bytes("thing", r#"thing = $plug"#, cbor::INT_1).err_mismatch();

    validate_cbor_bytes("thing", r#"thing = { * $$plug }"#, &empty_map).unwrap();
    validate_cbor_bytes("thing", r#"thing = { $$plug }"#, &empty_map).err_mismatch();
}

#[test]
fn cbor_mismatch_reports_nested_map_path() {
    #[derive(Serialize)]
    struct Person<'a> {
        name: &'a str,
        age: &'a str,
    }

    #[derive(Serialize)]
    struct Root<'a> {
        person: Person<'a>,
    }

    let cddl_input = r#"root = { person: { name: tstr, age: int } }"#;
    let cbor_bytes = cbor_to_vec(&Root {
        person: Person {
            name: "Bob",
            age: "old",
        },
    })
    .unwrap();

    let err = validate_cbor_bytes("root", cddl_input, &cbor_bytes).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected int at $.person.age bytes 22..26)"
    );
    assert_eq!(err.path().as_deref(), Some("$.person.age"));
    assert_byte_spans(&err, &[(22, 26)]);
}

#[test]
fn cbor_mismatch_reports_missing_key_path() {
    #[derive(Serialize)]
    struct Person<'a> {
        name: &'a str,
    }

    #[derive(Serialize)]
    struct Root<'a> {
        person: Person<'a>,
    }

    let cddl_input = r#"root = { person: { name: tstr, age: int } }"#;
    let cbor_bytes = cbor_to_vec(&Root {
        person: Person { name: "Bob" },
    })
    .unwrap();

    let err = validate_cbor_bytes("root", cddl_input, &cbor_bytes).unwrap_err();
    assert_eq!(
        err.to_string(),
        r#"Mismatch(expected map{"age"} at $.person.age near bytes 8..18)"#
    );
    assert_eq!(err.path().as_deref(), Some("$.person.age"));
    assert_anchor_spans(&err, &[(8, 18)]);
}

#[test]
fn cbor_mismatch_reports_array_element_path() {
    use ciborium::value::Value;

    let cddl_input = r#"root = { people: [* { age: int, name: tstr }] }"#;
    let cbor_bytes = cbor_to_vec(&Value::Map(vec![(
        Value::Text("people".into()),
        Value::Array(vec![
            Value::Map(vec![
                (Value::Text("age".into()), Value::Integer(10.into())),
                (Value::Text("name".into()), Value::Text("Bob".into())),
            ]),
            Value::Map(vec![
                (Value::Text("age".into()), Value::Text("eleven".into())),
                (Value::Text("name".into()), Value::Text("Alice".into())),
            ]),
        ]),
    )]))
    .unwrap();
    let err = validate_cbor_bytes("root", cddl_input, &cbor_bytes).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Mismatch(expected shorter array at $.people[1] bytes 24..47)"
    );
    assert_eq!(err.path().as_deref(), Some("$.people[1]"));
    assert_byte_spans(&err, &[(24, 47)]);
}

#[test]
fn cbor_representation_integer_widths() {
    // CBOR major 0 with additional-info values.
    // 0x00..=0x17 encode 0..=23 directly; 0x18 1-byte follows; 0x19 2 bytes; etc.
    validate_cbor_bytes("thing", r#"thing = #0.0"#, b"\x00").unwrap();
    validate_cbor_bytes("thing", r#"thing = #0.23"#, cbor::INT_23).unwrap();
    validate_cbor_bytes("thing", r#"thing = #0.24"#, cbor::INT_24).unwrap();
    validate_cbor_bytes("thing", r#"thing = #0.25"#, cbor::INT_65535).unwrap();
    validate_cbor_bytes("thing", r#"thing = #0.26"#, cbor::INT_65536).unwrap();
    validate_cbor_bytes("thing", r#"thing = #0.27"#, cbor::INT_1T).unwrap();

    // Wrong additional-info should reject even for matching numeric type.
    validate_cbor_bytes("thing", r#"thing = #0.24"#, cbor::INT_23).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = #0.23"#, cbor::INT_24).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = #0.25"#, cbor::INT_24).err_mismatch();

    // Positive integers should never match nint representations.
    validate_cbor_bytes("thing", r#"thing = #1"#, cbor::INT_1).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = #0"#, cbor::NINT_1).err_mismatch();

    // Negative integer specific widths:
    // NINT_1 = 0x20 (-1) direct encoding
    // NINT_999 = 0x39 0x03 0xe6 (2-byte encoding)
    validate_cbor_bytes("thing", r#"thing = #1.0"#, cbor::NINT_1).unwrap();
    validate_cbor_bytes("thing", r#"thing = #1.25"#, cbor::NINT_999).unwrap();
    validate_cbor_bytes("thing", r#"thing = #1.0"#, cbor::NINT_999).err_mismatch();
}

#[test]
fn cbor_representation_length_selectors() {
    // #2.n (byte string with specific length encoding), #3.n (text), #4.n (array), #5.n (map)
    // BYTES_123 = 0x43 0x01 0x02 0x03 (length 3, direct encoding ai=3)
    validate_cbor_bytes("thing", r#"thing = #2.3"#, cbor::BYTES_123).unwrap();
    validate_cbor_bytes("thing", r#"thing = #2.4"#, cbor::BYTES_123).err_mismatch();

    // TEXT_IETF = 0x64 "IETF" (length 4, ai=4)
    validate_cbor_bytes("thing", r#"thing = #3.4"#, cbor::TEXT_IETF).unwrap();
    validate_cbor_bytes("thing", r#"thing = #3.3"#, cbor::TEXT_IETF).err_mismatch();

    // ARRAY_123 = 0x83 ... (length 3, ai=3)
    validate_cbor_bytes("thing", r#"thing = #4.3"#, cbor::ARRAY_123).unwrap();
    validate_cbor_bytes("thing", r#"thing = #4.2"#, cbor::ARRAY_123).err_mismatch();

    // Empty containers.
    validate_cbor_bytes("thing", r#"thing = #2.0"#, cbor::BYTES_EMPTY).unwrap();
    validate_cbor_bytes("thing", r#"thing = #3.0"#, cbor::TEXT_EMPTY).unwrap();
    validate_cbor_bytes("thing", r#"thing = #4.0"#, cbor::ARRAY_EMPTY).unwrap();

    // Type-mismatched majors.
    validate_cbor_bytes("thing", r#"thing = #2"#, cbor::TEXT_EMPTY).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = #3"#, cbor::BYTES_EMPTY).err_mismatch();
}

#[test]
fn cbor_representation_major_7_simples() {
    // Major 7 carries booleans, null, undefined, floats, and other simples.
    validate_cbor_bytes("thing", r#"thing = #7.20"#, cbor::BOOL_FALSE).unwrap();
    validate_cbor_bytes("thing", r#"thing = #7.21"#, cbor::BOOL_TRUE).unwrap();
    validate_cbor_bytes("thing", r#"thing = #7.22"#, cbor::NULL).unwrap();
    validate_cbor_bytes("thing", r#"thing = #7.23"#, cbor::UNDEFINED).unwrap();

    // Wrong additional info for simple values.
    validate_cbor_bytes("thing", r#"thing = #7.20"#, cbor::BOOL_TRUE).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = #7.21"#, cbor::BOOL_FALSE).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = #7.22"#, cbor::UNDEFINED).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = #7.23"#, cbor::NULL).err_mismatch();

    // #7 without ai should accept any simple/float/bool/null/undefined.
    validate_cbor_bytes("thing", r#"thing = #7"#, cbor::BOOL_TRUE).unwrap();
    validate_cbor_bytes("thing", r#"thing = #7"#, cbor::NULL).unwrap();
    validate_cbor_bytes("thing", r#"thing = #7"#, cbor::UNDEFINED).unwrap();
    validate_cbor_bytes("thing", r#"thing = #7"#, cbor::FLOAT_1_0).unwrap();

    // Float ai 25/26/27 identifies the actual encoded width.
    validate_cbor_bytes("thing", r#"thing = #7.25"#, cbor::FLOAT_0_0).unwrap();
    validate_cbor_bytes("thing", r#"thing = #7.26"#, cbor::FLOAT_1E5).unwrap();
    validate_cbor_bytes("thing", r#"thing = #7.27"#, cbor::FLOAT_1E300).unwrap();
    // 1e300 cannot be represented in f16 or f32.
    validate_cbor_bytes("thing", r#"thing = #7.25"#, cbor::FLOAT_1E300).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = #7.26"#, cbor::FLOAT_1E300).err_mismatch();
}

#[test]
fn cbor_representation_tag_major_6() {
    // #6 as a pure representation selector (not tagged-with-type syntax)
    // should match any tagged value; #6.n should restrict to that tag.
    let tagged_24 =
        cbor_to_vec(&CborValue::Tag(24, Box::new(CborValue::Bytes(vec![0x17])))).unwrap();
    let self_describe = cbor_to_vec(&CborValue::Tag(
        55799,
        Box::new(CborValue::Integer(1.into())),
    ))
    .unwrap();

    validate_cbor_bytes("thing", r#"thing = #6"#, &tagged_24).unwrap();
    validate_cbor_bytes("thing", r#"thing = #6.24"#, &tagged_24).unwrap();
    validate_cbor_bytes("thing", r#"thing = #6.55799"#, &self_describe).unwrap();

    // Wrong tag number fails.
    validate_cbor_bytes("thing", r#"thing = #6.55799"#, &tagged_24).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = #6"#, cbor::INT_1).err_mismatch();
}

#[test]
fn cbor_float_special_values_match_any_width() {
    // NaN and Infinity are representable in any float width; they should
    // validate against float16/float32 regardless of the encoded width.
    let nan_bytes = cbor_to_vec(&f64::NAN).unwrap();
    let pos_inf = cbor_to_vec(&f64::INFINITY).unwrap();
    let neg_inf = cbor_to_vec(&f64::NEG_INFINITY).unwrap();
    let zero = cbor_to_vec(&0.0f64).unwrap();
    let neg_zero = cbor_to_vec(&-0.0f64).unwrap();

    for cddl in [
        r#"thing = float16"#,
        r#"thing = float32"#,
        r#"thing = float64"#,
        r#"thing = float"#,
    ] {
        validate_cbor_bytes("thing", cddl, &nan_bytes).unwrap();
        validate_cbor_bytes("thing", cddl, &pos_inf).unwrap();
        validate_cbor_bytes("thing", cddl, &neg_inf).unwrap();
        validate_cbor_bytes("thing", cddl, &zero).unwrap();
        validate_cbor_bytes("thing", cddl, &neg_zero).unwrap();
    }
}

#[test]
fn cbor_undefined_in_structures() {
    // Undefined placed inside an array should match when the schema allows it.
    let arr_with_undef = cbor_to_vec(&vec![
        CborValue::Integer(Integer::from(1)),
        CborValue::Null, // placeholder; we'll patch below
    ])
    .unwrap();
    // Manually craft: array of 2 items (0x82), 1 (0x01), undefined (0xf7).
    let arr_with_undef = {
        let mut _unused = arr_with_undef;
        _unused.clear();
        _unused.extend_from_slice(b"\x82\x01\xf7");
        _unused
    };
    validate_cbor_bytes("thing", r#"thing = [int, undefined]"#, &arr_with_undef).unwrap();
    validate_cbor_bytes("thing", r#"thing = [int, int]"#, &arr_with_undef).err_mismatch();

    // Undefined accepted under `any`.
    validate_cbor_bytes("thing", r#"thing = any"#, cbor::UNDEFINED).unwrap();

    // Undefined in a choice.
    validate_cbor_bytes("thing", r#"thing = undefined / tstr"#, cbor::UNDEFINED).unwrap();
    validate_cbor_bytes("thing", r#"thing = undefined / tstr"#, cbor::TEXT_IETF).unwrap();

    // Undefined should be rejected by strict prelude types.
    validate_cbor_bytes("thing", r#"thing = int"#, cbor::UNDEFINED).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = bool"#, cbor::UNDEFINED).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = nil"#, cbor::UNDEFINED).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = tstr"#, cbor::UNDEFINED).err_mismatch();
    validate_cbor_bytes("thing", r#"thing = bstr"#, cbor::UNDEFINED).err_mismatch();

    // Optional key whose value is undefined.
    let map_with_undef = b"\xa1\x63\x6b\x65\x79\xf7"; // {"key": undefined}
    validate_cbor_bytes("thing", r#"thing = { key: undefined }"#, map_with_undef).unwrap();
}

#[test]
fn cbor_hexfloat_edge_cases() {
    // Negative exponent: 0x1.8 = 1.5; 1.5 * 2^-1 = 0.75
    let point_75 = cbor_to_vec(&0.75f64).unwrap();
    validate_cbor_bytes("thing", r#"thing = 0x1.8p-1"#, &point_75).unwrap();

    // No fractional part.
    let two = cbor_to_vec(&2.0f64).unwrap();
    validate_cbor_bytes("thing", r#"thing = 0x1p+1"#, &two).unwrap();

    // Multi-hex-digit whole part.
    let big = cbor_to_vec(&32.0f64).unwrap();
    validate_cbor_bytes("thing", r#"thing = 0x10p+1"#, &big).unwrap();

    // Zero exponent: 0x1.0p+0 = 1.0
    validate_cbor_bytes("thing", r#"thing = 0x1.0p+0"#, cbor::FLOAT_1_0).unwrap();

    // Uppercase P accepted.
    validate_cbor_bytes("thing", r#"thing = 0x1.0P+0"#, cbor::FLOAT_1_0).unwrap();
}

#[test]
fn cbor_trailing_data_error() {
    // `\x01\x02` is two successive one-byte CBOR items; the first parses fully
    // and the second is treated as trailing data for the single-item API.
    let err = validate_cbor_bytes("thing", r#"thing = int"#, b"\x01\x02").unwrap_err();
    assert!(
        matches!(err, ValidateError::InputParse { ref message, .. } if message.contains("trailing CBOR data")),
        "unexpected error: {:?}",
        err
    );
    // Trailing span covers the unconsumed tail.
    assert_byte_spans(&err, &[(1, 2)]);
}

#[test]
fn cbor_invalid_input_errors() {
    // Zero bytes — unexpected EOF at position 0.
    let err = validate_cbor_bytes("thing", r#"thing = int"#, b"").unwrap_err();
    assert!(matches!(err, ValidateError::InputParse { .. }));
    assert_byte_spans(&err, &[(0, 0)]);

    // Truncated array header: needed byte 2 but input was 2 bytes long.
    let err = validate_cbor_bytes("thing", r#"thing = [int, int]"#, b"\x82\x01").unwrap_err();
    assert_byte_spans(&err, &[(2, 2)]);

    // A bare `break` token is not valid at the top level; it sits at byte 0.
    let err = validate_cbor_bytes("thing", r#"thing = int"#, b"\xff").unwrap_err();
    assert!(
        matches!(err, ValidateError::InputParse { ref message, .. } if message.contains("break")),
        "unexpected error: {:?}",
        err
    );
    assert_byte_spans(&err, &[(0, 1)]);

    // Reserved additional-info (ai=28) is invalid CBOR syntax.
    let err = validate_cbor_bytes("thing", r#"thing = int"#, b"\x1c").unwrap_err();
    assert!(
        matches!(err, ValidateError::InputParse { ref message, .. } if message.contains("syntax")),
        "unexpected error: {:?}",
        err
    );
    assert_byte_spans(&err, &[(0, 1)]);

    // Invalid UTF-8 inside a text string: the span covers the whole text value.
    // 0x62 = text, length 2; then two bytes that aren't valid UTF-8.
    let err = validate_cbor_bytes("thing", r#"thing = tstr"#, b"\x62\xff\xff").unwrap_err();
    assert!(
        matches!(err, ValidateError::InputParse { ref message, .. } if message.contains("UTF-8")),
        "unexpected error: {:?}",
        err
    );
    assert_byte_spans(&err, &[(0, 3)]);
}

#[test]
fn cbor_byte_location_top_level_mismatches() {
    // Single-byte value at offset 0..1.
    let err = validate_cbor_bytes("thing", r#"thing = tstr"#, cbor::INT_1).unwrap_err();
    assert_byte_spans(&err, &[(0, 1)]);

    // Two-byte value (ai=24 prefix + data).
    let err = validate_cbor_bytes("thing", r#"thing = tstr"#, cbor::INT_24).unwrap_err();
    assert_byte_spans(&err, &[(0, 2)]);

    // Representation selector mismatch should also report a byte span.
    let err = validate_cbor_bytes("thing", r#"thing = #0.24"#, cbor::INT_23).unwrap_err();
    assert_byte_spans(&err, &[(0, 1)]);
}

#[test]
fn cbor_byte_location_nested_array() {
    // Schema: array of three ints; feed array with a non-int in the middle.
    // Bytes: 0x83 0x01 0x63 "foo" 0x02  => [1, "foo", 2]
    // offsets: 0: header(0x83), 1: 0x01, 2: 0x63 "foo" (4 bytes), 6: 0x02
    let bytes = b"\x83\x01\x63foo\x02";
    let err = validate_cbor_bytes("thing", r#"thing = [int, int, int]"#, bytes).unwrap_err();
    assert_eq!(err.path().as_deref(), Some("$[1]"));
    assert_byte_spans(&err, &[(2, 6)]);
}

#[test]
fn cbor_extension_incompatible_generics() {
    // Extending a rule that declares generic parameters with a mismatched
    // parameter list should surface as a generic error (or structural).
    let cddl = "foo<T> = T\nfoo<U, V> = U\nmain = foo";
    let result = validate_cbor_bytes("main", cddl, cbor::INT_1);
    assert!(result.is_err(), "expected error, got {:?}", result);
}

#[test]
fn cbor_duplicate_rule_is_structural() {
    // Two plain `=` rules with the same name are a duplicate definition.
    let cddl = "thing = int\nthing = tstr";
    let result = validate_cbor_bytes("thing", cddl, cbor::INT_1);
    assert!(
        matches!(result, Err(ValidateError::Structural(_))),
        "expected structural error, got {:?}",
        result
    );
}

#[test]
fn cbor_group_extension_accumulates_choices() {
    // `//=` should let additional group choices participate in validation.
    let cddl = r#"
        msg //= (tag: 1, value: int)
        msg //= (tag: 2, value: tstr)
        outer = { msg }
    "#;
    // {tag: 1, value: 7}
    let msg_int = cbor_to_vec(&CborValue::Map(vec![
        (CborValue::Text("tag".into()), CborValue::Integer(1.into())),
        (
            CborValue::Text("value".into()),
            CborValue::Integer(7.into()),
        ),
    ]))
    .unwrap();
    // {tag: 2, value: "ok"}
    let msg_tstr = cbor_to_vec(&CborValue::Map(vec![
        (CborValue::Text("tag".into()), CborValue::Integer(2.into())),
        (
            CborValue::Text("value".into()),
            CborValue::Text("ok".into()),
        ),
    ]))
    .unwrap();
    // {tag: 3, value: []} — not covered by either extension
    let msg_bad = cbor_to_vec(&CborValue::Map(vec![
        (CborValue::Text("tag".into()), CborValue::Integer(3.into())),
        (CborValue::Text("value".into()), CborValue::Array(vec![])),
    ]))
    .unwrap();

    validate_cbor_bytes("outer", cddl, &msg_int).unwrap();
    validate_cbor_bytes("outer", cddl, &msg_tstr).unwrap();
    validate_cbor_bytes("outer", cddl, &msg_bad).err_mismatch();
}
