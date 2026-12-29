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
fn initial_selection_is_local_task_data_only_after_creation() {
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
    assert!(db.messages(p.route, 0, i64::MAX, 10).unwrap().is_empty());
    assert_eq!(
        db.initial_selection(&db.task(p.route.task).unwrap())
            .unwrap(),
        Some(1)
    );
    let private = Route {
        private: true,
        ..p.route
    };
    assert!(matches!(db.message(private, 1), Err(Fault::Stale)));
    assert!(p.selection.is_none());
}

#[test]
fn old_selection_is_only_in_details_even_on_replay() {
    for (header, language) in [("选区", "en-US"), ("Selection", "zh-Hans")] {
        let (mut db, mut p, task) = project();
        let lang = Lang::new(language);
        let selection = format!("{header} · src/search.ts:1–1\ninitial");
        // Reopen data from the old version, including after a language switch.
        db.post(&task, p.route, &selection).unwrap();
        p.open_saved(&task);
        p.picker = true;
        let chat = Value::from(p.render(&mut db, lang).unwrap()).to_string();
        assert!(!chat.contains("src/search.ts:1–1"), "{chat}");
        assert!(chat.contains(&task.criteria));
        assert!(chat.contains(lang.t("引用选区", "Quote code")));
        assert!(!chat.contains("quote-"));
        p.overview = true;
        let details = Value::from(p.render(&mut db, lang).unwrap()).to_string();
        assert!(details.contains("full-1."));
        p.overview = false;
        p.target("first.0123456789abcdef00000000", false).unwrap();
        p.change(&p.action("scope"), "task").unwrap();
        assert!(!send(&mut p, &db, &task).text.contains(&selection));
        p.pending.clear();
        db.post(&task, p.route, "写一个快速排序算法").unwrap();
        let req = prepare(&db, &task, p.route, lang, Scope::Task, false).unwrap();
        assert_eq!(req.count, 1);
        assert!(req.draft.text.contains("快速排序"));
        assert!(!req.draft.text.contains(&selection));
        db.receive(&req.ticket, "ok").unwrap();
        let replay = prepare(&db, &task, p.route, lang, Scope::Task, true).unwrap();
        assert!(replay.draft.text.contains("快速排序"));
        assert!(!replay.draft.text.contains(&selection));
    }
}

#[test]
fn paging_past_the_first_message_never_shows_the_legacy_selection() {
    for (header, language) in [("选区", "en-US"), ("Selection", "zh-Hans")] {
        let (mut db, mut p, task) = project();
        let lang = Lang::new(language);
        db.post(
            &task,
            p.route,
            &format!("{header} · src/search.ts:1–1\ninitial"),
        )
        .unwrap();
        p.picker = true;
        for index in 0..view::PAGE {
            db.post(&task, p.route, &format!("note {index}")).unwrap();
        }
        let chat = Value::from(p.render(&mut db, lang).unwrap()).to_string();
        assert!(
            !chat.contains("older.") && !chat.contains("quote-"),
            "{chat}"
        );
        assert!(chat.contains("note 0"));
        db.post(&task, p.route, "next").unwrap();
        let chat = Value::from(p.render(&mut db, lang).unwrap()).to_string();
        assert!(chat.contains("older."));
        p.before = 3;
        let earlier = Value::from(p.render(&mut db, lang).unwrap()).to_string();
        assert!(earlier.contains("note 0") && !earlier.contains("src/search.ts:1–1"));
    }
}

#[test]
fn ordinary_messages_and_deliberate_code_quotes_keep_their_text() {
    let lang = Lang::default();
    for (private, text) in [
        (
            false,
            "Selection · src/search.ts:1–1\ninitial\nPlease review this.",
        ),
        (false, "Selection · src/search.ts:1–1\nnot the baseline"),
        (false, "Code excerpt · src/search.ts:1–1\ninitial"),
        (false, "代码摘录 · src/search.ts:1–1\ninitial"),
        (true, "Selection · src/search.ts:1–1\ninitial"),
    ] {
        let (mut db, mut p, task) = project();
        p.route.private = private;
        db.post(&task, p.route, text).unwrap();
        let chat = Value::from(p.render(&mut db, lang).unwrap()).to_string();
        assert!(chat.contains(text.lines().last().unwrap()), "{chat}");
        assert!(!chat.contains("quote-"), "{chat}");
    }
}

