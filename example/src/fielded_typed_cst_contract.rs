#[adze::grammar("fielded_typed_cst_contract")]
pub mod grammar {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Pair {
        #[adze::field("left")]
        #[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<i32>())]
        pub left: i32,

        #[adze::field("right")]
        #[adze::leaf(text = "+")]
        pub right: (),
    }
}
