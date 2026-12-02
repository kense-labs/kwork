//! Direct project-directory I/O for the local IDE file explorer.

use std::{
    io,
    path::{Component, Path, PathBuf},
};

use cap_std::{
    ambient_authority,
    fs::{Dir, OpenOptions},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EntryKind {
    File,
    Directory,
}

#[derive(Debug)]
pub(crate) struct ProjectEntry {
    pub(crate) path: PathBuf,
    pub(crate) label: String,
    pub(crate) kind: EntryKind,
}

fn project_directory(root: &Path, relative: &Path) -> io::Result<Dir> {
    if !relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a project-relative folder",
        ));
    }
    let root = Dir::open_ambient_dir(root, ambient_authority())?;
    if relative.as_os_str().is_empty() {
        Ok(root)
    } else {
        root.open_dir(relative)
    }
}

pub(crate) fn read_directory(
    root: &Path,
    relative: &Path,
    show_hidden: bool,
) -> io::Result<Vec<ProjectEntry>> {
    let folder = project_directory(root, relative)?;
    let mut items = Vec::new();
    for entry in folder.entries()? {
        let entry = entry?;
        let name = entry.file_name();
        let label = name.to_string_lossy();
        if label == ".git" || (!show_hidden && label.starts_with('.')) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let kind = if file_type.is_dir() {
            EntryKind::Directory
        } else if file_type.is_file()
            || (file_type.is_symlink()
                && folder
                    .metadata(&name)
                    .is_ok_and(|metadata| metadata.is_file()))
        {
            EntryKind::File
        } else {
            continue;
        };
        items.push(ProjectEntry {
            path: relative.join(&name),
            label: label.into_owned(),
            kind,
        });
    }
    items.sort_by_cached_key(|entry| {
        (
            entry.kind == EntryKind::File,
            entry.label.to_lowercase(),
            entry.path.clone(),
        )
    });
    Ok(items)
}

pub(crate) fn create_entry(
    root: &Path,
    parent: &Path,
    name: &str,
    kind: EntryKind,
) -> io::Result<PathBuf> {
    let path = entry_name(name)?;
    let directory = project_directory(root, parent)?;
    match kind {
        EntryKind::File => {
            drop(directory.open_with(path, OpenOptions::new().write(true).create_new(true))?)
        }
        EntryKind::Directory => directory.create_dir(path)?,
    }
    Ok(parent.join(path))
}

fn entry_name(name: &str) -> io::Result<&Path> {
    let path = Path::new(name);
    // Parse exactly one native file name, including the original whitespace.
    if name.eq_ignore_ascii_case(".git")
        || !matches!(path.components().next(), Some(Component::Normal(part)) if part == path.as_os_str())
        || path.components().count() != 1
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Enter one file or folder name",
        ));
    }
    Ok(path)
}

pub(crate) const CAN_RENAME: bool = cfg!(any(target_os = "linux", target_os = "macos"));

pub(crate) fn rename_entry(root: &Path, old: &Path, name: &str) -> io::Result<PathBuf> {
    let new_name = entry_name(name)?;
    let parent = old.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let old_name = old.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    if old_name.eq_ignore_ascii_case(".git") {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let directory = project_directory(root, parent)?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        rustix::fs::renameat_with(
            &directory,
            old_name,
            &directory,
            new_name,
            rustix::fs::RenameFlags::NOREPLACE,
        )?;
        Ok(parent.join(new_name))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (directory, new_name);
        Err(io::ErrorKind::Unsupported.into())
    }
}

pub(crate) fn relocated(path: &Path, old: &Path, new: &Path) -> Option<PathBuf> {
    let suffix = path.strip_prefix(old).ok()?;
    Some(if suffix.as_os_str().is_empty() {
        new.to_owned()
    } else {
        new.join(suffix)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_project_entries_are_created_without_overwriting() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let deep = Path::new("modules/one/two/three/four/five");
        std::fs::create_dir_all(root.join(deep))?;
        let folder = create_entry(root, deep, "新增 目录", EntryKind::Directory)?;
        let file = create_entry(root, &folder, "入口.k", EntryKind::File)?;
        std::fs::write(root.join(&file), "fn main() {}")?;
        assert_eq!(
            create_entry(root, &folder, "入口.k", EntryKind::File)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists,
        );
        assert_eq!(std::fs::read_to_string(root.join(&file))?, "fn main() {}");
        assert_eq!(read_directory(root, &folder, false)?[0].path, file);
        assert!(create_entry(root, deep, "../other.k", EntryKind::File).is_err());
        assert!(create_entry(root, deep, ".git", EntryKind::Directory).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_project_link_cannot_create_an_entry_outside_the_root() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        std::os::unix::fs::symlink(outside.path(), root.path().join("link"))?;
        assert!(
            create_entry(root.path(), Path::new("link"), "outside.k", EntryKind::File).is_err()
        );
        assert!(!outside.path().join("outside.k").exists());
        assert!(read_directory(root.path(), Path::new("link"), false).is_err());
        if CAN_RENAME {
            std::fs::write(outside.path().join("original.k"), "outside")?;
            assert!(rename_entry(root.path(), Path::new("link/original.k"), "renamed.k").is_err());
            assert!(outside.path().join("original.k").is_file());
        }
        Ok(())
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn project_rename_keeps_nested_files_and_refuses_overwrites() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let root = root.path();
        std::fs::create_dir_all(root.join("src/module/deep"))?;
        std::fs::write(root.join("src/module/deep/Main.k"), "original")?;
        std::fs::write(root.join("src/module/deep/existing.k"), "existing")?;
        let original = Path::new("src/module/deep/Main.k");
        assert_eq!(
            rename_entry(root, original, "existing.k")
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(rename_entry(root, original, "../Main.k").is_err());
        assert!(rename_entry(root, original, ".GiT").is_err());
        let file = rename_entry(root, original, "main.k")?;
        assert_eq!(file, Path::new("src/module/deep/main.k"));
        assert!(
            read_directory(root, file.parent().unwrap(), false)?
                .iter()
                .any(|entry| entry.label == "main.k")
        );
        let folder = rename_entry(root, Path::new("src/module"), "目录")?;
        assert_eq!(folder, Path::new("src/目录"));
        assert_eq!(
            std::fs::read_to_string(root.join(&folder).join("deep/main.k"))?,
            "original"
        );
        assert_eq!(
            std::fs::read_to_string(root.join(&folder).join("deep/existing.k"))?,
            "existing"
        );
        assert!(!root.join("src/module").exists());
        Ok(())
    }
}
