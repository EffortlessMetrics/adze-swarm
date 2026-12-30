use adze_macro as adze;

#[adze::grammar("retry-policy")]
mod policy {
    #[adze::language]
    #[derive(Debug)]
    pub enum Decision {
        #[adze::leaf(text = "go")]
        Go,
    }
}

fn main() {}
