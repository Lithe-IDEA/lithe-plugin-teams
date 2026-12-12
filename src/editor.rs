//! The only host reads. A file is an editor buffer, never a path to open from the backend.
use crate::lang::{Fault, Lang, Result};
use crate::relay::Snapshot;
use crate::store::{File, Task};
use lithe_plugin_sdk::{Context, WorkspaceContext};
use serde_json::{json, Value};
use std::path::PathBuf;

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

    fn snapshot(&self, doc: &Value) -> Result<File> {
        self.ensure("lithe/host/documents/getSnapshot", Fault::Missing)?;
        let snap = self
            .ctx
            .host()
            .documents()
            .get_snapshot(self.ws, json!({"documentID":doc["documentID"]}))
            .map_err(|_| Fault::Missing)?;
        file_from(doc, &snap)
    }

    pub fn current(&self) -> Result<File> {
        self.snapshot(&self.active()?)
    }

    /// A relay follows a known editor identity after the native agent tab takes focus.
    /// Unsaved or dirty files cannot be handed to a CLI reading the disk version.
    pub fn relay_snapshot(&self, id: Option<&str>) -> Result<Snapshot> {
        let doc = if let Some(id) = id {
            id.to_owned()
        } else {
            self.active()?["documentID"]
                .as_str()
                .ok_or(Fault::Missing)?
                .to_owned()
        };
        self.ensure("lithe/host/documents/getSnapshot", Fault::Missing)?;
        let snap = self
            .ctx
            .host()
            .documents()
            .get_snapshot(self.ws, json!({"documentID":doc}))
            .map_err(|_| Fault::Missing)?;
        let meta = &snap["document"];
        if meta["documentID"] != doc || meta["isDirty"] != false || meta["isReadOnly"] != false {
            return Err(Fault::Changed);
        }
        Ok(Snapshot {
            id: doc,
            version: meta["version"].as_u64().ok_or(Fault::Missing)?,
            file: file_from(meta, &snap)?,
        })
    }

    pub fn selected(&self, lang: Lang) -> Result<(File, String)> {
        let doc = self.active()?;
        self.ensure("lithe/host/editor/getSelections", Fault::Selection)?;
        let sel = self
            .ctx
            .host()
            .editor()
            .get_selections(self.ws, json!({"documentID":doc["documentID"]}))
            .map_err(|_| Fault::Selection)?;
        let file = self.snapshot(&doc)?;
        let quote = selection(lang, &doc, &sel, &file)?;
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

fn selection(lang: Lang, doc: &Value, sel: &Value, file: &File) -> Result<String> {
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
        "{} · {}:{}–{}\n{}",
        lang.t("选区", "Selection"),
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
        let quote = selection(Lang::new("zh-CN"), &doc, &selected, &file).unwrap();
        assert_eq!(quote, "选区 · src/a.rs:2–2\n🚗x");
        selected["selections"][0]["active"]["column"] = json!(3);
        assert_eq!(
            selection(Lang::default(), &doc, &selected, &file),
            Err(Fault::Selection)
        );
        selected["version"] = json!(5);
        assert_eq!(
            selection(Lang::default(), &doc, &selected, &file),
            Err(Fault::Changed)
        );
        let mut next = doc.clone();
        next["version"] = json!(6);
        assert_eq!(file_from(&next, &snap), Err(Fault::Changed));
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
}
