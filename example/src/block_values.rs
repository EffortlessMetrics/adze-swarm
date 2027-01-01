/// Blocks that end with a value, and names that cannot be keywords.
#[adze::grammar("block_values")]
pub mod grammar {
    /// `{ let a = 1; a + 2 }`
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Block {
        #[adze::leaf(text = "{")]
        _open: (),
        pub body: Option<Body>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    /// A block without statements is a form of its own. With one struct that
    /// holds a `Vec<Stmt>` that can be empty and an `Option<Expr>`, the parser
    /// would have to know at the first token whether a statement follows.
    #[derive(Debug, PartialEq)]
    pub enum Body {
        Value(Box<Expr>),
        Stmts(
            #[adze::repeat(non_empty = true)] Vec<Stmt>,
            Option<Box<Expr>>,
        ),
    }

    #[derive(Debug, PartialEq)]
    pub enum Stmt {
        Let(
            #[adze::leaf(text = "let")] (),
            Name,
            #[adze::leaf(text = "=")] (),
            Expr,
            #[adze::leaf(text = ";")] (),
        ),
        Expr(Expr, #[adze::leaf(text = ";")] ()),
    }

    #[derive(Debug, PartialEq)]
    pub enum Expr {
        #[adze::prec_right(1)]
        Lambda(
            #[adze::leaf(text = "|")] (),
            Name,
            #[adze::leaf(text = "|")] (),
            LambdaBody,
        ),
        #[adze::prec_left(2)]
        Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),
        Decimal(#[adze::leaf(pattern = r"\d+\.\d+")] f64),
        Number(
            #[adze::leaf(pattern = r"\d(?:_?\d)*", try_transform = |s| s.replace('_', "").parse::<i64>())]
             i64,
        ),
        Text(#[adze::leaf(pattern = r#""[^"\n]*""#)] String),
        Name(Name),
    }

    /// `|x| x + 1` holds the whole sum, so the level is needed here too.
    #[derive(Debug, PartialEq)]
    pub enum LambdaBody {
        #[adze::prec_right(1)]
        Value(Box<Expr>),
        Block(Box<Block>),
    }

    #[derive(Debug, PartialEq)]
    pub struct Name {
        #[adze::word]
        #[adze::leaf(pattern = r"[a-zA-Z_]\w*", try_transform = |s| super::name(s))]
        pub text: String,
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _space: (),
    }
}

fn name(text: &str) -> Result<String, String> {
    if text == "let" {
        return Err(format!("`{text}` is a keyword"));
    }
    Ok(text.to_owned())
}
