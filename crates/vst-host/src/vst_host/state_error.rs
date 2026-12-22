//! VST3 プラグインの状態取得で、未実装（`kNotImplemented`）をほかの失敗と区別する。

/// プラグインが状態の保存を実装していない（`getState` が `kNotImplemented`）ときのエラーの目印。
pub const STATE_NOT_IMPLEMENTED_TAG: &str = "VST3_STATE_NOT_IMPLEMENTED";

/// エラーの文言が、状態の保存の未実装を表すか（そのほかの失敗と区別する）。
///
/// `VstInstance::get_state` は `Failed to get state from component: <TResult>` を返す。
/// `kNotImplemented` の結果コードと、明示的な目印の両方を受け付ける。
pub fn is_state_not_implemented(message: &str) -> bool {
    if message.contains(STATE_NOT_IMPLEMENTED_TAG) {
        return true;
    }
    let code = format!(
        "Failed to get state from component: {}",
        vst3::Steinberg::kNotImplemented
    );
    message.contains(&code)
}

#[cfg(test)]
mod tests {
    use super::{is_state_not_implemented, STATE_NOT_IMPLEMENTED_TAG};

    #[test]
    fn tagged_or_k_not_implemented_errors_are_recognized() {
        let tagged = format!("{STATE_NOT_IMPLEMENTED_TAG}: Failed to get state from component: 1");
        assert!(is_state_not_implemented(&tagged));
        assert!(is_state_not_implemented(&format!(
            "Failed to get state: {tagged}"
        )));
        let raw = format!(
            "Failed to get state from component: {}",
            vst3::Steinberg::kNotImplemented
        );
        assert!(is_state_not_implemented(&raw));
        assert!(!is_state_not_implemented(
            "Failed to get state from component: 1"
        ));
        assert!(!is_state_not_implemented("IPC timeout"));
    }
}
