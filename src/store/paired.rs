//! A short lease serializes two windows on one task. A durable row never drives
//! an agent. A run can advance only with the view-local grant held in memory.
use super::*;
use crate::relay::{Outcome, Relay, Snapshot};

impl Store {
    /// Keep the verdict for this revision visible even if later discussion
    /// has moved it off the first page. Private messages never qualify.
    pub fn review_summary(&self, task: &Task) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT body FROM messages WHERE task=? AND revision=? AND channel='room'
             AND (author='review' OR author GLOB 'review.*') ORDER BY id DESC LIMIT 1",
                params![task.id, task.revision],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn latest_public(&self, task: i64) -> Result<i64> {
        Ok(self.0.query_row(
            "SELECT COALESCE(MAX(id),0) FROM messages WHERE task=? AND channel='room'",
            [task],
            |r| r.get(0),
        )?)
    }

    pub fn claim(&self, r: &Relay) -> Result<i64> {
        self.atomic(|| {
            self.update(
                "UPDATE tasks SET epoch=epoch+1,reviewed=0
                 WHERE id=?1 AND epoch=?2 AND NOT accepted AND NOT paused
                 AND NOT EXISTS(SELECT 1 FROM paired_runs WHERE task=?1 AND state='running' AND expires>unixepoch())",
                params![r.task, r.epoch],
            )?;
            if self.latest_public(r.task)? != r.through {
                return Err(Fault::Stale);
            }
            // The room message and the single-use lease are committed together.
            let mut through = r.through;
            if let Some(body) = &r.staged {
                self.update(
                    "INSERT INTO messages(task,channel,author,body,revision)
                     SELECT id,'room','user',?1,revision FROM tasks WHERE id=?2",
                    params![body, r.task],
                )?;
                through = self.0.last_insert_rowid();
            }
            self.0.execute(
                "INSERT INTO paired_runs(task,run,epoch,expires,step,state,workspace)
                 VALUES(?1,?2,?3,unixepoch()+900,1,'running',?4) ON CONFLICT(task) DO UPDATE SET
                 run=excluded.run, epoch=excluded.epoch, expires=excluded.expires,
                 step=1, state='running', workspace=excluded.workspace",
                params![r.task, r.proposal.run, r.epoch+1, r.workspace_scope()],
            )?;
            Ok(through)
        })
    }

    pub fn release(&self, r: &Relay) -> Result<()> {
        self.0.execute(
            "UPDATE paired_runs SET state='stopped' WHERE task=? AND run=? AND state='running'",
            params![r.task, r.proposal.run],
        )?;
        Ok(())
    }

    /// The revision, reply, receipt and next allowed step move in one transaction.
    pub fn commit_step(
        &self,
        r: &Relay,
        snapshot: Option<&Snapshot>,
        reply: &str,
        outcome: Outcome,
    ) -> Result<()> {
        let step = r.proposal.step;
        let next = if outcome == Outcome::Continue {
            step + 1
        } else {
            step
        };
        self.atomic(|| {
            self.update(
                "UPDATE paired_runs SET step=?1,epoch=epoch+1,state=?2
                 WHERE task=?3 AND run=?4 AND epoch=?5 AND step=?6 AND expires>unixepoch()
                 AND state='running' AND workspace=?7",
                params![next, outcome.key(), r.task, r.proposal.run, r.epoch, step, snapshot.is_none()],
            )?;
            if self.latest_public(r.task)? != r.through {
                return Err(Fault::Stale);
            }
            if let Some(snapshot) = snapshot {
                self.update(
                    "UPDATE tasks SET body=?1,revision=revision+(body<>?1),epoch=epoch+1,reviewed=?2
                     WHERE id=?3 AND epoch=?4 AND path=?5 AND NOT paused AND NOT accepted",
                    params![snapshot.file.text, outcome == Outcome::Ready, r.task, r.epoch, snapshot.file.path],
                )?;
            } else {
                // A workspace verdict must not mark the stored document as reviewed.
                self.update(
                    "UPDATE tasks SET epoch=epoch+1 WHERE id=? AND epoch=? AND NOT paused AND NOT accepted",
                    params![r.task, r.epoch],
                )?;
            }
            self.0.execute(
                "INSERT INTO receipts(node,task,channel,recipient,through,consumed)
                 VALUES(?1,?2,'room',?3,?4,0)",
                params![r.node(), r.task, r.role().key(), r.through],
            )?;
            self.update(
                "INSERT INTO messages(task,channel,author,body,revision)
                 SELECT id,'room',?1,?2,revision FROM tasks WHERE id=?3",
                params![r.role().key(), clean(reply), r.task],
            )
        })
    }
}
