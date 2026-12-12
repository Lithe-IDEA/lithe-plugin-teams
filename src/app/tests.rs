use super::*;
use crate::store::File;

#[test]
fn reopening_a_passed_run_shows_the_review_without_restoring_a_grant() {
    use crate::relay::{Relay, Snapshot};
    let (mut db, mut panel, task) = project();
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
    // The user can leave a completed review to inspect the discussion.
    // Keep exactly one action leading back to this revision's decision.
    panel.picker = true;
    panel.overview = false;
    let chat = Value::from(panel.render(&mut db, lang).unwrap()).to_string();
    assert_eq!(chat.matches("details.").count(), 1, "{chat}");
    assert!(chat.contains("查看改动并验收") && !chat.contains("agentRelay"));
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
fn a_new_revision_returns_an_expired_assignment_to_chat_and_keeps_the_note() {
    let (mut db, mut p, task) = project();
    let lang = Lang::default();
    p.picker = true;
    p.change(&p.action("body"), "verify the next revision")
        .unwrap();
    p.target("first.0123456789abcdef00000000", false).unwrap();
    p.prepare(&db, &task, lang, false).unwrap();
    let node = p.pending[&p.route].ticket.node.clone();
    p.render(&mut db, lang).unwrap();
    assert!(p.manual && p.pending.len() == 1);
    db.capture(&task, &file("revised")).unwrap();
    let view = Value::from(p.render(&mut db, lang).unwrap()).to_string();
    assert!(
        view.contains("manual.") && !view.contains("agentDraft"),
        "{view}"
    );
    assert!(p.pending.is_empty() && !p.manual && p.route.member.is_none());
    assert_eq!(p.composer().unwrap().body, "verify the next revision");
    p.receive(&mut db, &node, "late reply", lang).unwrap();
    assert!(db.messages(p.route, 0, i64::MAX, 10).unwrap().is_empty());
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

#[test]
fn private_drafts_and_acknowledgements_follow_the_member_across_swaps() {
    let (mut db, mut panel, task) = project();
    let lang = Lang::default();
    let one = "abcd1234abcd1234abcd1234";
    let two = "555566667777888899990000";
    panel.picker = true;
    panel.target(&format!("first.{one}"), true).unwrap();
    let old = panel.route;
    panel.change(&panel.action("body"), "private note").unwrap();
    panel.prepare(&db, &task, lang, false).unwrap();
    let pending = &panel.pending[&old];
    let node = pending.ticket.node.clone();
    assert_eq!(pending.draft.recipient, old.target());
    assert_eq!(pending.draft.text.matches("private note").count(), 1);
    assert!(db.messages(old, 0, i64::MAX, 10).unwrap().is_empty());
    panel.pair_changed(&format!("{two}.{one}")).unwrap();
    panel.receive(&mut db, &node, "late", lang).unwrap();
    let new = panel.route;
    assert_eq!(new.who, Role::Review);
    assert_eq!(new.thread(), old.thread());
    assert!(panel.pending.is_empty());
    assert_eq!(panel.composer().unwrap().body, "private note");
    assert!(db.messages(old, 0, i64::MAX, 10).unwrap().is_empty());
    panel.prepare(&db, &task, lang, false).unwrap();
    let request = &panel.pending[&new];
    assert_eq!(request.draft.recipient, new.target());
    let node = request.ticket.node.clone();
    panel.target(&format!("first.{two}"), true).unwrap();
    assert!(panel.composer().is_none());
    panel
        .receive(&mut db, &node, "private response", lang)
        .unwrap();
    panel.receive(&mut db, &node, "duplicate", lang).unwrap();
    for route in [
        panel.route,
        Route {
            task: task.id,
            ..Default::default()
        },
    ] {
        assert_ne!(route.thread(), new.thread());
        assert!(db.messages(route, 0, i64::MAX, 10).unwrap().is_empty());
        assert_eq!(db.cursor(route).unwrap().through, 0);
    }
    let messages = db.messages(old, 0, i64::MAX, 10).unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].text, "private note");
    assert_eq!(messages[1].text, "private response");
    assert_eq!(db.cursor(old).unwrap().through, messages[0].id);
    panel.target(&format!("second.{one}"), true).unwrap();
    assert!(panel.composer().is_none());
    panel
        .pair_changed(&format!("{two}.aaaaaaaaaaaaaaaaaaaaaaaa"))
        .unwrap();
    assert!(!panel.route.private);
}

