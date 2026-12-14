use super::*;
use crate::store::{File, Role};

fn snapshot(text: &str, version: u64) -> Snapshot {
    Snapshot {
        id: "d1".into(),
        version,
        file: File {
            path: "src/search.mjs".into(),
            text: text.into(),
        },
    }
}
fn run() -> (Store, Relay) {
    let db = Store::memory();
    let doc = snapshot("original", 0);
    let id = db
        .create("Fix search", "Last request wins", Some(&doc.file))
        .unwrap();
    let t = db.task(id).unwrap();
    db.post(
        &t,
        Route {
            task: id,
            private: true,
            who: Role::Build,
            member: None,
        },
        "secret-marker",
    )
    .unwrap();
    db.post(
        &t,
        Route {
            task: id,
            ..Route::default()
        },
        "public input",
    )
    .unwrap();
    let r = Relay::prepare(&db, &t, doc, Lang::default()).unwrap();
    assert!(!r.started);
    assert!(!r.proposal.text.contains("secret-marker"));
    assert!(r.proposal.text.contains("public input"));
    (db, r)
}

#[test]
fn pass_after_rework_only_enables_user_acceptance() {
    let (db, mut r) = run();
    assert_eq!(
        r.reply(&db, snapshot("v1", 1), "answer", Lang::default()),
        Err(Fault::Stale)
    );
    r.start(&db, snapshot("original", 0)).unwrap();
    assert_eq!(
        r.reply(&db, snapshot("v1", 1), "edit", Lang::default()),
        Ok(Outcome::Continue)
    );
    assert!(r.proposal.text.contains("current"));
    assert!(!r.proposal.text.contains("secret-marker"));
    assert_eq!(
        r.reply(
            &db,
            snapshot("v1", 1),
            "REVISE v1\nretry repeated inputs",
            Lang::default()
        ),
        Ok(Outcome::Continue)
    );
    assert!(r.proposal.text.contains("retry repeated inputs"));
    assert!(!r.proposal.text.contains("public input"));
    assert!(!db.task(1).unwrap().reviewed);
    r.reply(&db, snapshot("v2", 2), "fixed", Lang::default())
        .unwrap();
    assert_eq!(
        r.reply(&db, snapshot("v2", 2), "PASS v2\nchecked", Lang::default()),
        Ok(Outcome::Ready)
    );
    let t = db.task(1).unwrap();
    assert!(t.reviewed && !t.accepted && t.ready());
    assert_eq!(t.revision, 2);
    assert!(db.accept(&t, &snapshot("drift", 3).file).is_err());
    db.accept(&t, &snapshot("v2", 2).file).unwrap();
    assert!(db.task(1).unwrap().accepted);
}

#[test]
fn ambiguous_old_or_wrong_version_never_unlocks_acceptance() {
    for verdict in [
        "PASS v0",
        "PASS v2",
        "passed",
        "PASS v1 but revise",
        "PASS v1\nREVISE v1",
        "PASS v1",
    ] {
        let (db, mut r) = run();
        r.start(&db, snapshot("original", 0)).unwrap();
        r.reply(&db, snapshot("candidate", 1), "one", Lang::default())
            .unwrap();
        assert_eq!(
            r.reply(&db, snapshot("candidate", 1), verdict, Lang::default()),
            Ok(Outcome::Unclear),
            "{verdict}"
        );
        assert!(!db.task(1).unwrap().reviewed);
    }
}

#[test]
fn revoked_and_stale_runs_cannot_publish_new_messages() {
    let (db, mut r) = run();
    let mut competing = Relay::prepare(
        &db,
        &db.task(1).unwrap(),
        snapshot("original", 0),
        Lang::default(),
    )
    .unwrap();
    assert!(r.start(&db, snapshot("different", 1)).is_err());
    r.start(&db, snapshot("original", 0)).unwrap();
    assert!(competing.start(&db, snapshot("original", 0)).is_err());
    let now = db.task(1).unwrap();
    assert!(now.running());
    assert!(db
        .post(
            &now,
            Route {
                task: 1,
                ..Route::default()
            },
            "injection"
        )
        .is_err());
    r.stop(&db).unwrap();
    assert!(r
        .reply(&db, snapshot("late", 1), "late", Lang::default())
        .is_err());
    assert!(!db.task(1).unwrap().running());
    assert_eq!(db.task(1).unwrap().revision, 0);
    assert_eq!(
        db.messages(
            Route {
                task: 1,
                ..Route::default()
            },
            0,
            i64::MAX,
            10
        )
        .unwrap()
        .len(),
        1
    );
}

#[test]
fn reviewer_edits_and_no_op_implementation_stop_the_pair() {
    let (db, mut r) = run();
    r.start(&db, snapshot("original", 0)).unwrap();
    assert_eq!(
        r.reply(&db, snapshot("original", 0), "unchanged", Lang::default()),
        Ok(Outcome::Unchanged)
    );
    let (db, mut r) = run();
    r.start(&db, snapshot("original", 0)).unwrap();
    r.reply(&db, snapshot("change", 1), "done", Lang::default())
        .unwrap();
    assert_eq!(
        r.reply(&db, snapshot("change", 2), "PASS v1\nOK", Lang::default()),
        Err(Fault::Changed)
    );
    assert!(!db.task(1).unwrap().reviewed);
}

