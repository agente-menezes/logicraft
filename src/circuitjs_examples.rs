//! Catalog of the example circuits installed with CircuitJS1.
//!
//! `setuplist.txt` beside the `circuits` folder gives each example a title
//! and a menu path. Lines starting with `+` open a submenu, `-` closes one
//! and `#` is a comment. A leading `>` marks the circuit shown at startup.
use crate::digital_examples::{Catalog, Entry, Library};
use std::path::{Path, PathBuf};

const UNSUPPORTED: &str = "Unsupported component";

pub(crate) fn discover() -> Option<Catalog> {
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("CIRCUITJS_EXAMPLES") {
        candidates.push(PathBuf::from(path));
    }
    #[cfg(target_os = "macos")]
    candidates.push(PathBuf::from("/Applications/CircuitJS1.app"));
    candidates.into_iter().find_map(|path| catalog(&path).ok())
}

/// Lists the examples that import with every component supported. `folder`
/// is the `circuits` folder, the folder that holds it, or the application.
pub(crate) fn catalog(folder: &Path) -> Result<Catalog, String> {
    let root = [
        "",
        "circuits",
        "circuitjs1/circuits",
        "war/circuitjs1/circuits",
        "Contents/Resources/app/war/circuitjs1/circuits",
    ]
    .into_iter()
    .map(|inner| folder.join(inner))
    .find(|path| path.ends_with("circuits") && path.is_dir())
    .ok_or("Choose the CircuitJS1 application or its circuits folder.")?
    .canonicalize()
    .map_err(|error| error.to_string())?;
    let listed = root
        .parent()
        .and_then(|parent| std::fs::read_to_string(parent.join("setuplist.txt")).ok())
        .map(|list| menu(&list))
        .filter(|entries| !entries.is_empty());
    // A folder without the menu file lists its files by name.
    let listed = match listed {
        Some(listed) => listed,
        None => {
            let mut files: Vec<String> = std::fs::read_dir(&root)
                .map_err(|error| error.to_string())?
                .flatten()
                .filter_map(|item| item.file_name().into_string().ok())
                .filter(|name| name.ends_with(".txt"))
                .collect();
            files.sort();
            files
                .into_iter()
                .map(|file| {
                    let title = file.trim_end_matches(".txt").to_owned();
                    (file, title, "General".to_owned())
                })
                .collect()
        }
    };
    let entries: Vec<Entry> = listed
        .into_iter()
        .filter_map(|(file, title, category)| {
            let path = root.join(&file);
            let text = std::fs::read_to_string(&path).ok()?;
            let (_, report) = crate::import::circuitjs::parse(&text).ok()?;
            if report.lines().iter().any(|line| line.starts_with(UNSUPPORTED)) {
                return None;
            }
            Some(Entry {
                search: format!("{file} {title} {category}").to_lowercase(),
                path,
                title: title.clone(),
                display_title: title,
                display_category: category.clone(),
                category,
                state_machine: false,
            })
        })
        .collect();
    if entries.is_empty() {
        return Err("This folder contains no CircuitJS1 text circuits that can be imported.".into());
    }
    Ok(Catalog {
        library: Library::CircuitJs,
        root,
        entries,
    })
}

/// File name, title and menu path of each example in a menu file.
fn menu(list: &str) -> Vec<(String, String, String)> {
    let mut path: Vec<&str> = Vec::new();
    let mut entries = Vec::new();
    for line in list.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('+') {
            path.push(name.trim());
        } else if line.starts_with('-') {
            path.pop();
        } else if !line.is_empty() && !line.starts_with('#') {
            let line = line.trim_start_matches('>');
            let Some((file, title)) = line.split_once(' ') else {
                continue;
            };
            let category = if path.is_empty() {
                "General".to_owned()
            } else {
                path.join(" / ")
            };
            entries.push((file.to_owned(), title.trim().to_owned(), category));
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_file_gives_titles_and_nested_categories() {
        let list = "# comment\n+Basics\nohms.txt Ohm's Law\n>lrc.txt LRC Circuit\n+Deep\n\
                    x.txt Inner one\n-\n-\nlast.txt Top level";
        assert_eq!(
            menu(list),
            [
                ("ohms.txt".into(), "Ohm's Law".into(), "Basics".into()),
                ("lrc.txt".into(), "LRC Circuit".into(), "Basics".into()),
                ("x.txt".into(), "Inner one".into(), "Basics / Deep".into()),
                ("last.txt".into(), "Top level".into(), "General".into()),
            ]
        );
    }

    #[test]
    fn installed_examples_are_listed_under_their_menu_titles() {
        let Some(folder) = std::env::var_os("CIRCUITJS_EXAMPLES") else {
            return;
        };
        let started = std::time::Instant::now();
        let catalog = catalog(Path::new(&folder)).unwrap();
        eprintln!("{} examples in {:?}", catalog.entries.len(), started.elapsed());
        assert!(catalog.entries.len() > 200);
        assert!(catalog.entries.iter().any(|entry| entry.display_title == "Ohm's Law"));
        for index in 0..catalog.entries.len() {
            catalog.load(index).unwrap();
        }
    }

    #[test]
    fn catalog_lists_importable_circuits_and_reports_what_an_import_changed() {
        let folder = tempfile::tempdir().unwrap();
        let circuits = folder.path().join("circuits");
        std::fs::create_dir(&circuits).unwrap();
        let header = "$ 1 5.0E-6 10 50 5.0\n";
        std::fs::write(circuits.join("ohms.txt"), format!("{header}r 0 0 64 0 0 100\n")).unwrap();
        // A diac imports with a note. A phase comparator is unsupported.
        std::fs::write(circuits.join("diac.txt"), format!("{header}203 0 0 64 0 0 500 1e8 30 0.01\n"))
            .unwrap();
        std::fs::write(circuits.join("pll.txt"), format!("{header}161 0 0 32 0 0\n")).unwrap();
        std::fs::write(
            folder.path().join("setuplist.txt"),
            "# list\n+Basics\nohms.txt Ohm's Law\ndiac.txt Diac\npll.txt Phase comparator\n\
             missing.txt Missing\n-\n",
        )
        .unwrap();
        // The folder that holds `circuits` and the folder itself both work.
        for chosen in [folder.path().to_owned(), circuits.clone()] {
            let catalog = catalog(&chosen).unwrap();
            assert_eq!(catalog.library, Library::CircuitJs);
            let titles: Vec<&str> = catalog
                .entries
                .iter()
                .map(|entry| entry.display_title.as_str())
                .collect();
            assert_eq!(titles, ["Ohm's Law", "Diac"]);
            assert_eq!(catalog.entries[0].section(), "Basics");
            let (circuit, report) = catalog.load(1).unwrap();
            assert!(circuit.analog.is_some());
            assert_eq!(report.lines().len(), 1);
        }
        assert!(catalog(&circuits.join("ohms.txt")).is_err());
    }
}