#[test]
fn new_member_in_the_same_role_receives_public_work_without_echoes_or_private_notes() {
    let lang = Lang::default();
    for who in [Role::Build, Role::Review] {
        let (mut db, panel, task) = project();
        let one = "111122223333444455556666";
        let two = "aaaabbbbccccddddeeeeffff";
        let original = Route {
            who,
            member: Some(Member::parse(one).unwrap()),
            ..panel.route
        };
        let replacement = Route {
            member: Some(Member::parse(two).unwrap()),
            ..original
        };
        let private = Route {
            private: true,
            ..original
        };
        db.post(&task, private, "private context").unwrap();
        db.post(&task, original, "shared question").unwrap();
        let first = prepare(&db, &task, original, lang, false).unwrap();
        db.receive(&first.ticket, "first conclusion").unwrap();
        let handoff = prepare(&db, &task, replacement, lang, false).unwrap();
        let text = &handoff.draft.text;
        assert!(text.contains("shared question") && text.contains("first conclusion"));
        assert!(!text.contains("private context") && !text.contains(one));
        db.receive(&handoff.ticket, "second conclusion").unwrap();
        let back = prepare(&db, &task, original, lang, false).unwrap();
        let text = &back.draft.text;
        assert!(text.contains("second conclusion") && !text.contains(two));
        assert!(!text.contains("first conclusion") && !text.contains("shared question"));
        assert_eq!(
            prepare(&db, &task, replacement, lang, false).unwrap().count,
            0
        );
        let messages = db.messages(original, 0, i64::MAX, 10).unwrap();
        assert_eq!(messages[1].author, who.key());
        if who == Role::Review {
            assert_eq!(
                db.review_summary(&task).unwrap().as_deref(),
                Some("second conclusion")
            );
        }
    }
}

#[test]
fn switching_from_legacy_to_named_handoffs_keeps_only_public_context_in_a_relay() {
    use crate::relay::{Relay, Snapshot};

    let (mut db, panel, task) = project();
    let legacy = panel.route;
    let lang = Lang::default();
    let key = "111122223333444455556666";
    let named = Route {
        member: Some(Member::parse(key).unwrap()),
        ..legacy
    };
    db.post(
        &task,
        Route {
            private: true,
            ..legacy
        },
        "old private note",
    )
    .unwrap();
    let old = prepare(&db, &task, legacy, lang, false).unwrap();
    db.receive(&old.ticket, "legacy public answer").unwrap();
    let next = prepare(&db, &task, named, lang, false).unwrap();
    assert!(next.draft.text.contains("legacy public answer"));
    assert!(!next.draft.text.contains("old private note"));
    db.receive(&next.ticket, "new public answer").unwrap();

    let snapshot = Snapshot {
        id: "d1".into(),
        version: 0,
        file: file("initial"),
    };
    let relay = Relay::prepare(&db, &task, snapshot, lang).unwrap();
    let text = &relay.proposal.text;
    assert!(text.contains("legacy public answer") && text.contains("new public answer"));
    assert!(!text.contains(key) && !text.contains("old private note"));
}

#[test]
fn intervening_message_rejects_an_old_preview_without_losing_user_input() {
    let (mut db, mut panel, task) = project();
    let lang = Lang::default();
    panel.picker = true;
    panel
        .target("second.99990000aaaa222233334444", true)
        .unwrap();
    panel.change(&panel.action("body"), "unsaved").unwrap();
    panel.prepare(&db, &task, lang, false).unwrap();
    let node = panel.pending[&panel.route].ticket.node.clone();
    db.post(&task, panel.route, "other window").unwrap();
    panel.receive(&mut db, &node, "late", lang).unwrap();
    let messages = db.messages(panel.route, 0, i64::MAX, 10).unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].text, "other window");
    assert_eq!(db.cursor(panel.route).unwrap().through, 0);
    assert!(panel.pending.is_empty());
    assert_eq!(panel.composer().unwrap().body, "unsaved");
}
