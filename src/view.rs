//! Native controls only. The host owns input focus, theme, scrolling, and the consent sheet.
use crate::app::{Composer, Panel};
use crate::editor::FileIssue;
use crate::handoff::Scope;
use crate::lang::{short, Lang, Result};
use crate::store::{Role, Store, Task};
use serde_json::{json, Value};

pub const PAGE: u32 = 3;

fn label(text: impl AsRef<str>, style: &str, tone: &str) -> Value {
    json!({"type":"label","text":short(text.as_ref(),1024),"style":style,"tone":tone})
}
fn body(text: &str) -> Value {
    json!({"type":"label","text":short(text,1024)})
}
fn note(text: impl AsRef<str>) -> Value {
    label(text, "caption", "secondary")
}
fn banner(text: impl AsRef<str>, tone: &str) -> Value {
    json!({"type":"banner","text":short(text.as_ref(),480),"tone":tone})
}
fn button(id: impl AsRef<str>, text: &str) -> Value {
    json!({"type":"button","id":id.as_ref(),"text":short(text,120)})
}
fn primary(id: impl AsRef<str>, text: &str) -> Value {
    let mut b = button(id, text);
    b["tone"] = json!("primary");
    b
}
fn row(items: Vec<Value>) -> Value {
    json!({"type":"row","children":items})
}
fn field(id: impl AsRef<str>, label: &str, placeholder: &str, value: &str) -> Value {
    json!({"type":"textField","id":id.as_ref(),"label":label,"placeholder":placeholder,"value":value,"width":"fill"})
}
fn choices(id: String, value: &str, options: &[(&str, &str)]) -> Value {
    let options = options
        .iter()
        .map(|(key, name)| json!({"value":key,"label":name}))
        .collect::<Vec<_>>();
    json!({"type":"segmented","id":id,"value":value,"options":options})
}

fn collaboration_mode(id: String, file: bool, l: Lang) -> Value {
    let mut mode = choices(
        id,
        if file { "file" } else { "workspace" },
        &[
            ("workspace", l.t("自由协作", "Free collaboration")),
            ("file", l.t("指定文件", "Specific file")),
        ],
    );
    mode["info"] = json!(l.t(
        "自由协作不自动附加文件。两位成员仍可按已有权限操作项目。指定文件会核对文件版本，并将快照交给成员。",
        "Free collaboration attaches no file. Agents retain their project permissions. Specific file checks revisions and shares snapshots.",
    ));
    mode
}

pub fn tasks(p: &Panel, tasks: &[(i64, String)], l: Lang) -> Vec<Value> {
    let mut out = vec![
        label(l.t("新建协作任务", "New task"), "title", "accent"),
        note(l.t(
            "默认自由协作。填写目标即可，按需选择文件。",
            "Start with a goal. Free collaboration needs no linked file.",
        )),
        field(
            "goal",
            l.t("目标", "Goal"),
            l.t("要解决什么问题？", "What needs fixing?"),
            &p.goal,
        ),
        field(
            "criteria",
            l.t("验收", "Check"),
            if !p.file_mode {
                l.t("可选，如何验证结果？", "Optional check")
            } else {
                l.t("如何确认已解决？", "How will you verify it?")
            },
            &p.criteria,
        ),
    ];
    out.push(collaboration_mode("newMode".into(), p.file_mode, l));
    if !p.file_mode {
        out.push(primary("create", l.t("创建任务", "Create task")));
    } else if let Some(file) = &p.baseline {
        out.push(note(format!("v0 · {}", file.path)));
        out.push(row(vec![
            primary("create", l.t("创建任务", "Create task")),
            button("detach", l.t("取消关联", "Detach")),
        ]));
    } else {
        out.push(row(vec![
            button("attach", l.t("关联当前文件", "Link active file")),
            button(
                "selected",
                l.t("关联文件并保存选区", "Link file and save selection"),
            ),
        ]));
    }
    if let Some(quote) = &p.selection {
        out.push(banner(
            l.t(
                "初始选区只在任务详情中查看。需要发送代码时，请点「引用选区」。",
                "This selection stays in task details. Use Quote code to attach it to a message.",
            ),
            "accent",
        ));
        out.push(note(short(quote, 240)));
    }
    if p.baseline.is_some() {
        out.push(note(l.t(
            "文件基线包含未保存的编辑，仅存于本项目的插件数据目录。",
            "Baseline includes unsaved changes. Stored in this project's private plugin data.",
        )));
    }
    if !p.notice.is_empty() {
        out.push(banner(&p.notice, "accent"));
    }
    if !tasks.is_empty() {
        out.push(label(
            l.t("最近任务", "Recent tasks"),
            "strong",
            "secondary",
        ));
        for (id, goal) in tasks {
            let title = format!(
                "T{id} · {}",
                short(&goal.split_whitespace().collect::<Vec<_>>().join(" "), 22)
            );
            out.push(button(format!("open.{id}"), &title));
        }
        if let Some((id, _)) = tasks.last().filter(|(id, _)| *id > 1) {
            out.push(button(
                format!("older.{id}"),
                l.t("更早的任务", "Older tasks"),
            ));
        }
    }
    if p.task_before != i64::MAX {
        out.push(button("latest", l.t("返回最新任务", "Latest tasks")));
    }
    out
}

