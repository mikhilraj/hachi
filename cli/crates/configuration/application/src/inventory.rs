//! Count each generated target's files once, keeping registry order.
use crate::SUBFOLDERS;

pub struct Inventory {
    pub registry: bool,
    pub generated: Vec<Target>,
    pub waiting: Vec<String>,
    pub later: Vec<String>,
}

pub struct Target {
    pub name: String,
    pub counts: [usize; SUBFOLDERS.len()],
    pub other: usize,
}

impl Target {
    pub fn count<'a>(name: &str, files: impl Iterator<Item = &'a str>) -> Self {
        let mut counts = [0; SUBFOLDERS.len()];
        let mut other = 0;
        for file in files {
            match file
                .split_once('/')
                .and_then(|(dir, _)| SUBFOLDERS.iter().position(|s| *s == dir))
            {
                Some(index) => counts[index] += 1,
                None => other += 1,
            }
        }
        Self {
            name: name.to_owned(),
            counts,
            other,
        }
    }
}
