use super::*;
use crate::store::File;

#[test]
fn reopening_a_passed_run_shows_the_review_without_restoring_a_grant() {
    use crate::relay::{Relay, Snapshot};
    let (db, mut panel, task) = project();
    let snap = |text: &str, version| Snapshot {
        id: "d1".into(),
        version,
        file: file(text),
    };
    let lang = Lang::new("zh-Hans");
    let mut r = Relay::prepare(&db, &task, snap("initial", 0), lang).unwrap();
    r.start(&db, snap("initial", 0)).unwrap();
    r.reply(&db, snap("new", 1), "implemented", lang).unwrap();
    r.reply(&db, snap("new", 1), "PASS v1\n本版已人工核对示例顺序", lang)
        .unwrap();
    let current = db.task(task.id).unwrap();
    panel.open_saved(&current);
    assert!(panel.overview && panel.relay.is_none());
    let nodes = view::task(&panel, &db, &current, lang).unwrap();
    let display = serde_json::to_string(&nodes).unwrap();
    for text in ["待你验收", "查看差异", "验收本版", "本版已人工核对示例顺序"]
    {
        assert!(display.contains(text), "{text}");
    }
    assert!(!display.contains("agentRelay") && !display.contains("确认验收"));
    assert!(!db.task(task.id).unwrap().accepted);
}

fn project() -> (Store, Panel, Task) {
    let db = Store::memory();
    let id = db
        .create(
            "Fix stale results",
            "Check clearing and repeating",
            Some(&file("initial")),
        )
        .unwrap();
    let mut panel = Panel::new(PathBuf::new(), true);
    panel.select(id);
    let task = db.task(id).unwrap();
    (db, panel, task)
}

#[test]
fn selection_becomes_a_scoped_message_only_after_creation() {
    let db = Store::memory();
    let mut p = Panel::new(PathBuf::new(), true);
    p.goal = "Fix selection".into();
    p.selection = Some("line 2".into());
    p.baseline = Some(file("original"));
    assert_eq!(p.create(&db), Err(Fault::Invalid));
    assert!(db.tasks(i64::MAX).unwrap().is_empty());
    p.criteria = "Run regression".into();
    p.create(&db).unwrap();
    assert_eq!(
        db.task(p.route.task).unwrap().base.as_deref(),
        Some("original")
    );
    assert_eq!(db.message(p.route, 1).unwrap().text, "line 2");
    let private = Route {
        private: true,
        ..p.route
    };
    assert!(matches!(db.message(private, 1), Err(Fault::Stale)));
    assert!(p.selection.is_none());
}

#[test]
fn failed_review_preparation_rolls_back_the_input_and_preserves_the_draft() {
    let (db, mut p, t) = project();
    db.capture(&t, &file(&"a".repeat(33000))).unwrap();
    let task = db.task(t.id).unwrap();
    p.route.who = Role::Review;
    p.change(&p.action("body"), "Please review this change")
        .unwrap();
    assert_eq!(
        p.prepare(&db, &task, Lang::default(), false),
        Err(Fault::TooLarge)
    );
    assert_eq!(p.composer().unwrap().body, "Please review this change");
    assert!(db.messages(p.route, 0, i64::MAX, 10).unwrap().is_empty());
    assert!(p.pending.is_empty());
}

#[test]
fn a_long_reply_can_be_read_to_the_end_without_leaking_to_a_different_channel() {
    let (mut db, mut p, task) = project();
    let body = format!("{}last line", "📌".repeat(800));
    db.post(&task, p.route, &body).unwrap();
    let lang = Lang::default();
    p.detail = Some((1, 1));
    let view = Value::from(p.render(&mut db, lang).unwrap()).to_string();
    assert!(view.contains("last line") && view.contains("2/2"));
    p.change(&p.action("tab"), "private").unwrap();
    let private = Value::from(p.render(&mut db, lang).unwrap()).to_string();
    assert!(!private.contains("last line"));
}

fn file(text: &str) -> File {
    File {
        path: "src/search.ts".into(),
        text: text.into(),
    }
}

fn send(panel: &mut Panel, db: &Store, task: &Task) -> TicketForTest {
    let request = prepare(db, task, panel.route, Lang::default(), false).unwrap();
    let id = request.ticket.node.clone();
    let text = request.draft.text.clone();
    panel.pending.insert(panel.route, request);
    TicketForTest { id, text }
}
struct TicketForTest {
    id: String,
    text: String,
}

