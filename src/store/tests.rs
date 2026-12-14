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

#[test]
fn version_three_keeps_file_reviews_and_excludes_old_selection_on_free_start() {
    let temp = Temp::new();
    let raw = Connection::open(temp.0.join("teams.sqlite3")).unwrap();
    raw.execute_batch(include_str!("../schema.sql")).unwrap();
    raw.execute_batch(include_str!("../relay.sql")).unwrap();
    raw.execute_batch("INSERT INTO tasks(id,goal,criteria,path,base,body,revision,reviewed)
          VALUES(1,'old','checks','a.js','private code','private code',0,0),
                (2,'file','checks','b.js','before','after',1,1);
          INSERT INTO paired_runs(task,run,epoch,expires,step,state) VALUES(2,'r',0,0,2,'ready');
          INSERT INTO messages(task,channel,author,body,revision)
          VALUES(1,'room','user','Selection · a.js:1–1\nprivate code',0),(1,'room','user','Sort numbers',0);").unwrap();
    drop(raw);
    for _ in 0..2 {
        let db = Store::open(&temp.0).unwrap();
        assert_eq!(
            db.0.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            4
        );
        let task = db.task(1).unwrap();
        let run =
            crate::relay::Relay::workspace(&db, &task, None, crate::lang::Lang::default()).unwrap();
        assert!(run.proposal.text.contains("Sort numbers"));
        assert!(!run.proposal.text.contains("private code") && !run.proposal.text.contains("a.js"));
        let reviewed = db.task(2).unwrap();
        assert!(reviewed.ready() && reviewed.reviewed && !reviewed.workspace_run);
        assert_eq!(db.accept_workspace(&reviewed), Err(Fault::NoReview));
        assert_eq!(db.latest_public(1).unwrap(), 2);
    }
}
