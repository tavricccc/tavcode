use std::fmt;

/// One problem in a bundle, with enough detail to fix it without looking anything up.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    /// Path inside the bundle, such as `layouts/composer.json`.
    pub file: String,
    /// Starts at 1. Missing when the problem is the file itself.
    pub line: Option<usize>,
    pub message: String,
    /// The closest valid name.
    pub suggestion: Option<String>,
}

impl Diagnostic {
    pub(crate) fn new(file: &str, line: impl Into<Option<usize>>, message: impl Into<String>) -> Self {
        Self { file: file.to_owned(), line: line.into(), message: message.into(), suggestion: None }
    }

    pub(crate) fn suggest(mut self, name: Option<&str>) -> Self {
        self.suggestion = name.map(str::to_owned);
        self
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.file)?;
        if let Some(line) = self.line {
            write!(f, " 第 {line} 行")?;
        }
        write!(f, "：{}", self.message)?;
        if let Some(name) = &self.suggestion {
            write!(f, "，建議使用「{name}」")?;
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UiError {
    #[error("{}", .0.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n"))]
    Invalid(Vec<Diagnostic>),
    #[error("介面更新的簽章無效，或不是由受信任的金鑰簽署")]
    Signature,
    #[error("拒絕降版：收到 revision {offered}，這台裝置已收過 {highest}")]
    Downgrade { offered: u64, highest: u64 },
    #[error("revision {0} 的內容與先前收到的不同，發布新內容必須提高 revision")]
    RevisionReused(u64),
    #[error("這版介面與目前的 App 不相容：{0}")]
    Incompatible(String),
    #[error("revision {0} 曾在這台裝置啟動失敗，等待更新的版本")]
    PreviouslyFailed(u64),
    #[error("檔案內容與簽章清單不符：{0}")]
    Integrity(String),
    #[error("超過大小上限：{0}")]
    TooLarge(String),
    #[error("下載失敗：{0}")]
    Fetch(String),
    #[error("設定錯誤：{0}")]
    Config(String),
    #[error("無法讀寫介面資料：{0}")]
    Storage(#[from] std::io::Error),
}

impl UiError {
    /// The same error as a list, for screens that show every problem on its own line.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        match self {
            Self::Invalid(list) => list.clone(),
            other => vec![Diagnostic::new("介面更新", None, other.to_string())],
        }
    }
}

pub(crate) fn closest<'a>(name: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let lower = name.to_lowercase();
    let limit = (name.chars().count() / 3).max(2);
    known
        .into_iter()
        .map(|k| (strsim::damerau_levenshtein(&lower, &k.to_lowercase()), k))
        .filter(|(distance, _)| *distance <= limit)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, k)| k)
}
