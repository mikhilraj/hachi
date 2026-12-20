//! One ordered group of findings from a configuration check.
#[derive(Default, Debug, Eq, PartialEq)]
pub struct Report {
    pub name: String,
    pub summary: String,
    pub failures: Vec<String>,
    pub pending: Vec<String>,
    pub notes: Vec<String>,
    pub findings: Vec<String>,
}
impl Report {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            ..Self::default()
        }
    }
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }
}