fn group(style: &str, children: Vec<Value>) -> Value {
    json!({"type":"section","style":style,"children":children})
}

fn action(p: &Panel, name: &str, title: &str, kind: &str) -> Value {
    let mut b = primary(p.action(name), title);
    if p.picker {
        b["agentPreview"] = json!(kind);
    }
    b
}

fn pair(p: &Panel, l: Lang, enabled: bool) -> Value {
    json!({"type":"agentPair","id":p.action("pair"),
        "label":l.t("负责实现","Builder"),"peerLabel":l.t("负责审查","Reviewer"),
        "enabled":enabled})
}

fn state(t: &Task, l: Lang) -> (&'static str, &'static str) {
    if t.accepted {
        (l.t("已验收", "Accepted"), "success")
    } else if t.paused {
        (l.t("已暂停", "Paused"), "secondary")
    } else if t.running() {
        (l.t("协作中", "Running"), "accent")
    } else if t.ready() {
        (l.t("待你验收", "Awaiting acceptance"), "success")
    } else if t.reviewed {
        (l.t("已收到审查意见", "Feedback received"), "accent")
    } else if t.changed() {
        (l.t("待审查", "Needs review"), "warning")
    } else if !t.run_state.is_empty() {
        (l.t("已停止", "Stopped"), "warning")
    } else {
        (l.t("待启动", "Ready to start"), "accent")
    }
}

fn header(p: &Panel, t: &Task, l: Lang) -> Vec<Value> {
    let (state, tone) = if p.route.private && p.picker && !p.overview && t.active() && !t.ready() {
        (l.t("私聊", "Private chat"), "accent")
    } else {
        state(t, l)
    };
    let mut top = vec![
        button("tasks", l.t("全部任务", "Tasks")),
        label(state, "caption", tone),
    ];
    if p.detail.is_none() && !t.running() {
        if p.overview || (p.picker && p.route.private && p.route.member.is_none()) {
            top.push(button(p.action("chat"), l.t("返回讨论", "Back to chat")));
        } else if !t.ready() {
            // A reviewed run already has the prominent action below.
            top.push(button(p.action("details"), l.t("任务详情", "Details")));
        }
    }
    let mut out = vec![
        row(top),
        json!({"type":"label","style":"title","text":short(&t.goal,160)}),
    ];
    if t.workspace_run && (t.ready() || t.accepted || t.running()) {
        out.push(note(format!(
            "T{} · {}",
            t.id,
            l.t("自由协作", "Free collaboration")
        )));
    } else if p.file_mode || t.accepted || t.ready() || (p.overview && t.reviewed) {
        if let Some(file) = &t.file {
            out.push(note(format!("T{} · {} · v{}", t.id, file.path, t.revision)));
        }
    }
    if !p.notice.is_empty() {
        out.push(banner(&p.notice, "accent"));
    }
    out
}

fn file_check_message(issue: &FileIssue, path: &str, l: Lang) -> String {
    let file = short(path, 120);
    let message = match issue {
        FileIssue::Unsaved => l.t(
            "「{file}」有未保存的修改。请确认并保存文件，再重新检查。",
            "{file} has unsaved changes. Review and save the file, then check again.",
        ),
        FileIssue::Missing => l.t(
            "请打开关联文件「{file}」，再重新检查。",
            "Open the linked file {file}, then check again.",
        ),
        FileIssue::OtherFile => l.t(
            "当前文件与任务不符。请切换到「{file}」，再重新检查。",
            "Switch to the linked file {file}, then check again.",
        ),
        FileIssue::ReadOnly => l.t(
            "「{file}」为只读。请打开可编辑的关联文件，再重新检查。",
            "{file} is read-only. Open the editable linked file, then check again.",
        ),
        FileIssue::Changed => l.t(
            "检查期间「{file}」的状态发生变化。请重新打开文件并检查。",
            "The state of {file} changed during the check. Reopen the file and check again.",
        ),
        FileIssue::NewRevision { .. } => l.t(
            "「{file}」已保存，内容与任务记录不同。记录新版本会使旧审查失效，确认授权后才会启动协作。",
            "The saved file {file} differs from the task. Capturing it invalidates earlier reviews. Collaboration still requires your approval.",
        ),
    };
    message.replace("{file}", &file)
}

