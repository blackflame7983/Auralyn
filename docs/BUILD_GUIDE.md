# Auralyn ビルド・開発ガイド

## 対象環境

- サポート対象は Windows 11 x64（READMEの契約に合わせる）。
- Node.js 24 LTS 系と npm を推奨。2026-10-15の作業環境は Node 24.21.0 / npm 11.19.0。Vite 7などの `engines` を確認し、古いNode 18を前提にしない。
- Rust stable。`AtomicU64::try_update` を使うため1.95以降が必要。2026-10-28の確認環境は rustc / cargo 1.99.1。依存更新時には各crateのMSRVも確認する。
- Microsoft C++ Build Tools、LLVM/Clang、ASIO SDK。固定SDK・対応ソースの扱いは `SOURCE-DISTRIBUTION.md` と `config/release-policy.json` を参照する。

上記のバージョン表示は環境の観測であり、全ビルドの成功記録やRust最小対応バージョンの保証ではない。

## 構成

- `src/`: React UI、APIラッパー、設定・プリセット。
- `src-tauri/src/lib.rs`: Tauriホストとコマンド。
- `src-tauri/src/bin/audio_engine.rs` / `plugin_scanner.rs`: 別プロセスのエンジン・スキャナー。
- `src-tauri/src/audio_engine/` / `vst_host/`: 音声処理とVST3ホスト。
- `src-tauri/bin/`: 実行するsidecarのコピー先。

## 開発

リポジトリルートで実行する。

```powershell
npm ci
npm run rebuild-engine
npm run tauri dev
```

`tauri dev` のbeforeDevCommandはVite起動のみ。エンジン・スキャナーの変更後は `npm run rebuild-engine` で両方のdebug binaryをコピーし、アプリを再起動する。
古いsidecarの動作を最新ソースの検証と誤認しない。

## 検証

```powershell
npm test -- --run
npm run test:release
npx tsc --noEmit
npx vite build
npm run release:check
```

テスト層別の実行は `npm run test:unit` / `npm run test:dom`。
実ブラウザのレイアウト試験は `npx playwright install chromium` 後に `npm run test:e2e`、
隔離した実Tauriの保存・再起動・実IPC試験は `npm run test:e2e:native` を使う。
後者は現行Hostとsidecarをビルドし、通常設定を使わず、音声を開始しない。
前提・検証境界・実機テストの明示実行は `docs/TESTING.md` を参照する。

`src-tauri` で実行するRust側の例:

```powershell
cargo check --locked --all-targets
cargo test --locked --lib --bins --test audio_queue_contract --test msix_coexistence
cargo test --locked --test integration_test --test repro_ott
cargo clippy --locked --all-targets
```

上記は音声入力を開始しない対象のテスト。実機録音・OTT GUI・実OTTの寿命試験は理由付きignoreとし、`--ignored` で対象を明示したときだけ実行する。範囲別の前提・手動確認は `docs/TESTING.md` を参照する。

## OBS送信のローカル試作（#223）

別プラグイン・通信仕様・未確認事項は [設計](plans/OBS_SOURCE_PLUGIN_223.md) を参照する。
リポジトリルートで次を実行する。通常ビルドではfeatureを指定しない。

```powershell
python scripts/validate-obs-poc.py
```

合成音exampleは実機器を開かず、別リポジトリ `Auralyn-OBS` の隔離libobs試験へ送る。
このスクリプトは有効な `CPAL_ASIO_DIR` を確認し、専用Cargo出力・必要な環境変数だけでtest、example build、clippy、通常featureのcheckを行う。
配布用sidecarをまだ用意していない隔離作業ツリーでは `--validation-config <試験用Tauri設定JSON>` を併用できる。試験用identifier・appDirectoriesOverride・`bundle.externalBin: []` を指定し、通常版の保存先と配布物を使わずに検証する。正式な配布ビルドの検証とは分ける。
ASIO依存が失敗時に環境全体を表示する場合にも資格情報を渡さず、検証ログを `test-results/issue223/` へ保存する。
現在の本体は `obs-source` を既定でコンパイルするが、送信設定はOFF。OBS設定の直接送信から有効にする。
旧 `obs-bridge-poc` と `AURALYN_OBS_POC_ENDPOINT` は単体engine検証の互換用で、製品UIの設定保存とは区別する。
`python scripts/validate-obs-poc.py --check-without-obs` は機能を明示的に除いたビルドを確認する。
実機運転中の実行ファイルを保護して全ライブラリ回帰だけを試す場合は `--library-tests-only` を使う。`--integration-tests-only` は音声queue・共存の契約を実行するが、Cargoが実行ファイルもビルドするため、同じtargetの実機運転を停止してから使う。どちらも制限環境と専用ログを維持し、既定の全検証とは分ける。
試作sidecarを通常配布用の `src-tauri/bin/` へ上書きしない。OBSプラグインのビルドは本体のビルド条件へ追加しない。
Hostの正規APIまで検証する場合は `python scripts/validate-obs-poc.py --build-host-config <隔離Tauri設定JSON>` を使う。試験用identifierと保存先の分離を必須とし、Host・engine・scannerを同じfeatureでビルドする。準備・起動・操作は別プラグインrepoの `tools/native_host_session.py` / `tools/native_host_modes.py` を参照する。製品画面の操作試験とは区別する。

## 配布ビルド

```powershell
npm run tauri build
```

beforeBuildCommandの `npm run build` はTypeScript・Vite・release sidecarのビルド・NSIS画像生成を実行する。
sidecarの開発・配布用ビルドは `--locked` で依存解決を固定する。配布用は両方のrelease成果物が必要で、欠落時にdebug版を代用しない。
成果物は `src-tauri/target/release/bundle/`。署名・対応ソース・公開先の条件は `docs/RELEASE_PLAN.md` を参照する。
通常版のビルド対象はNSIS（EXE）のみ。MSI/WiXは生成せず、公開スクリプトも残存MSIを代用しない。既存の公開済みファイルは削除しない。
MSIXを今後の主軸とし、専用手順は [MSIX_PROTOTYPE.md](MSIX_PROTOTYPE.md)、設定分離・移行・自動更新の工程は [MSIX_STORAGE.md](MSIX_STORAGE.md) を参照する。
`release:upload` はビルドだけのコマンドではなくGitHubへ書き込むため、公開の許可後に使用する。

## ファイルロックと古いバイナリ

ファイルロックが出た場合は、まずこのプロジェクトのアプリ・devサーバー・ビルドを終了する。
別のビルドが動作中なら終了を待ち、対象のプロセスを特定する。
全cargo / rustcプロセスの一括強制終了や `cargo clean` を通常の解決手順にしない。
作業中の他プロジェクトを守り、対象を特定してから必要な操作だけを行う。
