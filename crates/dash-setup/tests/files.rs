//! What setup does with files: nothing of the user's is lost, and a failure changes nothing.
use dash_setup::*;
use std::{fs, path::Path};

fn write(file: &Path, text: &str) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

fn read(file: impl AsRef<Path>) -> String {
    fs::read_to_string(file.as_ref()).unwrap_or_else(|_| "-".into())
}

/// A package in which every file holds `text`.
fn pack(dir: &Path, run: u64, text: &str, files: &[&str]) -> Build {
    for f in files {
        write(&dir.join(f), text);
    }
    let build = Build {
        version: "1".into(),
        run,
        branch: "main".into(),
        repository: "me/dash".into(),
        files: files.iter().map(|f| f.to_string()).collect(),
        ..Build::default()
    };
    write(&dir.join(BUILD), &serde_json::to_string(&build).unwrap());
    package(dir).unwrap().unwrap()
}

const FILES: [&str; 4] = [PROGRAM, SETUP, "docs/guide/setup.md", "projects/one.toml"];

#[test]
fn over_the_old_dashboard_and_back() {
    let t = tempfile::tempdir().unwrap();
    let (new, to) = (t.path().join("new"), t.path().join("dash"));
    let theirs = [
        "config.json",
        "models.ini",
        "dash.db",
        "launcher.py",
        "docs/mine.md",
    ];
    theirs.iter().for_each(|f| write(&to.join(f), "mine"));
    // A copy put there by hand, before setup existed.
    write(&to.join(PROGRAM), "by hand");
    let build = pack(&new, 5, "v5", &FILES);
    may_use(&to).unwrap();
    assert_eq!(install(&new, &build, &to).unwrap(), Done::default());
    assert!(FILES.iter().all(|f| read(to.join(f)) == "v5"));
    assert_eq!(installed(&to).unwrap(), build);

    let last = package(&previous(&to)).unwrap().unwrap();
    assert_eq!(
        (last.run, last.files.as_slice()),
        (0, [PROGRAM.to_string()].as_slice())
    );
    let copy = t.path().join("copy");
    pack(&copy, 0, "by hand", &[PROGRAM]);
    install(&copy, &last, &to).unwrap();
    assert_eq!(read(to.join(PROGRAM)), "by hand");
    assert_eq!(read(to.join(SETUP)), "v5", "setup stays, to update again");
    assert!(installed(&to).unwrap().files.contains(&SETUP.to_string()));
    assert_eq!(package(&previous(&to)).unwrap().unwrap().run, 5);

    install(&new, &build, &to).unwrap();
    assert!(remove(&to).is_empty());
    assert!(FILES[..3].iter().all(|f| read(to.join(f)) == "-"));
    assert!(!to.join("docs/guide").exists() && !to.join("setup").exists());
    assert_eq!(read(to.join("projects/one.toml")), "v5", "projects stay");
    assert!(theirs.iter().all(|f| read(to.join(f)) == "mine"));
}

#[test]
fn a_changed_project_file_is_the_users() {
    let t = tempfile::tempdir().unwrap();
    let to = t.path().join("dash");
    let one = to.join("projects/one.toml");
    let update = |run: u64, text: &str| {
        let new = t.path().join(run.to_string());
        let build = pack(&new, run, text, &FILES);
        install(&new, &build, &to).unwrap().kept
    };
    assert!(update(1, "v1").is_empty());
    assert!(update(2, "v2").is_empty());
    assert_eq!(read(&one), "v2", "not changed by the user, so it follows");
    write(&one, "mine");
    let kept = update(3, "v3");
    assert_eq!((kept.len(), read(&kept[0].1).as_str()), (1, "v3"));
    assert_eq!(read(&one), "mine");
    assert_eq!(update(4, "v4").len(), 1);
    fs::remove_file(&one).unwrap();
    assert!(update(5, "v5").is_empty());
    assert!(!one.exists(), "deleted by the user, so it stays away");
}

