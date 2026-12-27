use adze_macro as adze;

#[adze::grammar("policy")]
mod policy {
    #[adze::language]
    pub struct First {
        #[adze::leaf(text = "go")]
        token: (),
    }

    #[adze::language]
    pub enum Second {
        #[adze::leaf(text = "stop")]
        Stop,
    }
}

fn main() {}
