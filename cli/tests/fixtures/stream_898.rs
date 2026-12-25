//! Intentionally conflicted. The same file is used by the edited
//! downstream crate and the static CLI runner.
use std::sync::atomic::{AtomicUsize, Ordering};

pub static CALLS: AtomicUsize = AtomicUsize::new(0);

fn number(source: &str) -> Result<i32, String> {
    CALLS.fetch_add(1, Ordering::SeqCst);
    source.parse::<i32>().map_err(|e| e.to_string())
}

#[adze::grammar("stream")]
pub mod grammar {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Binary(
            Box<Expr>,
            #[adze::leaf(pattern = r"[-+*/]")] String,
            Box<Expr>,
        ),
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |s| super::number(s))] i32),
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _space: (),
    }
}
