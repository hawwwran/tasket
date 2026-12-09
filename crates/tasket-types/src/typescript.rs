//! The browser extension's TypeScript types, generated from the types here, in
//! `extension/src/api`. The test fails when those are out of date;
//! `TASKET_WRITE_TS=1 cargo test -p tasket-types typescript` writes them. That folder
//! holds generated files only: writing replaces every `.ts` file in it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use ts_rs::{Config, TS};

use crate::*;

/// The types the extension sends and reads; the ones they hold come along.
fn export(cfg: &Config) {
    macro_rules! export_all {
        ($($root:ty),+ $(,)?) => {
            $(<$root as TS>::export_all(cfg).unwrap();)+
        };
    }
    export_all!(
        ApiError,
        Health,
        PairRequest,
        PairReply,
        AgentView,
        Project,
        NewProject,
        ProjectPatch,
        NewTask,
        NewComment,
        TaskDetail,
        Inbox,
        Event,
    );
}

#[test]
fn the_extension_has_the_current_types() {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extension/src/api");
    let scratch = tempfile::tempdir().unwrap();
    // Ids and times are i64, which JSON.parse gives as a number, not a bigint.
    let cfg = Config::new()
        .with_large_int("number")
        .with_out_dir(scratch.path());
    export(&cfg);
    let fresh = typescript_files(scratch.path());
    if std::env::var("TASKET_WRITE_TS").is_ok_and(|value| value == "1") {
        for name in typescript_files(&target).keys() {
            fs::remove_file(target.join(name)).unwrap();
        }
        fs::create_dir_all(&target).unwrap();
        for (name, text) in &fresh {
            fs::write(target.join(name), text).unwrap();
        }
        return;
    }
    let current = typescript_files(&target);
    let stale: BTreeSet<_> = fresh
        .keys()
        .chain(current.keys())
        .filter(|name| fresh.get(*name) != current.get(*name))
        .collect();
    assert!(
        stale.is_empty(),
        "extension/src/api is out of date in {stale:?}: run \
         TASKET_WRITE_TS=1 cargo test -p tasket-types typescript"
    );
}

fn typescript_files(dir: &Path) -> BTreeMap<String, String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return BTreeMap::new();
    };
    entries
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ts"))
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, fs::read_to_string(&path).unwrap())
        })
        .collect()
}