#[test]
fn private_route_never_enters_a_room_or_a_second_private_channel() {
    let (db, p, task) = project();
    let room = p.route;
    let private = Route {
        private: true,
        ..room
    };
    let other = Route {
        who: Role::Review,
        ..private
    };
    let room_reviewer = Route {
        who: Role::Review,
        ..room
    };
    db.post(&task, room, "Room evidence").unwrap();
    db.post(&task, private, "Personal note").unwrap();
    db.post(&task, other, "Reviewer private").unwrap();
    let lang = Lang::default();
    let a = prepare(&db, &task, room_reviewer, lang, false).unwrap();
    let b = prepare(&db, &task, private, lang, false).unwrap();
    let c = prepare(&db, &task, other, lang, false).unwrap();
    assert!(a.draft.text.contains("Room evidence"));
    assert!(!a.draft.text.contains("Personal note") && !a.draft.text.contains("Reviewer private"));
    assert!(b.draft.text.contains("Personal note"));
    assert!(!b.draft.text.contains("Room evidence") && !b.draft.text.contains("Reviewer private"));
    assert!(c.draft.text.contains("Reviewer private"));
    assert!(!c.draft.text.contains("Personal note") && !c.draft.text.contains("Room evidence"));
    let all = std::collections::HashSet::from([
        room.thread(),
        room_reviewer.thread(),
        private.thread(),
        other.thread(),
    ]);
    assert_eq!(all.len(), 4);
}

#[test]
fn sharing_after_switching_tasks_goes_to_the_original_recipient_once() {
    let (mut db, mut p, task) = project();
    let lang = Lang::default();
    p.route.private = true;
    let original = p.route;
    db.post(&task, original, "not shared").unwrap();
    let req = send(&mut p, &db, &task);
    assert_eq!(db.cursor(original).unwrap().through, 0);
    let next = db.create("Different fix", "Other checks", None).unwrap();
    p.select(next);
    p.receive(&mut db, &req.id, "sensitive reply", lang)
        .unwrap();
    p.receive(&mut db, &req.id, "duplicate", lang).unwrap();
    assert_eq!(db.cursor(original).unwrap().through, 1);
    assert_eq!(db.messages(original, 0, i64::MAX, 20).unwrap().len(), 2);
    assert!(db.messages(p.route, 0, i64::MAX, 20).unwrap().is_empty());
    let visible = serde_json::to_string(&Value::from(p.render(&mut db, lang).unwrap())).unwrap();
    assert!(!visible.contains("sensitive reply"));
    assert_eq!(p.route.task, next);
}

#[test]
fn only_a_confirmed_reply_advances_the_recipient_to_the_frozen_boundary() {
    let (mut db, mut p, task) = project();
    let lang = Lang::default();
    db.post(&task, p.route, "first question").unwrap();
    let req = send(&mut p, &db, &task);
    assert!(req.text.contains("first question"));
    let ticket = p.pending[&p.route].ticket.clone();
    db.post(&task, p.route, "a question added meanwhile")
        .unwrap();
    assert_eq!(db.cursor(p.route).unwrap().through, 0);
    p.receive(&mut db, &req.id, "done", lang).unwrap();
    assert_eq!(db.receive(&ticket, "replay"), Err(Fault::Stale));
    let next = prepare(&db, &task, p.route, lang, false).unwrap();
    assert!(!next.draft.text.contains("first question"));
    assert!(next.draft.text.contains("a question added meanwhile"));
    assert!(prepare(&db, &task, p.route, lang, true)
        .unwrap()
        .draft
        .text
        .contains("first question"));
    let other = Route {
        who: Role::Review,
        ..p.route
    };
    assert!(prepare(&db, &task, other, lang, false)
        .unwrap()
        .draft
        .text
        .contains("first question"));
}

#[test]
fn review_requires_the_exact_public_snapshot_and_a_separate_user_acceptance() {
    let (mut db, mut p, base) = project();
    let lang = Lang::default();
    let v1 = file("first change");
    assert!(db.capture(&base, &v1).unwrap());
    let task = db.task(base.id).unwrap();
    assert_eq!(task.revision, 1);
    assert!(!db.capture(&task, &v1).unwrap());
    p.route.who = Role::Review;
    p.route.private = true;
    let private = send(&mut p, &db, &task);
    assert!(!private.text.contains("first change"));
    p.receive(&mut db, &private.id, "looks fine", lang).unwrap();
    assert_eq!(
        db.accept(&db.task(task.id).unwrap(), &v1),
        Err(Fault::NoReview)
    );
    p.route.private = false;
    let review = send(&mut p, &db, &task);
    assert!(review.text.contains("first change") && review.text.contains("initial"));
    p.receive(&mut db, &review.id, "Line 4 can still race", lang)
        .unwrap();
    let reviewed = db.task(task.id).unwrap();
    assert!(reviewed.reviewed && !reviewed.accepted);
    let v2 = file("second change");
    assert_eq!(db.accept(&reviewed, &v2), Err(Fault::Changed));
    assert!(db.capture(&reviewed, &v2).unwrap());
    assert_eq!(db.accept(&reviewed, &v1), Err(Fault::Stale));
    let updated = db.task(task.id).unwrap();
    assert_eq!(updated.revision, 2);
    assert!(!updated.reviewed);
    assert_eq!(db.accept(&updated, &v2), Err(Fault::NoReview));
    let second = send(&mut p, &db, &updated);
    p.receive(&mut db, &second.id, "Checks pass", lang).unwrap();
    db.accept(&db.task(task.id).unwrap(), &v2).unwrap();
    let accepted = db.task(task.id).unwrap();
    assert!(accepted.accepted);
    assert_eq!(db.post(&accepted, p.route, "late"), Err(Fault::Stale));
}

