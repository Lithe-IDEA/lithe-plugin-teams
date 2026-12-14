//! The only host reads. A file is an editor buffer, never a path to open from the backend.
use crate::lang::{Fault, Result};
use crate::relay::Snapshot;
use crate::store::{File, Task};
use lithe_plugin_sdk::{Context, WorkspaceContext};
use serde_json::{json, Value};
use std::path::PathBuf;

/// Expected blockers keep the panel usable. They are never relayed to a model.
#[derive(Debug, PartialEq, Eq)]
pub enum FileIssue {
    Missing,
    OtherFile,
    Unsaved,
    ReadOnly,
    Changed,
    NewRevision { id: String, version: u64 },
}

impl FileIssue {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Missing => "teams.openFile",
            Self::OtherFile => "teams.otherFile",
            Self::Unsaved => "teams.unsaved",
            Self::ReadOnly => "teams.readOnly",
            Self::Changed => "teams.documentChanged",
            Self::NewRevision { .. } => "teams.newRevision",
        }
    }
}

pub enum FileCheck {
    Ready(Snapshot),
    Blocked(FileIssue),
}

pub struct Editor<'a> {
    ctx: &'a Context,
    ws: &'a WorkspaceContext,
}

impl<'a> Editor<'a> {
    pub fn new(ctx: &'a Context) -> Result<Self> {
        Ok(Self {
            ctx,
            ws: ctx.workspace_context().ok_or(Fault::Workspace)?,
        })
    }

    fn ensure(&self, method: &str, error: Fault) -> Result<()> {
        if self.ctx.cancellation().is_cancelled() {
            return Err(Fault::Cancelled);
        }
        if !self
            .ctx
            .host()
            .supports(method)
            .map_err(|_| Fault::Workspace)?
        {
            return Err(error);
        }
        Ok(())
    }

    pub fn directory(&self) -> Result<PathBuf> {
        self.ensure("lithe/host/workspace/getContext", Fault::Workspace)?;
        let context = self
            .ctx
            .host()
            .workspace()
            .get_context(self.ws)
            .map_err(|_| Fault::Workspace)?;
        if context["authority"]["kind"] != "local"
            || context["contextID"] != self.ws.context_id()
            || context["generation"] != self.ws.generation()
        {
            return Err(Fault::Workspace);
        }
        Ok(PathBuf::from(
            context["stateDirectory"].as_str().ok_or(Fault::Workspace)?,
        ))
    }

    fn active(&self) -> Result<Value> {
        self.ensure("lithe/host/editor/getActive", Fault::Missing)?;
        let doc = self
            .ctx
            .host()
            .editor()
            .get_active(self.ws)
            .map_err(|_| Fault::Missing)?;
        if doc["documentID"].is_null() || doc["path"].is_null() {
            return Err(Fault::Missing);
        }
        Ok(doc)
    }

    fn document_snapshot(&self, id: &Value) -> Result<Value> {
        self.ensure("lithe/host/documents/getSnapshot", Fault::Missing)?;
        self.ctx
            .host()
            .documents()
            .get_snapshot(self.ws, json!({"documentID":id}))
            .map_err(|_| Fault::Missing)
    }

    fn snapshot(&self, doc: &Value) -> Result<File> {
        file_from(doc, &self.document_snapshot(&doc["documentID"])?)
    }

    pub fn current(&self) -> Result<File> {
        self.snapshot(&self.active()?)
    }

    /// Only the initial preview follows the active tab. Reject another file
    /// before requesting its contents, even when that file is also dirty.
    pub fn check_file(&self, linked: &File) -> Result<FileCheck> {
        let doc = match self.active() {
            Ok(doc) => doc,
            Err(Fault::Missing) => return Ok(FileCheck::Blocked(FileIssue::Missing)),
            Err(err) => return Err(err),
        };
        if doc["path"].as_str() != Some(&linked.path) {
            return Ok(FileCheck::Blocked(FileIssue::OtherFile));
        }
        let id = doc["documentID"].as_str().ok_or(Fault::Missing)?;
        let snap = match self.document_snapshot(&doc["documentID"]) {
            Ok(snap) => snap,
            Err(Fault::Missing) => return Ok(FileCheck::Blocked(FileIssue::Changed)),
            Err(err) => return Err(err),
        };
        if doc["version"] != snap["document"]["version"] {
            return Ok(FileCheck::Blocked(FileIssue::Changed));
        }
        checked_snapshot(id, Some(&linked.path), &snap)
    }