#[test]
fn failed_review_preparation_rolls_back_the_input_and_preserves_the_draft() {
    let (db, mut p, t) = project();
    db.capture(&t, &file(&"a".repeat(33000))).unwrap();
    let task = db.task(t.id).unwrap();
    p.relays = true;
    p.change(&p.action("mode"), "file").unwrap();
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
    panel.prepare(db, task, Lang::default(), false).unwrap();
    let request = &panel.pending[&panel.route];
    let id = request.ticket.node.clone();
    let text = request.draft.text.clone();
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
    let a = prepare(&db, &task, room_reviewer, lang, Scope::Task, false).unwrap();
    let b = prepare(&db, &task, private, lang, Scope::Task, false).unwrap();
    let c = prepare(&db, &task, other, lang, Scope::Task, false).unwrap();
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
    let next = prepare(&db, &task, p.route, lang, Scope::Task, false).unwrap();
    assert!(!next.draft.text.contains("first question"));
    assert!(next.draft.text.contains("a question added meanwhile"));
    assert!(prepare(&db, &task, p.route, lang, Scope::Task, true)
        .unwrap()
        .draft
        .text
        .contains("first question"));
    let other = Route {
        who: Role::Review,
        ..p.route
    };
    assert!(prepare(&db, &task, other, lang, Scope::Task, false)
        .unwrap()
        .draft
        .text
        .contains("first question"));
}