#[test]
fn pause_and_capture_invalidate_delayed_replies_without_changing_the_cursor() {
    let (mut db, mut p, task) = project();
    let lang = Lang::default();
    let req = send(&mut p, &db, &task);
    db.pause(&task, true).unwrap();
    db.pause(&db.task(task.id).unwrap(), false).unwrap();
    p.receive(&mut db, &req.id, "late", lang).unwrap();
    let latest = db.task(task.id).unwrap();
    let req = send(&mut p, &db, &latest);
    db.capture(&latest, &file("new")).unwrap();
    p.receive(&mut db, &req.id, "stale", lang).unwrap();
    assert_eq!(db.cursor(p.route).unwrap().through, 0);
    assert!(db.messages(p.route, 0, i64::MAX, 4).unwrap().is_empty());
}

#[test]
fn drafts_are_scoped_and_a_late_field_change_cannot_move_between_recipients() {
    let (_, mut p, _) = project();
    let member = p.action("member");
    let tab = p.action("tab");
    let initial = p.action("body");
    p.change(&initial, "room").unwrap();
    p.change(&p.action("tab"), "private").unwrap();
    p.change(&initial, "stray change").unwrap();
    assert!(p.composer().is_none());
    p.change(&p.action("body"), "first secret").unwrap();
    p.change(&p.action("member"), "review").unwrap();
    assert_eq!(p.action("member"), member);
    assert_eq!(p.action("tab"), tab);
    assert!(p.composer().is_none());
    p.change(&p.action("member"), "build").unwrap();
    assert_eq!(p.composer().unwrap().body, "first secret");
    p.change(&p.action("tab"), "room").unwrap();
    assert_eq!(p.composer().unwrap().body, "room");
}

#[test]
fn history_is_bounded_but_review_evidence_is_never_silently_shortened() {
    let (mut db, mut p, task) = project();
    for n in 0..24 {
        db.post(&task, p.route, &format!("event {n}")).unwrap();
    }
    let request = prepare(&db, &task, p.route, Lang::default(), false).unwrap();
    assert!(request.more && !request.draft.text.contains("event 23"));
    assert_eq!(request.count, 20);
    db.receive(&request.ticket, "read first batch").unwrap();
    let next = prepare(&db, &task, p.route, Lang::default(), false).unwrap();
    assert!(
        !next.more && next.draft.text.contains("event 23") && !next.draft.text.contains("event 19")
    );
    assert!(!next.draft.text.contains("read first batch"));
    assert_eq!(next.count, 4);
    p.route.who = Role::Review;
    db.capture(&task, &file(&"a".repeat(33000))).unwrap();
    assert_eq!(
        prepare(
            &db,
            &db.task(task.id).unwrap(),
            p.route,
            Lang::default(),
            false
        )
        .unwrap_err(),
        Fault::TooLarge
    );
}

#[test]
fn large_responses_continue_at_exact_unicode_boundaries() {
    let (mut db, p, task) = project();
    let lang = Lang::default();
    let reply = "🦊".repeat(50000);
    let sender = prepare(&db, &task, p.route, lang, false).unwrap();
    db.receive(&sender.ticket, &reply).unwrap();
    let reader = Route {
        who: Role::Review,
        ..p.route
    };
    let first = prepare(&db, &task, reader, lang, false).unwrap();
    assert!(first.more);
    assert_eq!(db.cursor(reader).unwrap().consumed, 0);
    db.receive(&first.ticket, "ack").unwrap();
    let stored = db.cursor(reader).unwrap();
    assert_eq!(stored.consumed, first.draft.text.matches('🦊').count());
    let second = prepare(&db, &task, reader, lang, false).unwrap();
    assert!(!second.more);
    assert_eq!(
        second.draft.text.matches('🦊').count() + stored.consumed,
        50000
    );
    db.receive(&second.ticket, "ok").unwrap();
    assert_eq!(db.cursor(reader).unwrap().consumed, 0);
    assert_eq!(prepare(&db, &task, reader, lang, false).unwrap().count, 0);
}

#[test]
fn unsupported_host_keeps_local_tasks_but_never_sends_an_unsupported_button() {
    let (mut db, mut p, task) = project();
    p.supported = false;
    p.change(&p.action("body"), "local note").unwrap();
    p.post(&db, &task).unwrap();
    let v = Value::from(p.render(&mut db, Lang::new("zh-Hans")).unwrap()).to_string();
    assert!(v.contains("当前宿主") && v.contains("local note"));
    assert!(!v.contains("agentDraft") && !v.contains("prepare."));
}