fn next_step(out: &mut Vec<Value>, p: &Panel, t: &Task, l: Lang) {
    if t.accepted {
        return;
    }
    if t.paused {
        out.push(primary(p.action("resume"), l.t("继续任务", "Resume task")));
        return;
    }
    if t.ready() {
        if !p.overview {
            out.push(primary(
                p.action("details"),
                if t.workspace_run {
                    l.t("查看结果并验收", "Review result")
                } else {
                    l.t("查看改动并验收", "Review changes")
                },
            ));
        }
        return;
    }
    if p.picker && t.active() {
        out.push(pair(p, l, p.pending.is_empty()));
    }
    if let Some(route) = p.pending.keys().find(|r| r.task == t.id) {
        if route != &p.route || p.overview {
            out.push(button(
                p.action("pending"),
                l.t("回到待处理草稿", "Return to draft"),
            ));
        }
        return;
    }
    if !p.supported {
        out.push(banner(l.t("当前宿主未开放 Agent 会话。请确认已信任本地项目，仍可在此记录消息。",
           "Agent sessions unavailable. Check project trust. You can still save local messages."),"warning"));
        return;
    }
    // Private messages have their own recipient and preview. Never put a
    // second primary action for both participants above a private composer.
    if p.route.private || p.manual {
        return;
    }
    out.push(collaboration_mode(p.action("mode"), p.file_mode, l));
    if !p.relays {
        return;
    }
    if !p.file_mode && !p.workspace_relays {
        out.push(note(l.t(
            "当前版本不支持自由协作。请更新桌面端，或手动选择指定文件。",
            "Update the desktop for free collaboration or explicitly choose a file.",
        )));
        return;
    }
    if p.file_mode && t.file.is_none() {
        out.push(primary(
            p.action("capture"),
            l.t("关联当前文件", "Link active file"),
        ));
        out.push(note(l.t(
            "打开并保存要修改的文件，关联后即可启动自动协作。",
            "Open and save a file, then link it for automatic collaboration.",
        )));
        return;
    }
    let (key, title) = if let Some(issue) = &p.file_issue {
        if let Some(file) = &t.file {
            out.push(banner(file_check_message(issue, &file.path, l), "warning"));
        }
        if matches!(issue, FileIssue::NewRevision { .. }) {
            (
                "captureAuto",
                l.t("记录新版本并预览", "Capture and preview"),
            )
        } else {
            ("auto", l.t("重新检查文件", "Recheck file"))
        }
    } else {
        ("auto", l.t("开始自动协作", "Start collaboration"))
    };
    let mut start = action(p, key, title, "relay");
    if p.picker {
        start["width"] = json!("fill");
        start["icon"] = json!("run");
    }
    out.push(start);
    if p.file_issue.is_some() {
        return;
    }
    out.push(note(if p.file_mode {
        l.t("确认后，一人修改代码，另一人审查。最多 3 轮，最后由你验收。",
            "After you confirm, one agent edits and the other reviews. Up to 3 rounds, then you decide.")
    } else {
        l.t("按需求实现和审查，不附加文件。最多 3 轮，最后由你验收。",
            "Work from the request without attaching a file. Up to 3 rounds, then you decide.")
    }));
}

fn run_notice(t: &Task, l: Lang) -> Option<Value> {
    if t.accepted || t.paused || t.reviewed {
        return None;
    }
    let text = match t.run_state.as_str() {
        "limit" => l.t(
            "已达三轮上限。请检查最后一条返工意见。",
            "Three rounds reached. Check the last revision request.",
        ),
        "unclear" => l.t(
            "审查未明确给出本版结论。请核对意见后再审查。",
            "No clear verdict for this version. Inspect the feedback and review again.",
        ),
        "unchanged" => l.t(
            "没有可审查的新改动。请检查实现回复。",
            "No new changes to review. Check the implementation reply.",
        ),
        "stopped" => l.t(
            "已停止。现有文件和记录已保留。",
            "Stopped. Changes and messages are preserved.",
        ),
        _ => return None,
    };
    Some(banner(text, "warning"))
}

