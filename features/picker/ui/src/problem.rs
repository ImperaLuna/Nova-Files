#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    NoSuchFile,
    CantOpen,
    CantSave,
    TooLong,
}

impl Problem {
    pub const fn label(self) -> &'static str {
        match self {
            Self::NoSuchFile => "No such file",
            Self::CantOpen => "Can't open folder",
            Self::CantSave => "Can't save here",
            Self::TooLong => "Name is too long",
        }
    }
}