#[test]
fn review_requires_the_exact_public_snapshot_and_a_separate_user_acceptance() {
    let (mut db, mut p, base) = project();
    p.relays = true;
    p.change(&p.action("mode"), "file").unwrap();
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
    let request = prepare(&db, &task, p.route, Lang::default(), Scope::Task, false).unwrap();
    assert!(request.more && !request.draft.text.contains("event 23"));
    assert_eq!(request.count, 20);
    db.receive(&request.ticket, "read first batch").unwrap();
    let next = prepare(&db, &task, p.route, Lang::default(), Scope::Task, false).unwrap();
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
            Scope::File,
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
    let sender = prepare(&db, &task, p.route, lang, Scope::Task, false).unwrap();
    db.receive(&sender.ticket, &reply).unwrap();
    let reader = Route {
        who: Role::Review,
        ..p.route
    };
    let first = prepare(&db, &task, reader, lang, Scope::Task, false).unwrap();
    assert!(first.more);
    assert_eq!(db.cursor(reader).unwrap().consumed, 0);
    db.receive(&first.ticket, "ack").unwrap();
    let stored = db.cursor(reader).unwrap();
    assert_eq!(stored.consumed, first.draft.text.matches('🦊').count());
    let second = prepare(&db, &task, reader, lang, Scope::Task, false).unwrap();
    assert!(!second.more);
    assert_eq!(
        second.draft.text.matches('🦊').count() + stored.consumed,
        50000
    );
    db.receive(&second.ticket, "ok").unwrap();
    assert_eq!(db.cursor(reader).unwrap().consumed, 0);
    assert_eq!(
        prepare(&db, &task, reader, lang, Scope::Task, false)
            .unwrap()
            .count,
        0
    );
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
fn private_preview_shows_the_question_before_the_task_context() {
    for locale in ["zh-Hans", "en-US"] {
        let (db, mut panel, task) = project();
        panel.picker = true;
        panel.change(&panel.action("mode"), "file").unwrap();
        panel
            .target("second.0123456789abcdef00000000", true)
            .unwrap();
        db.post(&task, panel.route, "previous note").unwrap();
        panel.change(&panel.action("body"), "这次的问题？").unwrap();
        panel.prepare(&db, &task, Lang::new(locale), false).unwrap();
        let draft = &panel.pending[&panel.route].draft.text;
        assert!(draft.starts_with("Lithe Teams · T1 · v0"));
        assert_eq!(draft.matches("这次的问题？").count(), 1);
        let question = draft.find("这次的问题？").unwrap();
        for context in [
            &task.goal[..],
            &task.criteria,
            "previous note",
            "src/search.ts",
        ] {
            assert!(question < draft.find(context).unwrap(), "{draft}");
        }
    }
}

#[test]
fn private_composer_has_one_clear_next_step_and_keeps_the_team_separate() {
    let (mut db, mut panel, _) = project();
    panel.picker = true;
    panel.relays = true;
    panel.workspace_relays = true;
    for locale in ["zh-Hans", "en-US"] {
        let l = Lang::new(locale);
        panel
            .target("first.0123456789abcdef00000000", true)
            .unwrap();
        let private = Value::from(panel.render(&mut db, l).unwrap()).to_string();
        assert!(
            !private.contains("auto."),
            "private chat offers a team action"
        );
        assert!(private.contains(l.t("预览私信", "Preview")));
        assert!(private.contains(l.t("引用选区", "Quote code")));
        assert!(private.contains(l.t("回车", "Enter")));
        panel.change(&panel.action("body"), "my question").unwrap();
        panel.target("room", true).unwrap();
        let shared = Value::from(panel.render(&mut db, l).unwrap()).to_string();
        assert!(shared.contains("auto.") && !shared.contains("my question"));
        assert!(!shared.contains("prepare."));
    }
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
        let first = prepare(&db, &task, original, lang, Scope::Task, false).unwrap();
        db.receive(&first.ticket, "first conclusion").unwrap();
        let handoff = prepare(&db, &task, replacement, lang, Scope::Task, false).unwrap();
        let text = &handoff.draft.text;
        assert!(text.contains("shared question") && text.contains("first conclusion"));
        assert!(!text.contains("private context") && !text.contains(one));
        db.receive(&handoff.ticket, "second conclusion").unwrap();
        let back = prepare(&db, &task, original, lang, Scope::Task, false).unwrap();
        let text = &back.draft.text;
        assert!(text.contains("second conclusion") && !text.contains(two));
        assert!(!text.contains("first conclusion") && !text.contains("shared question"));
        assert_eq!(
            prepare(&db, &task, replacement, lang, Scope::Task, false)
                .unwrap()
                .count,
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
    let old = prepare(&db, &task, legacy, lang, Scope::Task, false).unwrap();
    db.receive(&old.ticket, "legacy public answer").unwrap();
    let next = prepare(&db, &task, named, lang, Scope::Task, false).unwrap();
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

#[test]
fn task_home_keeps_the_room_and_moves_task_bound_private_chats_to_details() {
    for locale in ["zh-Hans", "en-US"] {
        let (mut db, mut panel, task) = project();
        panel.picker = true;
        panel.relays = true;
        panel.workspace_relays = true;
        let lang = Lang::new(locale);
        let home = Value::from(panel.render(&mut db, lang).unwrap()).to_string();
        assert!(home.contains("agentPair") && home.contains("auto.") && home.contains("manual."));
        assert!(home.contains(lang.t("团队讨论", "Team chat")));
        assert!(
            !home.contains("audience.") && !home.contains("agentTarget"),
            "{home}"
        );
        panel.overview = true;
        let details = Value::from(panel.render(&mut db, lang).unwrap()).to_string();
        assert!(details.contains("audience.") && details.contains("agentTarget"));
        panel
            .change(&panel.action("audience"), "second.0123456789abcdef00000000")
            .unwrap();
        db.post(&task, panel.route, "prior private entry").unwrap();
        let private = Value::from(panel.render(&mut db, lang).unwrap()).to_string();
        assert!(private.contains("prior private entry") && private.contains("prepare."));
        panel.change(&panel.action("audience"), "room").unwrap();
        let home = Value::from(panel.render(&mut db, lang).unwrap()).to_string();
        assert!(!home.contains("prior private entry") && !home.contains("audience."));
    }
}

#[test]
fn assignment_defaults_to_messages_and_can_remove_the_task_before_preview() {
    let (mut db, mut panel, t) = project();
    db.post(&t, panel.route, "选区 · src/search.ts:1–1\ninitial")
        .unwrap();
    db.post(&t, panel.route, "写一个快速排序算法").unwrap();
    db.capture(&t, &file("new revision")).unwrap();
    let task = db.task(t.id).unwrap();
    panel.picker = true;
    panel.relays = true;
    panel.change(&panel.action("mode"), "file").unwrap();
    panel
        .target("second.0123456789abcdef00000000", false)
        .unwrap();
    let lang = Lang::new("zh-Hans");
    let mut threads = Vec::new();
    for opt in ["messages", "task", "messages"] {
        panel.change(&panel.action("scope"), opt).unwrap();
        panel.prepare(&db, &task, lang, false).unwrap();
        let req = panel.pending.remove(&panel.route).unwrap();
        assert_eq!(req.count, 1);
        assert_eq!(req.ticket.review, opt == "task");
        assert!(!req.draft.text.contains("选区 ·"));
        if opt == "task" {
            assert!(
                req.draft.text.contains(&task.goal)
                    && req.draft.text.contains("new revision")
                    && req.draft.text.contains("baseline")
            );
        } else {
            assert_eq!(req.draft.text, "写一个快速排序算法");
        }
        threads.push(req.draft.thread);
    }
    assert_eq!(threads[0], threads[2]);
    assert_ne!(threads[0], threads[1]);
    assert_eq!(db.cursor(panel.route).unwrap().through, 0);
    panel.prepare(&db, &task, lang, false).unwrap();
    let req = panel.pending.remove(&panel.route).unwrap();
    db.receive(&req.ticket, "ok").unwrap();
    assert!(!db.task(task.id).unwrap().reviewed);
}

#[test]
fn explicit_quote_is_sent_once_and_only_to_the_selected_channel() {
    let (db, mut panel, task) = project();
    panel.picker = true;
    panel
        .target("first.0123456789abcdef00000000", false)
        .unwrap();
    let quote = "代码摘录 · src/search.ts:1–1\ninitial";
    panel.change(&panel.action("body"), "检查这段").unwrap();
    let key = panel.composer_route(panel.route);
    for text in ["", quote, ""] {
        panel.composers.get_mut(&key).unwrap().quote = text.into();
        panel.prepare(&db, &task, Lang::default(), false).unwrap();
        let req = panel.pending.remove(&panel.route).unwrap();
        assert_eq!(req.draft.text, format!("{text}\n检查这段").trim());
        assert_eq!(req.count, 1);
    }
}

#[test]
fn a_partial_receipt_for_an_old_selection_does_not_trim_the_next_question() {
    let (mut db, panel, task) = project();
    let route = panel.route;
    db.post(&task, route, "选区 · src/search.ts:1–1\ninitial")
        .unwrap();
    // Older builds could split an excerpt at a draft budget boundary.
    let mut old = prepare(&db, &task, route, Lang::default(), Scope::Task, false)
        .unwrap()
        .ticket;
    old.next = crate::store::Cursor {
        through: 0,
        consumed: 8,
    };
    db.receive(&old, "earlier response").unwrap();
    db.post(&task, route, "整条问题").unwrap();
    let next = prepare(&db, &task, route, Lang::default(), Scope::Messages, false).unwrap();
    assert_eq!(next.draft.text, "整条问题");
    assert_eq!(next.ticket.next.consumed, 0);
    assert!(!next.more);
    assert_eq!(db.cursor(route).unwrap().consumed, 8);
}

#[test]
fn a_saved_excerpt_alone_offers_no_empty_assignment_or_history() {
    let (mut db, mut panel, task) = project();
    let lang = Lang::new("zh-Hans");
    db.post(&task, panel.route, "选区 · src/search.ts:1–1\ninitial")
        .unwrap();
    panel.picker = true;
    panel
        .target("first.0123456789abcdef00000000", false)
        .unwrap();
    let ui = Value::from(panel.render(&mut db, lang).unwrap()).to_string();
    assert!(ui.contains("暂无新消息") && !ui.contains("prepare.") && !ui.contains("replay."));
    panel.change(&panel.action("scope"), "task").unwrap();
    panel.prepare(&db, &task, lang, false).unwrap();
    let req = panel.pending.remove(&panel.route).unwrap();
    assert!(req.draft.text.contains(&task.goal));
    assert_eq!(req.count, 0);
    assert!(!req.draft.text.contains("initial"));
    panel
        .target("second.111122223333444455556666", false)
        .unwrap();
    assert_eq!(panel.scope, Scope::Messages);
    panel.change(&panel.action("body"), "只交给这位").unwrap();
    panel.prepare(&db, &task, lang, false).unwrap();
    assert_eq!(panel.pending[&panel.route].draft.text, "只交给这位");
}

#[test]
fn blocked_start_preserves_drafts_and_requires_the_exact_saved_revision() {
    use crate::relay::Snapshot;
    let (mut db, mut panel, task) = project();
    panel.picker = true;
    panel.relays = true;
    panel.workspace_relays = true;
    panel.file_mode = true;
    let lang = Lang::new("zh-Hans");
    panel.change(&panel.action("body"), "local draft").unwrap();
    let snapshot = |id: &str, version, text: &str| {
        FileCheck::Ready(Snapshot {
            id: id.to_string(),
            version,
            file: file(text),
        })
    };
    panel
        .check_collaboration(
            &db,
            &task,
            FileCheck::Blocked(FileIssue::Unsaved),
            false,
            lang,
        )
        .unwrap();
    let warning = Value::from(panel.render(&mut db, lang).unwrap()).to_string();
    assert!(warning.contains("有未保存的修改") && warning.contains("重新检查文件"));
    assert!(!warning.contains("agentRelay") && !warning.contains("captureAuto."));
    panel
        .check_collaboration(&db, &task, snapshot("one", 1, "saved"), false, lang)
        .unwrap();
    let update = Value::from(panel.render(&mut db, lang).unwrap()).to_string();
    assert!(update.contains("记录新版本并预览") && !update.contains("agentRelay"));
    panel
        .check_collaboration(&db, &task, snapshot("two", 1, "reopened"), true, lang)
        .unwrap();
    assert_eq!(db.task(task.id).unwrap().revision, 0);
    assert!(panel.relay.is_none());
    panel
        .check_collaboration(&db, &task, snapshot("two", 2, "latest"), true, lang)
        .unwrap();
    assert_eq!(db.task(task.id).unwrap().revision, 0);
    assert!(panel.relay.is_none());
    panel
        .check_collaboration(&db, &task, snapshot("two", 2, "latest"), true, lang)
        .unwrap();
    let current = db.task(task.id).unwrap();
    assert_eq!(current.revision, 1);
    assert_eq!(current.base.as_deref(), Some("initial"));
    assert_eq!(current.file, Some(file("latest")));
    assert!(!current.running());
    assert_eq!(panel.composer().unwrap().body, "local draft");
    let run = panel.relay.as_ref().unwrap();
    assert!(
        !run.started
            && run.proposal.text.contains("latest")
            && !run.proposal.text.contains("local draft")
    );
}

#[test]
fn unchanged_after_saving_needs_no_new_revision_and_failed_previews_roll_back() {
    use crate::relay::Snapshot;
    let (db, mut panel, task) = project();
    let lang = Lang::default();
    let snap = |text: &str| {
        FileCheck::Ready(Snapshot {
            id: "d".into(),
            version: 3,
            file: file(text),
        })
    };
    panel
        .check_collaboration(
            &db,
            &task,
            FileCheck::Blocked(FileIssue::Unsaved),
            false,
            lang,
        )
        .unwrap();
    panel
        .check_collaboration(&db, &task, snap("initial"), false, lang)
        .unwrap();
    assert!(panel.file_issue.is_none() && !panel.relay.as_ref().unwrap().started);
    assert_eq!(db.task(task.id).unwrap().revision, 0);
    panel.stop_pair(&db).unwrap();
    let huge = "x".repeat(33000);
    panel
        .check_collaboration(&db, &task, snap(&huge), false, lang)
        .unwrap();
    assert_eq!(
        panel.check_collaboration(&db, &task, snap(&huge), true, lang),
        Err(Fault::TooLarge)
    );
    assert_eq!(db.task(task.id).unwrap().revision, 0);
    assert!(panel.relay.is_none());
}

#[test]
fn repeated_empty_posts_keep_the_room_and_never_reuse_an_earlier_message() {
    for locale in ["zh-Hans", "en-US"] {
        let (mut db, mut panel, task) = project();
        panel.picker = true;
        panel.relays = true;
        panel.workspace_relays = true;
        let lang = Lang::new(locale);
        let hint = lang.t(
            "请先输入消息或引用选区",
            "Type a message or quote code first",
        );
        db.post(&task, panel.route, "选区 · src/search.ts:1–1\ninitial")
            .unwrap();
        db.post(&task, panel.route, "写一个快速排序算法").unwrap();
        for whitespace in ["", "  ", "\u{3000}\t\n", ""] {
            panel.change(&panel.action("body"), whitespace).unwrap();
            panel.post(&db, &task).unwrap();
            let view = Value::from(panel.render(&mut db, lang).unwrap()).to_string();
            assert!(
                view.contains(hint) && view.contains("auto.") && view.contains("manual."),
                "{view}"
            );
            assert_eq!(view.matches("写一个快速排序算法").count(), 1);
            assert!(!view.contains("agentDraft") && !view.contains("agentRelay"));
        }
        assert_eq!(db.messages(panel.route, 0, i64::MAX, 20).unwrap().len(), 2);
        assert_eq!(db.cursor(panel.route).unwrap().through, 0);
        assert!(panel.pending.is_empty() && panel.relay.is_none());
        panel
            .change(&panel.action("body"), "  a follow-up  ")
            .unwrap();
        let view = Value::from(panel.render(&mut db, lang).unwrap()).to_string();
        assert!(!view.contains(hint));
        panel.post(&db, &task).unwrap();
        let notes = db.chat(&task, panel.route, i64::MAX, 20).unwrap();
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[1].text, "a follow-up");
        assert_eq!(panel.composer().unwrap().body, "");
    }
}

#[test]
fn empty_private_save_is_local_to_its_composer_and_quote_alone_is_valid() {
    let (mut db, mut panel, task) = project();
    panel.picker = true;
    let lang = Lang::default();
    let room = panel.route;
    panel
        .target("first.0123456789abcdef00000000", true)
        .unwrap();
    let private = panel.route;
    panel.post(&db, &task).unwrap();
    let hint = "Type a message or quote code first";
    assert!(Value::from(panel.render(&mut db, lang).unwrap())
        .to_string()
        .contains(hint));
    assert!(db.messages(private, 0, i64::MAX, 1).unwrap().is_empty());
    panel.target("room", true).unwrap();
    assert!(!Value::from(panel.render(&mut db, lang).unwrap())
        .to_string()
        .contains(hint));
    panel
        .target("first.0123456789abcdef00000000", true)
        .unwrap();
    let key = panel.composer_route(private);
    let quote = "Code excerpt · src/search.ts:1–1\ninitial";
    panel.composers.get_mut(&key).unwrap().quote = quote.into();
    assert!(!Value::from(panel.render(&mut db, lang).unwrap())
        .to_string()
        .contains(hint));
    panel.post(&db, &task).unwrap();
    panel.post(&db, &task).unwrap();
    let notes = db.chat(&task, private, i64::MAX, 3).unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].text, quote);
    assert!(db.chat(&task, room, i64::MAX, 3).unwrap().is_empty());
    assert!(panel.composer().unwrap().quote.is_empty());
}

