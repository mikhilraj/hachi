/// A boundary violation within the source file being inspected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// Source line, starting at one.
    pub line: usize,
    pub message: String,
}