pub fn task(p: &Panel, db: &Store, t: &Task, l: Lang) -> Result<Vec<Value>> {
    if let Some(r) = &p.relay {
        return relay_panel(p, db, t, r, l);
    }
    let mut out = header(p, t, l);
    if t.running() {
        out.push(banner(
            l.t(
                "另一个窗口正在协作。请在原窗口停止，或稍后刷新。",
                "Another window is running this task. Stop it there or refresh later.",
            ),
            "warning",
        ));
        out.push(button("refresh", l.t("刷新任务", "Refresh task")));
        return Ok(out);
    }
    if let Some((id, page)) = p.detail {
        let msg = db.message(p.route, id)?;
        let pages = msg.text.chars().count().div_ceil(800).max(1);
        let index = page.min(pages - 1);
        let excerpt = msg
            .text
            .chars()
            .skip(index * 800)
            .take(800)
            .collect::<String>();
        out.push(label(
            format!(
                "{} · #{} · v{} · {}/{}",
                l.speaker(&msg.author),
                id,
                msg.revision,
                index + 1,
                pages
            ),
            "caption",
            "accent",
        ));
        let mut actions = vec![button(p.action("back"), l.t("返回", "Back"))];
        if index > 0 {
            actions.push(button(p.action("prev"), l.t("上一页", "Previous")));
        }
        if index + 1 < pages {
            actions.push(button(p.action("next"), l.t("下一页", "Next")));
        }
        out.push(row(actions));
        out.push(body(&excerpt));
        return Ok(out);
    }
    if let Some(help) = run_notice(t, l) {
        out.push(help)
    }
    let archive = p.picker && p.route.private && p.route.member.is_none();
    if !archive {
        next_step(&mut out, p, t, l);
    }
    if p.overview {
        overview(&mut out, p, db, t, l)?;
        return Ok(out);
    }
    if archive {
        out.push(banner(
            l.t(
                "旧版私聊仅供查阅，没有关联到当前 Agent。",
                "Previous private notes are read-only and not linked to a current agent.",
            ),
            "warning",
        ));
        out.push(note(l.name(p.route.who)));
    } else if p.picker && t.active() && !t.ready() {
        if p.route.private {
            out.push(json!({"type":"agentTarget","id":p.action("audience"),"text":l.t("团队讨论","Team chat"),"value":p.route.target()}));
        } else {
            out.push(label(l.t("团队讨论", "Team chat"), "strong", "secondary"));
        }
    } else if !p.picker {
        out.push(choices(
            p.action("tab"),
            if p.route.private { "private" } else { "room" },
            &[
                ("room", l.t("团队讨论", "Team chat")),
                ("private", l.t("私聊", "Private")),
            ],
        ));
        out.push(choices(
            p.action("member"),
            p.route.who.key(),
            &[
                ("build", l.name(Role::Build)),
                ("review", l.name(Role::Review)),
            ],
        ));
    }
    history(&mut out, p, db, t, l)?;
    if t.active() && !archive && !t.ready() {
        let controls = composer(p, db, t, l)?;
        if p.picker {
            out.push(group("footer", controls))
        } else {
            out.extend(controls)
        }
    }
    Ok(out)
}

