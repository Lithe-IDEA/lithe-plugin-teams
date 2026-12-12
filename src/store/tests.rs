use super::*;
use std::fs;
use std::path::PathBuf;

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(Store::memory().next_node().unwrap());
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn projects_are_isolated_and_records_survive_a_reopen() {
    let one = Temp::new();
    let two = Temp::new();
    let id = Store::open(&one.0)
        .unwrap()
        .create("one", "test", None)
        .unwrap();
    assert_eq!(Store::open(&one.0).unwrap().task(id).unwrap().goal, "one");
    assert!(Store::open(&two.0)
        .unwrap()
        .tasks(i64::MAX)
        .unwrap()
        .is_empty());
}

#[cfg(unix)]
#[test]
fn a_host_alias_is_valid_but_the_database_itself_cannot_be_a_symlink() {
    use std::os::unix::fs::symlink;
    let temp = Temp::new();
    let actual = temp.0.join("actual");
    let alias = temp.0.join("alias");
    fs::create_dir(&actual).unwrap();
    symlink(&actual, &alias).unwrap();
    let dir = alias.join("state");
    fs::create_dir(&dir).unwrap();
    drop(Store::open(&dir).unwrap());
    let file = dir.join("teams.sqlite3");
    fs::remove_file(&file).unwrap();
    let outside = temp.0.join("outside");
    symlink(&outside, &file).unwrap();
    assert!(Store::open(&dir).is_err());
    assert!(!outside.exists());
}
