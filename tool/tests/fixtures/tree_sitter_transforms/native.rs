// Compiled by the macro and linked to an independent Tree-sitter parser.
// Its definition is outside the annotated modules scanned by adze-tool.
#[adze::grammar("independent")]
pub mod independent {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct NativePair {
        #[adze::leaf(pattern = r"[0-9]+|solo")]
        pub left: String,
        #[adze::leaf(pattern = r"[0-9]+")]
        pub right: Option<String>,
    }
}
