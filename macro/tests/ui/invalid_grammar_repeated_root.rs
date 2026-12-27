use adze_macro as adze;

#[adze::grammar("policy")]
mod policy {
    #[adze::language]
    #[derive(Debug)]
    #[adze::language]
    pub enum Decision {
        #[adze::leaf(text = "go")]
        Go,
    }
}

fn main() {}