    /// A running relay follows its original document after the agent tab
    /// takes focus. A failed check stops the run instead of offering a retry.
    pub fn relay_snapshot(&self, id: &str) -> Result<Snapshot> {
        let snap = self.document_snapshot(&json!(id))?;
        match checked_snapshot(id, None, &snap)? {
            FileCheck::Ready(snapshot) => Ok(snapshot),
            FileCheck::Blocked(_) => Err(Fault::Changed),
        }
    }

    pub fn selected(&self, heading: &str) -> Result<(File, String)> {
        let doc = self.active()?;
        self.ensure("lithe/host/editor/getSelections", Fault::Selection)?;
        let sel = self
            .ctx
            .host()
            .editor()
            .get_selections(self.ws, json!({"documentID":doc["documentID"]}))
            .map_err(|_| Fault::Selection)?;
        let file = self.snapshot(&doc)?;
        let quote = selection(heading, &doc, &sel, &file)?;
        Ok((file, quote))
    }

    pub fn diff(&self, task: &Task) -> Result<()> {
        self.ensure("lithe/host/editor/showDiff", Fault::Diff)?;
        let file = task.file.as_ref().ok_or(Fault::Missing)?;
        let result = self
            .ctx
            .host()
            .editor()
            .show_diff(
                self.ws,
                json!({
                    "original":task.base.as_ref().ok_or(Fault::Missing)?,
                    "modified":file.text,
                    "title":format!("Lithe Teams · T{} · v{}", task.id,task.revision),
                    "originalTitle":"v0", "modifiedTitle":format!("v{}",task.revision)
                }),
            )
            .map_err(|_| Fault::Diff)?;
        if result["opened"] != true {
            return Err(Fault::Diff);
        }
        Ok(())
    }
}

fn checked_snapshot(id: &str, expected_path: Option<&str>, snap: &Value) -> Result<FileCheck> {
    let meta = &snap["document"];
    let Some(version) = meta["version"].as_u64() else {
        return Ok(FileCheck::Blocked(FileIssue::Changed));
    };
    if meta["documentID"] != id {
        return Ok(FileCheck::Blocked(FileIssue::Changed));
    }
    if expected_path.is_some_and(|path| meta["path"] != path) {
        return Ok(FileCheck::Blocked(FileIssue::OtherFile));
    }
    // Missing flags are not evidence that the disk version is safe to use.
    let issue = match (meta["isDirty"].as_bool(), meta["isReadOnly"].as_bool()) {
        (_, Some(true)) => FileIssue::ReadOnly,
        (Some(true), _) => FileIssue::Unsaved,
        (Some(false), Some(false)) => {
            return Ok(FileCheck::Ready(Snapshot {
                id: id.to_owned(),
                version,
                file: file_from(meta, snap)?,
            }))
        }
        _ => FileIssue::Changed,
    };
    Ok(FileCheck::Blocked(issue))
}