#[test]
fn reopening_a_linked_task_requires_an_explicit_file_choice() {
    let (mut db, mut panel, task) = project();
    let l = Lang::new("zh-Hans");
    panel.picker = true;
    panel.relays = true;
    panel.workspace_relays = true;
    panel.open_saved(&task);
    let screen = Value::from(panel.render(&mut db, l).unwrap()).to_string();
    assert!(screen.contains("自由协作") && screen.contains("开始自动协作"));
    assert!(!screen.contains(&file("initial").path) && !panel.file_mode);
    panel.change(&panel.action("mode"), "file").unwrap();
    assert!(panel.file_mode);
    panel.file_issue = Some(FileIssue::Missing);
    let screen = Value::from(panel.render(&mut db, l).unwrap()).to_string();
    assert!(screen.contains("重新检查文件"));
    panel.change(&panel.action("mode"), "workspace").unwrap();
    assert!(!panel.file_mode && panel.file_issue.is_none());
    panel.change(&panel.action("body"), "quicksort").unwrap();
    panel.preview_workspace(&db, &task, l).unwrap();
    let proposal = &panel.relay.as_ref().unwrap().proposal;
    assert_eq!(proposal.wire()["scope"], "workspace");
    assert!(proposal.text.contains("quicksort") && !proposal.text.contains("initial"));
    panel.stop_pair(&db).unwrap();
    assert_eq!(panel.composer().unwrap().body, "quicksort");
    assert_eq!(db.latest_public(task.id).unwrap(), 0);
    panel.workspace_relays = false;
    let unsupported = Value::from(panel.render(&mut db, l).unwrap()).to_string();
    assert!(!unsupported.contains("开始自动协作") && unsupported.contains("不支持自由协作"));
}

