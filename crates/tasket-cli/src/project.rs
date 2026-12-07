//! What a directory's project is called: the name of its git root, else of the
//! directory itself. Tasks and agents carry that name, and the server's projects table
//! is keyed by it.

use std::path::Path;

pub(crate) fn project_of(dir: &Path) -> Option<String> {
    let root = dir
        .ancestors()
        .find(|ancestor| ancestor.join(".git").exists())
        .unwrap_or(dir);
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::project_of;

    #[test]
    fn the_git_root_names_the_project() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("shop-web");
        let deep = repo.join("src/components");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::create_dir(repo.join(".git")).unwrap();
        assert_eq!(project_of(&deep).as_deref(), Some("shop-web"));
        let loose = tmp.path().join("notes");
        std::fs::create_dir(&loose).unwrap();
        assert_eq!(project_of(&loose).as_deref(), Some("notes"));
    }
}
