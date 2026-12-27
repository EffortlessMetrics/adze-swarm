//! Roundtrip and error-path tests for `BinaryFormat::deserialize`.
//!
//! Byte fixtures are laid out exactly as `BinarySerializer` writes them:
//! `u16` node-type id, `u8` flags, optional `u16` field id, `u32` start
//! byte, `u32` end byte, `u16` child count, then children recursively
//! (all integers little-endian). A child count of 65,535 is followed by the
//! actual count in 32 bits.

#![cfg(feature = "serialization")]

use adze::serialization::{BinaryDecodeError, BinaryFormat};

const FLAG_NAMED: u8 = 0x01;
const FLAG_ERROR: u8 = 0x02;
const FLAG_MISSING: u8 = 0x04;
const FLAG_HAS_FIELD: u8 = 0x08;

fn encode_node(
    type_id: u16,
    flags: u8,
    field_id: Option<u16>,
    start: u32,
    end: u32,
    children: &[Vec<u8>],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&type_id.to_le_bytes());
    out.push(flags);
    if flags & FLAG_HAS_FIELD != 0 {
        out.extend_from_slice(&field_id.expect("field flag requires id").to_le_bytes());
    }
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&end.to_le_bytes());
    out.extend_from_slice(&(children.len() as u16).to_le_bytes());
    for child in children {
        out.extend_from_slice(child);
    }
    out
}

/// Field fixture differs by backend: the pure-Rust encoder writes the raw
/// language field id and never populates `field_names`, while the
/// tree-sitter encoder interns field names into `field_names`.
#[cfg(feature = "pure-rust")]
fn field_fixture() -> (Vec<String>, u16, &'static str) {
    (Vec::new(), 3, "field_3")
}

#[cfg(not(feature = "pure-rust"))]
fn field_fixture() -> (Vec<String>, u16, &'static str) {
    (vec!["name".to_string()], 0, "name")
}

fn sample_format() -> BinaryFormat {
    let (field_names, field_id, _) = field_fixture();
    let leaf = encode_node(1, FLAG_NAMED | FLAG_HAS_FIELD, Some(field_id), 0, 3, &[]);
    let error_leaf = encode_node(2, FLAG_ERROR | FLAG_MISSING, None, 4, 7, &[]);
    let root = encode_node(0, FLAG_NAMED, None, 0, 7, &[leaf, error_leaf]);
    BinaryFormat {
        node_types: vec![
            "program".to_string(),
            "identifier".to_string(),
            "ERROR".to_string(),
        ],
        field_names,
        tree_data: root,
    }
}

#[test]
fn binary_deserialize_roundtrips_nested_tree() {
    let (_, _, expected_field) = field_fixture();
    let decoded = sample_format().deserialize().expect("valid format decodes");

    assert_eq!(decoded.kind, "program");
    assert!(decoded.is_named);
    assert!(!decoded.is_error);
    assert!(!decoded.is_missing);
    assert_eq!(decoded.field_name, None);
    assert_eq!((decoded.start_byte, decoded.end_byte), (0, 7));
    // Row/column positions and leaf text are not stored in the binary
    // format, so the decoder must not fabricate them.
    assert_eq!(decoded.start_position, (0, 0));
    assert_eq!(decoded.end_position, (0, 0));
    assert_eq!(decoded.text, None);
    assert_eq!(decoded.children.len(), 2);

    let leaf = &decoded.children[0];
    assert_eq!(leaf.kind, "identifier");
    assert!(leaf.is_named);
    assert_eq!(leaf.field_name.as_deref(), Some(expected_field));
    assert_eq!((leaf.start_byte, leaf.end_byte), (0, 3));

    let error_leaf = &decoded.children[1];
    assert_eq!(error_leaf.kind, "ERROR");
    assert!(!error_leaf.is_named);
    assert!(error_leaf.is_error);
    assert!(error_leaf.is_missing);
    assert_eq!((error_leaf.start_byte, error_leaf.end_byte), (4, 7));
}

