//! Durable project state. No connection crosses a view event or a host call.
use crate::lang::{clean, Fault, Result};
mod paired;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::{path::Path, time::Duration};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Role {
    #[default]
    Build,
    Review,
}

impl Role {
    pub fn key(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Review => "review",
        }
    }
}

/// A native selection discloses only a scoped correlation key. The provider,
/// account, session and executable are not part of plugin state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Member(u128);

impl Member {
    pub fn parse(key: &str) -> Result<Self> {
        if key.len() != 24
            || !key
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return Err(Fault::Invalid);
        }
        u128::from_str_radix(key, 16)
            .map(Self)
            .map_err(|_| Fault::Invalid)
    }

    fn key(self) -> String {
        format!("{:024x}", self.0)
    }
}

/// A private conversation with a given recipient never shares its message
/// query, acknowledgement cursor or native conversation key with the room.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Route {
    pub task: i64,
    pub private: bool,
    pub who: Role,
    pub member: Option<Member>,
}

impl Route {
    // Old role-only conversations are a separate archive. Never assign them
    // to whichever provider happens to occupy that role on a newer host.
    pub fn channel(self) -> String {
        if self.private {
            self.member
                .map_or_else(|| self.who.key().to_owned(), |m| format!("p.{}", m.key()))
        } else {
            "room".into()
        }
    }

    pub fn target(self) -> Option<String> {
        self.member.map(|m| {
            format!(
                "{}.{}",
                if self.who == Role::Build {
                    "first"
                } else {
                    "second"
                },
                m.key()
            )
        })
    }

    fn receipt_key(self) -> String {
        match self.member {
            Some(m) if self.private => m.key(),
            Some(m) => format!("{}.{}", self.who.key(), m.key()),
            None => self.who.key().to_owned(),
        }
    }

    // In a shared room two members can hold the same role in succession.
    // Only the exact originating thread should skip its own reply. A private
    // channel already identifies its member, even after swapping roles.
    fn reply_author(self) -> String {
        if self.private {
            self.who.key().to_owned()
        } else {
            self.receipt_key()
        }
    }

    pub fn thread(self) -> String {
        if let Some(m) = self.member {
            let kind = if self.private {
                "p"
            } else if self.who == Role::Build {
                "b"
            } else {
                "r"
            };
            return format!("t{}.{kind}{}", self.task, m.key());
        }
        format!("t{}.{}.{}", self.task, self.channel(), self.who.key())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Task {
    pub id: i64,
    pub goal: String,
    pub criteria: String,
    pub base: Option<String>,
    pub file: Option<File>,
    pub revision: i64,
    pub epoch: i64,
    pub paused: bool,
    pub accepted: bool,
    pub reviewed: bool,
    pub run_state: String,
    pub workspace_run: bool,
}

impl Task {
    pub fn changed(&self) -> bool {
        self.file
            .as_ref()
            .is_some_and(|f| Some(&f.text) != self.base.as_ref())
    }

    pub fn active(&self) -> bool {
        !self.paused && !self.accepted && !self.running()
    }
    pub fn running(&self) -> bool {
        self.run_state == "running"
    }
    pub fn ready(&self) -> bool {
        (self.workspace_run || self.reviewed) && self.run_state == "ready"
    }
}

#[derive(Debug)]
pub struct Message {
    pub id: i64,
    pub author: String,
    pub text: String,
    pub revision: i64,
}

#[derive(Clone, Debug)]
pub struct Ticket {
    pub node: String,
    pub route: Route,
    pub epoch: i64,
    pub revision: i64,
    pub next: Cursor,
    pub review: bool,
    // A preview is reversible. Only a confirmed reply records this input.
    pub staged: Option<(i64, String)>,
}

/// Last fully included message and the Unicode scalar offset within the next
/// unread message. Messages are append-only and ordered within each audience.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub through: i64,
    pub consumed: usize,
}

impl Message {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        // Keep the member key inside the store. Display and automatic
        // handoffs see the same role as older, role-only records.
        let mut author: String = row.get(1)?;
        if let Some(end) = author.find('.') {
            author.truncate(end);
        }
        Ok(Self {
            id: row.get(0)?,
            author,
            text: row.get(2)?,
            revision: row.get(3)?,
        })
    }
}

pub struct Store(Connection);

#[cfg(test)]
mod tests;

impl Store {
    pub fn open(directory: &Path) -> Result<Self> {
        if !directory.is_absolute() || !directory.is_dir() {
            return Err(Fault::Workspace);
        }
        // The host's absolute storage path may pass through a system alias
        // (e.g. /var on macOS). Resolve the trusted directory only, never
        // the untrusted database entry. SQLite still refuses file symlinks.
        #[cfg(unix)]
        let directory = directory.canonicalize().map_err(|_| Fault::Workspace)?;
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let db = Connection::open_with_flags(directory.join("teams.sqlite3"), flags)?;
        Self::init(db)
    }

