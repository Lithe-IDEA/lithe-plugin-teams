use crate::editor::{Editor, FileCheck, FileIssue};
use crate::handoff::{prepare, Pending, Scope};
use crate::lang::{clean, Fault, Lang, Result};
use crate::relay::{Outcome, Relay};
use crate::store::{File, Member, Role, Route, Store, Task};
use crate::view;
use lithe_plugin_sdk::view::{
    ScopedViewResult, ViewEvent, ViewEventKind as Kind, ViewResult, ViewSurface,
};
use lithe_plugin_sdk::{Context, FunctionError, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

const WINDOW: &str = "io.github.mucheen.lithe-teams.panel";

#[cfg(test)]
mod tests;

#[derive(Default)]
pub struct Teams {
    // The host serializes each view's events. An empty slot means an event owns
    // the state temporarily. No global lock is held while calling the host.
    views: Mutex<HashMap<(String, u64, String), Option<Panel>>>,
}

impl Teams {
    pub fn handle(
        &self,
        event: ViewEvent,
        ctx: &Context,
    ) -> std::result::Result<ScopedViewResult, FunctionError> {
        if matches!(event.kind, Kind::Change | Kind::Refresh | Kind::Close) {
            ctx.suppress_success_diagnostics();
        }
        let lang = Lang::new(&event.language);
        self.dispatch(event, ctx, lang)
            .map_err(|err| err.report(lang).into())
    }

    fn dispatch(&self, event: ViewEvent, ctx: &Context, lang: Lang) -> Result<ScopedViewResult> {
        if ctx.caller().is_some() || event.surface != ViewSurface::ToolWindow(WINDOW.into()) {
            return Err(Fault::Workspace);
        }
        let ws = ctx.workspace_context().ok_or(Fault::Workspace)?;
        let key = (
            ws.context_id().to_string(),
            ws.generation(),
            event.instance.clone(),
        );
        let views = || self.views.lock().map_err(|_| Fault::Storage);
        if event.kind == Kind::Close {
            return self.close(&key);
        }
        let editor = Editor::new(ctx)?;
        let mut panel = if event.kind == Kind::Open {
            let directory = editor.directory()?;
            let mut db = Store::open(&directory)?;
            let mut p = Panel::new(directory, event.agent_drafts);
            p.relays = event.agent_relays;
            p.workspace_relays = event.agent_workspace_relays;
            p.picker = event.agent_picker;
            if let Some((id, _)) = db.tasks(i64::MAX)?.first() {
                p.open_saved(&db.task(*id)?);
            }
            p.landing = p.route.task == 0;
            let result = p.render(&mut db, lang)?;
            if !p.supported {
                ctx.suppress_success_diagnostics();
                ctx.diagnostics()
                    .degraded("function-call", "teams.draftsUnavailable", None)
                    .map_err(|_| Fault::Workspace)?;
            }
            views()?.insert(key, Some(p));
            return Ok(ScopedViewResult::Keep(result));
        } else {
            views()?
                .get_mut(&key)
                .ok_or(Fault::Stale)?
                .take()
                .ok_or(Fault::Busy)?
        };
        let result = (|| {
            if ctx.cancellation().is_cancelled() {
                return Err(Fault::Cancelled);
            }
            if panel.supported != event.agent_drafts {
                ctx.suppress_success_diagnostics();
                let log = ctx.diagnostics();
                if event.agent_drafts {
                    log.recovered("function-call", "teams.draftsUnavailable", None)
                } else {
                    log.degraded("function-call", "teams.draftsUnavailable", None)
                }
                .map_err(|_| Fault::Workspace)?;
                panel.supported = event.agent_drafts;
                panel.pending.clear();
            }
            let mut db = Store::open(&panel.directory)?;
            if (panel.relays && !event.agent_relays)
                || (!event.agent_workspace_relays
                    && panel.relay.as_ref().is_some_and(|r| r.workspace_scope()))
            {
                panel.stop_pair(&db)?;
            }
            panel.relays = event.agent_relays;
            panel.workspace_relays = event.agent_workspace_relays;
            if panel.picker != event.agent_picker {
                panel.picker = event.agent_picker;
                panel.pending.clear();
                // Never relabel private role-only data with a new agent's name.
                panel.room();
            }
            let node = event.node.as_deref().unwrap_or("");
            let value = event.value.as_ref().and_then(Value::as_str).unwrap_or("");
            match event.kind {
                Kind::AgentRelayStart | Kind::AgentRelayReply | Kind::AgentRelayStop
                    if panel.relays =>
                {
                    panel.relay_event(&db, &editor, event.kind, node, value, lang)?;
                }
                Kind::Click
                    if node == "withdrawRelay"
                        && panel.relay.as_ref().is_some_and(|r| !r.started) =>
                {
                    panel.stop_pair(&db)?
                }
                _ if panel.relay.is_some() => (),
                Kind::AgentReply if panel.supported => panel.receive(&mut db, node, value, lang)?,
                Kind::Change => panel.change(node, value)?,
                Kind::Click => {
                    let checking =
                        node == panel.action("auto") || node == panel.action("captureAuto");
                    let previous = panel.file_issue.as_ref().map(FileIssue::code);
                    panel.click(&db, &editor, node, lang)?;
                    if node == panel.action("post")
                        && panel.composer().is_some_and(Composer::needs_input)
                    {
                        ctx.suppress_success_diagnostics();
                        ctx.diagnostics()
                            .degraded("function-call", "teams.emptyMessage", None)
                            .map_err(|_| Fault::Workspace)?;
                    } else if checking {
                        if let Some(issue) = &panel.file_issue {
                            ctx.suppress_success_diagnostics();
                            ctx.diagnostics()
                                .degraded("function-call", issue.code(), None)
                                .map_err(|_| Fault::Workspace)?;
                        } else if let Some(code) = previous.filter(|_| panel.relay.is_some()) {
                            ctx.suppress_success_diagnostics();
                            ctx.diagnostics()
                                .recovered("function-call", code, None)
                                .map_err(|_| Fault::Workspace)?;
                        }
                    }
                }
                Kind::Refresh => (),
                _ => return Ok(ViewResult::Unchanged),
            }
            panel.render(&mut db, lang)
        })();
        let mut locked = views()?;
        if let Some(slot) = locked.get_mut(&key).filter(|s| s.is_none()) {
            *slot = Some(panel);
        } else {
            // Close may overtake a slow snapshot call. Never orphan its lease.
            drop(locked);
            panel.release_closed()?;
        }
        result.map(ScopedViewResult::Keep)
    }

    // A missing entry is a stale close. An empty slot belongs to a handler
    // that must finish its own cleanup before the backend can be stopped.
    fn close(&self, key: &(String, u64, String)) -> Result<ScopedViewResult> {
        let mut views = self.views.lock().map_err(|_| Fault::Storage)?;
        let Some(Some(panel)) = views.remove(key) else {
            return Ok(ScopedViewResult::Keep(ViewResult::Unchanged));
        };
        drop(views);
        panel.release_closed()?;
        if self.views.lock().map_err(|_| Fault::Storage)?.is_empty() {
            Ok(ScopedViewResult::ReleaseBackend)
        } else {
            Ok(ScopedViewResult::Keep(ViewResult::Unchanged))
        }
    }
}

#[derive(Default)]
pub struct Composer {
    pub body: String,
    pub quote: String,
    empty_submit: bool,
}

impl Composer {
    pub fn has_content(&self) -> bool {
        !self.body.trim().is_empty() || !self.quote.trim().is_empty()
    }

    pub fn needs_input(&self) -> bool {
        self.empty_submit && !self.has_content()
    }
}

#[derive(Default)]
pub struct Panel {
    directory: PathBuf,
    pub supported: bool,
    pub relays: bool,
    pub workspace_relays: bool,
    pub file_mode: bool,
    pub picker: bool,
    pub manual: bool,
    pub scope: Scope,
    pub relay: Option<Relay>,
    pub file_issue: Option<FileIssue>,
    pub landing: bool,
    pub goal: String,
    pub criteria: String,
    pub baseline: Option<File>,
    pub selection: Option<String>,
    pub detail: Option<(i64, usize)>,
    pub route: Route,
    pub overview: bool,
    pub pending: HashMap<Route, Pending>,
    composers: HashMap<Route, Composer>,
    pub notice: String,
    pub confirm: Option<(i64, i64)>,
    pub before: i64,
    pub task_before: i64,
    // Prevent a second window's change from silently updating the meaning of a visible button.
    displayed: Option<(i64, i64)>,
}

impl Panel {
    fn new(directory: PathBuf, supported: bool) -> Self {
        Self {
            directory,
            supported,
            before: i64::MAX,
            task_before: i64::MAX,
            ..Self::default()
        }
    }

    fn render(&mut self, db: &mut Store, lang: Lang) -> Result<ViewResult> {
        if self.landing {
            self.displayed = None;
            return Ok(ViewResult::View(view::tasks(
                self,
                &db.tasks(self.task_before)?,
                lang,
            )));
        }
        let task = db.task(self.route.task)?;
        if self
            .displayed
            .is_some_and(|stamp| stamp != (task.id, task.epoch))
        {
            self.file_issue = None;
        }
        self.displayed = Some((task.id, task.epoch));
        // An expired assignment must not leave its old recipient selected for
        // the next revision. Room input is shared across public assignments.
        if self.manual
            && self
                .pending
                .get(&self.route)
                .is_some_and(|p| p.ticket.epoch != task.epoch)
        {
            self.room();
        }
        self.pending
            .retain(|route, p| route.task != task.id || p.ticket.epoch == task.epoch);
        Ok(ViewResult::View(view::task(self, db, &task, lang)?))
    }

    fn release_closed(&self) -> Result<()> {
        if let Some(run) = self.relay.as_ref().filter(|r| r.started) {
            run.stop(&Store::open(&self.directory)?)?;
        }
        Ok(())
    }

    fn stop_pair(&mut self, db: &Store) -> Result<()> {
        if let Some(r) = &self.relay {
            r.stop(db)?;
            self.overview = r.started;
            if r.started {
                self.room();
            }
        }
        self.relay = None;
        Ok(())
    }

    // A visible room input can go straight to the consent sheet. Only the
    // grant commits it. A hidden composer, including a private one, stays local.
    fn preview_workspace(&mut self, db: &Store, task: &Task, lang: Lang) -> Result<()> {
        let input = if !self.overview && !self.route.private && !self.manual {
            self.composer()
                .filter(|c| c.has_content())
                .map(|c| format!("{}\n{}", c.quote, c.body).trim().to_owned())
        } else {
            None
        };
        self.file_issue = None;
        match Relay::workspace(db, task, input, lang) {
            Ok(relay) => self.relay = Some(relay),
            Err(Fault::TooLarge) => {
                self.notice = lang.t(
                    "讨论内容过长，尚未启动。请精简输入，或在「全部任务」中新建任务。",
                    "The discussion is too long to start. Shorten your input or create a task in All tasks.",
                ).into();
            }
            Err(err) => return Err(err),
        }
        Ok(())
    }

    /// Record only a saved version the user has explicitly chosen. Another
    /// save or reopening the file invalidates that choice. Building the
    /// proposal and capturing the version either both succeed or both roll back.
    fn check_collaboration(
        &mut self,
        db: &Store,
        task: &Task,
        check: FileCheck,
        capture: bool,
        lang: Lang,
    ) -> Result<()> {
        let snapshot = match check {
            FileCheck::Blocked(issue) => {
                self.file_issue = Some(issue);
                return Ok(());
            }
            FileCheck::Ready(snapshot) => snapshot,
        };
        let linked = task.file.as_ref().ok_or(Fault::Missing)?;
        if snapshot.file.path != linked.path {
            self.file_issue = Some(FileIssue::OtherFile);
            return Ok(());
        }
        let proposal = if snapshot.file == *linked {
            Relay::prepare(db, task, snapshot, lang)?
        } else {
            let confirmed = capture
                && matches!(
                    &self.file_issue,
                    Some(FileIssue::NewRevision { id, version })
                        if *id == snapshot.id && *version == snapshot.version
                );
            if !confirmed {
                self.file_issue = Some(FileIssue::NewRevision {
                    id: snapshot.id,
                    version: snapshot.version,
                });
                return Ok(());
            }
            db.atomic(|| {
                db.capture(task, &snapshot.file)?;
                Relay::prepare(db, &db.task(task.id)?, snapshot, lang)
            })?
        };
        self.file_issue = None;
        self.relay = Some(proposal);
        Ok(())
    }

    fn relay_event(
        &mut self,
        db: &Store,
        editor: &Editor,
        kind: Kind,
        node: &str,
        value: &str,
        lang: Lang,
    ) -> Result<()> {
        let Some(run) = self.relay.as_mut() else {
            return Ok(());
        };
        if kind == Kind::AgentRelayStop {
            if run.proposal.run == node {
                self.stop_pair(db)?;
            }
            return Ok(());
        }
        if run.node() != node || (kind == Kind::AgentRelayStart) == run.started {
            return Ok(());
        }
        let publish = kind == Kind::AgentRelayStart && run.staged.is_some();
        let result = run
            .proposal
            .document_id()
            .map(|id| editor.relay_snapshot(id))
            .transpose()
            .and_then(|doc| {
                if kind == Kind::AgentRelayStart {
                    run.start(db, doc)?;
                    Ok(Outcome::Continue)
                } else {
                    run.reply(db, doc, value, lang)
                }
            });
        match result {
            Ok(Outcome::Continue) => {
                if publish {
                    self.composers.remove(&self.composer_route(self.route));
                    self.before = i64::MAX;
                }
            }
            Ok(_) => {
                // The final step has already ended the lease. Always leave a
                // private channel before showing shared evidence for the run.
                self.relay = None;
                self.room();
                self.overview = true;
                self.confirm = None;
            }
            Err(err) => {
                self.stop_pair(db)?;
                self.notice = match err {
                    Fault::TooLarge => lang.t(
                        "资料过长，已停止自动协作。请缩小范围。",
                        "The evidence is too large. Narrow the scope before retrying.",
                    ),
                    Fault::Changed | Fault::Missing => lang.t(
                        "文档已变动或关闭，自动协作已停止。请检查文件。",
                        "The document changed or closed. Check the file before restarting.",
                    ),
                    Fault::Stale => lang.t(
                        "本次授权已过期，未继续自动协作。",
                        "This authorization expired. The exchange has stopped.",
                    ),
                    _ => return Err(err),
                }
                .into();
            }
        }
        Ok(())
    }

    pub fn composer(&self) -> Option<&Composer> {
        self.composers.get(&self.composer_route(self.route))
    }

    fn composer_route(&self, mut route: Route) -> Route {
        if route.member.is_some() {
            // An unsaved room note has no recipient. A private note follows
            // its person, even when that person takes the other role.
            route.who = Role::Build;
            if !route.private {
                route.member = None;
            }
        }
        route
    }

    fn room(&mut self) {
        self.route = Route {
            task: self.route.task,
            ..Default::default()
        };
        self.manual = false;
        self.scope = Scope::Messages;
        self.detail = None;
        self.before = i64::MAX;
    }

    fn target(&mut self, value: &str, private: bool) -> Result<()> {
        if value == "room" && private {
            // Retain a manual handoff while changing channels.
            if let Some(route) = self
                .pending
                .keys()
                .find(|r| r.task == self.route.task && !r.private)
                .copied()
            {
                self.route = route;
                self.manual = true;
            } else {
                self.room();
            }
        } else {
            let (slot, key) = value.split_once('.').ok_or(Fault::Invalid)?;
            let role = match slot {
                "first" => Role::Build,
                "second" => Role::Review,
                _ => return Err(Fault::Invalid),
            };
            let member = Member::parse(key)?;
            self.route = Route {
                task: self.route.task,
                private,
                who: role,
                member: Some(member),
            };
            self.manual = !private;
            self.scope = Scope::Messages;
        }
        self.overview = false;
        self.before = i64::MAX;
        Ok(())
    }

    fn pair_changed(&mut self, value: &str) -> Result<()> {
        let (first, second) = value.split_once('.').ok_or(Fault::Invalid)?;
        let keys = [Member::parse(first)?, Member::parse(second)?];
        if keys[0] == keys[1] {
            return Err(Fault::Invalid);
        }
        // A changed assignment invalidates an old proposal, never its input.
        self.pending.clear();
        self.scope = Scope::Messages;
        if let Some(m) = self.route.member {
            if m == keys[0] {
                self.route.who = Role::Build;
            } else if m == keys[1] {
                self.route.who = Role::Review;
            } else {
                self.room();
            }
        }
        Ok(())
    }

    pub fn action(&self, action: &str) -> String {
        // A selector keeps its identity as its value changes. Otherwise the
        // host restores the previous local choice when returning to a route.
        // Composer inputs and delivery actions, by contrast, belong to one route.
        match action {
            "tab" | "member" | "pair" | "audience" | "assignee" | "mode" => {
                format!("{action}.t{}", self.route.task)
            }
            "body" => format!("body.{}", self.composer_route(self.route).thread()),
            _ if action.starts_with("full-") => {
                format!("{action}.t{}", self.route.task)
            }
            _ => format!("{action}.{}", self.route.thread()),
        }
    }

    // Restore a completed review to its decision page, never to an active grant.
    fn open_saved(&mut self, task: &Task) {
        self.select(task.id);
        self.overview = task.ready() || task.accepted;
    }

    fn select(&mut self, id: i64) {
        self.file_mode = false;
        self.baseline = None;
        self.selection = None;
        self.file_issue = None;
        self.landing = false;
        self.detail = None;
        self.route = Route {
            task: id,
            ..Route::default()
        };
        self.overview = false;
        self.manual = false;
        self.scope = Scope::Messages;
        self.confirm = None;
        self.before = i64::MAX;
        self.task_before = i64::MAX;
    }

    fn change(&mut self, node: &str, value: &str) -> Result<()> {
        if value.chars().count() > 1024 {
            return Err(Fault::Invalid);
        }
        self.notice.clear();
        self.confirm = None;
        self.detail = None;
        if (self.landing && node == "newMode")
            || (!self.landing && self.supported && node == self.action("mode"))
        {
            self.file_mode = match value {
                "workspace" => false,
                "file" => true,
                _ => return Err(Fault::Invalid),
            };
            if !self.file_mode {
                self.baseline = None;
                self.selection = None;
            }
            self.file_issue = None;
        } else if self.landing {
            match node {
                "goal" => self.goal = clean(value),
                "criteria" => self.criteria = clean(value),
                _ => (),
            }
        } else if node == self.action("body") && !self.pending.contains_key(&self.route) {
            let composer = self
                .composers
                .entry(self.composer_route(self.route))
                .or_default();
            composer.body = clean(value);
            composer.empty_submit = false;
        } else if self.picker && node == self.action("pair") {
            self.pair_changed(value)?;
        } else if self.picker && node == self.action("audience") {
            self.target(value, true)?;
        } else if self.picker && self.manual && node == self.action("assignee") {
            self.target(value, false)?;
        } else if self.manual
            && !self.route.private
            && node == self.action("scope")
            && !self.pending.contains_key(&self.route)
        {
            self.scope = match value {
                "task" => Scope::Task,
                "messages" => Scope::Messages,
                _ => return Err(Fault::Invalid),
            };
        } else if !self.picker && node == self.action("tab") {
            match value {
                "task" => self.overview = true,
                "room" | "private" => {
                    self.overview = false;
                    self.route.private = value == "private";
                }
                _ => return Err(Fault::Invalid),
            }
            self.before = i64::MAX;
        } else if !self.picker && node == self.action("member") {
            self.route.who = match value {
                "build" => Role::Build,
                "review" => Role::Review,
                _ => return Err(Fault::Invalid),
            };
            self.before = i64::MAX;
        }
        Ok(())
    }

    fn create(&mut self, db: &Store) -> Result<()> {
        let id = db.atomic(|| {
            let id = db.create(&self.goal, &self.criteria, self.baseline.as_ref())?;
            if let Some(quote) = &self.selection {
                db.save_selection(id, quote)?;
            }
            Ok(id)
        })?;
        self.goal.clear();
        self.criteria.clear();
        let linked = self.baseline.take().is_some();
        self.selection = None;
        self.select(id);
        self.file_mode = linked;
        Ok(())
    }

    fn landing_action(
        &mut self,
        db: &Store,
        editor: &Editor,
        node: &str,
        lang: Lang,
    ) -> Result<()> {
        match node {
            "create" if !self.file_mode || self.baseline.is_some() => {
                if self.baseline.is_none()
                    && !self.goal.trim().is_empty()
                    && self.criteria.trim().is_empty()
                {
                    self.criteria = lang
                        .t(
                            "完成目标，说明结果与验证情况。",
                            "Meet the goal and explain the result and checks.",
                        )
                        .into();
                }
                self.create(db)?
            }
            "attach" | "selected" if self.file_mode => {
                let selected = if node == "selected" {
                    editor
                        .selected(lang.t("选区", "Selection"))
                        .map(|(file, quote)| (file, Some(clean(&quote))))
                } else {
                    editor.current().map(|file| (file, None))
                };
                match selected {
                    Ok((file, selection)) => {
                        self.baseline = Some(file);
                        self.selection = selection;
                    }
                    Err(Fault::Missing | Fault::Selection) => {
                        self.notice = if node == "selected" {
                            lang.t(
                                "请先在项目文件中选择代码。",
                                "Select code in a project file first.",
                            )
                        } else {
                            lang.t(
                                "请打开要关联的项目文件，或切回自由协作。",
                                "Open a project file to link or switch to free collaboration.",
                            )
                        }
                        .into();
                    }
                    Err(e) => return Err(e),
                }
            }
            "detach" => {
                self.baseline = None;
                self.selection = None;
            }
            "latest" => self.task_before = i64::MAX,
            _ => {
                if let Some(id) = number(node, "open.") {
                    self.open_saved(&db.task(id)?);
                } else if let Some(id) = number(node, "older.") {
                    self.task_before = id;
                }
            }
        }
        Ok(())
    }

    fn click(&mut self, db: &Store, editor: &Editor, node: &str, lang: Lang) -> Result<()> {
        self.notice.clear();
        if self.landing {
            return self.landing_action(db, editor, node, lang);
        }
        if node == "tasks" {
            self.landing = true;
            self.file_mode = false;
            self.file_issue = None;
            self.confirm = None;
            return Ok(());
        }
        if node == "refresh" {
            self.confirm = None;
            return Ok(());
        }
        let route = self.route;
        let task = db.task(route.task)?;
        if self.displayed != Some((task.id, task.epoch)) {
            return Err(Fault::Stale);
        }
        let Some(action) = node
            .strip_suffix(&format!(".{}", route.thread()))
            .or_else(|| {
                node.strip_suffix(&format!(".t{}", route.task))
                    .filter(|s| s.starts_with("full-"))
            })
        else {
            return Ok(());
        };
        if !matches!(action, "auto" | "captureAuto") {
            self.file_issue = None;
        }
        let confirmation = self.confirm.take();
        if let Some(id) = number(action, "full-") {
            db.message(route, id)?;
            self.detail = Some((id, 0));
            return Ok(());
        }
        if let Some((id, page)) = self.detail {
            self.detail = match action {
                "prev" => Some((id, page.saturating_sub(1))),
                "next" => Some((id, page.saturating_add(1))),
                "back" => None,
                _ => self.detail,
            };
            return Ok(());
        }
        match action {
            "details" => self.overview = true,
            "chat" => {
                self.overview = false;
                if self.picker && route.private && route.member.is_none() {
                    self.room();
                }
            }
            "archive-build" | "archive-review" if self.picker => {
                self.route = Route {
                    task: route.task,
                    private: true,
                    who: if action == "archive-build" {
                        Role::Build
                    } else {
                        Role::Review
                    },
                    member: None,
                };
                self.before = i64::MAX;
                self.manual = false;
                self.overview = false;
            }
            "pending" => {
                if let Some(next) = self.pending.keys().find(|r| r.task == task.id).copied() {
                    self.route = next;
                    self.manual = !next.private && self.picker;
                    self.overview = false;
                    self.before = i64::MAX;
                }
            }
            "diff" => editor.diff(&task)?,
            "older" => {
                if let Some(m) = db.chat(&task, route, self.before, view::PAGE)?.first() {
                    self.before = m.id;
                }
            }
            "newest" => self.before = i64::MAX,
            "resume" if task.paused => db.pause(&task, false)?,
            _ if !task.active() => return Err(Fault::Stale),
            "pause" => {
                db.pause(&task, true)?;
                self.notice = lang
                    .t(
                        "已停止交接。运行中的 Agent 请在其会话中停止。",
                        "Handoffs stopped. Stop any running agent in its own conversation.",
                    )
                    .into();
            }
            "auto" | "captureAuto"
                if self.relays && self.supported && !task.ready() && !route.private =>
            {
                if self.pending.keys().any(|k| k.task == task.id) {
                    return Err(Fault::Busy);
                }
                if self.file_mode {
                    let Some(linked) = task.file.as_ref() else {
                        return Ok(());
                    };
                    let check = editor.check_file(linked)?;
                    self.check_collaboration(db, &task, check, action == "captureAuto", lang)?;
                } else if self.workspace_relays && action == "auto" {
                    self.preview_workspace(db, &task, lang)?;
                }
            }
            "manual" if self.picker && !route.private => {
                self.manual = true;
                self.scope = Scope::Messages;
            }
            "cancelManual" if !route.private => self.room(),
            "capture" if self.file_mode => {
                let file = match editor.current() {
                    Ok(file) => file,
                    Err(Fault::Missing) => {
                        self.notice=lang.t("请先在编辑器打开要关联的文件，或切回自由协作。","Open the file to link in the editor or switch to free collaboration.").into();
                        return Ok(());
                    }
                    Err(e) => return Err(e),
                };
                self.notice = if db.capture(&task, &file)? {
                    lang.t(
                        "已记录文件，可开始协作。",
                        "File recorded. You can start collaboration.",
                    )
                } else {
                    lang.t("文件与记录一致。", "The file matches the recorded version.")
                }
                .into();
            }
            "check" if task.reviewed || task.ready() => self.confirm = Some((task.id, task.epoch)),
            "accept" if confirmation == Some((task.id, task.epoch)) => {
                if task.workspace_run && task.ready() {
                    db.accept_workspace(&task)?
                } else {
                    db.accept(&task, &editor.current()?)?
                }
            }
            "dismiss" => (),
            "withdraw" => {
                self.pending.remove(&route);
                if self.manual {
                    self.room();
                }
            }
            "quote" => {
                let quote = editor.selected(lang.t("代码摘录", "Code excerpt"))?.1;
                let composer = self
                    .composers
                    .entry(self.composer_route(route))
                    .or_default();
                composer.quote = clean(&quote);
                composer.empty_submit = false;
            }
            "remove" => self
                .composers
                .entry(self.composer_route(route))
                .or_default()
                .quote
                .clear(),
            "post" => self.post(db, &task)?,
            "prepare" | "replay" if self.supported => {
                self.prepare(db, &task, lang, action == "replay")?
            }
            _ => (),
        }
        Ok(())
    }

    /// Including the task never opts in to a historical attachment. This
    /// applies equally to private chats and to the manual-only host.
    pub fn draft_scope(&self, task: &Task) -> Scope {
        if self.picker && !self.route.private && self.scope == Scope::Messages {
            Scope::Messages
        } else if self.file_mode && task.file.is_some() {
            Scope::File
        } else {
            Scope::Task
        }
    }

    fn prepare(&mut self, db: &Store, task: &Task, lang: Lang, replay: bool) -> Result<()> {
        if self.picker && self.route.member.is_none() {
            return Err(Fault::Invalid);
        }
        if self.pending.contains_key(&self.route) {
            return Err(Fault::Busy);
        }
        let request = db.atomic(|| {
            let scope = self.draft_scope(task);
            let mut pending = prepare(db, task, self.route, lang, scope, replay)?;
            if let Some(c) = self.composer().filter(|c| c.has_content()) {
                pending.stage(db, format!("{}\n{}", c.quote, c.body), lang)?;
            }
            if pending.draft.text.is_empty() {
                return Err(Fault::Invalid);
            }
            Ok(pending)
        })?;
        self.before = i64::MAX;
        self.pending.insert(self.route, request);
        Ok(())
    }

    fn post(&mut self, db: &Store, task: &Task) -> Result<()> {
        let composer = self
            .composers
            .entry(self.composer_route(self.route))
            .or_default();
        // A second click can arrive after the preceding post cleared the field.
        // Keep the draft and history local to this channel, without writing a row.
        if !composer.has_content() {
            composer.empty_submit = true;
            return Ok(());
        }
        let body = format!("{}\n{}", composer.quote, composer.body);
        db.post(task, self.route, &body)?;
        *composer = Composer::default();
        self.before = i64::MAX;
        Ok(())
    }

    fn receive(&mut self, db: &mut Store, node: &str, value: &str, lang: Lang) -> Result<()> {
        let Some(ticket) = self
            .pending
            .values()
            .find(|p| p.ticket.node == node)
            .map(|p| p.ticket.clone())
        else {
            // Withdrawn, closed, or already delivered. A late result cannot re-open anything.
            return Ok(());
        };
        match db.receive(&ticket, value) {
            Ok(()) => {
                let key = self.composer_route(ticket.route);
                if let Some((_, input)) = &ticket.staged {
                    if self
                        .composers
                        .get(&key)
                        .is_some_and(|c| format!("{}\n{}", c.quote, c.body).trim() == input)
                    {
                        self.composers.remove(&key);
                    }
                }
                if ticket.route == self.route {
                    self.before = i64::MAX;
                    if self.picker && !ticket.route.private {
                        self.room();
                    }
                }
                self.notice = format!(
                    "T{} · {} · {}",
                    ticket.route.task,
                    lang.name(ticket.route.who),
                    if ticket.route.private {
                        lang.t("私聊已回复", "Private reply received")
                    } else {
                        lang.t("讨论已回复", "Discussion reply received")
                    }
                );
            }
            Err(Fault::Stale) => {
                self.notice = lang
                    .t(
                        "原交接已过期，回复未写入。",
                        "The original handoff expired. Reply discarded.",
                    )
                    .into()
            }
            Err(err) => return Err(err),
        }
        self.pending.remove(&ticket.route);
        Ok(())
    }
}

fn number(node: &str, prefix: &str) -> Option<i64> {
    node.strip_prefix(prefix)?
        .parse::<i64>()
        .ok()
        .filter(|&n| n > 0 && n < i64::MAX)
}