#[test]
fn binary_deserialize_rejects_empty_input() {
    let format = BinaryFormat {
        node_types: vec!["program".to_string()],
        field_names: Vec::new(),
        tree_data: Vec::new(),
    };
    assert_eq!(
        format.deserialize().unwrap_err(),
        BinaryDecodeError::EmptyInput
    );
}

#[test]
fn binary_deserialize_rejects_truncated_input() {
    let mut format = sample_format();
    format.tree_data.truncate(format.tree_data.len() - 1);
    assert!(matches!(
        format.deserialize(),
        Err(BinaryDecodeError::Truncated { .. })
    ));
}

#[test]
fn binary_deserialize_rejects_unknown_node_type() {
    let format = BinaryFormat {
        node_types: vec!["program".to_string()],
        field_names: Vec::new(),
        tree_data: encode_node(9, FLAG_NAMED, None, 0, 0, &[]),
    };
    assert_eq!(
        format.deserialize().unwrap_err(),
        BinaryDecodeError::UnknownNodeType(9)
    );
}

#[cfg(not(feature = "pure-rust"))]
#[test]
fn binary_deserialize_rejects_unknown_field_name() {
    let format = BinaryFormat {
        node_types: vec!["program".to_string()],
        field_names: Vec::new(),
        tree_data: encode_node(0, FLAG_NAMED | FLAG_HAS_FIELD, Some(4), 0, 0, &[]),
    };
    assert_eq!(
        format.deserialize().unwrap_err(),
        BinaryDecodeError::UnknownFieldName(4)
    );
}

#[test]
fn binary_deserialize_rejects_unknown_flags() {
    let format = BinaryFormat {
        node_types: vec!["program".to_string()],
        field_names: Vec::new(),
        tree_data: encode_node(0, 0x80, None, 0, 0, &[]),
    };
    assert_eq!(
        format.deserialize().unwrap_err(),
        BinaryDecodeError::UnknownFlags(0x80)
    );
}

#[test]
fn binary_deserialize_decodes_deeply_nested_tree() {
    let mut data = encode_node(0, FLAG_NAMED, None, 0, 0, &[]);
    for _ in 0..1100 {
        data = encode_node(0, FLAG_NAMED, None, 0, 0, &[data]);
    }
    let format = BinaryFormat {
        node_types: vec!["program".to_string()],
        field_names: Vec::new(),
        tree_data: data,
    };
    let decoded = format.deserialize().expect("deep tree decodes");
    // Walk iteratively so the test itself does not rely on recursion.
    let mut depth = 0;
    let mut current = &decoded;
    while let Some(child) = current.children.first() {
        depth += 1;
        current = child;
    }
    assert_eq!(depth, 1100);
    assert!(current.children.is_empty());
}

#[test]
fn binary_deserialize_rejects_invalid_byte_range() {
    let format = BinaryFormat {
        node_types: vec!["program".to_string()],
        field_names: Vec::new(),
        tree_data: encode_node(0, FLAG_NAMED, None, 10, 2, &[]),
    };
    assert_eq!(
        format.deserialize().unwrap_err(),
        BinaryDecodeError::InvalidByteRange { start: 10, end: 2 }
    );
}

#[test]
fn binary_deserialize_rejects_excessive_depth() {
    // One level past the decoder cap: the payload must be rejected, not
    // decoded into a tree whose recursive drop overflows the stack.
    let mut data = encode_node(0, FLAG_NAMED, None, 0, 0, &[]);
    for _ in 0..4096 {
        data = encode_node(0, FLAG_NAMED, None, 0, 0, &[data]);
    }
    let format = BinaryFormat {
        node_types: vec!["program".to_string()],
        field_names: Vec::new(),
        tree_data: data,
    };
    assert_eq!(
        format.deserialize().unwrap_err(),
        BinaryDecodeError::DepthLimitExceeded(4096)
    );
}

#[test]
fn binary_deserialize_rejects_trailing_bytes() {
    let mut format = sample_format();
    format.tree_data.push(0xFF);
    assert_eq!(
        format.deserialize().unwrap_err(),
        BinaryDecodeError::TrailingBytes(1)
    );
}
