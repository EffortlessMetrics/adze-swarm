//! Compact generated acceptance fixtures for canonical field facts (#1061/#1165).
//!
//! The annotated Rust grammars here carry the shapes the shared semantic schema
//! must agree on, and the runtime acceptance test
//! (`runtime/tests/fielded_cardinality_generated.rs`) states independently
//! expected facts from the grammar surface. It never compares two consumers of
//! the same generator.
//!
//! `fielded_cardinality_contract` covers the shapes that already reach the
//! generated metadata path:
//!
//! - mandatorily present fields (`document.pair`, `document.content`,
//!   `document.list`, `pair.first`, `content.value`);
//! - an absent/present optional field (`pair.second`);
//! - a repeated field (`list.item`) parsed zero, one and several times;
//! - a same-named field whose target kind differs per alternative
//!   (`payload.value`);
//! - a field after a leading token/sequence (`pair.first` follows `"("`).
//!
//! `fielded_repeated_binding_contract` isolates one field bound twice in a
//! single alternative. The mandatory number and optional word share their
//! field name and keep distinct symbol identities.

#[adze::grammar("fielded_cardinality_contract")]
pub mod grammar {
    /// `document = pair content list`.
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Document {
        #[adze::field("pair")]
        pub pair: Pair,

        #[adze::field("content")]
        pub content: Content,

        #[adze::field("list")]
        pub list: List,
    }

    /// `pair = "(" <number> <word>? ")"`.
    #[derive(Debug, PartialEq, Eq)]
    pub struct Pair {
        #[adze::leaf(text = "(")]
        pub _open: (),

        #[adze::field("first")]
        #[adze::leaf(pattern = r"\d+", try_transform = |value| value.parse::<i32>())]
        pub first: i32,

        #[adze::field("second")]
        #[adze::leaf(pattern = r"[a-z]+", transform = |value| value.to_string())]
        pub second: Option<String>,

        #[adze::leaf(text = ")")]
        pub _close: (),
    }

    /// `content = "[" payload "]"`.
    #[derive(Debug, PartialEq, Eq)]
    pub struct Content {
        #[adze::leaf(text = "[")]
        pub _open: (),

        #[adze::field("value")]
        pub value: Payload,

        #[adze::leaf(text = "]")]
        pub _close: (),
    }

    /// `list = "{" (payload ("," payload)*)? "}"`.
    #[derive(Debug, PartialEq, Eq)]
    pub struct List {
        #[adze::leaf(text = "{")]
        pub _open: (),

        #[adze::field("item")]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub items: Vec<Payload>,

        #[adze::leaf(text = "}")]
        pub _close: (),
    }

    /// Same-named field `value`, different target kinds per alternative.
    #[derive(Debug, PartialEq, Eq)]
    pub enum Payload {
        Number {
            #[adze::field("value")]
            #[adze::leaf(pattern = r"\d+", try_transform = |value| value.parse::<i32>())]
            value: i32,
        },
        Word {
            #[adze::field("value")]
            #[adze::leaf(pattern = r"[a-z]+", transform = |value| value.to_string())]
            value: String,
        },
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}

/// One field bound twice in one alternative: mandatory number, optional word.
#[adze::grammar("fielded_repeated_binding_contract")]
pub mod repeated_binding {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Root {
        #[adze::leaf(text = "(")]
        pub _open: (),

        #[adze::field("item")]
        #[adze::leaf(pattern = r"\d+", try_transform = |value| value.parse::<i32>())]
        pub first: i32,

        #[adze::field("item")]
        #[adze::leaf(pattern = r"[a-z]+", transform = |value| value.to_string())]
        pub second: Option<String>,

        #[adze::leaf(text = ")")]
        pub _close: (),
    }
}

/// Both alternatives can reduce an empty input. Nonempty input must select
/// the corresponding list and conversion even with the same field name.
#[adze::grammar("fielded_list_alternatives")]
pub mod list_alternatives {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Root {
        Words {
            #[adze::field("value")]
            #[adze::leaf(pattern = "[a-z]+", transform = |s| s.to_owned())]
            #[adze::delimited(#[adze::leaf(text = ",")] ())]
            words: Vec<String>,
        },
        Numbers {
            #[adze::field("value")]
            #[adze::leaf(pattern = "[0-9]+", try_transform = |s| s.parse::<u8>())]
            #[adze::delimited(#[adze::leaf(text = ",")] ())]
            numbers: Vec<u8>,
        },
    }
}
