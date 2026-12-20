//! Run only after the starter has learned subtraction.

use calc::grammar::{self, Expr};
use std::hint::black_box;
use std::time::Instant;

fn main() {
    let input = "9 - 2";
    let expected = Expr::Sub(Box::new(Expr::Number(9)), (), Box::new(Expr::Number(2)));
    assert!(grammar::parse("9 ~ 2").is_err(), "unexpected alias");
    for _ in 0..3 {
        assert_eq!(grammar::parse(input).expect("warmup failed"), expected);
    }

    let mut samples = [0; 30];
    for sample in &mut samples {
        let start = Instant::now();
        let result = black_box(grammar::parse(black_box(input)));
        *sample = start.elapsed().as_nanos();
        assert_eq!(result.expect("parse failed"), expected);
    }
    for sample in samples {
        println!("{sample}");
    }
}
