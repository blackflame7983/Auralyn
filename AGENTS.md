# Auralyn の作業入口

## 索引

- 開発の優先順位と次の作業は[製品ロードマップ](docs/plans/product-roadmap.md)を参照する。まず音楽鑑賞（Listening）を仕上げ、その後に配信・通話（Voice）を再設計する。
- 全体の構成とプロセスの境界：[ARCHITECTURE](docs/ARCHITECTURE.md)。機能から探す：[feature-map](docs/feature-map.md)。設計：[CODING_GUIDELINES](docs/CODING_GUIDELINES.md)。検査とその例外：[GARDENING](docs/GARDENING.md)。ビルド・容量・PowerShell の注意：[BUILD_GUIDE](docs/BUILD_GUIDE.md)。検証の手順：[TESTING](docs/TESTING.md)。依存の更新：[DEPENDENCY_MAINTENANCE](docs/DEPENDENCY_MAINTENANCE.md)。
- GPUI の書き方と落とし穴は [docs/gpui/knowledge.md](docs/gpui/knowledge.md)、理由つきの決定は [docs/gpui/decisions.md](docs/gpui/decisions.md)。作って分かったことはここへ足す。見た目の決定は `docs/DESIGN.md` が外部スキルより優先する。`.claude/skills/` の外部スキル（`impeccable` など）は、使う前に [PROVENANCE.md](.claude/skills/PROVENANCE.md) のそのスキルの節を読み、読み替えに従う。
- 版・タグ・リリースの提案は [version-management](.agents/skills/version-management/SKILL.md)、利用者向けドキュメントは [user-docs](.agents/skills/user-docs/SKILL.md) を読む。
- `docs/plans/` の計画や過去のチェック済み記録は、現在の実装・検証済みの証拠ではない。[docs/archive/](docs/archive/README.md) は過去の記録で、今の仕様として読まない。

## リポジトリ固有の前提

- GPUI は GPUI Kit（版は `Cargo.lock` の `gpui-kit`・`gpui-pre`）。Zed 本体の `gpui` とは API が違う。API は記憶や例ではなく、この版の依存クレートのソースで確かめる。分からないことは未決の問いとして挙げる。
- 振る舞いの規則（メーターの読み・判定など）は GPUI に依存しない `crates/auralyn-ui-model` に置き、`cargo test` で確かめる。部品は描くだけにする。
- JSON-RPC、サイドカー分離、音声コールバックの無割当・非ブロッキングを保つ。新しい RT 経路にも、RT 境界の Clippy 検査（GARDENING）を付ける。
- 実アプリは起動直後に保存設定で音声を自動で始めることがある。確かめる前に止め、終わったら閉じる。
- 依存のメジャー更新や音声処理の置換を、規約整理など別の目的の変更に混ぜない。

## 完了条件

- `npm run verify` が通る（未コミット変更の静的検査）。Rust を変えたら `npm run verify -- --static --rust`、`scripts/*.cjs` を変えたら `npm run verify -- --full`（全ファイルの静的検査と `scripts/*.test.cjs`）。Rust の fmt・Clippy・試験は、`--rust` を付けたときだけ流れる。
- GPUI の画面を変えたら、Windows の実機で実行時例外・フォーカス・狭い窓・日英の表示を確かめ、確かめた日・手順・結果を PR に書く（[src-gpui/README.md](src-gpui/README.md)）。クラウドでの型検査や CI の成功は実機の合格ではない。
- RT を変えたら、既存の無割当・解放・状態遷移の試験も通す。検査の成功は実音声・聴感・長時間運転の合格ではない。
- 試験の期待値は変えない。変えたくなったら理由を報告する。
- 複雑な UI・非同期フローを変えたら、イベント・失敗・取消・再試行を含むユーザー視点の Mermaid 状態遷移図を差分説明に示す（図は動作の証拠ではない）。
- 報告では、調査と実装、ローカル確認と実機・公開確認を分け、実行した確認・失敗・未実施・残るリスクを区別する。説明は日本語。

## 安全境界

- 開始時に Git 状態を確かめる。未コミット・未追跡・ignored のファイルと別作業の成果物を消さない・上書きしない。
- 作業は `main` 以外の、目的が分かる名前のブランチで行う（接頭辞は問わない）。`main` はルールセットで PR と必須チェックを強制している。
- worktree は使ってよい。worktree ごとに `CARGO_TARGET_DIR` を分ける（BUILD_GUIDE）。
- `git push`・PR 作成・マージ・タグ・公開・デプロイの前に、差分と検証結果を示して明示の承認を得る。PR 前に独立レビューを受ける。実装依頼だけからこれらを推測しない。
- 破壊的操作・課金・外部サービスへの書き込みは、許可された対象だけ。資格情報や個人情報を出力・ログ・コミットへ含めない。
- タスクを通すために Lint・型・テスト・CI の設定や検査対象を緩めない。検査器・台帳・CI の変更は目的と影響を示し、人間の明示許可を得る（設定の指紋で検出される）。
- 人間から修正指示を受けたら、修正とともに、Lint・型・テストで再発を防ぐ方法を1つ提案する。
