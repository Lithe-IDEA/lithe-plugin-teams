//! Native controls only. The host owns input focus, theme, scrolling, and the consent sheet.
use crate::app::Panel;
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

pub fn tasks(p: &Panel, tasks: &[(i64, String)], l: Lang) -> Vec<Value> {
    let mut out = vec![
        label(l.t("新任务", "New task"), "title", "accent"),
        field(
            "goal",
            l.t("目标", "Goal"),
            l.t("要解决什么问题？", "What needs fixing?"),
            &p.goal,
        ),
        field(
            "criteria",
            l.t("验收", "Check"),
            l.t("如何确认已解决？", "How will you verify it?"),
            &p.criteria,
        ),
    ];
    let attach = if let Some(file) = &p.baseline {
        out.push(note(format!("v0 · {}", file.path)));
        button("detach", l.t("取消引用", "Detach"))
    } else {
        button("attach", l.t("记录当前文件", "Use active file"))
    };
    let mut buttons = vec![primary("create", l.t("创建任务", "Create task")), attach];
    if p.baseline.is_none() {
        buttons.push(button("selected", l.t("从选区引用", "Use selection")));
    }
    out.push(row(buttons));
    if let Some(quote) = &p.selection {
        out.push(banner(
            l.t(
                "创建时将把这段选区写入任务讨论。",
                "Creating the task adds this selection to Discussion.",
            ),
            "accent",
        ));
        out.push(note(short(quote, 240)));
    }
    out.push(note(l.t(
        "可选。文件基线包含未保存的编辑，仅存于本项目的插件数据目录。",
        "Optional baseline includes unsaved changes. Stored in this project's private plugin data.",
    )));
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

pub fn task(p: &Panel, db: &Store, t: &Task, l: Lang) -> Result<Vec<Value>> {
    let route = p.route;
    if let Some(r) = &p.relay {
        return relay_panel(db, t, r, l);
    }
    let state = if t.accepted {
        l.t("已验收", "Accepted")
    } else if t.paused {
        l.t("已停止", "Stopped")
    } else if t.running() {
        l.t("自动协作中", "Running")
    } else if t.ready() {
        l.t("待你验收", "Awaiting acceptance")
    } else if t.reviewed {
        l.t("已收到审查意见", "Feedback received")
    } else if t.changed() {
        l.t("待审查", "Needs review")
    } else {
        l.t("进行中", "Active")
    };
    let tab = if p.overview {
        "task"
    } else if route.private {
        "private"
    } else {
        "room"
    };
    let status = format!("T{} · v{} · {}", t.id, t.revision, state);
    let mut out = vec![
        row(vec![
            button("tasks", l.t("全部任务", "Tasks")),
            label(
                status,
                "caption",
                if t.accepted { "success" } else { "accent" },
            ),
        ]),
        json!({"type":"label","style":"strong","text":short(&t.goal,160)}),
        choices(
            p.action("tab"),
            tab,
            &[
                ("room", l.t("讨论", "Discussion")),
                ("private", l.t("私聊", "Private")),
                ("task", l.t("任务", "Task")),
            ],
        ),
    ];
    if !p.notice.is_empty() {
        out.push(banner(&p.notice, "accent"));
    }
    if t.running() {
        out.push(banner(
            l.t(
                "另一个窗口正在自动协作。请在原窗口停止，或稍后刷新。",
                "An exchange is running in another window. Stop it there or refresh later.",
            ),
            "warning",
        ));
        out.push(button("refresh", l.t("刷新任务", "Refresh task")));
        return Ok(out);
    }
    if !t.accepted && !t.paused && !t.reviewed {
        let help = match t.run_state.as_str() {
            "limit" => l.t(
                "已达三轮上限，仍需返工。请检查最后一条意见。",
                "Three rounds reached. Inspect the remaining feedback.",
            ),
            "unclear" => l.t(
                "审查未明确给出本版结论。请核对意见，尚不能验收。",
                "No clear verdict for this revision. Inspect the feedback before accepting.",
            ),
            "unchanged" => l.t(
                "未得到可审查的新改动，已停止。请检查实现回复。",
                "No new change to review. Check the implementation reply.",
            ),
            "stopped" => l.t(
                "自动协作已停止，已保存的文件和记录仍保留。",
                "Exchange stopped. Existing changes and records are preserved.",
            ),
            _ => "",
        };
        if !help.is_empty() {
            out.push(banner(help, "warning"))
        }
    }
    if p.overview {
        let summary = if t.ready() {
            db.review_summary(t)?
        } else {
            None
        };
        overview(&mut out, p, t, l, summary.as_deref());
        return Ok(out);
    }
    if let Some((id, page)) = p.detail {
        let msg = db.message(route, id)?;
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
    out.push(choices(
        p.action("member"),
        route.who.key(),
        &[
            ("build", l.name(Role::Build)),
            ("review", l.name(Role::Review)),
        ],
    ));
    out.push(note(if route.private {
        l.t(
            "仅本成员可见，私聊消息不进入讨论。",
            "Only this member. Private messages stay out of Discussion.",
        )
    } else {
        l.t(
            "讨论记录对团队可见，本次只交给选中的成员。",
            "Team history. Only the selected member gets this handoff.",
        )
    }));
    let messages = db.messages(route, 0, p.before, PAGE + 1)?;
    if messages.len() > PAGE as usize {
        out.push(button(p.action("older"), l.t("更早消息", "Older messages")));
    }
    if messages.is_empty() {
        out.push(note(l.t(
            "写下第一条消息，或引用编辑器选区。",
            "Write a message or quote selected code.",
        )));
    }
    for msg in messages
        .iter()
        .skip(messages.len().saturating_sub(PAGE as usize))
    {
        let mut head = vec![label(
            format!(
                "{} · #{} · v{}",
                l.speaker(&msg.author),
                msg.id,
                msg.revision
            ),
            "caption",
            if msg.revision < t.revision {
                "muted"
            } else if msg.author == "review" {
                "accent"
            } else {
                "secondary"
            },
        )];
        if t.active() {
            head.push(button(
                p.action(&format!("quote-{}", msg.id)),
                l.t("引用", "Quote"),
            ));
        }
        if msg.text.chars().nth(240).is_some() {
            head.push(button(
                p.action(&format!("full-{}", msg.id)),
                l.t("全文", "Read more"),
            ));
        }
        out.push(row(head));
        out.push(body(&short(&msg.text, 240)));
    }
    if p.before != i64::MAX {
        out.push(button(
            p.action("newest"),
            l.t("最新消息", "Latest messages"),
        ));
    }
    if !t.active() {
        out.push(note(l.t("可在任务页查看详情。", "See Task for details.")));
        return Ok(out);
    }
    if !p.supported {
        out.push(banner(
            l.t(
                "当前宿主不支持会话交接。仍可在本地记录消息。",
                "Agent handoffs unavailable on this host. Local messages still work.",
            ),
            "warning",
        ));
    }
    let composer = p.composer();
    if let Some(c) = composer.filter(|s| !s.quote.is_empty()) {
        out.push(note(short(&c.quote, 200)));
        out.push(button(p.action("remove"), l.t("取消引用", "Remove quote")));
    }
    out.push(field(
        p.action("body"),
        l.t("消息", "Message"),
        l.t(
            "输入问题、决定或验证结果",
            "Question, decision or test result",
        ),
        composer.map_or("", |c| c.body.as_str()),
    ));
    out.push(row(vec![
        button(p.action("quote"), l.t("引用选区", "Quote selection")),
        button(p.action("post"), l.t("仅记录", "Save locally")),
    ]));
    if let Some(pending) = p.pending.get(&route) {
        let details = if pending.ticket.review {
            l.t("含基线和当前文件", "Includes both snapshots")
        } else {
            l.t("含任务目标与验收条件", "Includes goal and checks")
        };
        out.push(banner(
            format!(
                "{} · v{} · {} {} · {}",
                l.name(route.who),
                pending.ticket.revision,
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
            ),
            "accent",
        ));
        if pending.more {
            out.push(banner(
                l.t(
                    "还有未交接的消息。分享本次回复后，可继续准备下一批。",
                    "More messages remain. Share a reply, then prepare the next batch.",
                ),
                "warning",
            ));
        }
        out.push(note(l.t(
            "请在原生会话中发送。完成后点「分享回复」带回本任务。",
            "Send in the agent tab. Use Share reply there to bring the answer back.",
        )));
        let mut draft = primary(&pending.ticket.node, l.t("检查草稿", "Review draft"));
        draft["agentDraft"] = json!(pending.draft);
        out.push(row(vec![
            draft,
            button(p.action("withdraw"), l.t("撤销交接", "Withdraw")),
        ]));
    } else if p.supported {
        let mut actions = vec![primary(
            p.action("prepare"),
            l.t("准备交接", "Prepare handoff"),
        )];
        if db.cursor(route)?.through > 0 {
            actions.push(button(
                p.action("replay"),
                l.t("附近期历史", "Include history"),
            ));
        }
        out.push(row(actions));
        out.push(note(l.t(
            "准备时会记录输入内容。发送前仍可编辑。",
            "Preparing saves your message. Edit the draft before sending.",
        )));
    }
    Ok(out)
}

fn relay_panel(db: &Store, t: &Task, r: &crate::relay::Relay, l: Lang) -> Result<Vec<Value>> {
    let step = r.proposal.step;
    let mut out = vec![
        label(
            format!("T{} · v{} · {}", t.id, t.revision, short(&t.goal, 100)),
            "strong",
            "accent",
        ),
        note(t.file.as_ref().map_or("", |f| f.path.as_str())),
    ];
    if r.started {
        out.push(banner(
            format!(
                "{} {}/3 · {}",
                l.t("轮次", "Round"),
                step.div_ceil(2),
                l.name(r.role())
            ),
            "accent",
        ));
    } else {
        out.push(body(&t.criteria));
        out.push(note(l.t("选择两个 Agent 并授权一次。仅共享本任务的目标、验收条件、关联文件、讨论与每轮最终回复，不含私聊。",
            "Choose two agents and authorize once. Share the task, criteria, tracked file, discussion and final replies. Private messages stay out.")));
        out.push(note(l.t("最多 3 轮，15 分钟。关闭侧栏即停止。审查通过后等你验收，不提交或合并。",
            "Up to 3 rounds in 15 minutes. Closing the panel stops the run. You accept after review. No commit or merge.")));
    }
    let mut offer = primary(
        r.node(),
        if r.started {
            l.t("等待本轮回复", "Waiting for a reply")
        } else {
            l.t("选择 Agent 并启动", "Choose agents and start")
        },
    );
    offer["agentRelay"] = json!(r.proposal);
    offer["enabled"] = json!(!r.started);
    out.push(offer);
    if !r.started {
        out.push(button("withdrawRelay", l.t("返回任务", "Back to task")));
    } else {
        out.push(note(l.t(
            "请保留侧栏和关联文件。工具授权在原生会话中处理。",
            "Keep this panel and the tracked file open. Tool approvals remain in the agent tab.",
        )));
    }
    let route = crate::store::Route {
        task: t.id,
        ..Default::default()
    };
    for msg in db.messages(route, 0, i64::MAX, 3)? {
        out.push(label(
            format!("{} · v{}", l.speaker(&msg.author), msg.revision),
            "caption",
            "secondary",
        ));
        out.push(body(&short(&msg.text, 200)));
    }
    Ok(out)
}

fn overview(out: &mut Vec<Value>, p: &Panel, t: &Task, l: Lang, summary: Option<&str>) {
    out.push(note(l.t("验收条件", "Acceptance criteria")));
    out.push(body(&t.criteria));
    if let Some(file) = &t.file {
        out.push(note(format!("{} · v0 → v{}", file.path, t.revision)));
    }
    if t.ready() && !t.accepted {
        out.push(banner(
            l.t(
                "本版复审通过。请核对改动，再由你决定是否验收。",
                "Review passed. Inspect the changes and decide whether to accept.",
            ),
            "success",
        ));
    }
    if let Some(review) = summary {
        out.push(note(l.t("复审意见", "Final review")));
        out.push(body(&short(review, 240)));
        if review.chars().count() > 240 {
            out.push(note(l.t(
                "在讨论里查看完整意见。",
                "Open Discussion for the full review.",
            )));
        }
    }
    if t.changed() {
        out.push(button(p.action("diff"), l.t("查看差异", "View diff")));
    }
    if t.accepted {
        out.push(banner(
            l.t(
                "仅此版本已验收，未合并或提交。",
                "This version was accepted. No merge or commit was performed.",
            ),
            "success",
        ));
    } else if t.paused {
        out.push(primary(p.action("resume"), l.t("继续任务", "Resume task")));
    } else {
        if p.relays && t.file.is_some() && !t.ready() {
            out.push(primary(
                p.action("auto"),
                l.t("自动协作", "Automatic collaboration"),
            ));
            out.push(note(l.t("先保存并打开关联文件。启动后只使用已记录的讨论，自动实现、审查和返工，验收由你决定。",
                "Save and open the tracked file. Use saved discussion only. Agents implement, review and revise. You decide whether to accept.")));
        }
        let capture = if t.ready() { button } else { primary };
        out.push(capture(
            p.action("capture"),
            if t.file.is_some() {
                l.t("记录新版本", "Capture revision")
            } else {
                l.t("记录文件基线", "Capture baseline")
            },
        ));
        out.push(note(l.t(
            "在前台打开同一文件再记录或验收。比较包含未保存的修改。",
            "Keep the same file active to capture or accept it. Includes unsaved edits.",
        )));
        if t.reviewed {
            if p.confirm == Some((t.id, t.epoch)) {
                out.push(banner(l.t("请核实审查意见、测试结果及当前文件。验收只针对这一版。","Check feedback, test results and the active file. Acceptance applies only to this version."),"warning"));
                out.push(row(vec![
                    primary(p.action("accept"), l.t("确认验收", "Confirm acceptance")),
                    button(p.action("dismiss"), l.t("取消", "Cancel")),
                ]));
            } else {
                out.push(primary(
                    p.action("check"),
                    l.t("验收本版", "Accept revision"),
                ));
            }
        } else if t.changed() {
            out.push(note(l.t(
                "在讨论区交给审查成员，分享回复后可由你验收。",
                "Hand off to Reviewer in Discussion. Share the reply before accepting.",
            )));
        }
        out.push(button(p.action("pause"), l.t("停止交接", "Stop handoffs")));
    }
    out.push(button("refresh", l.t("刷新任务", "Refresh task")));
}