fn history(out: &mut Vec<Value>, p: &Panel, db: &Store, t: &Task, l: Lang) -> Result<()> {
    let messages = db.chat(t, p.route, p.before, PAGE + 1)?;
    if messages.len() > PAGE as usize {
        out.push(button(p.action("older"), l.t("更早消息", "Older messages")));
    }
    if messages.is_empty() {
        if p.route.private && p.picker && p.supported && p.route.member.is_some() {
            out.push(label(
                l.t("单独问这位成员", "Ask this agent privately"),
                "strong",
                "secondary",
            ));
            out.push(body(l.t(
                "在下方输入问题，按回车预览。打开草稿后，在会话里发送。另一位成员看不到这条私信。",
                "Type below and press Enter to preview. Open the draft and send it in the agent tab. The other agent won't see it.",
            )));
        } else if p.route.private {
            out.push(note(l.t(
                "这段私聊只有你和所选成员使用。私信不会加入团队讨论。",
                "Private messages stay between you and the selected agent.",
            )));
        } else {
            out.push(label(
                l.t("验收条件", "Acceptance criteria"),
                "strong",
                "secondary",
            ));
            out.push(body(&short(&t.criteria, 180)));
        }
    }
    let entries = messages
        .iter()
        .skip(messages.len().saturating_sub(PAGE as usize));
    for msg in entries {
        let mut head = vec![label(
            if t.file.is_some() && p.file_mode {
                format!("{} · v{}", l.speaker(&msg.author), msg.revision)
            } else {
                l.speaker(&msg.author).to_owned()
            },
            "caption",
            if msg.revision < t.revision {
                "muted"
            } else if msg.author == "review" {
                "accent"
            } else {
                "secondary"
            },
        )];
        if msg.text.chars().nth(180).is_some() {
            head.push(button(
                p.action(&format!("full-{}", msg.id)),
                l.t("全文", "Read more"),
            ));
        }
        let content = vec![row(head), body(&short(&msg.text, 180))];
        if p.picker {
            out.push(group("card", content))
        } else {
            out.extend(content)
        }
    }
    if p.before != i64::MAX {
        out.push(button(
            p.action("newest"),
            l.t("最新消息", "Latest messages"),
        ));
    }
    Ok(())
}

fn delivery_summary(t: &Task, route: crate::store::Route, scope: Scope, l: Lang) -> &'static str {
    if scope == Scope::Messages {
        l.t("仅含消息，不附任务背景", "Messages without task context")
    } else if scope.reviews_file(t, route) {
        l.t(
            "含目标、验收条件和两版文件全文",
            "Goal, checks and both full file versions",
        )
    } else if scope == Scope::File {
        l.t("含目标、验收条件和文件路径", "Goal, checks and file path")
    } else {
        l.t("含目标和验收条件", "Goal and checks")
    }
}

