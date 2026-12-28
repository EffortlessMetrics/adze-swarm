// Compiled by the macro and linked to an independent Tree-sitter parser.
// Its definition is outside the annotated modules scanned by adze-tool.
#[adze::grammar("independent")]
pub mod independent {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct NativePair {
        #[adze::leaf(pattern = r"[0-9]+|solo")]
        pub left: String,
        #[adze::leaf(pattern = r"#[a-z]+")]
        pub comment: Option<String>,
        #[adze::leaf(pattern = r"[0-9]+")]
        pub right: Option<String>,
    }
}

#[adze::grammar("independent")]
pub mod indexed {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Pair(
        #[adze::leaf(text = "x")] pub String,
        #[adze::leaf(text = "y")] pub String,
    );
}

#[adze::grammar("independent")]
pub mod numbers {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Pair {
        pub left: Number,
        pub right: Number,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum Number {
        N(#[adze::leaf(pattern = r"[0-9]+", try_transform = |s| s.parse::<u8>())] u8),
    }
}

#[adze::grammar("independent")]
pub mod competing {
    #[adze::language]
    #[derive(Debug)]
    pub struct Pair {
        pub left: Choice,
    }

    #[derive(Debug)]
    pub enum Choice {
        Integer(#[adze::leaf(pattern = r"[0-9]+", try_transform = |s| super::count(s))] u8),
        Code(#[adze::leaf(pattern = r"[1-9]+", try_transform = |s| super::count(s))] u8),
    }
}

// The parser has a `source_file` rule of its own around the constructor.
#[adze::grammar("independent")]
pub mod named_like_the_root {
    #[adze::language]
    #[allow(non_camel_case_types)]
    #[derive(Debug, PartialEq, Eq)]
    pub enum source_file {
        #[adze::no_inline]
        Number {
            #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| s.parse::<u8>())]
            value: u8,
        },
    }
}

#[adze::grammar("independent")]
pub mod explicit_wrapper {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Value {
        Number {
            #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| super::count(s))]
            value: u8,
        },
    }
}