#[test]
fn three_reviews_exhaust_the_grant() {
    let (db, mut r) = run();
    r.start(&db, snapshot("original", 0)).unwrap();
    for ver in 1..=3 {
        let v = ver.to_string();
        r.reply(&db, snapshot(&v, ver), "done", Lang::default())
            .unwrap();
        let reply = format!("REVISE v{ver}\nfix it");
        let result = r
            .reply(&db, snapshot(&v, ver), &reply, Lang::default())
            .unwrap();
        assert_eq!(
            result,
            if ver < 3 {
                Outcome::Continue
            } else {
                Outcome::Limit
            }
        );
    }
    assert_eq!(r.proposal.step, 6);
    assert!(!db.task(1).unwrap().running());
    assert!(!db.task(1).unwrap().reviewed);
}

#[test]
fn first_selection_is_excluded_before_limits_but_still_protects_the_lease() {
    for count in [0, 19, 20] {
        let db = Store::memory();
        let doc = snapshot("original", 0);
        let id = db.create("Fix", "Check", Some(&doc.file)).unwrap();
        let task = db.task(id).unwrap();
        let room = Route {
            task: id,
            ..Default::default()
        };
        db.post(&task, room, "选区 · src/search.mjs:1–1\noriginal")
            .unwrap();
        for i in 0..count {
            db.post(&task, room, &format!("user-request-{i}")).unwrap();
        }
        let mut run = Relay::prepare(&db, &task, doc.clone(), Lang::default()).unwrap();
        assert!(!run.proposal.text.contains("选区 ·"));
        assert_eq!(run.proposal.text.matches("original").count(), 1);
        assert_eq!(run.proposal.text.matches("user-request-").count(), count);
        run.start(&db, doc.clone()).unwrap();
        if count < 20 {
            run.reply(&db, snapshot("updated", 1), "done", Lang::default())
                .unwrap();
            assert!(!run.proposal.text.contains("选区 ·"));
            assert!(run.proposal.text.contains("updated"));
        }
    }
}

#[test]
fn collaboration_keeps_an_explicit_code_excerpt_and_omits_the_local_marker() {
    let db = Store::memory();
    let doc = snapshot("original", 0);
    let id = db.create("Fix", "Check", Some(&doc.file)).unwrap();
    let task = db.task(id).unwrap();
    let room = Route {
        task: id,
        ..Default::default()
    };
    db.post(&task, room, "Selection · src/search.mjs:1–1\noriginal")
        .unwrap();
    db.post(&task, room, "Code excerpt · src/search.mjs:1–1\noriginal")
        .unwrap();
    let run = Relay::prepare(&db, &task, doc, Lang::default()).unwrap();
    assert!(!run.proposal.text.contains("Selection ·"));
    assert_eq!(run.proposal.text.matches("Code excerpt ·").count(), 1);
}

#[test]
fn workspace_consent_and_acceptance_work_without_a_document() {
    let l = Lang::default();
    for linked in [false, true] {
        let db = Store::memory();
        let file = snapshot("do not share the baseline", 1);
        let id = db
            .create("Sort", "ascending", linked.then_some(&file.file))
            .unwrap();
        let t = db.task(id).unwrap();
        let route = Route {
            task: id,
            ..Default::default()
        };
        db.post(
            &t,
            Route {
                private: true,
                ..route
            },
            "secret",
        )
        .unwrap();
        let mut r = Relay::workspace(&db, &t, Some("use quicksort".into()), l).unwrap();
        assert_eq!(db.latest_public(id).unwrap(), 0);
        assert!(r.start(&db, file.clone()).is_err());
        r.start(&db, None).unwrap();
        assert_eq!(db.chat(&t, route, i64::MAX, 6).unwrap().len(), 1);
        assert!(r.reply(&db, file.clone(), "unexpected", l).is_err());
        for answer in ["first", "REVISE\ncheck empty", "second", "PASS\ncorrect"] {
            let rendered = r.proposal.wire().to_string();
            assert!(
                r.workspace_scope()
                    && !rendered.contains("documentID")
                    && !rendered.contains("version")
            );
            for forbidden in ["secret", "do not share", "src/search", "baseline"] {
                assert!(!rendered.contains(forbidden));
            }
            if r.proposal.step <= 2 {
                assert_eq!(rendered.matches("use quicksort").count(), 1);
            }
            r.reply(&db, None, answer, l).unwrap();
        }
        let done = db.task(id).unwrap();
        assert!(done.ready() && done.workspace_run && !done.reviewed);
        assert_eq!(done.file, t.file);
        assert_eq!(done.revision, 0);
        assert!(db.accept(&done, &file.file).is_err());
        db.accept_workspace(&done).unwrap();
        assert!(db.accept_workspace(&done).is_err());
        let accepted = db.task(id).unwrap();
        assert!(accepted.accepted && accepted.workspace_run);
    }
}

#[test]
fn workspace_rejects_a_stale_preview_and_stops_at_the_round_limit() {
    let (db, r) = run();
    let t = db.task(r.task).unwrap();
    let l = Lang::default();
    let mut stale = Relay::workspace(&db, &t, Some("only after approval".into()), l).unwrap();
    db.post(
        &t,
        Route {
            task: t.id,
            ..Default::default()
        },
        "changed",
    )
    .unwrap();
    assert!(stale.start(&db, None).is_err());
    let mut fresh = Relay::workspace(&db, &t, None, l).unwrap();
    assert!(!fresh.proposal.text.contains("only after approval"));
    fresh.start(&db, None).unwrap();
    for i in 1..=3 {
        assert_eq!(fresh.reply(&db, None, "draft", l), Ok(Outcome::Continue));
        assert_eq!(
            fresh.reply(&db, None, "REVISE\ntry again", l),
            Ok(if i == 3 {
                Outcome::Limit
            } else {
                Outcome::Continue
            })
        );
    }
    assert!(!db.task(t.id).unwrap().ready());
}
