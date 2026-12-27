use adze_macro as adze;

#[adze::grammar("policy")]
mod policy {
    #[adze::language]
    pub struct Quota {
        #[adze::leaf(pattern = "[0-9]+", transform = |_: &str| 1u16, try_transform = |s| s.parse::<u16>())]
        count: u16,
    }
}

fn main() {}
