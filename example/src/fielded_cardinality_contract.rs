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

/// Both reductions accept a row, so a streaming constructor sees retained
/// carriers. The two decimal labels deliberately differ in their relation
/// to the declaration order. Neither label is a tuple index.
#[adze::grammar("fielded_numeric_labels")]
pub mod numeric_labels {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Row {
        Header(Header),
        Record(Record),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Header(pub Content);

    #[derive(Debug, PartialEq, Eq)]
    pub struct Record(pub Content);

    #[derive(Debug, PartialEq, Eq)]
    pub struct Content {
        #[adze::leaf(text = "[")]
        pub open: (),
        #[adze::field("0")]
        #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| s.parse::<u8>())]
        pub count: Option<u8>,
        #[adze::field("2")]
        pub tag: Option<Tag>,
        #[adze::leaf(text = "]")]
        pub close: (),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Tag {
        #[adze::leaf(pattern = "[a-z]+", transform = |s| s.to_owned())]
        pub name: String,
    }
}

/// A retained carrier surrounds each list. Converting either carrier as
/// one element can join distinct words and enlarge numeric error spans.
#[adze::grammar("fielded_streaming_lists")]
pub mod streaming_lists {
    use adze::Spanned;

    #[adze::language]
    #[derive(Debug)]
    pub enum Row {
        Header(Header),
        Record(Record),
    }

    #[derive(Debug)]
    pub struct Header(pub Content);

    #[derive(Debug)]
    pub struct Record(pub Content);

    #[derive(Debug)]
    pub struct Content {
        #[adze::leaf(text = "[")]
        pub open: (),
        #[adze::field("item")]
        #[adze::leaf(pattern = "[a-z]+", transform = |s| s.to_owned())]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub words: Spanned<Vec<Spanned<String>>>,
        #[adze::leaf(text = ":")]
        pub colon: (),
        #[adze::leaf(pattern = "[0-9]+", try_transform = |s| s.parse::<u8>())]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub numbers: Spanned<Vec<Spanned<u8>>>,
        #[adze::leaf(text = "]")]
        pub close: (),
    }
}

/// The two leaves consume different strings, but their generated token
/// kinds are both "_/[0-9]+/". Dispatch must use the selected wrapper.
#[adze::grammar("shared_leaf_kind")]
pub mod shared_kind {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Choice {
        Number {
            #[adze::field("value")]
            #[adze::leaf(pattern = "[0-9]+", try_transform = |s| s.parse::<u8>())]
            n: u8,
        },
        Marker {
            #[adze::field("value")]
            #[adze::leaf(text = "_/[0-9]+/", transform = |s| s.to_owned())]
            text: String,
        },
        // This separately ranked sequence cannot compete with a bare value.
        #[adze::prec_left(1)]
        Prefixed(
            #[adze::leaf(text = "!")] (),
            #[adze::leaf(text = "_/[0-9]+/")] (),
        ),
    }
}

/// The designated word must remain lexical even though its displayed
/// kind is also the literal accepted by Marker.
#[adze::grammar("shared_word")]
pub mod shared_word {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Choice {
        Id {
            #[adze::word]
            #[adze::leaf(pattern = "[a-z]+", transform = |s| s.to_owned())]
            value: String,
        },
        Marker {
            #[adze::leaf(text = "_/[a-z]+/", transform = |s| s.to_owned())]
            value: String,
        },
    }
}

/// The same regex with different conversions. A failed conversion of
/// the selected number must not fall through to the text alternative.
#[adze::grammar("shared_regex")]
pub mod shared_regex {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Choice {
        Number {
            #[adze::field("value")]
            #[adze::leaf(pattern = "[0-9]+", try_transform = |s| s.parse::<u8>())]
            n: u8,
        },
        Word {
            #[adze::field("value")]
            #[adze::leaf(pattern = "[0-9]+", transform = |s| s.to_owned())]
            word: String,
        },
        #[adze::prec_left(1)]
        Prefixed(
            #[adze::leaf(text = "!")] (),
            #[adze::leaf(pattern = "[0-9]+")] (),
        ),
    }
}

/// Single-field conversions can share a literal with separately ranked
/// owners that run after the choice. Their reductions never compete.
#[adze::grammar("shared_literal_roles")]
pub mod shared_literal {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Root {
        pub choice: Choice,
        pub low: Low,
        pub high: High,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum Choice {
        A {
            #[adze::leaf(text = "x")]
            value: (),
        },
        B {
            #[adze::leaf(text = "x")]
            value: (),
        },
    }

    #[adze::prec_left(1)]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Low {
        #[adze::leaf(text = "x")]
        pub token: (),
    }

    #[adze::prec_left(2)]
    #[derive(Debug, PartialEq, Eq)]
    pub struct High {
        #[adze::leaf(text = "x")]
        pub token: (),
    }
}

/// A named vector without a delimiter must preserve the same zero, one and
/// many item semantics as the delimited list above.
#[adze::grammar("undelimited_fielded_vector")]
pub mod undelimited {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct List {
        #[adze::leaf(text = "[")]
        pub open: (),
        #[adze::field("item")]
        pub items: Vec<Payload>,
        #[adze::leaf(text = "]")]
        pub close: (),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum Payload {
        Number(#[adze::leaf(pattern = "[0-9]+", try_transform = |value| value.parse::<u8>())] u8),
        Word(#[adze::leaf(pattern = "[a-z]+", transform = |value| value.to_owned())] String),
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
