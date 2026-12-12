use crate::store::Role;
use lithe_plugin_sdk::PluginError;

#[derive(Clone, Copy, Debug, Default)]
pub struct Lang(bool);

impl Lang {
    pub fn new(tag: &str) -> Self {
        Self(
            tag.split(['-', '_'])
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case("zh")),
        )
    }

    pub fn t<'a>(self, zh: &'a str, en: &'a str) -> &'a str {
        if self.0 {
            zh
        } else {
            en
        }
    }

    pub fn name(self, role: Role) -> &'static str {
        match role {
            Role::Build => self.t("实现", "Builder"),
            Role::Review => self.t("审查", "Reviewer"),
        }
    }

    pub fn speaker(self, source: &str) -> &'static str {
        match source {
            "build" => self.name(Role::Build),
            "review" => self.name(Role::Review),
            _ => self.t("我", "You"),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    Workspace,
    Storage,
    Invalid,
    Missing,
    Changed,
    TooLarge,
    Selection,
    Diff,
    Stale,
    NoReview,
    Busy,
    Cancelled,
}

pub type Result<T> = std::result::Result<T, Fault>;

impl Fault {
    // SDK diagnostics contain the stable category, never a database error, file name or prompt.
    pub fn report(self, lang: Lang) -> PluginError {
        let (code, zh, en) = match self {
            Self::Workspace => ("teams.workspace", "请在受信任的本地项目中打开协作视图。", "Open Teams in a trusted local project."),
            Self::Storage => ("teams.storage", "无法读写当前项目的协作记录。请检查存储权限和可用空间后重试。", "Cannot access team records. Check storage permissions and free space, then retry."),
            Self::Invalid => ("teams.input", "请填写有效内容，每个输入框最多 1024 个字符。", "Enter valid text of up to 1,024 characters per field."),
            Self::Missing => ("teams.document", "请在前台打开要引用的项目文本文件。", "Open the intended project text file in the active editor."),
            Self::Changed => ("teams.changed", "文档或版本已变化。请重新记录并审查最新版本。", "The file or revision changed. Capture and review the latest version."),
            Self::TooLarge => ("teams.limit", "本次交接超出限制。请使用更小的文件或选区，避免截断证据。", "This handoff is too large. Choose a smaller file or selection to preserve the evidence."),
            Self::Selection => ("teams.selection", "请先在项目文件中选中一段代码。", "Select code in a project file first."),
            Self::Diff => ("teams.diff", "无法打开只读差异对比，请检查宿主支持和权限。", "Cannot open the read-only comparison. Check host support and permissions."),
            Self::Stale => ("teams.stale", "该操作已过期。请刷新任务后重试。", "This action has expired. Refresh the task and retry."),
            Self::NoReview => ("teams.review", "请先让审查成员针对当前版本在讨论区回复。", "Ask the reviewer for feedback on the current version in Discussion first."),
            Self::Busy => ("teams.busy", "已有待处理的交接。请先带回回复或撤销交接。", "Share a reply or withdraw the outstanding handoff first."),
            Self::Cancelled => ("teams.cancelled", "操作已取消。", "Operation cancelled."),
        };
        PluginError::new(code, lang.t(zh, en))
    }
}

impl From<rusqlite::Error> for Fault {
    fn from(_: rusqlite::Error) -> Self {
        Self::Storage
    }
}

// UI strings allow tabs and line feeds only. Never abbreviate a stored snapshot.
pub fn clean(s: &str) -> String {
    s.replace("\r\n", "\n")
        .chars()
        .map(|c| match c {
            '\r' => '\n',
            '\n' | '\t' => c,
            _ if c.is_control() => '�',
            _ => c,
        })
        .collect()
}

pub fn short(s: &str, limit: usize) -> String {
    let mut chars = s.chars();
    let mut out = chars.by_ref().take(limit).collect::<String>();
    if chars.next().is_some() && limit != 0 {
        out.pop();
        out.push('…');
    }
    out
}