fn composer(p: &Panel, db: &Store, t: &Task, l: Lang) -> Result<Vec<Value>> {
    let route = p.route;
    let mut out = vec![];
    if let Some(pending) = p.pending.get(&route) {
        let details = delivery_summary(t, route, pending.scope, l);
        out.push(note(format!(
            "{} · {} {} · {}",
            l.name(route.who),
            pending.count,
            l.t(
                "条消息",
                if pending.count == 1 {
                    "message"
                } else {
                    "messages"
                }
            ),
            details
        )));
        if pending.more {
            out.push(note(l.t(
                "分享回复后可继续下一批。",
                "Share a reply before the next batch.",
            )));
        }
        out.push(note(if pending.ticket.staged.is_some() {
            l.t("在会话中发送。分享回复时，原始输入和回复会一起记入当前频道。",
                "Send in the agent tab. Sharing a reply saves your original note and the answer in this channel.")
        } else {
            l.t("在 Agent 标签页发送，再点「分享回复」带回本任务。",
                "Send in the agent tab. Choose Share reply there to bring the answer back.")
        }));
        let mut b = primary(&pending.ticket.node, l.t("检查草稿", "Review draft"));
        b["agentDraft"] = json!(pending.draft);
        out.push(row(vec![
            b,
            button(p.action("withdraw"), l.t("返回编辑", "Back to editing")),
        ]));
        return Ok(out);
    }
    if p.manual && !route.private {
        out.push(note(l.t(
            "选择收件人和要附带的内容。",
            "Choose a recipient and what to include.",
        )));
        let mut target = json!({"type":"agentTarget","id":p.action("assignee")});
        if let Some(key) = route.target() {
            target["value"] = json!(key);
        }
        out.push(target);
        let mut actions = vec![button(
            p.action("cancelManual"),
            l.t("返回讨论", "Back to chat"),
        )];
        if route.member.is_some() {
            out.push(choices(
                p.action("scope"),
                if p.scope == Scope::Task {
                    "task"
                } else {
                    "messages"
                },
                &[
                    ("messages", l.t("仅发消息", "Messages only")),
                    ("task", l.t("附任务背景", "Include task")),
                ],
            ));
            let cursor = db.discussion_cursor(t, route)?;
            let can_replay = cursor.through > db.chat_start(t, route)?;
            let has_input = p.composer().is_some_and(Composer::has_content);
            if p.scope == Scope::Task || has_input || !db.unread(route, cursor, 1)?.is_empty() {
                out.push(note(delivery_summary(t, route, p.draft_scope(t), l)));
                actions.push(action(
                    p,
                    "prepare",
                    l.t("预览交办", "Preview draft"),
                    "draft",
                ));
            } else {
                out.push(note(l.t(
                    "暂无新消息。可返回讨论输入消息，或选择「附任务背景」。",
                    "No new messages. Go back to type a message or choose Include task.",
                )));
            }
            if can_replay {
                actions.push(button(
                    p.action("replay"),
                    l.t("附近期历史", "Include history"),
                ));
            }
        }
        out.push(row(actions));
        return Ok(out);
    }
    let input = p.composer();
    if let Some(c) = input.filter(|s| !s.quote.is_empty()) {
        out.push(note(short(&c.quote, 90)));
        out.push(button(p.action("remove"), l.t("取消引用", "Remove quote")));
    }
    let direct = route.private && p.supported && p.picker;
    let hint = if direct {
        l.t("输入问题，回车预览", "Type a question, Enter to preview")
    } else if route.private {
        l.t("写给所选成员，不进入讨论", "Write a private message")
    } else {
        l.t("输入讨论消息", "Type a message")
    };
    let mut message = field(
        p.action("body"),
        if direct {
            l.t("私信", "Private")
        } else {
            l.t("消息", "Message")
        },
        hint,
        input.map_or("", |c| c.body.as_str()),
    );
    message["info"] = json!(if !p.supported {
        l.t("当前仅能保存本地消息。信任项目并启用原生 Agent 后可使用会话。", "Only local notes are available. Trust the project and enable a native agent to use conversations.")
    } else if route.private {
        l.t("「存到本地」只记下这条私信，不会发送。预览后可在会话里发送。分享回复时也会保存原始输入。", "Save locally keeps a note without sending. Preview the draft, then send it in the agent tab. Sharing a reply also saves the original input.")
    } else if !p.picker {
        l.t(
            "加入讨论只保存本地记录。准备草稿后请在原生会话中确认和发送。",
            "Add to chat saves a local note. Prepare a draft to review and send in the agent tab.",
        )
    } else {
        l.t("加入讨论只保存本地记录。开始协作时两位成员可见，也可以点「交给一人」指定收件人。", "Add to chat saves a local note. Both agents receive it when you start collaboration. Assign one lets you choose a single recipient.")
    });
    out.push(message);
    let mut actions = vec![button(p.action("quote"), l.t("引用选区", "Quote code"))];
    if route.private {
        actions.push(button(p.action("post"), l.t("存到本地", "Save locally")));
        if p.supported {
            actions.push(action(p, "prepare", l.t("预览私信", "Preview"), "draft"));
        }
    } else {
        if p.picker {
            actions.push(button(p.action("manual"), l.t("交给一人", "Assign one")));
        } else if p.supported {
            actions.push(button(
                p.action("prepare"),
                l.t("准备草稿", "Prepare draft"),
            ));
        }
        let post = l.t("加入讨论", "Add to chat");
        actions.push(if p.picker && p.relays {
            button(p.action("post"), post)
        } else {
            primary(p.action("post"), post)
        });
    }
    if (!p.picker || route.private)
        && p.supported
        && db.cursor(route)?.through > db.chat_start(t, route)?
    {
        actions.push(button(
            p.action("replay"),
            l.t("附近期历史", "Include history"),
        ));
    }
    out.push(row(actions));
    if input.is_some_and(Composer::needs_input) {
        out.push(label(
            l.t(
                "请先输入消息或引用选区。",
                "Type a message or quote code first.",
            ),
            "caption",
            "accent",
        ));
        return Ok(out);
    }
    if direct {
        return Ok(out);
    }
    out.push(note(if !p.supported {
        l.t("仅保存在本项目。", "Saved only in this project.")
    } else if route.private {
        l.t(
            "仅交给所选成员。预览后在会话里发送。",
            "Only the selected agent. Send in the agent tab after preview.",
        )
    } else {
        if p.workspace_relays && !p.file_mode {
            l.t(
                "可直接开始协作。授权后，本条消息会加入讨论。",
                "Start directly. Approval adds this message to the discussion.",
            )
        } else {
            l.t(
                "点「加入讨论」保存，启动协作时一起交给成员。",
                "Add to chat saves a note to share when the task starts.",
            )
        }
    }));
    Ok(out)
}
fn relay_panel(
    p: &Panel,
    db: &Store,
    t: &Task,
    r: &crate::relay::Relay,
    l: Lang,
) -> Result<Vec<Value>> {
    let step = r.proposal.step;
    let mut out = vec![
        label(&t.goal, "title", "accent"),
        if r.workspace_scope() {
            note(format!(
                "T{} · {}",
                t.id,
                l.t("自由协作", "Free collaboration")
            ))
        } else {
            note(format!(
                "T{} · {} · v{}",
                t.id,
                t.file.as_ref().map_or("", |f| f.path.as_str()),
                t.revision
            ))
        },
    ];
    if p.picker {
        out.push(pair(p, l, false));
    }
    let mut offer = primary(
        r.node(),
        if r.started {
            l.t("等待本轮回复", "Waiting for reply")
        } else if p.picker {
            l.t("查看授权内容", "Review authorization")
        } else {
            l.t("选择 Agent 并启动", "Choose agents and start")
        },
    );
    offer["agentRelay"] = r.proposal.wire();
    offer["enabled"] = json!(!r.started);
    if !r.started {
        out.push(label(
            l.t("等待授权", "Awaiting authorization"),
            "strong",
            "accent",
        ));
        out.push(body(&t.criteria));
        if r.workspace_scope() {
            out.push(note(l.t("只共享目标、验收条件、公开讨论和最终回复。Agent 可按已有权限操作项目。","Share the goal, checks, public discussion and final replies. Agents retain project permissions.")));
            if let Some(input) = &r.staged {
                out.push(label(
                    l.t("授权后加入讨论", "Added to chat on approval"),
                    "strong",
                    "accent",
                ));
                out.push(body(&short(input, 240)));
            }
        } else {
            out.push(note(l.t("共享目标、验收条件、文件快照、已记录的讨论和每轮最终回复。私聊和草稿不会共享。",
          "Share the goal, checks, file snapshots, saved discussion and final replies. Private messages and drafts stay out.")));
        }
        out.push(note(l.t("最多 3 轮或 15 分钟，关闭侧栏即停止。审查通过后由你验收。",
          "Up to 3 rounds or 15 minutes. Closing the panel stops the run. You decide whether to accept.")));
        out.push(row(vec![
            offer,
            button("withdrawRelay", l.t("返回任务", "Back to task")),
        ]));
    } else {
        let status = match (r.role(), step) {
            (Role::Build, 1) => l.t("正在实现", "Implementing"),
            (Role::Build, _) => l.t("正在返工", "Revising"),
            (Role::Review, 2) => l.t("正在审查", "Reviewing"),
            (Role::Review, _) => l.t("正在复审", "Reviewing changes"),
        };
        out.push(label(
            format!("{} {}/3 · {status}", l.t("轮次", "Round"), step.div_ceil(2)),
            "strong",
            "accent",
        ));
        out.push(note(if r.workspace_scope() {
            l.t(
                "请保留侧栏，工具授权在各自的会话中处理。",
                "Keep this panel open. Check each agent tab for tool requests.",
            )
        } else {
            l.t(
                "请保留侧栏和关联文件。工具授权在各自的会话中处理。",
                "Keep this panel and the file open. Check each agent tab for tool requests.",
            )
        }));
        out.push(offer);
        timeline(&mut out, p, db, t, l)?;
    }
    Ok(out)
}

