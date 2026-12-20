use crate::{kotlin, python, rust, typescript, umbrella};
use module_files_domain::Kind;

pub fn is_input(path: &str) -> bool {
    Kind::locate(path).is_some()
}

pub fn check<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<String> {
    module_files_application::check(files, |kind, text| match kind {
        Kind::RustLibrary | Kind::RustModule => rust::read(text, kind == Kind::RustLibrary),
        Kind::Python => python::read(text).into_iter().collect(),
        Kind::Kotlin => kotlin::read(text).into_iter().collect(),
        Kind::TypeScript => typescript::read(text),
        Kind::CSdk | Kind::CRuntime | Kind::CppSdk | Kind::CppRuntime => {
            umbrella::read(kind, text).into_iter().collect()
        }
    })
}
