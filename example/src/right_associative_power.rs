#[adze::grammar("right_associative_power")]
pub mod grammar {
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub enum Expr {
        Number(#[adze::leaf(pattern = r"[0-9]+", try_transform = |s| s.parse::<i32>())] i32),

        #[adze::prec_right(1)]
        Pow(Box<Expr>, #[adze::leaf(text = "^")] (), Box<Expr>),
    }
}