fn timeline(out: &mut Vec<Value>, p: &Panel, db: &Store, t: &Task, l: Lang) -> Result<()> {
    let route = crate::store::Route {
        task: t.id,
        ..Default::default()
    };
    for m in db
        .messages(route, 0, i64::MAX, 6)?
        .into_iter()
        .filter(|m| m.author != "user")
    {
        let (name, tone) = match (m.author.as_str(), m.text.lines().next().unwrap_or_default()) {
            ("review", v) if v == format!("PASS v{}", m.revision) || v == "PASS" => {
                (l.t("审查通过", "Review passed"), "success")
            }
            ("review", v) if v == format!("REVISE v{}", m.revision) || v == "REVISE" => {
                (l.t("需要返工", "Changes requested"), "warning")
            }
            _ => (l.speaker(&m.author), "secondary"),
        };
        let content = vec![
            label(
                if t.workspace_run {
                    name.to_owned()
                } else {
                    format!("{name} · v{}", m.revision)
                },
                "caption",
                tone,
            ),
            body(&short(&m.text, 180)),
        ];
        if p.picker {
            out.push(group("card", content))
        } else {
            out.extend(content)
        }
    }
    Ok(())
}

fn overview(out: &mut Vec<Value>, p: &Panel, db: &Store, t: &Task, l: Lang) -> Result<()> {
    out.push(label(
        l.t("验收条件", "Acceptance criteria"),
        "strong",
        "secondary",
    ));
    out.push(body(&t.criteria));
    if !p.route.private {
        if let Some(id) = db.initial_selection(t)? {
            out.push(button(
                p.action(&format!("full-{id}")),
                l.t("查看初始选区", "View initial selection"),
            ));
        }
    }
    if t.workspace_run && (t.accepted || t.ready()) {
        if t.accepted {
            out.push(banner(
                l.t(
                    "已验收本次协作结果，未提交或合并。",
                    "Result accepted. Nothing was committed or merged.",
                ),
                "success",
            ));
        } else {
            out.push(banner(
                l.t(
                    "审查通过。请核对本次回复和项目改动后再验收。",
                    "Review passed. Check the replies and any project changes before accepting.",
                ),
                "success",
            ));
            if p.confirm == Some((t.id, t.epoch)) {
                out.push(row(vec![
                    primary(p.action("accept"), l.t("确认验收", "Confirm acceptance")),
                    button(p.action("dismiss"), l.t("取消", "Cancel")),
                ]));
            } else {
                out.push(primary(p.action("check"), l.t("验收结果", "Accept result")));
            }
        }
        timeline(out, p, db, t, l)?;
        return Ok(());
    }
    if t.accepted {
        out.push(banner(
            l.t(
                "仅此版本已验收，未合并或提交。",
                "This version was accepted. No merge or commit was performed.",
            ),
            "success",
        ));
    }
    if t.ready() && !t.accepted {
        out.push(banner(
            l.t(
                "本版复审通过。请核对差异，再决定是否验收。",
                "Review passed. Inspect the changes and decide whether to accept.",
            ),
            "success",
        ));
        if let Some(summary) = db.review_summary(t)? {
            out.push(body(&short(&summary, 240)));
        }
    }
    let mut actions = vec![];
    if t.changed() {
        actions.push(button(p.action("diff"), l.t("查看差异", "View diff")));
    }
    if t.reviewed && t.active() {
        if p.confirm == Some((t.id, t.epoch)) {
            out.push(banner(l.t("请核实审查意见、测试结果和当前文件。仅验收这一版，不会提交或合并。","Check the feedback, tests and file. Acceptance applies only to this version, without committing or merging."),"warning"));
            actions.push(primary(
                p.action("accept"),
                l.t("确认验收", "Confirm acceptance"),
            ));
            actions.push(button(p.action("dismiss"), l.t("取消", "Cancel")));
        } else {
            actions.push(primary(
                p.action("check"),
                l.t("验收本版", "Accept revision"),
            ));
        }
    }
    if !actions.is_empty() {
        out.push(row(actions));
    }
    if t.ready() || t.accepted {
        timeline(out, p, db, t, l)?;
    }
    if t.active() {
        if p.file_mode && (t.file.is_some() || !p.relays) {
            out.push(button(
                p.action("capture"),
                if t.file.is_some() {
                    l.t("记录新版本", "Capture revision")
                } else {
                    l.t("记录文件基线", "Capture baseline")
                },
            ));
            out.push(note(l.t("手动修改后，在前台打开同一文件再记录。新版本需要重新审查。","After manual edits, open the same file and capture it. New revisions need a new review.")));
        }
        out.push(button(p.action("pause"), l.t("暂停任务", "Pause task")));
    }
    if p.picker {
        // Standalone conversations belong to the native tabs. This separate
        // path deliberately includes task context and keeps old notes reachable.
        if t.active() && !t.ready() && !p.route.private && !p.manual {
            out.push(label(
                l.t("带任务背景的私聊", "Private chat with task context"),
                "strong",
                "secondary",
            ));
            out.push(json!({"type":"agentTarget","id":p.action("audience"),"text":l.t("团队讨论","Team chat")}));
        }
        let mut archive = Vec::new();
        for (role, action, text) in [
            (
                Role::Build,
                "archive-build",
                l.t("旧版实现私聊", "Previous builder notes"),
            ),
            (
                Role::Review,
                "archive-review",
                l.t("旧版审查私聊", "Previous reviewer notes"),
            ),
        ] {
            let route = crate::store::Route {
                task: t.id,
                who: role,
                private: true,
                member: None,
            };
            if !db.messages(route, 0, i64::MAX, 1)?.is_empty() {
                archive.push(button(p.action(action), text));
            }
        }
        if !archive.is_empty() {
            out.push(row(archive));
        }
    }
    out.push(button("refresh", l.t("刷新任务", "Refresh task")));
    Ok(())
}