#[test]
fn workspace_preview_leaves_hidden_and_private_inputs_alone() {
    let (db, mut p, t) = project();
    p.change(&p.action("body"), "hidden text").unwrap();
    p.overview = true;
    p.preview_workspace(&db, &t, Lang::default()).unwrap();
    assert!(p.relay.take().unwrap().staged.is_none());
    p.overview = false;
    p.route.private = true;
    p.change(&p.action("body"), "private note").unwrap();
    p.preview_workspace(&db, &t, Lang::default()).unwrap();
    assert!(!p.relay.unwrap().proposal.text.contains("private note"));
}

#[test]
fn free_preview_reserves_room_for_review_before_granting_a_turn() {
    let (db, mut panel, t) = project();
    let lang = Lang::new("zh-Hans");
    for n in 0..19 {
        db.post(&t, panel.route, &format!("note-{n}")).unwrap();
    }
    panel.change(&panel.action("body"), "unsent").unwrap();
    panel.preview_workspace(&db, &t, lang).unwrap();
    assert!(panel.relay.is_none() && panel.notice.contains("尚未启动"));
    assert_eq!(panel.composer().unwrap().body, "unsent");
    assert_eq!(db.latest_public(t.id).unwrap(), 19);
    panel.change(&panel.action("body"), "").unwrap();
    panel.preview_workspace(&db, &t, lang).unwrap();
    let run = panel.relay.as_mut().unwrap();
    run.start(&db, None).unwrap();
    run.reply(&db, None, "builder answer", lang).unwrap();
    assert_eq!(run.proposal.text.matches("note-").count(), 19);
    assert!(run.proposal.text.contains("builder answer"));
    run.stop(&db).unwrap();
}

