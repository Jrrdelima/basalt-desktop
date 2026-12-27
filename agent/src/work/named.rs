//! Which files of a folder a reply means when it writes a path.
use super::fs::{rel, resolve};
use std::collections::BTreeMap;
use std::path::Path;

/// How many paths one question may hold.
const MOST: usize = 500;

/// The files among `written` that are in the folder, each with its path in it. A path may be written with backslashes,
/// or whole from the root of the disk.
pub fn named(root: &Path, written: &[String]) -> BTreeMap<String, String> {
    let whole = |path: &str| Path::new(path).strip_prefix(root).ok().map(|inside| rel(root, inside));
    written
        .iter()
        .take(MOST)
        .filter_map(|text| {
            let path = whole(text).unwrap_or_else(|| text.replace('\\', "/"));
            let file = resolve(root, &path).ok().filter(|file| file.is_file())?;
            Some((text.clone(), rel(root, &file)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::named;

    #[test]
    fn only_files_of_the_folder_are_named() {
        let dir = tempfile::tempdir().unwrap();
        let root = basalt_common::realpath::real_path(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("src/ui")).unwrap();
        std::fs::write(root.join("src/ui/mod.rs"), "").unwrap();
        std::fs::write(dir.path().join("README.md"), "").unwrap();
        let whole = root.join("src").join("ui").join("mod.rs").to_string_lossy().into_owned();
        let ask = [
            "src/ui/mod.rs",
            r"src\ui\mod.rs",
            "./README.md",
            "src/ui",
            "src/none.rs",
            "../README.md",
            "/etc/hosts",
            "",
        ];
        let mut ask: Vec<String> = ask.map(String::from).to_vec();
        ask.push(whole.clone());
        let found = named(&root, &ask);
        let expected = [
            ("src/ui/mod.rs", "src/ui/mod.rs"),
            (r"src\ui\mod.rs", "src/ui/mod.rs"),
            ("./README.md", "README.md"),
            (whole.as_str(), "src/ui/mod.rs"),
        ];
        assert_eq!(found, expected.into_iter().map(|(a, b)| (a.to_owned(), b.to_owned())).collect());
    }
}
