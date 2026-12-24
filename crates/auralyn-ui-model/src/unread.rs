//! 状態をまだ一度も読めていないカードに出すもの。空のカードにせず、待てばよいのか、読み直すのかを分ける。

/// 読めていない理由。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unread {
    /// 頼んだ結果を待っている。
    Loading,
    /// 読めなかった（理由）。読み直せる。
    Failed(String),
}

impl Unread {
    /// `failed` は最後の読み込みが失敗した理由（まだ結果が無ければ `None`）。
    pub fn of(failed: Option<String>) -> Self {
        failed.map_or(Unread::Loading, Unread::Failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_is_not_a_failure() {
        assert_eq!(Unread::of(None), Unread::Loading);
        assert_eq!(
            Unread::of(Some("理由".into())),
            Unread::Failed("理由".into())
        );
    }
}