#[test]
fn changing_back_to_free_discards_only_the_unconfirmed_file() {
    let db = Store::memory();
    let mut p = Panel::new(PathBuf::new(), true);
    p.landing = true;
    p.change("goal", "Sort").unwrap();
    p.change("criteria", "ascending").unwrap();
    let l = Lang::new("zh-Hans");
    let start = serde_json::json!(view::tasks(&p, &[], l)).to_string();
    assert!(start.contains("自由协作") && !start.contains("关联当前文件"));
    p.change("newMode", "file").unwrap();
    p.baseline = Some(file("old text"));
    p.selection = Some("excerpt".into());
    p.change("newMode", "workspace").unwrap();
    assert!(p.baseline.is_none() && p.selection.is_none());
    p.create(&db).unwrap();
    let task = db.task(p.route.task).unwrap();
    assert!(task.file.is_none() && task.goal == "Sort" && task.criteria == "ascending");
}

#[test]
fn task_drafts_follow_file_choice_even_for_private_and_reopened_tasks() {
    let (mut db, mut panel, base) = project();
    db.capture(&base, &file("unpublished revision")).unwrap();
    let t = db.task(base.id).unwrap();
    panel.picker = true;
    panel.relays = true;
    panel.workspace_relays = true;
    let lang = Lang::new("zh-Hans");
    for private in [false, true] {
        let mut threads = Vec::new();
        for mode in [None, Some("file"), Some("workspace")] {
            panel.open_saved(&t);
            if let Some(mode) = mode {
                panel.change(&panel.action("mode"), "file").unwrap();
                panel.change(&panel.action("mode"), mode).unwrap();
            }
            panel
                .target("second.0123456789abcdef00000000", private)
                .unwrap();
            if !private {
                panel.change(&panel.action("scope"), "task").unwrap();
            }
            panel.prepare(&db, &t, lang, false).unwrap();
            let view = Value::from(panel.render(&mut db, lang).unwrap()).to_string();
            let draft = panel.pending.remove(&panel.route).unwrap();
            let with_file = mode == Some("file");
            assert!(draft.draft.text.contains(&t.goal) && draft.draft.text.contains(&t.criteria));
            assert_eq!(draft.draft.text.contains("src/search.ts"), with_file);
            assert_eq!(
                draft.draft.text.contains("unpublished revision"),
                with_file && !private
            );
            assert_eq!(draft.draft.text.contains("initial"), with_file && !private);
            assert_eq!(draft.ticket.review, with_file && !private);
            assert_eq!(view.contains("文件路径"), with_file && private);
            assert_eq!(view.contains("两版文件全文"), with_file && !private);
            threads.push(draft.draft.thread);
        }
        assert_ne!(threads[0], threads[1]);
        assert_eq!(threads[0], threads[2]);
    }
}

#[test]
fn close_offers_release_only_after_the_last_owned_view_is_cleaned_up() {
    let app = Teams::default();
    let first = ("workspace".to_string(), 1, "panel".to_string());
    let second = ("workspace".to_string(), 2, "panel".to_string());
    for key in [&first, &second] {
        app.views
            .lock()
            .unwrap()
            .insert(key.clone(), Some(Panel::new(PathBuf::new(), true)));
    }
    let keep = ScopedViewResult::Keep(ViewResult::Unchanged);
    assert_eq!(app.close(&first).unwrap(), keep);
    assert_eq!(app.close(&first).unwrap(), keep);
    assert_eq!(
        app.close(&second).unwrap(),
        ScopedViewResult::ReleaseBackend
    );
    assert_eq!(app.close(&second).unwrap(), keep);
}

#[test]
fn a_close_that_overtakes_an_event_leaves_cleanup_to_its_handler() {
    let app = Teams::default();
    let key = ("workspace".to_string(), 1, "busy".to_string());
    app.views.lock().unwrap().insert(key.clone(), None);
    assert_eq!(
        app.close(&key).unwrap(),
        ScopedViewResult::Keep(ViewResult::Unchanged)
    );
    assert!(!app.views.lock().unwrap().contains_key(&key));
}