fn file_from(doc: &Value, snap: &Value) -> Result<File> {
    let path = doc["path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(Fault::Missing)?;
    // The UI and prompt only receive displayable, workspace-relative paths.
    if path.starts_with(['/', '\\'])
        || path.chars().any(char::is_control)
        || path.as_bytes().get(1) == Some(&b':')
        || path.split(['/', '\\']).any(|s| s == "..")
    {
        return Err(Fault::Missing);
    }
    for key in ["documentID", "version", "path"] {
        if doc[key].is_null() || doc[key] != snap["document"][key] {
            return Err(Fault::Changed);
        }
    }
    let text = snap["text"].as_str().ok_or(Fault::Missing)?;
    if text.len() > 128 * 1024 || path.chars().count() > 480 {
        return Err(Fault::TooLarge);
    }
    Ok(File {
        path: path.into(),
        text: text.into(),
    })
}

fn selection(heading: &str, doc: &Value, sel: &Value, file: &File) -> Result<String> {
    if sel["documentID"] != doc["documentID"] || sel["version"] != doc["version"] {
        return Err(Fault::Changed);
    }
    let primary = sel["primaryIndex"].as_u64().ok_or(Fault::Selection)? as usize;
    let range = &sel["selections"][primary];
    let mut start = offset(&file.text, &range["anchor"])?;
    let mut end = offset(&file.text, &range["active"])?;
    if start > end {
        std::mem::swap(&mut start, &mut end);
    }
    let excerpt = file
        .text
        .get(start.0..end.0)
        .filter(|s| !s.trim().is_empty())
        .ok_or(Fault::Selection)?;
    let quote = format!(
        "{heading} · {}:{}–{}\n{}",
        file.path,
        start.1,
        end.1 - usize::from(excerpt.ends_with('\n')),
        excerpt
    );
    if quote.chars().count() > 4096 {
        return Err(Fault::TooLarge);
    }
    Ok(quote)
}

/// Earlier tasks stored the opening selection as a localized v0 note. Only
/// recognize a standalone excerpt from the exact linked path and line range.
pub fn is_initial_selection(note: &str, path: &str, base: &str) -> bool {
    let Some((header, excerpt)) = note.split_once('\n') else {
        return false;
    };
    let Some((kind, range)) = header.split_once(" · ") else {
        return false;
    };
    if !matches!(kind, "选区" | "Selection") || excerpt.is_empty() {
        return false;
    }
    let Some((start, end)) = range
        .strip_prefix(path)
        .and_then(|s| s.strip_prefix(':'))
        .and_then(|s| s.split_once('–'))
    else {
        return false;
    };
    let (Ok(first), Ok(last)) = (start.parse::<usize>(), end.parse::<usize>()) else {
        return false;
    };
    if first == 0 || first > last {
        return false;
    }
    let mut lines = base.lines().skip(first - 1);
    let mut parts = excerpt.split('\n').peekable();
    let matches = (first..=last).all(|row| {
        let Some(line) = lines.next() else {
            return false;
        };
        // Store::post trims the note, but the header still counts selected
        // blank lines and any indentation at the start of the final line.
        let Some(part) = parts.next() else {
            return line.trim().is_empty()
                || (row == last && line.starts_with(char::is_whitespace));
        };
        let line = if row < last && parts.peek().is_none() {
            line.trim_end()
        } else {
            line
        };
        match (row == first, row == last) {
            (true, true) => line.contains(part),
            (true, false) => line.ends_with(part),
            (false, true) => line.starts_with(part),
            (false, false) => line == part,
        }
    });
    matches && parts.next().is_none()
}

/// Convert one-based UTF-16 coordinates to UTF-8 boundaries. CRLF is one line break.
fn offset(text: &str, pos: &Value) -> Result<(usize, usize)> {
    let one_based = |key: &str| {
        pos[key]
            .as_u64()
            .and_then(|n| n.checked_sub(1))
            .and_then(|n| usize::try_from(n).ok())
            .ok_or(Fault::Selection)
    };
    let line = one_based("line")?;
    let column = one_based("column")?;
    let start = if line == 0 {
        0
    } else {
        text.match_indices('\n')
            .nth(line - 1)
            .ok_or(Fault::Selection)?
            .0
            + 1
    };
    let row = text[start..]
        .split(['\r', '\n'])
        .next()
        .ok_or(Fault::Selection)?;
    let mut units = 0;
    for (i, c) in row.char_indices() {
        if units == column {
            return Ok((start + i, line + 1));
        }
        units += c.len_utf16();
        if units > column {
            return Err(Fault::Selection);
        }
    }
    if units == column {
        Ok((start + row.len(), line + 1))
    } else {
        Err(Fault::Selection)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reversed_selection_measures_utf16_and_holds_the_version() {
        let doc = json!({"documentID":"doc","path":"src/a.rs","version":4});
        let snap = json!({"document":doc,"text":"aa\r\n猫🚗xyz\n"});
        let file = file_from(&doc, &snap).unwrap();
        let mut selected = json!({"documentID":"doc","version":4,"primaryIndex":0,
            "selections":[{"anchor":{"line":2,"column":5},"active":{"line":2,"column":2}}]});
        let quote = selection("选区", &doc, &selected, &file).unwrap();
        assert_eq!(quote, "选区 · src/a.rs:2–2\n🚗x");
        assert!(is_initial_selection(&quote, &file.path, &file.text));
        let manual = selection("代码摘录", &doc, &selected, &file).unwrap();
        assert!(!is_initial_selection(&manual, &file.path, &file.text));
        selected["selections"][0]["active"]["column"] = json!(3);
        assert_eq!(
            selection("Selection", &doc, &selected, &file),
            Err(Fault::Selection)
        );
        selected["version"] = json!(5);
        assert_eq!(
            selection("Selection", &doc, &selected, &file),
            Err(Fault::Changed)
        );
        let mut next = doc.clone();
        next["version"] = json!(6);
        assert_eq!(file_from(&next, &snap), Err(Fault::Changed));
    }

    #[test]
    fn stored_selection_can_end_in_blank_lines_or_indentation() {
        let doc = json!({"documentID":"doc","path":"src/a.rs","version":1});
        let snap = json!({"document":doc,"text":"prefix code  \r\n\r\n  next\r\n"});
        let file = file_from(&doc, &snap).unwrap();
        for (line, column) in [(3, 1), (3, 3)] {
            let range = json!({"documentID":"doc","version":1,"primaryIndex":0,
                "selections":[{"anchor":{"line":1,"column":8},"active":{"line":line,"column":column}}]});
            let quote = selection("Selection", &doc, &range, &file).unwrap();
            // Match the normalization used when creating and posting a task.
            let note = crate::lang::clean(&quote);
            let note = note.trim();
            assert!(is_initial_selection(note, &file.path, &file.text), "{note}");
            assert!(!is_initial_selection(
                note,
                &file.path,
                "prefix code\nmismatch\n  next"
            ));
            assert!(!is_initial_selection(note, &file.path, "prefix code"));
        }
    }

    #[test]
    fn refuses_non_project_buffers_and_excessive_snapshots() {
        for path in ["/etc/hosts", "C:\\file", "..\\from-other", "a/../b", "a\nb"] {
            let doc = json!({"documentID":"d","path":path,"version":1});
            assert_eq!(
                file_from(&doc, &json!({"document":doc,"text":"x"})),
                Err(Fault::Missing)
            );
        }
        let doc = json!({"documentID":"d","path":"a.rs","version":2});
        assert_eq!(
            file_from(&doc, &json!({"document":doc,"text":"a".repeat(128*1024+1)})),
            Err(Fault::TooLarge)
        );
    }
    #[test]
    fn collaboration_requires_the_named_clean_writable_snapshot() {
        let mut doc = json!({"documentID":"d","version":7,"path":"src/file.ts","isReadOnly":false,"isDirty":true});
        let check = |doc: &Value| {
            checked_snapshot(
                "d",
                Some("src/file.ts"),
                &json!({"document":doc,"text":"latest"}),
            )
            .unwrap()
        };
        assert!(matches!(
            check(&doc),
            FileCheck::Blocked(FileIssue::Unsaved)
        ));
        doc["path"] = json!("other.ts");
        assert!(matches!(
            check(&doc),
            FileCheck::Blocked(FileIssue::OtherFile)
        ));
        doc["path"] = json!("src/file.ts");
        doc["isDirty"] = json!(false);
        doc["isReadOnly"] = json!(true);
        assert!(matches!(
            check(&doc),
            FileCheck::Blocked(FileIssue::ReadOnly)
        ));
        doc["isReadOnly"] = Value::Null;
        assert!(matches!(
            check(&doc),
            FileCheck::Blocked(FileIssue::Changed)
        ));
        doc["isReadOnly"] = json!(false);
        doc["documentID"] = json!("replaced");
        assert!(matches!(
            check(&doc),
            FileCheck::Blocked(FileIssue::Changed)
        ));
        doc["documentID"] = json!("d");
        assert!(matches!(check(&doc),FileCheck::Ready(s) if s.version==7 && s.file.text=="latest"));
    }
}
