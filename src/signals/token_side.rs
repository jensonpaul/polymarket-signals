use std::fmt;

/// Which side of a binary market a token represents.
///
/// This must be stored explicitly when a market is set up — never inferred
/// from price or from which side currently looks like it's "winning".
/// A YES token trading at 4 cents and a NO token trading at 4 cents are
/// both "the losing side, ask extinguishing", but they resolve to opposite
/// real-world outcomes, and any code that confuses them will be correct
/// about the orderbook mechanics and wrong about everything that matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenSide {
    Yes,
    No,
}

impl TokenSide {
    pub fn opposite(self) -> Self {
        match self {
            TokenSide::Yes => TokenSide::No,
            TokenSide::No => TokenSide::Yes,
        }
    }
}

impl fmt::Display for TokenSide {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenSide::Yes => write!(f, "YES"),
            TokenSide::No => write!(f, "NO"),
        }
    }
}