#[test]
fn a_failure_halfway_changes_nothing() {
    let t = tempfile::tempdir().unwrap();
    let (a, b, to) = (
        t.path().join("a"),
        t.path().join("b"),
        t.path().join("dash"),
    );
    install(&a, &pack(&a, 1, "v1", &FILES), &to).unwrap();
    let mut files = FILES.to_vec();
    files.push("zz.txt");
    let build = pack(&b, 2, "v2", &files);
    // The last file cannot step aside: something else lies in its way and cannot be deleted.
    write(&to.join("zz.txt"), "mine");
    write(&to.join("zz.txt.old/full"), "x");
    assert!(install(&b, &build, &to).is_err());
    assert!(FILES.iter().all(|f| read(to.join(f)) == "v1"));
    assert_eq!(read(to.join("zz.txt")), "mine");
    assert_eq!(installed(&to).unwrap().run, 1);
    assert!(!to.join(format!("{PROGRAM}.new")).exists());
}

#[test]
fn files_that_an_update_drops_go_away() {
    let t = tempfile::tempdir().unwrap();
    let (a, b, to) = (
        t.path().join("a"),
        t.path().join("b"),
        t.path().join("dash"),
    );
    install(&a, &pack(&a, 1, "v1", &FILES), &to).unwrap();
    install(&b, &pack(&b, 2, "v2", &[PROGRAM, SETUP]), &to).unwrap();
    assert!(!to.join(FILES[2]).exists());
    assert_eq!(read(to.join(FILES[3])), "v1");
}

#[test]
fn unpacked_into_the_dashboards_own_folder() {
    let t = tempfile::tempdir().unwrap();
    let to = t.path();
    write(&to.join("config.json"), "mine");
    let build = pack(to, 3, "v3", &FILES);
    install(to, &build, to).unwrap();
    assert_eq!(installed(to).unwrap().run, 3);
    assert!(FILES.iter().all(|f| read(to.join(f)) == "v3"));
    assert!(remove(to).is_empty());
    assert!(!to.join(BUILD).exists() && !to.join(PROGRAM).exists());
    assert_eq!(read(to.join("config.json")), "mine");
}

#[test]
fn only_whole_and_honest_packages() {
    let t = tempfile::tempdir().unwrap();
    assert!(package(t.path()).unwrap().is_none());
    pack(t.path(), 1, "x", &FILES);
    fs::remove_file(t.path().join(FILES[2])).unwrap();
    assert!(
        package(t.path())
            .unwrap_err()
            .to_string()
            .contains("whole zip")
    );
    for bad in ["../x", "/x", "C:/x", "a:b", "a\\..\\b", "", "a/../../b"] {
        let build = Build {
            files: vec![PROGRAM.into(), bad.into()],
            ..Build::default()
        };
        write(
            &t.path().join(BUILD),
            &serde_json::to_string(&build).unwrap(),
        );
        assert!(
            package(t.path())
                .unwrap_err()
                .to_string()
                .contains("outside"),
            "{bad}"
        );
    }
}

#[test]
fn not_every_folder_will_do() {
    let t = tempfile::tempdir().unwrap();
    may_use(t.path()).unwrap();
    may_use(&t.path().join("new")).unwrap();
    write(&t.path().join("holiday.jpg"), "x");
    assert!(may_use(t.path()).is_err());
    write(&t.path().join("launcher.py"), "x");
    may_use(t.path()).unwrap();
    assert!(may_use(Path::new("dash")).is_err());
    assert!(may_use(t.path().ancestors().last().unwrap()).is_err());
}

#[test]
fn the_newest_green_run_of_our_branch_or_main() {
    let run = |n: u64, branch: &str, end: &str| {
        format!(
            r#"{{"databaseId":{},"number":{n},"headBranch":"{branch}","conclusion":"{end}"}}"#,
            n + 1000
        )
    };
    let list = [
        run(7, "main", "success"),
        run(9, "mine", "success"),
        run(10, "mine", "failure"),
        run(11, "other", "success"),
    ];
    let list = format!("[{}]", list.join(","));
    let ours = |run| Build {
        run,
        branch: "mine".into(),
        ..Build::default()
    };
    assert_eq!(newer_run(&list, &ours(5)).unwrap(), Some((1009, 9)));
    assert_eq!(newer_run(&list, &ours(9)).unwrap(), None);
    let on_main = Build {
        run: 5,
        branch: "main".into(),
        ..Build::default()
    };
    assert_eq!(newer_run(&list, &on_main).unwrap(), Some((1007, 7)));
    assert!(newer_run("nonsense", &ours(1)).is_err());
}
