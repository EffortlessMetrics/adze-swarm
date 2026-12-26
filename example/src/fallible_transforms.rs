//! Generated fallible conversions on ordinary fields, unit items and user-defined types.

/// Custom domain type produced by a fallible leaf conversion.
#[derive(Debug, PartialEq, Eq)]
pub enum Unit {
    /// The `mm` unit token.
    Millimetres,
    /// The `cm` unit token.
    Centimetres,
}

fn parse_unit(text: &str) -> Result<Unit, String> {
    match text {
        "mm" => Ok(Unit::Millimetres),
        "cm" => Ok(Unit::Centimetres),
        other => Err(format!("unknown unit `{other}`")),
    }
}

#[adze::grammar("fallible_transforms")]
pub mod grammar {
    /// A labelled measurement such as `λ 12 mm`.
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub struct Measurement {
        /// Multibyte label token preceding the converted fields.
        #[adze::leaf(text = "λ")]
        pub label: String,
        /// Numeric amount; conversion overflows `i32` on long digit runs.
        #[adze::leaf(pattern = r"\d+", try_transform = |s| s.parse::<i32>())]
        pub value: i32,
        /// Unit converted through a custom fallible conversion.
        #[adze::leaf(pattern = r"[a-z]+", try_transform = |s| super::parse_unit(s))]
        pub unit: super::Unit,
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _ws: (),
    }
}

/// Container-level fallible transforms on grammar items without Rust fields.
#[adze::grammar("unit_transforms")]
pub mod units {
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Number of attempted conversions on the unit struct.
    pub static VERB_CALLS: AtomicUsize = AtomicUsize::new(0);
    /// Conversions on the rejecting variant.
    pub static QUESTION_CALLS: AtomicUsize = AtomicUsize::new(0);

    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Command {
        pub verb: Verb,
        pub mark: Mark,
    }

    #[derive(Debug, PartialEq, Eq)]
    #[adze::leaf(pattern = r"[a-z]+", try_transform = |text| {
        VERB_CALLS.fetch_add(1, Ordering::SeqCst);
        if text == "go" { Ok(()) } else { Err(format!("unknown verb {text}")) }
    })]
    pub struct Verb;

    #[derive(Debug, PartialEq, Eq)]
    pub enum Mark {
        #[adze::leaf(text = "!")]
        Bang,
        #[adze::leaf(text = "?", try_transform = |text| {
            QUESTION_CALLS.fetch_add(1, Ordering::SeqCst);
            Err::<(), _>(format!("forbidden mark {text}"))
        })]
        Question,
    }
}

/// Ordinary application type, distinct from `adze::WithLeaf`.
#[derive(Debug, PartialEq, Eq)]
pub struct WithLeaf<T>(pub T);

#[adze::grammar("fallible_hygiene")]
pub mod hygiene {
    use super::WithLeaf;

    // A call-site parameter named __adze_text would shadow this function.
    fn __adze_text() -> u16 {
        41
    }

    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub struct Entry {
        #[adze::leaf(
            pattern = r"[a-z]+",
            try_transform = |s| Ok::<_, String>(WithLeaf(s.to_owned()))
        )]
        pub name: WithLeaf<String>,
        #[adze::leaf(
            pattern = r"\d+",
            try_transform = |s| s.parse::<u8>().map(|n| u16::from(n) + __adze_text())
        )]
        pub count: u16,
    }
}

/// Primitive fields use their built-in conversion, without a user closure.
#[adze::grammar("primitive_values")]
pub mod primitive {
    #[derive(Debug, PartialEq)]
    #[adze::language]
    pub struct Entry {
        #[adze::leaf(text = "λ")]
        pub prefix: String,
        #[adze::leaf(pattern = r"[0-9]+")]
        pub count: u8,
        #[adze::leaf(pattern = r"[a-z]+")]
        pub enabled: bool,
    }
}

/// Unranked binary operations exercise the conflicted generated parser.
#[adze::grammar("primitive_binary")]
pub mod primitive_binary {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Binary(Box<Expr>, #[adze::leaf(text = "+")] String, Box<Expr>),
        Number(#[adze::leaf(pattern = r"\d+")] u8),
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}
