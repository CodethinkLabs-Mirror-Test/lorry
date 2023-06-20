pub mod gitlab;
pub mod local;

//TODO maybe this module can be merged with `downstream`?

#[derive(Copy, Clone, Debug)]
pub enum Protocol {
    Ssh,
    Http,
    Https,
}

impl Protocol {
    pub fn scheme_component(self) -> &'static str {
        match self {
            Protocol::Ssh => "ssh",
            Protocol::Http => "http",
            Protocol::Https => "https",
        }
    }
}

impl TryFrom<&str> for Protocol {
    type Error = &'static str; // TODO not sure if a string error type is appropriate.

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "ssh" => Ok(Protocol::Ssh),
            "http" => Ok(Protocol::Http),
            "https" => Ok(Protocol::Https),
            _ => Err("Bad protocol value (must be one of ssh,http,https)"),
        }
    }
}
