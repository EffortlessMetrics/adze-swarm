use adze_macro as adze;

#[adze::grammar("policy")]
mod policy {
    pub struct Decision {
        #[adze::leaf(text = "go")]
        token: (),
    }
}

fn main() {}
