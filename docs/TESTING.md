# テスト計画書 (Verification Plan)

本アプリケーションの品質、安定性、および使いやすさを確認するための自動・手動テストの手順です。

日常の入口は`npm run verify -- --changed`。`scripts/*.cjs`を変えたら`--full`（全ファイルの静的検査と`scripts/*.test.cjs`。`--rust`を付けない限り、Rustのfmt・Clippy・試験は流れない）。Rustの関連検証は`--static --rust`。
準備・出力・既存負債の扱いは[GARDENING](GARDENING.md)、機能からの探索は[feature-map](feature-map.md)、画面（GPUI 版）の確かめ方は [src-gpui/README.md](../src-gpui/README.md) を参照する。

類似アプリとの比較やリソース使用量を含む評価の軸は [EVALUATION_CRITERIA.md](EVALUATION_CRITERIA.md) に定める。

検証用のビルド・一時領域の作成と終了後の整理は [ビルド領域・容量管理](BUILD_GUIDE.md#ビルド領域容量管理) に従う。並行検証に必要な隔離と証跡を保ち、再生成可能な成果物を作業ごとに残し続けない。

## 自動テストの層と実行方法

- 利用者向けドキュメント（`user-docs/`）の照合は、`auralyn-ui-model` の `docs.rs` の試験（アプリが使う行き先が `links.json` にあること）と、`auralyn-core` の `user_docs_labels` の試験（原稿の UI 名と文言カタログ、2026-12-06）で行う。`links.json` の印が原稿に実在するかは試験していない。

### Pull Requestの自動チェック

`.github/workflows/rustsec-audit.yml` は PR・main 更新・週次・手動で直下の `Cargo.lock` を最新の RustSec DB と照合する。ローカルでも依存更新時とリリース前に `cargo audit --file Cargo.lock` を実行する。導入と例外の扱いは [DEPENDENCY_MAINTENANCE.md](DEPENDENCY_MAINTENANCE.md) を参照する。これは署名、実機、Rustビルドの検証とは別であり、GitHub 上の実行結果と branch protection 設定は別途確認する。

`.github/workflows/frontend-quality.yml` はPR、main更新、手動実行で検査を回す（名前は既存の必須チェックに合わせて残している）。
`checks`（Windows）は Node.js 24・Python 3.12 で `npm run verify -- --full`（設定指紋・Ruff・Rust 例外台帳・検査器の試験・UI用語・文書のリンク・制御文字・スクリプト試験）を実行する。
`rust`（Linux）は直下の `cargo fmt --all -- --check` と、`auralyn-core`・`auralyn-ui-model` の Clippy と試験を実行する。
`gpui`（Windows）は `config/asio-sdk.json` で固定した ASIO SDK を `scripts/prepare-asio-sdk.cjs` で用意し（zip はキャッシュし、SHA-256 は毎回照合する）、`cargo test --locked -p auralyn-gpui` を実行する。
`vst-host`（Windows）は同じ ASIO SDK を用意し、`cargo test --locked -p vst-host --lib --bins --tests --no-fail-fast` と、`cargo clippy --locked -p vst-host -p auralyn-gpui --all-targets -- -D warnings` を実行する。
最後の `frontend` は `checks`・`rust`・`gpui`・`vst-host` のすべての成功を要求し、失敗・取消・skipを成功扱いにしない。
CIで失敗した検証CLIの詳細は`test-results/gardening`から7日間のartifactへ保存する。
既存証拠を含む `test-results` の初期化を避け、公開・デバイス開始・通常設定の変更は行わない。

これらのjobは、配布用（release）のビルド、GPUI 版の実機、ASIO/WASAPI の実際の入出力、聴感、長時間運転の合格を表さない。
`vst-host` の試験は音声の機器を開かない。機器・VST・手動の計測が要る次の10件は、理由つきの `#[ignore]` で CI と `verify` の対象から外れている（2026-12-21 時点。CI のために足したものはない）。必要なときだけ `--ignored` で名前を指定して流す。

| 理由 | 試験 | 件数 |
| --- | --- | --- |
| 実機の音声入出力・ASIO が要る | `audio_engine_hardware_recording_lifecycle`（`tests/integration_test.rs`）、ASIO の能力の観測（`audio_engine/core/capabilities.rs`） | 2 |
| OTT のインストールが要る | `tests/repro_ott.rs`、`tests/ott_module_lifetime.rs` | 2 |
| 手動の時間・CPU の計測 | `audio_analysis.rs`、`audio_engine/core/user_event_tests.rs`、`audio_engine/deesser.rs`、`audio_engine/frame_timing/periods.rs`、`audio_engine/true_peak_limiter.rs` | 5 |
| 指定した素材の評価専用 | `audio_engine/core/noise_evaluation.rs` | 1 |

workflowの追加とGitHub上での実行成功は別に記録する。branch protectionへの必須チェック登録はリポジトリ管理者が設定する。
Actionsは公式リポジトリのcommitへ固定し、更新時は [checkout](https://github.com/actions/checkout)、[setup-node](https://github.com/actions/setup-node)、[upload-artifact](https://github.com/actions/upload-artifact) の対応runner・Node要件を確認する。

`npm run lint:terms` は、`crates/auralyn-core/locales/{ja,en}.json` の日本語と英語を `config/ui-terms.json` と照合する。使わないと決めた語、かぎかっこや空白だけを挟んだ同じ語句の重なり（英語は同じ単語の連続）、用語集の使う語から離れた定義を、人の評価より前に止める。
同じ検査は、文言と `user-docs/{ja,en}/*.md` の文で、数と英字の単位がくっついた書き方（`500ms`・`{ms}ms`・`1400px`）も止める（`docs/COPY_GUIDELINES.md` の単位の表記）。全角の数字（`５００ms`）と、間が全角空白・改行しない空白の書き方も止める。原稿のコード・リンク先は見ない。`%` は英字の単位ではないので対象外。4桁の数に続く `s` は年代（`1980s`）とみなして見ない。

直すときは、失敗したキーの文言を `docs/DESIGN.md` 4章の使う語へ合わせる。その語が文脈上正しいときは、`config/ui-terms.json` の `allow` に `key`、`term`、`reason` を足す。用語を足したり変えたりしたときは、4章の表と `terms` の `use` を両方更新する。`use` が4章の使う語の列に無いと検査は失敗する。

| 層 | 目的 | 実行 |
| --- | --- | --- |
| 画面の規則（Rust） | メーターの読み・判定・候補の絞り込みなど、GPUI に依存しない規則 | `cargo test -p auralyn-ui-model` |
| 中核（Rust） | 計算・変換・バリデーション・IPC引数・状態遷移 | `crates/vst-host` の `cargo test --locked --lib`、下記の統合試験 |
| 画面（GPUI） | 画面の組み立て・部品の試験 | `cargo test -p auralyn-gpui`（Windows） |
| 実機 | 実際の描画・フォーカス・狭い窓・日英・実音声 | Windows の実機。手順は [src-gpui/README.md](../src-gpui/README.md) |

### 変更中の確認と全体確認

Rustの単体処理を変更中は `cargo test --locked --lib <対象名>` を使い、IPC・プロセス寿命を変更した場合は対応する統合試験も実行する。
ビルド時間とテスト本体の時間は分けて記録する。
外部キューの契約試験やクラス名の確認は件数だけを理由に削除せず、実処理・実画面で同じ契約を検出できることを確認してから整理する。

### 実sidecarのプロセス境界と実機試験

`crates/vst-host`で `cargo test --locked --test integration_test --test repro_ott` を実行すると、
現行Cargo成果物のsidecarへ実IPCで要求し、未対応hostの拒否、空ラックの順序変更、停止、stdin EOF後の正常終了を確認する。
応答欠落・想定外応答・エラーイベント・強制終了が必要な状態は失敗にする。失敗時も起動した子プロセスを回収する。
実機録音とOTTエディタのテストは理由付きignoreとし、通常の自動テスト成功へ含めない。

以下は入出力デバイス／VST GUIを実際に使うため、その確認を行うときだけ明示実行する。

```powershell
# 既定WASAPI入出力で録音。開始・停止・readyと正の録音時間・正常終了を必須にする。
cargo test --locked --test integration_test audio_engine_hardware_recording_lifecycle -- --ignored
# インストール済みOTTを音声開始なしで読込・GUI表示・閉じる／アンロードする。
cargo test --locked --test repro_ott -- --ignored
```

OTTがない、デバイスを開けない、録音できない、エディタが開けない場合は成功へ読み替えない。
GUI応答の成功だけでは描画欠け・DPI・聴感・OBSへの到達を保証しない。以下の実機手順と分けて記録する。

### 音声エンジンの子プロセスの寿命（W 群。F1a-1、D-13）

設計は [audio-session-controller.md](plans/audio-session-controller.md) の 18.3、合格の行は [audio-session-acceptance.md](plans/audio-session-acceptance.md) の B16・B17・B17b・B18・B40a・D7・W1〜W4。
子は試験の実行ファイル自身（`compat_support.rs` の台本つきの子）で、製品と同じ手順（停止の状態で作成、Job への割り当て、`ResumeThread`）を通る。
差し替えは `#[cfg(test)]` の `engine_life::seam` だけ（Job の作成・割り当て・再開の戻り値・`try_wait`・時計。試験のスレッドごと）。本番に差し替え口はない。

```powershell
Set-Location D:\Programming\App\VSTHost\crates\vst-host
$env:CARGO_TARGET_DIR = 'D:\Programming\App\VSTHost\target'
cargo test --locked --lib audio::engine_life_tests
cargo test --locked --lib audio::post_mix::life_tests
```

| 行 | 試験 | 種別 |
|---|---|---|
| W1a | `w1a_job_creation_failure_ends_the_suspended_child_and_a_later_start_works` | 注入＋実プロセス（子が実際に終わる） |
| W1b | `w1b_assignment_failure_blocks_the_same_role_until_the_exit_is_confirmed` | 注入＋実プロセス |
| W1b' | `w1b_prime_a_job_that_refuses_the_child_leaves_no_unmanaged_process`（`ActiveProcessLimit = 1` の Job に別のプロセスを入れて渡す） | 実プロセス（OS の拒否） |
| W1c | `w1c_a_resume_result_of_zero_or_failure_ends_the_child_and_fails_the_start`（戻り値 `0`・`u32::MAX`、先に実際に再開した子）、`w1c_a_resume_result_of_two_succeeds_and_the_child_runs_once_the_external_suspend_is_released`（外の停止を `SuspendThread` で1回重ねて戻り値 `2`。起動は成功し、解くと子が動く。J-24）。確認の命令の書き込みの失敗・期限切れでも配信ミックスとオケの入力が残ることは `p2_a_write_failure_or_timeout_during_the_start_confirmation_keeps_the_post_mix_and_mixing`、通常の起動が確認を送らないことは `a_normal_start_sends_no_confirmation_command_to_the_child`。製品の経路は `the_product_spawn_creates_the_child_suspended_so_the_resume_succeeds` が `2` の場合も通る。停止が解かれない場合は `w1c_a_child_whose_external_suspend_is_never_released_is_retired_and_the_start_fails`（期限で主の子だけを回収して起動の失敗。終了を確かめられなければ `engine_unconfirmed`。次の操作で作り直せる）、確認への応答が EOF・拒否のときは `w1c_an_eof_or_a_rejection_during_the_start_confirmation_is_a_failed_start`、配信ミックスの子とオケの入力の選択が残ることは `p2_a_failed_start_confirmation_keeps_the_post_mix_child_and_the_mixing_selection` | 注入＋実プロセス |
| W2 | 主：`b17_d7_*`・`b17b_*`・`w2_a_primary_write_failure_*`・`j13_*`。配信ミックス：`post_mix::life_tests::w2_*`（停止・開始・書き込み・EOF 後の `snapshot()`・`State` の差し替え） | 注入 |
| B40a・B18 | `b40a_*`・`b18_*`（配信ミックスを挟む場合は `post_mix::life_tests::b40a_*`） | 実プロセスに、終了の確認の失敗を注入する試験 |
| W4a | `w4a_a_normal_exit_leaves_no_child_or_grandchild`（親＝試験の実行ファイルが `process::exit(0)`／`Drop` の後に終了。子と孫のハンドルで確かめる） | 実プロセス |
| W4b (1)(2)(3) | `w4b_forced_exit_*`（親だけを `TerminateProcess`。(1) は試験が持つ子のハンドルで残ったことを確かめ、そのハンドルで片付ける） | 実プロセス |

- 孫は、台本つきの子が作る別のプロセス（試験の実行ファイル。`Step::SpawnGrandchild`）。実 sidecar の `--scan` の孫ではない。
- (1)(2) は、試験の継ぎ目（`seam::on_stage`）で親を「作成の直後」「割り当ての直後」に止めてから強制終了する。
- `try_wait` を差し替える試験は、時計も仮想にして実際には待たない。子の終了は、試験のハンドルで実際に待ってから `Real` に戻す。
- W4a の `app.exit(0)` は、Tauri のアプリを使わず、親プロセスの `process::exit(0)` で代用している（Job の kill-on-close は、プロセスの終了でハンドルが閉じることで働く）。

実アプリ（実 sidecar）で確かめる手順（自動にしていない。必要なときだけ手で行い、結果を PR に記録する）：

1. アプリを起動して音声を開始する。`Get-Process auralyn-gpui,audio_engine` で、sidecar が1つ動いていることを確かめる。
2. 通常の終了（トレイの「Auralyn を終了」）の後、`Get-Process audio_engine` が空になることを確かめる。
3. もう一度起動して音声を開始し、`Stop-Process -Name auralyn-gpui -Force` で親だけを強制終了する。数秒以内に `audio_engine` が残らないことを確かめる。
4. 更新・アンインストールが子の残りで妨げられた場合は、Windows を再起動してから再試行する（J-15）。

#### 実アプリでの確認の結果（2026-11-21、codex/audio-session-f1a1、D-13 の条件）

構成：`npm run tauri -- dev --no-watch --config src-tauri/tauri.debug-global.conf.json`（`TAURI_CONFIG` の `externalBin` を空にして、`target\debug\audio_engine.exe` の既存の debug の子を使用）、Tauri MCP CLI 0.13.2 で `invoke` を実行。起動と終了だけの確認で、`Start` の明示操作はしていない（保存済みの設定の自動開始は、アプリが自分で行った）。音・聴感の確認ではない。

使った成果物（実行後に、ファイルから読み直した記録）：

- Host：`D:\Programming\App\VSTHost\target\debug\AuralynHost.exe`（ファイルの版 1.1.0、更新時刻 2026-11-21 21:54:12、47357440 バイト、SHA-256 `FFEDB027A2666C725376548F8D2CA14419A403FEE2AE0C07736B9C9AC8CD675E`）。`tauri dev` が作業ツリーからビルドした（2分24秒）。ソースは 8a826618 に、のちに 6d8ea1f4 でコミットした未コミットの変更（`spawn_engine_binary` への分割と `apply_creation_flags`）を足したもの。ビルド時点の差分の SHA は記録なし。実行後に Host は作り直していない。
- 子：`D:\Programming\App\VSTHost\target\debug\audio_engine.exe`（ファイルの版 1.1.0、更新時刻 2026-11-21 15:23:31、5642240 バイト、SHA-256 `D209780413B2A2024278BB479B8692C04819C988C78F901185CAE7C3C33B439D`）。この確認では作り直していない（改名して戻しただけで、内容は同じ）。ビルド時のコミットは記録なし。`audio_engine` と `bin` のソースが最後に変わったコミットは ef32e034（2026-11-20）で、それ以降は変更がないため、そのソースと同じ内容と推定する。release の子は使っていない。
- 実行したコマンド：`$env:CARGO_TARGET_DIR = <リポジトリ>\target`、`$env:TAURI_CONFIG = '{"bundle":{"externalBin":[]}}'`、`npm run tauri -- dev --no-watch --config src-tauri/tauri.debug-global.conf.json`、`npx -y -p @hypothesi/tauri-mcp-cli@0.13.2 tauri-mcp driver-session start --host 127.0.0.1 --port 9223`。

- (a) 起動：主の子（PID 5140）が起動し、`IsProcessInJob` が真。`stop_audio` の後に `post_mix` の `restore_saved` で配信ミックスの子（`--post-mix-worker`）が起動し、同じく Job に入っていた。起動の失敗：主の子を `Stop-Process` し、`audio_engine.exe` を一時的に改名すると、`get_audio_devices` は「Audio Engine binary not found」で失敗した。元の名前へ戻した後の同じ操作は成功し、新しい子が起動した。この失敗は、子が見つからない経路（Job の失敗の経路ではない。Job・割り当て・再開の失敗は注入の試験で確認した）。
- (b) 通常の終了：主の子（PID 54892）が動き、`get_audio_devices`（再検出）が作る `--scan` の孫（PID 26372）が生きている状態で、`quit_app` を実行した。孫は一瞬で終わるため、監視のジョブが現れた瞬間に `NtSuspendProcess` で止めて生かした（孫は実プロセス）。監視のジョブが起動時に取った Process のハンドル（開始時刻つき）で、Host の終了コード 0、子と孫の終了を確認した。残ったプロセスはなかった。
- (c) 強制の終了：別の起動（Host 56820、主の子 47596、孫 55820＝止めた `--scan`）で、`Stop-Process -Id <Host> -Force` により Host だけを終了した（終了コード -1）。同じ方法で、子と孫がどちらも終了したことを確認した。
- 実行後、`AuralynHost`・`audio_engine` のプロセス、`.hold` に改名したファイルの残りはない。
- MSIX：行っていない。当時の `docs/MSIX_PROTOTYPE.md`（2026-11-28 に削除）の手順は、署名用の証明書の作成と、LocalMachine の信頼するストアへの登録（管理者の操作）、`Add-AppxPackage` が要る。システムの設定を変えるので実施していない。必要なのは、(1) 試験用の証明書の信頼登録（管理者）、(2) 署名済みの MSIX のインストール、(3) 同じ確認（ネストした Job の下での主・配信ミックスの起動、通常と強制の終了）。

#### 配布用ビルド（release の Host と、その横の release の子）での確認の結果（2026-11-21）

インストーラー（NSIS）では確認していない。理由：インストーラーは PC にインストールするため、利用者がふだん使っている Auralyn を上書きするおそれがある。代わりに、`npm run tauri -- build --no-bundle` で作った release の Host と、その同じフォルダーに置かれた release の子（インストール後と同じ並び）を、ビルド先から直接起動した。`--no-bundle` にした理由：`createUpdaterArtifacts` が有効で、NSIS の成果物の段階は署名の鍵を要するため。インストーラーの生成、署名、MSIX、インストール先のパス（`Program Files` 配下など）での確認は未実施。

- ビルド：`$env:CARGO_TARGET_DIR = <リポジトリ>\target` のもとで `npm run tauri -- build --no-bundle`（`beforeBuildCommand` の `npm run build` が release の `audio_engine` と `plugin_scanner` を作る）。`Built application at: ...\target\release\AuralynHost.exe`、終了コード 0。ビルド時のコミットは 2a41e452（作業ツリーの未コミットの差分は、試験・文書だけ。製品のコードは同じ）。
- Host：`D:\Programming\App\VSTHost\target\release\AuralynHost.exe`（ファイルの版 1.1.0、更新時刻 2026-11-21 22:38:58、18089984 バイト、SHA-256 `B8C7ADE3DA013F827066DD12E9D354A4AA278228035732557B296B498CC86538`）。
- 子：`D:\Programming\App\VSTHost\target\release\audio_engine.exe`（ファイルの版 1.1.0、更新時刻 2026-11-21 22:37:12、5662208 バイト、SHA-256 `4367FE1657593F0BE0B80EA5F3982F7891EC163B8F56EA762E82B1FA5A19F458`）。実行中のプロセスの `ExecutablePath` がこのファイルであることを確認した。参考：`src-tauri\bin\audio_engine-x86_64-pc-windows-msvc.exe` の SHA-256 は `D43D30471C835A4AAFAB2B3BA1FD425B782749A84ECB45F41A8CF4B7B3078F75` で、上のファイルとは一致しなかった（原因は調べていない。確認に使ったのは上の `release\audio_engine.exe`）。
- 起動と操作：`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333` を設定して Host を直接起動し、WebView2 の DevTools プロトコル（`Runtime.evaluate`）で `window.__TAURI_INTERNALS__.invoke` を実行した（release にはデバッグ用の bridge がないため）。
- (a) 起動：主の子が起動し Job に入っていた。`stop_audio` の後、`post_mix` の `restore_saved` で配信ミックスの子が起動し、同じく Job に入っていた。子を終了して `audio_engine.exe` を一時的に改名すると `get_audio_devices` は「Audio Engine binary not found」で失敗し、戻した後の同じ操作は成功して新しい子が起動し、Job に入っていた（子が見つからない経路。Job の失敗の経路は注入の試験で確認した）。
- (b) 通常の終了：Host 40428、主の子 46860、`--scan` の孫 53860（現れた瞬間に `NtSuspendProcess` で止めて生かした実プロセス）。`quit_app` の後、Host の終了コード 0、子と孫が終了した。ハンドルは、起動のときに取った Process（開始時刻つき）。
- (c) 強制の終了：Host 66716、主の子 43032、孫 32608（止めた `--scan`）。`stop_audio` で音声を止めてから、`Stop-Process -Id <Host> -Force` で Host だけを終了した（終了コード -1）。子と孫が終了した。
- 自動の開始：起動の直後に、保存した設定で音声が自動で始まった。(a) と (c) は確かめる前に `stop_audio` で止めた。(b) は止めずに `quit_app` した（終了とともに止まった）。聴感の確認ではない。
- 後始末：実行後に `AuralynHost`・`audio_engine` のプロセスはなく、改名したファイルは元の名前に戻した。容量は足りたので、キャッシュは消していない（空き約 16 GB）。

### 落ちる・固まるVSTでの実機の確認（#462）

試験用の VST3「Auralyn Crash Test」（`crates/vst-host/examples/crash_vst3.rs`。配布しない）は、指定した操作で `abort` する、または止まらずに回り続ける。指定は `%TEMP%\auralyn-crash-vst3.txt`（前後の空白は無視）に書く。

- 操作名：`load`・`set_state`・`get_state`・`open_editor`・`processing_setup`・`process`。`hang:<操作名>` なら落ちずに固まる。ファイルがない・一致しないときは普通に動く。
- 落とすのは、実行ファイル名が `audio_engine` で始まるプロセスの中だけ（スキャナーでは落とさない）。`process` は `setupProcessing` でファイルを読んで控えるので、音声スレッドではファイルを読まない。

```powershell
$env:CARGO_TARGET_DIR = 'D:\Programming\App\VSTHost\target'
cargo build --manifest-path crates/vst-host/Cargo.toml --locked --example crash_vst3 --release
$bundle = "$env:CARGO_TARGET_DIR\crash-vst3\Auralyn Crash Test.vst3\Contents\x86_64-win"
New-Item -ItemType Directory -Force $bundle | Out-Null
Copy-Item "$env:CARGO_TARGET_DIR\release\examples\crash_vst3.dll" "$bundle\Auralyn Crash Test.vst3" -Force
```

Auralyn の「VSTを追加」の「探すフォルダー」へ `...\target\crash-vst3` を足すと見つかる。`C:\Program Files` へは置かない。DLL は音声エンジンが読んでいる間は上書きできない（アプリを終了してから写す）。確認の結果は [ISSUE_462_ACCEPTANCE_2026-11-24.md](archive/verification/ISSUE_462_ACCEPTANCE_2026-11-24.md)。

今の制限（2026-11-24 に旧画面で利用者が「作らない」と決めたもの。GPUI 版の動きはコードで確かめたが、同じ決定を続けるかは利用者に確かめていない）：

- 読まなかった VST を1本ずつ選んで戻す操作は無い。読めていない VST をまとめて読み直す（`src-gpui/src/engine/slots.rs` の `reload_missing`）。
- エンジンの制御スレッドが固まっているあいだ、画面には出さない。記録はログの `Control stall: command=… plugin_id=… module=… elapsed_ms=…` だけ。`module` は止まった位置の DLL で、VST が眠って待っているときは `ntdll.dll` になる。

### 自発的に状態が変わるVSTの確認（#465）

開発用CLI `vst_state_drift` は、操作なしで生成信号をVSTへ渡し、`getState`の内容を比較する。
本体と同じカタログクラス選択・bus交渉・遅延接続・処理準備を使うが、音声デバイスとエディターは開かず、出力音声は破棄する。
`externalBin`には追加せず、配布物には含めない。新しいcrate依存は不要。

PowerShellの例（既存の `target` に出力する）：

```powershell
Set-Location D:\Programming\App\VSTHost\crates\vst-host
cargo run --locked --bin vst_state_drift -- --help
cargo run --locked --bin vst_state_drift -- --plugin 'C:\Program Files\Common Files\VST3\TDR Nova.vst3' --seconds 60 --interval 5 --signal noise
# 音声時間10秒分を待機なしで処理し、JSONで報告する。
cargo run --locked --bin vst_state_drift -- --plugin 'C:\Program Files\Common Files\VST3\TDR Nova.vst3' --seconds 10 --interval 2 --fast --json
$LASTEXITCODE
```

`--plugin`は必須。`.vst3`のファイルとバンドル（フォルダー）のどちらも指定でき、バンドルはスキャンと同じ規則で`Contents_64-win`の実体を読む。複数クラスのVSTは`--class <CID>`でカタログの対象クラスを選べる。
既定は60秒、5秒間隔、48000 Hz、512 frame、2 ch、`silence`。
`--seconds`、`--interval`、`--rate`、`--block`は正の整数、`--channels`は1または2を指定する。
`--signal noise`は固定種の一様乱数（約-20 dBFS RMS）、`sine`は1 kHz（-18 dBFS peak）。左右には同じ信号を渡す。

処理前に状態を連続2回取得し、その後は指定間隔を越えた最初のblock末尾と計測終了時に取得する。
最後のblockも全体を処理するため、計測時間は最大1 block未満だけ長くなる。
経過msは壁時計でなく処理frame数から計算する。最初の2行はどちらも0 ms。
JSONの`initial_size`は最初の状態のbyte数、`initial_reads_equal`は連続取得の一致を表す。
各`sample`には大きさ、直前から変わったか、異なるbyte数、最初に違う位置（0始まり）、初期状態から変わったかを記録する。
長さが違うときは末尾の追加・欠落も異なるbyteに数える。生の状態データは出力しない。

| 判定 | 観測した内容 | 今の保存の仕組みとの関係 |
| --- | --- | --- |
| `Stable` | 計測中に変化なし | 同じ内容は再書き込みしない |
| `ChangesOnRead` | 処理前の連続2回が異なる | 取得に伴う変化の候補。表示中も毎回状態が異なれば、10秒ごとの取得で毎回書き込む |
| `DriftsWithAudio` | 処理前は一致し、音声処理後に変化 | 表示中は10秒ごとに取得し、前回保存した内容と異なる場合に書き込む |

どの判定でも、エディターを閉じて操作していなければ定期取得がなく、書き込みは増えない。
閉じた直後と、停止・終了・用途の切り替えの前にも取得して保存する。並びの変更では取得し直さない。どの場合も、同じ内容なら書き込まない。
表示中の間隔は、前の取得が終わってから10秒（取得に0.1秒より長くかかる VST では、かかった時間の100倍）。
Auralynには「未保存の印」の表示はないため、#465の完了条件は保存頻度で確認する。
間隔は`crates/vst-host/src/audio_engine/core/editor_autosave.rs`、保存の順序と書き直しの省略は`src-gpui/src/engine/mod.rs`の試験で確認する。

終了コードは0が変化なし、2が変化あり、1がエラー。
状態取得や処理に失敗した場合はそこで止め、JSONの`report.error`と取得行の`error`に原因を残し、`verdict`は`null`にする。
読込・引数エラーはトップレベルの`error`となる。診断ログはstderr、JSONはstdoutへ出す。

この道具では処理と状態取得を同じスレッドで交互に行う。本体は別スレッドで並行するため、結果は本体の動作を保証しない。
判定名は観測条件の分類であり、変化の原因を断定するものではない。
実時間依存のVSTは`--fast`の有無で、乱数や非同期処理を使うVSTは再実行でも結果が異なり得る。
必要に応じて実時間でも繰り返し、信号・rate・block・クラスと結果を一緒に記録する。

### Tab で移った位置が見えるかの確認（#1071）

1. 音声を止めた状態で画面を開き、マウスを動かさずに Tab を1回ずつ押す。自前の部品の枠は、マウスを動かすと消える（最後の入力がキーのときだけ出す）。
2. 1回ごとに、輪か枠がちょうど1か所に見えることを確かめる。Shift+Tab でも逆順に見る。
3. 自前の部品を必ず通る：右の列の緊急ミュート（ミュート中も）・「再生元の音量」の行・音量の値・「ミュートを解除」の札、エフェクトの「詳細」の行、音づくりの畳む区画（リバーブなど）、接続の詳しい設定の行。
4. 3つのテーマと、日本語・英語、窓の幅 900px で繰り返す。

ページの下に隠れた部品へ移ったとき、ページはまだ送られない（#1093）。先にポインターをページの上に置いてから Tab を押し、輪が見えないときは、ポインターを動かさずホイールで送って確かめる。

## 現行の検証手順（2026-10-15 改訂）

プロセス入力の改善版での長時間運転・異常時停止は[2026-11-02の後続記録](archive/PROCESS_LOOPBACK_FOLLOWUP_2026-11-02.md)を参照する。
停止後の学習値保持、実素材の声用途、Chrome音声子プロセス終了後の確認は[2026-11-03の修正・検証記録](archive/PROCESS_INPUT_LEARNING_RETENTION_2026-11-03.md)を参照する。
明示runnerは`scripts/verify_process_material_nr.py`。PythonのNumPy・SoundFile、Node.js、インストール済みChrome、既存probe、未使用のCABLE Inputと別の原音用出力を必要とする。`--engine`、`--probe`、`--material`、`--raw-endpoint`、`--output-endpoint`、新規の`--output-dir`を指定する。物理マイクを開かず、通常のアプリ設定を使用しない。
許諾済み配信のNR比較は[素材評価手順](NR_MATERIAL_EVALUATION_2026-11-02.md)を使う。
`export_same_input_noise_candidates`は素材評価専用のignored試験で、`AURALYN_NR_EVALUATION_INPUT`へ絶対パスのfloat32ステレオWAV（最大10秒）、`AURALYN_NR_EVALUATION_OUTPUT`へ未作成の絶対パスを指定して明示実行する。
通常アプリの設定と学習結果を使わず、製品の既存候補生成処理を評価する。通常の自動テストで素材や音声デバイスを要求しない。

固定ゲインの提案・聞き比べは [AUTO_GAIN.md](AUTO_GAIN.md) の検証境界も参照する。

以下の過去ログ・チェック済み項目は当時の記録です。現在のHEADの動作保証として扱わず、変更に応じて再確認してください。

| 変更範囲 | 必要な確認 |
| --- | --- |
| 文書・規約 | 実装との整合、参照リンク、`git diff --check` |
| 画面（GPUI） | `npm run verify -- --static --rust`、Windows の実機で変更画面の操作・フォーカス・狭い窓・日英 |
| Rust / IPC | `cargo test --locked`、`cargo check --locked --all-targets`、`cargo clippy --locked --all-targets`（`crates/vst-host`で実行）。対象テストに実機・プラグインが必要か事前確認 |
| 音声系 / native window依存 | Rust検証に加え、WASAPI / ASIO、44.1k / 48k、異なるバッファ、デバイス切替、VST追加・削除・復元、GUI開閉・DPI、連続運転で音切れ・CPU・遅延・音質を更新前後比較 |
| インストーラー / updater | 署名ビルド、旧版からの更新、設定・プリセット移行、Source ZIP・SHA-256・manifest整合、公開後の取得確認 |

実行していない実機・インストール・OBS・公開確認は「未確認」と報告してください。
依存更新時は RustSec 監査も行います。自動テスト成功だけで音声・配布の互換性を保証しません。

DSPの初回処理・resetをpanic=abortで計測する手順は[DSP_ABORT_VERIFICATION.md](DSP_ABORT_VERIFICATION.md)を参照する。
検証用featureを明示したexampleだけを実行し、音声デバイスやストリームを起動しない。

割当回数の検査とは分離した、実機ストリームなしの時間・保持メモリ比較は[DSP_RELEASE_PERFORMANCE.md](archive/DSP_RELEASE_PERFORMANCE.md)を参照する。
性能比較のexampleでは検証用featureを有効にしない。

### OTTエディタの回帰確認

OTT 1.37 / Windows 11 x64 / 96 DPIで、InitDll未実行時に要求サイズが4×4となり、背景・ノブ画像・ロゴが欠ける症状を再現した。詳細は [OTT_EDITOR_FIX.md](archive/OTT_EDITOR_FIX.md)。
再確認では最新ソースからビルドしたaudio_engineを使用し、ビルド中にコピーされる古い配布sidecarを実行しない。

- 音声ストリームを開始せずOTTを追加・表示し、310×440の内容全体、背景・ノブ・ロゴ・数値を確認する。
- DEPTHを操作して保存状態が変わること、状態を復元できることを確認する。
- 複数OTTの同時表示で片方の操作・削除がもう片方へ影響しないことを確認する。
- 閉じる・再表示、リサイズ、表示中削除、削除後の再ロードを繰り返す。
- TDR Novaなど別のプラグインで、描画と開閉・リサイズ・削除を再確認する。

OTTをインストールした環境では、`crates/vst-host`で `cargo test --locked --test ott_module_lifetime -- --ignored` を明示実行し、複数インスタンスの遅延解放とDLL共有寿命を確認する。メモリ内の無音だけを処理し、実機ストリームは開始しない。通常のテスト実行ではignoreされる。

100%以外の実DPI・異なるOTT版・長時間音声中の挙動は別途検証する。

Tauri 版の画面で確かめた回帰確認（UI監査・再レビュー・デザイン監査・各 Issue）の記録は [archive/TESTING-tauri-ui.md](archive/TESTING-tauri-ui.md) へ移した。GPUI 版の合格を表さないが、確かめ直すべき利用者の目的の一覧として使う。
