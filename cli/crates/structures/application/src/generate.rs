use structures_domain::maps::{Page, Snapshot, Target};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub trait Maps {
    fn snapshot(&self) -> Result<Snapshot>;
    fn markdown(&self, target: &Target) -> Page;
    fn readme(&self, view: &Snapshot) -> Page;
    fn index(&self, view: &Snapshot) -> Page;
    fn explorer(&self, view: &Snapshot) -> Result<Page>;
    fn current(&self, page: &Page) -> Result<bool>;
    fn publish(&self, page: &Page) -> Result<()>;
}

pub struct Report {
    pub pages: usize,
    pub paths: usize,
    pub changed: Vec<(String, usize)>,
}

pub fn render(maps: &impl Maps, view: &Snapshot) -> Result<Vec<Page>> {
    let mut pages = view
        .targets
        .iter()
        .map(|target| maps.markdown(target))
        .collect::<Vec<_>>();
    pages.push(maps.readme(view));
    pages.push(maps.index(view));
    pages.push(maps.explorer(view)?);
    Ok(pages)
}

/// Prepare every candidate and check destinations before replacing files.
/// A verification run does no writes; unchanged pages keep their timestamps.
pub fn generate(maps: &impl Maps, check: bool) -> Result<Report> {
    let view = maps.snapshot()?;
    let pages = render(maps, &view)?;
    let mut changed = Vec::new();
    for page in &pages {
        if !maps.current(page)? {
            changed.push(page);
        }
    }
    if !check {
        for page in &changed {
            maps.publish(page)?;
        }
    }
    Ok(Report {
        pages: pages.len(),
        paths: view.total(),
        changed: changed
            .iter()
            .map(|p| (p.name.clone(), p.contents.len()))
            .collect(),
    })
}