    #[cfg(test)]
    pub fn memory() -> Self {
        Self::init(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn init(mut db: Connection) -> Result<Self> {
        db.busy_timeout(Duration::from_millis(500))?;
        db.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY;",
        )?;
        let version = db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?;
        match version {
            0 => db.execute_batch(include_str!("schema.sql"))?,
            1 => db.execute_batch("BEGIN IMMEDIATE; ALTER TABLE receipts ADD COLUMN consumed INTEGER NOT NULL DEFAULT 0; PRAGMA user_version=2; COMMIT;")?,
            2..=4 => (),
            _ => return Err(Fault::Storage),
        }
        if version < 3 {
            db.execute_batch(include_str!("relay.sql"))?;
        }
        if version < 4 {
            // A second window may have completed the migration while we waited.
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if tx.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))? == 3 {
                tx.execute_batch("ALTER TABLE paired_runs ADD COLUMN workspace INTEGER NOT NULL DEFAULT 0 CHECK(workspace IN (0,1)); PRAGMA user_version=4;")?;
            }
            tx.commit()?;
        }
        Ok(Self(db))
    }

    // The selection and task, or the typed message and draft snapshot, form
    // one user action. Commit both before discarding the local input.
    pub fn atomic<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        let tx = self.0.unchecked_transaction()?;
        let value = action()?;
        tx.commit()?;
        Ok(value)
    }

    pub fn create(&self, goal: &str, criteria: &str, file: Option<&File>) -> Result<i64> {
        let (goal, criteria) = (goal.trim(), criteria.trim());
        if goal.is_empty()
            || criteria.is_empty()
            || [goal, criteria].iter().any(|s| s.chars().count() > 1024)
        {
            return Err(Fault::Invalid);
        }
        self.0.execute(
            "INSERT INTO tasks(goal,criteria,path,base,body) VALUES(?1,?2,?3,?4,?4)",
            params![
                clean(goal),
                clean(criteria),
                file.map(|f| &f.path),
                file.map(|f| &f.text)
            ],
        )?;
        Ok(self.0.last_insert_rowid())
    }

    pub fn tasks(&self, before: i64) -> Result<Vec<(i64, String)>> {
        let mut stmt = self
            .0
            .prepare("SELECT id,goal FROM tasks WHERE id<? ORDER BY id DESC LIMIT 10")?;
        let rows = stmt.query_map([before], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn task(&self, id: i64) -> Result<Task> {
        self.0.query_row(
            "SELECT t.id,goal,criteria,path,base,body,revision,t.epoch,paused,accepted,reviewed,
              CASE WHEN r.state='running' AND r.expires<=unixepoch() THEN 'stopped' ELSE COALESCE(r.state,'') END,
              COALESCE(r.workspace,0)
             FROM tasks t LEFT JOIN paired_runs r ON r.task=t.id AND r.epoch=t.epoch WHERE t.id=?",
            [id], |row| {
                let path: Option<String> = row.get(3)?;
                let file = match path { Some(path) => Some(File{path, text:row.get(5)?}), None => None };
                Ok(Task { id:row.get(0)?, goal:row.get(1)?, criteria:row.get(2)?, base:row.get(4)?, file,
                    revision:row.get(6)?, epoch:row.get(7)?, paused:row.get(8)?, accepted:row.get(9)?, reviewed:row.get(10)?,run_state:row.get(11)?,workspace_run:row.get(12)? })
            }).optional()?.ok_or(Fault::Stale)
    }

    pub fn pause(&self, task: &Task, paused: bool) -> Result<()> {
        if task.running() {
            return Err(Fault::Busy);
        }
        self.update("UPDATE tasks SET paused=?1,epoch=epoch+1 WHERE id=?2 AND epoch=?3 AND paused<>?1 AND NOT accepted",
            params![paused,task.id,task.epoch])
    }

    pub fn capture(&self, task: &Task, file: &File) -> Result<bool> {
        if !task.active() {
            return Err(Fault::Stale);
        }
        if let Some(current) = &task.file {
            if current.path != file.path {
                return Err(Fault::Changed);
            }
            if current == file {
                return Ok(false);
            }
        }
        // A first capture binds the baseline. Only subsequent changes make new reviewable versions.
        self.update(
            "UPDATE tasks SET path=?1, base=COALESCE(base,?2), body=?2,
                revision=revision+(path IS NOT NULL), epoch=epoch+1, reviewed=0
             WHERE id=?3 AND epoch=?4 AND NOT paused AND NOT accepted",
            params![file.path, file.text, task.id, task.epoch],
        )?;
        Ok(true)
    }

    /// A workspace verdict covers this run only, never the saved file revision.
    pub fn accept_workspace(&self, task: &Task) -> Result<()> {
        if !task.workspace_run || !task.ready() {
            return Err(Fault::NoReview);
        }
        self.atomic(|| {
            self.update(
                "UPDATE tasks SET accepted=1,epoch=epoch+1
                 WHERE id=? AND epoch=? AND NOT paused AND NOT accepted AND NOT reviewed",
                params![task.id, task.epoch],
            )?;
            self.update(
                "UPDATE paired_runs SET epoch=epoch+1
                 WHERE task=? AND epoch=? AND workspace=1 AND state='ready'",
                params![task.id, task.epoch],
            )
        })
    }

    pub fn accept(&self, task: &Task, current: &File) -> Result<()> {
        if !task.reviewed || !task.changed() {
            return Err(Fault::NoReview);
        }
        if task.file.as_ref() != Some(current) {
            return Err(Fault::Changed);
        }
        self.update(
            "UPDATE tasks SET accepted=1,epoch=epoch+1
            WHERE id=? AND epoch=? AND revision=? AND reviewed AND NOT paused AND NOT accepted",
            params![task.id, task.epoch, task.revision],
        )
    }

    fn update(&self, sql: &str, params: impl rusqlite::Params) -> Result<()> {
        if self.0.execute(sql, params)? != 1 {
            return Err(Fault::Stale);
        }
        Ok(())
    }

    pub fn post(&self, task: &Task, route: Route, body: &str) -> Result<()> {
        let body = body.trim();
        if body.is_empty() || body.chars().count() > 8192 {
            return Err(Fault::Invalid);
        }
        if !task.active() || task.id != route.task {
            return Err(Fault::Stale);
        }
        self.update("INSERT INTO messages(task,channel,author,body,revision)
            SELECT id,?1,'user',?2,revision FROM tasks WHERE id=?3 AND epoch=?4 AND NOT paused AND NOT accepted",
            params![route.channel(), clean(body), route.task, task.epoch])
    }

    /// Kept next to the task for local inspection, never in a deliverable channel.
    pub fn save_selection(&self, task: i64, quote: &str) -> Result<()> {
        self.update("INSERT INTO messages(task,channel,author,body,revision)
            SELECT id,'initial','user',?1,0 FROM tasks WHERE id=?2 AND path IS NOT NULL AND revision=0",
            params![quote, task])
    }

    pub fn initial_selection(&self, task: &Task) -> Result<Option<i64>> {
        if let Some(id) = self
            .0
            .query_row(
                "SELECT id FROM messages WHERE task=? AND channel='initial' LIMIT 1",
                [task.id],
                |row| row.get(0),
            )
            .optional()?
        {
            return Ok(Some(id));
        }
        self.legacy_selection(task)
    }

    pub fn chat(&self, task: &Task, route: Route, before: i64, limit: u32) -> Result<Vec<Message>> {
        let start = self.chat_start(task, route)?;
        self.messages(route, start, before, limit)
    }

    /// Older databases put the selection first in the room. Exclude it
    /// before paging, replay, unread limits and relay consent. Keep the
    /// original IDs so previously acknowledged messages stay acknowledged.
    pub fn chat_start(&self, task: &Task, route: Route) -> Result<i64> {
        if route.task != task.id {
            return Err(Fault::Stale);
        }
        if route.private {
            return Ok(0);
        }
        Ok(self.legacy_selection(task)?.unwrap_or(0))
    }

    fn legacy_selection(&self, task: &Task) -> Result<Option<i64>> {
        let (Some(file), Some(base)) = (&task.file, &task.base) else {
            return Ok(None);
        };
        // Check the first row, not the first row that looks like code. A later
        // selection is a deliberate message and must remain in the thread.
        let first = self
            .0
            .query_row(
                "SELECT id,author,body,revision FROM messages
             WHERE task=? AND channel='room' ORDER BY id LIMIT 1",
                [task.id],
                Message::read,
            )
            .optional()?;
        Ok(first
            .filter(|m| {
                m.author == "user"
                    && m.revision == 0
                    && crate::editor::is_initial_selection(&m.text, &file.path, base)
            })
            .map(|m| m.id))
    }

    /// A bounded, keyset-paginated window in chronological order. No lookup by
    /// unscoped message ID is exposed, including the full-text action.
    pub fn messages(
        &self,
        route: Route,
        since: i64,
        before: i64,
        limit: u32,
    ) -> Result<Vec<Message>> {
        let mut stmt = self.0.prepare(
            "SELECT id,author,body,revision FROM messages
            WHERE task=? AND channel=? AND id>? AND id<? ORDER BY id DESC LIMIT ?",
        )?;
        let rows = stmt.query_map(
            params![route.task, route.channel(), since, before, limit],
            Message::read,
        )?;
        let mut messages = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        messages.reverse();
        Ok(messages)
    }

    pub fn message(&self, route: Route, id: i64) -> Result<Message> {
        if !(1..i64::MAX).contains(&id) {
            return Err(Fault::Stale);
        }
        // The task details button is the only way to open the local excerpt.
        self.0
            .query_row(
                "SELECT id,author,body,revision FROM messages WHERE task=?1 AND id=?2
               AND (channel=?3 OR (?3='room' AND channel='initial'))",
                params![route.task, id, route.channel()],
                Message::read,
            )
            .optional()?
            .ok_or(Fault::Stale)
    }

    pub fn cursor(&self, route: Route) -> Result<Cursor> {
        Ok(self
            .0
            .query_row(
                "SELECT through,consumed FROM receipts WHERE task=? AND channel=? AND recipient=?
             ORDER BY through DESC,consumed DESC LIMIT 1",
                params![route.task, route.channel(), route.receipt_key()],
                |row| {
                    Ok(Cursor {
                        through: row.get(0)?,
                        consumed: row.get(1)?,
                    })
                },
            )
            .optional()?
            .unwrap_or_default())
    }

    /// Never apply a partial offset from a legacy selection to a user's next message.
    pub fn discussion_cursor(&self, task: &Task, route: Route) -> Result<Cursor> {
        let cursor = self.cursor(route)?;
        let start = self.chat_start(task, route)?;
        if cursor.through < start {
            return Ok(Cursor {
                through: start,
                consumed: 0,
            });
        }
        Ok(cursor)
    }

    pub fn unread(&self, route: Route, cursor: Cursor, limit: u32) -> Result<Vec<Message>> {
        let mut stmt = self.0.prepare(
            "SELECT id,author,body,revision FROM messages
             WHERE task=? AND channel=? AND id>?
             AND CASE WHEN ?4='' THEN author='user' ELSE author<>?4 END ORDER BY id LIMIT ?5",
        )?;
        let rows = stmt.query_map(
            params![
                route.task,
                route.channel(),
                cursor.through,
                if route.private && route.member.is_some() {
                    String::new()
                } else {
                    route.reply_author()
                },
                limit
            ],
            Message::read,
        )?;
        let mut recent = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        if cursor.consumed > 0 {
            let first = recent.first_mut().ok_or(Fault::Stale)?;
            first.text = first.text.chars().skip(cursor.consumed).collect();
            if first.text.is_empty() {
                return Err(Fault::Stale);
            }
        }
        Ok(recent)
    }

    pub fn next_node(&self) -> Result<String> {
        Ok(self
            .0
            .query_row("SELECT 'send.'||lower(hex(randomblob(16)))", [], |r| {
                r.get(0)
            })?)
    }

    /// The receiver is fixed at preparation, independently of the active tab.
    /// Duplicate deliveries and stale versions roll back without moving the cursor.
    pub fn receive(&mut self, ticket: &Ticket, reply: &str) -> Result<()> {
        if reply.trim().is_empty() || reply.len() > 256 * 1024 {
            return Err(Fault::Invalid);
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let route = ticket.route;
        let mut next = ticket.next;
        if let Some((last, input)) = &ticket.staged {
            let latest: i64 = tx.query_row(
                "SELECT COALESCE(MAX(id),0) FROM messages WHERE task=? AND channel=?",
                params![route.task, route.channel()],
                |row| row.get(0),
            )?;
            if *last != latest {
                return Err(Fault::Stale);
            }
            tx.execute(
                "INSERT INTO messages(task,channel,author,body,revision) VALUES(?,?,'user',?,?)",
                params![route.task, route.channel(), input, ticket.revision],
            )?;
            next = Cursor {
                through: tx.last_insert_rowid(),
                consumed: 0,
            };
        }
        let accepted = tx.execute("INSERT OR IGNORE INTO receipts(node,task,channel,recipient,through,consumed)
            SELECT ?1,id,?2,?3,?4,?5 FROM tasks WHERE id=?6 AND epoch=?7 AND revision=?8 AND NOT paused AND NOT accepted",
            params![ticket.node,route.channel(),route.receipt_key(),next.through,next.consumed,route.task,ticket.epoch,ticket.revision])?;
        if accepted != 1 {
            return Err(Fault::Stale);
        }
        tx.execute(
            "INSERT INTO messages(task,channel,author,body,revision) VALUES(?,?,?,?,?)",
            params![
                route.task,
                route.channel(),
                route.reply_author(),
                clean(reply),
                ticket.revision
            ],
        )?;
        if ticket.review && !route.private && route.who == Role::Review {
            // Feedback is evidence only. User approval is a separate action.
            tx.execute(
                "UPDATE tasks SET reviewed=1 WHERE id=? AND base<>body",
                [route.task],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}
