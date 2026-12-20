# Listening 接続診断・案内基盤 技術調査書

作成日: 2026-12-20 / 改訂日: 2026-12-20（3 モデル独立レビュー反映） / 基準コミット: `cc4d2488`（`feature/listening-phase5-acceptance`）

本調査は、Auralyn の音楽鑑賞（Listening）における中核コンセプト**「聴きたい音と、聴きたい機器を選ぶ。あとは Auralyn がつなぎ方と異常原因を案内する」**を実現するため、現行コードベース（`crates/vst-host`・`crates/auralyn-core`・`crates/auralyn-ui-model`・`src-gpui`）で既に取得できる情報、追加実装で取得できる情報、OS や外部ソフトの境界上取得できない情報を実コードに基づいて整理するものである。あわせて、将来構想である**オプトインの MCP サーバー／スキル連携**を無理なく載せるための設計要件も定義する。

関連: [機能仕様書](../features/listening-connect-spec.md) / [音声経路の前提](../features/audio-routing.md) / [Listening の機能仕様](../features/listening.md) / [製品方針](../PRODUCT.md)

---

## 1. 調査の要約（結論）

1. **基盤の約 6〜7 割は既にコードベースに存在する。** 機器列挙、再生中アプリと出力先の取得、Windows 共有モード周波数と既定機器の診断、RT 無割当の 32ch ピーク監視、VB-CABLE 対判定・循環検出、直近 60 秒の遅着・音切れ監視が既に実装されている。
2. **ただし、部品が未接続・未統合であり、実コード上の盲点も複数ある。**
   - `routing_diag.rs` の Windows ルーティング診断は呼び出し元・IPC が無く、同期 COM かつ名前一致で既定機器を突合している。
   - `Command::SetChannelScan { active: true }` は `crates/vst-host/src/audio_engine/core/commands.rs:55` で音楽入力（`Purpose::Music`）に対して拒否されている（`src-gpui/src/view.rs:675` は既に音楽接続画面から送信しており、現行でも拒否に当たる）。
   - `sessions.rs` は `IAudioMeterInformation` による実ピークを未読取であり、`Route.muted` はアプリ個別ではなく**エンドポイントのミュート**である。また `Route.id`（生 MMDevice ID）と `DeviceInfo.id`（`wasapi:` 接頭辞付き）の形式が揃っていない。
   - 同一ケーブル循環検出（`cable_loops`）は現在 `auralyn-ui-model` / `src-gpui` にしか無く、**`vst-host` 側でのハードブロックが未実装**である。
3. **追加クレートなしで実信号観測を強化できるが、Windows API の限界を織り込む必要がある。** `crates/vst-host/Cargo.toml` では既に `windows` クレートの `Win32_Media_Audio_Endpoints` 機能が有効であり、`IAudioMeterInformation::GetPeakValue()` を導入できる。ただし未オープン Capture 端点や WASAPI Exclusive / ASIO では常に `0.0` を返すため、「`0.0` ＝確実に無音」と断定してはならない。
4. **OS から観測できない領域は必ず残る。** 外部ミキサー内部の配線（PATCH INSERT 等）、物理機器の電源・音量、耳で聴こえているか、別経路での原音重複は OS API だけでは断定できない。したがって、**確度（`Confidence`: 確認済み / 推定 / 未確認）× 健全性（`HealthStatus`: 正常 / 要確認 / 異常）の 2 軸モデル**と、利用者参加型の**「無音プローブによるチャンネル探索」「Auralyn 通過確認（エンジン側独立 −24 dB 一時減衰テスト）」**が不可欠になる。
5. **将来の MCP / スキル連携に備え、JSON 契約（DTO）および共通の純粋判定（`cable_loops` 系統）は既に `serde` を持つ `crates/auralyn-core` へ置く。** `crates/auralyn-ui-model` は `auralyn-core` へのローカル path 依存のみを許して再エクスポートし、**GPUI 非依存・crates.io への直接依存を追加しない**規約を維持する。変更操作の承認は外部クライアントに委ねず、Auralyn 自身の GPUI 画面内で完結させる。

---

## 2. 現行コードベースの診断・検出資産（実コード根拠）

### 2.1 既存モジュールの棚卸し

| 領域 | 既存実装の場所 | 今できること（コード確認済み） | 現行のギャップ・制約 |
| --- | --- | --- | --- |
| オーディオ機器一覧 | `crates/vst-host/src/audio_engine/devices.rs`<br>`crates/vst-host/src/ipc.rs` (`DeviceInfo`) | `--scan` 子プロセスで WASAPI 入出力と登録済み ASIO ドライバー名を安全に列挙（30 秒タイムアウト・取消可能）。`is_default`（WASAPI 既定）・`sample_rate_ranges`・`buffer_size_range` を保持 | ASIO は `--scan` 時にドライバーを開かない設計のため開始前は `channels: 0`。`DeviceInfo.id` に `wasapi:` 等のホスト接頭辞が付く。物理機器・仮想機器・HDMI 等の構造化分類がない |
| Windows ルーティング診断 | `crates/vst-host/src/routing_diag.rs`<br>(`collect_routing_diagnostics`) | `IMMDeviceEnumerator` で全有効 Render/Capture の `mix_format_sample_rate_hz`・`is_default`（`eConsole`）・`is_default_communications`（`eCommunications`）・`is_virtual_cable` を収集し、仮想ケーブルとエンジン周波数の不一致を検出 | **呼び出し元・IPC が存在しない**。同期 COM 実行で UI スレッドから直接呼べない。既定機器突合が名前一致に依存。エンドポイント ID・抜去/無効状態・ミュート・ピーク値が無い |
| 再生中アプリと出力先 | `crates/vst-host/src/audio_engine/process_capture/sessions.rs` | 全有効 Render エンドポイントの `AudioSessionStateActive` セッションを列挙し、親プロセス統合・アプリ名・SHA-256 `app_key`・出力先 `Route { id, name, muted }` を取得。フルパスは外へ出さない | `AudioSessionStateActive` は一時停止中でも残るアプリがある。`IAudioMeterInformation` 未読取。**`Route.muted` は `IAudioEndpointVolume::GetMute()`（端点ミュート）でありアプリ個別ミュートではない**。`Route.id` は生 MMDevice ID で `DeviceInfo.id` と形式が異なる。`process_capture/mod.rs` の Windows Build 20348+ 制限は録音側であり、読み取り診断は切り離す必要がある |
| ASIO チャンネル信号監視 | `crates/vst-host/src/audio_engine/channel_scan.rs`<br>`crates/vst-host/src/audio_engine/core.rs`<br>`crates/vst-host/src/audio_engine/core/input.rs`<br>`crates/auralyn-ui-model/src/channel_signal.rs` | RT 無割当（0-alloc 試験済み）で最大 32ch のピークを 100ms 間隔で通知。`Signal` が 2 秒ホールドで鳴動中のステレオ組を算出 | **1. `commands.rs:55` で `Purpose::Music` の `SetChannelScan { active: true }` が拒否されている。**<br>**2. `core.rs:825-844` が連続全ゼロ通知を抑止し、キュー満杯時はピーク保持する。タイムスタンプ／世代番号／連番が無い。**<br>**3. `core/input.rs:66-70` は `input_gain` 適用後に計測するため、入力音量 0% や極小時に閾値判定が破綻する。**<br>**4. 開始中のみ観測可能で、通常 `Start` は設定・履歴を上書きし、ASIO 既定 `1/2` 出力事故の恐れがある。**<br>**5. 32ch 上限（Banana 22ch は収まるが Potato 34ch の 33/34 は範囲外）。** |
| 仮想ケーブル・Voicemeeter 判定 | `crates/auralyn-ui-model/src/music.rs`<br>`crates/auralyn-ui-model/src/connect.rs`<br>`src-gpui/src/engine/mod.rs:1656` | VB-CABLE（無印 / -A / -B）の `CABLE Output` ↔ `CABLE Input` 対応名生成と同一ケーブル循環検出（`cable_loops`）。音楽用途の Voicemeeter Insert で 7/8 候補提示と Insert 既定化（`offers_vaio`）。5 秒無音での案内（`SourceHint`） | **`cable_loops` が `vst-host` 側で強制されていない**（将来 MCP や別経路から回避される恐れ）。VB-CABLE 以外の仮想ケーブル対、Voicemeeter 起動有無の判定、複数候補の根拠つき順位付けが未整備 |
| 稼働統計・音切れ監視・バッファ制御 | `crates/auralyn-ui-model/src/diagnostics.rs`<br>`crates/vst-host/src/ipc.rs`<br>`crates/vst-host/src/audio_engine/core/startup.rs:323`<br>`crates/vst-host/src/audio_engine/core/capabilities.rs:200` | `max_jitter_us`・累積 `glitches`・直近 60 秒の `recent_late`（警告 ≥ 10）と `recent_underflow`（警告 ≥ 3）を計測。遅延内訳（`LatencyStages`）も取得可能 | `glitches` は累積、`recent_late`/`recent_underflow` は再起動でリセット。`locked_buffer_override` は ASIO 固定バッファ（`min == max`）時にエラーにせず黙って上書きする。WASAPI `Default` は `512` を報告する。`cpal 0.17.3` には ASIO コントロールパネル起動 API が無い |
| ループバック検証 | `crates/vst-host/src/audio.rs:2436` (`AudioHost::probe_loopback`)<br>`crates/vst-host/src/audio_engine/core.rs:1077` | WASAPI でテストトーン送出 → 指定入力のモノラル録音で到達を自動判定 | ASIO 排他モードでは実行不可。利用者の耳・スピーカーまでの実通過確認には使えない |
| 接続設定の保存・共有クレート構成 | `crates/vst-host/src/audio.rs` (`ActiveAudioConfig`)<br>`src-gpui/src/usage_file.rs`<br>`crates/auralyn-core/Cargo.toml`<br>`crates/auralyn-ui-model/Cargo.toml` | 用途別の `last_audio_config.json` と共通候補履歴 `gpui_usage_devices.json` を保存。`auralyn-core` は `serde`/`serde_json` を保持、`auralyn-ui-model` は外部依存 0 | **「最後に正常に音が流れた環境（Last-Known-Good）」の別保存が無い**。通常 `Start` が即座に `last_audio_config.json` と履歴を更新するため、試行開始がクラッシュすると未承認設定が残留する |

### 2.2 調査で見つかった実装上の重要ブロッカー

1. **`commands.rs:55` の音楽入力向け `SetChannelScan` 拒否**
   - `crates/vst-host/src/audio_engine/core/commands.rs:36-57` において、`music && matches!(&cmd, ... | Command::SetChannelScan { active: true })` がエラーを返している。
   - `src-gpui/src/view.rs:675` は既に音楽接続画面でも `SetChannelScan { active: true }` を送っているため、Stage 1 で優先して制限から外す（声専用の測定である `StartNoiseLearning` や `StartVoiceCheckRecording` とは性質が異なるため、分離が妥当）。
2. **ASIO ドライバーの開始前チャンネル数 0 問題と安全プローブ要件**
   - `devices.rs:41-56` は `--scan` 時に ASIO ドライバーを開かず、レジストリ登録名のみ返す（開くだけでハング・排他競合する ASIO ドライバーが存在するため意図的）。
   - よって、ASIO チャンネルの実測・信号探索は**「利用者が診断または接続を明示開始したとき」にだけ**ドライバーを開き、かつ**出力無音・VST バイパス・設定非永続のプローブ開始モード**を使う必要がある。
3. **エンドポイント ID 形式の不一致**
   - `DeviceInfo.id`（`"wasapi:{0.0.0.00000000}.{...}"` 等）と Windows MMDevice ID（`"{0.0.0.00000000}.{...}"`）を安全に突合するため、Stage 1 で正規化型 `EndpointId`（`Wasapi(String)` / `Asio(String)` / `Other(String)` のように ASIO 表現も含む）を `auralyn-core` に定義する。
   - 既存コード（`core/mixing.rs` 等）に散在する `strip_prefix("wasapi:")` は Stage 1 では触らず、新規の診断・環境観測コードから `EndpointId` を採用する。
4. **環境観測の実行プロセスと失敗耐性**
   - 読み取り専用の環境観測は新しい IPC コマンドを増やさず、既存の `process_capture::candidates()`（`AudioHost` 側 MTA スレッド）と同様に **`AudioHost` 側の専用非同期 MTA ワーカー**で実行する。
   - ただし `candidates()` と異なり、呼び出し元を `join()` で待たせず、Windows Build 20348+ の録音ゲートを通らない独立入口とする。1 つの端点の COM 呼び出し（`Activate` / `GetMute` 等）が失敗しても列挙全体を失敗させず、該当端点のみ欠損扱いとして継続する。

---

## 3. 追加取得可能な情報と技術的限界（OS・外部ソフト境界）

### 3.1 追加クレートなしで強化できる Windows API 観測と限界

`crates/vst-host/Cargo.toml` には既に `windows = { version = "0.62.2", features = [..., "Win32_Media_Audio", "Win32_Media_Audio_Endpoints", "Win32_Devices_FunctionDiscovery", "Win32_UI_Shell_PropertiesSystem", ...] }` が入っている。読み取り専用の診断 COM 処理は専用ワーカースレッド上で非同期実行し、短 TTL キャッシュで UI ブロックを避ける。

| 取得対象 | 使用する Windows API | 得られる情報 | 技術的限界と回避策 |
| --- | --- | --- | --- |
| エンドポイント別の実ピーク | `IMMDevice::Activate::<IAudioMeterInformation>()` → `GetPeakValue()`（**`DEVICE_STATE_ACTIVE` のみ**） | いま音が流れている再生／録音エンドポイント（0.0〜1.0） | ① **未オープン Capture 端点（停止中の `CABLE Output` 等）は常に `0.0`** → VB-CABLE 停止時は対になる Render 端点（`CABLE Input`）とセッションピークを見る。<br>② **WASAPI Exclusive / ASIO / KS はハードウェアメーター非搭載だと常に `0.0`** → `0.0` でも「無音確定」にせず `Unverified` と扱う。<br>③ ピークホールドが無いため、短時間（例: 150〜250ms 間に 3〜5 回）サンプリングして最大値を取る |
| アプリ（セッション）別の実ピークとミュート | `IAudioSessionControl2` → `IAudioMeterInformation::GetPeakValue()` および `ISimpleAudioVolume::GetMute()` | 一時停止中でセッションだけ残るアプリと、**実際にいま音を出しているアプリ**を区別し、端点ミュートとアプリ個別ミュートを切り分ける | `AudioSessionStateActive` が残るアプリでもピークで区別可能。ただし排他モード出力中のアプリは共有セッションに現れない。読み取り専用診断は `process_capture` の Windows Build 20348+ 録音ゲートから切り離す |
| デバイス種別メタデータ | `IPropertyStore` の `PKEY_Device_DeviceDesc`・`PKEY_DeviceInterface_FriendlyName`・`PKEY_AudioEndpoint_FormFactor` | ヘッドホン／スピーカー／HDMI／ライン／仮想デバイスの分類精度向上 | COM `PROPVARIANT` の所有・解放と `CoTaskMemFree` の対をテスト・レビューで確認する。仮想機器判定（Voicemeeter）は登録ドライバーだけでなく**Voicemeeter プロセス起動有無**も確認する |
| エンドポイントの無効・抜去状態 | `IMMDeviceEnumerator::EnumAudioEndpoints(..., DEVICE_STATEMASK_ALL)` | 前回使った機器が `ACTIVE` / `UNPLUGGED`（ジャック抜け） / `NOTPRESENT`（**USB DAC 抜去**） / `DISABLED`（Windows で無効化）のどれかを正確に区別 | **`DEVICE_STATE_ACTIVE` 以外の端点には `Activate()` を絶対に呼ばない**（失敗・例外の原因になる）。COM は単体試験で模擬できないため、「どの状態の端点を `Activate` 対象にするか」を判定する純粋関数を切り出して単体試験で守る。USB 抜去は `UNPLUGGED` ではなく `NOTPRESENT` になるため `DEVICE_STATEMASK_ALL` が必須 |

### 3.2 Voicemeeter 内部状態の読み取り可能性と方針

ユーザー環境（Voicemeeter Banana）では、**PATCH INSERT OFF** が原因で「Auralyn の入出力メーターは動くのに、VST と緊急ミュートがスピーカー出力に効かない」現象が発生し得る。

| 方式 | できること | リスク・制約 | 採用判断 |
| --- | --- | --- | --- |
| **方式 A（標準・DLL 非依存）**: OS 情報＋Auralyn 信号＋「通過確認テスト」 | Voicemeeter に一切依存せず、出力一時減衰テストで「音が変わらない → PATCH INSERT 7/8 や A1 送りを確認」と案内できる | 利用者が確認ボタンを押すまで PATCH INSERT OFF を事前検知できない | **全 Stage の必須基盤として採用** |
| **方式 B（将来・任意拡張・読み取り専用 DLL 照会）**: `VoicemeeterRemote64.dll` を別プロセス等で読み取り専用参照 | PATCH INSERT 7/8 の ON/OFF、VAIO の A1 送出状態、A1 出力機器名を事前検知できる | ① **GPL-3.0-only とのライセンス整合性**の事前確認が必要<br>② DLL の信頼パス・署名検証と**別プロセス分離**（本体クラッシュ防止）が必須<br>③ 絶対に `SetParameter` を呼ばない境界とモック試験が必要 | **MVP 対象外（Stage 6 以降の別途検討候補）**。不在・失敗・未採用時は常に方式 A で完結させる |

> **原則**: どの方式でも、Auralyn が Windows の既定機器や Voicemeeter の設定を自動変更することは行わない（[audio-routing.md](../features/audio-routing.md) 準拠）。

### 3.3 OS API だけでは原理的に観測できない境界（2 軸モデル）

次の事象は Windows API からは証明できない。

1. 物理 DAC・アンプ・ヘッドホンの電源、物理ボリューム、ケーブル抜け（USB 認識維持時）
2. 外部ミキサー内部の任意ルーティング（Voicemeeter の PATCH INSERT や A1 出力先など）
3. 利用者が実際に耳で聴いている音に原音が混ざっているか（二重再生の最終確認）
4. 一般的な USB DAC の ASIO ドライバーが「PC 再生音の入力（ループバック）」を持つかどうか

確度（どこまで証拠があるか）と健全性（正常か異常か）を 1 つの列挙型へ混ぜると「確定した異常」と「推測の異常」を区別できない。そのため、データ契約は **2 軸** に分離する。

| 軸 | 列挙子（`auralyn-core`） | 意味 |
| --- | --- | --- |
| **確度（`Confidence`）** | `Verified`（確認済み） | 実測ピーク・OS 設定・通過確認テストで事実を確認した（根拠・確認時刻を保持） |
| | `Inferred`（推定） | 機器構成や命名規則（CABLE Input↔Output、Voicemeeter VAIO 等）から合理的に判断した |
| | `Unverified`（未確認） | 外部ソフト内部・ASIO/Exclusive 出力先・物理機器の先など、Auralyn から直接読めない区間 |
| **健全性（`HealthStatus`）** | `Ok`（正常） | 期待どおりの信号・設定が確認されている（または異常兆候なし） |
| | `ActionNeeded`（要確認） | 外部ソフト設定の確認、通過確認テスト、チャンネル探索など利用者の確認が必要 |
| | `Problem`（異常） | 機器抜去・無効化・周波数不一致・循環・無音継続・通過テスト不一致など明確な問題あり |

> UI 表示では利用者の認知負荷を抑えるため、健全性の 3 状態（正常／要確認／異常）を主視覚にし、確度（確認済み／推定／未確認）を補助ラベル・根拠テキストで併記する。

---

## 4. 新規コア技術要素の設計指針

### 4.1 無音プローブ開始と信号連動チャンネル探索

現行 `channel_signal.rs` には「通常 `Start` で不要な音が出たり設定が上書きされる」「`core.rs` の連続ゼロ抑止・`input_gain` 後段計測」「複数鳴動時に先頭を返す」「人間の操作時間に短い固定 2 秒窓」という課題がある。以下で解消する。

1. **専用の無音・非永続プローブ開始モード（`StartMode::Probe`）**:
   - 停止中から探索する場合、**出力を完全ミュート・VST バイパス・`last_audio_config.json` / `gpui_usage_devices.json` / `gpui_known_good.json` へ一切書き込まない**プローブモードで対象 ASIO ドライバーを開く（開始前に「探索中は一時的に音が止まります」と明示）。
   - 既に正常動作中から探索する場合は、ストリームを止めずに `SetChannelScan { active: true }` を利用する（`commands.rs:55` の Music 制限を Stage 1 で解除）。
2. **テレメトリの強化**:
   - `ChannelLevels` に `stream_generation`・`seq`・`elapsed_ms`（固定窓計測）を付与し、探索有効中は**連続ゼロ抑止を解除**する。
   - 探索用ピークは **`input_gain` 適用前段**で測定し、入力音量が 0% や低い状態でも入力チャンネル到達を正しく検出する（RT 境界は既存どおり 0-alloc を維持）。
3. **2 段階＋任意一時停止相関（`auralyn-ui-model` の純粋状態機械）**:
   - **Step A（再生中観測・2〜3 秒）**: 音楽再生中に各ステレオ組 `p` の最大ピーク `play1[p]` を記録（有効閾値: `>= 0.02` ≒ −34 dBFS）。
     - **活性ペアが 0 組** → 「このドライバーに音が届いていません（音量が小さい・別出力先・ドライバー違いの可能性）」を案内。**※ PATCH INSERT OFF でもメーターは動くため、0 組の原因には挙げない。**
     - **活性ペアが 1 組のみ** → 即座に第一候補として提示（`[この入力を使う]`）。確度を上げたい場合だけ任意で「一時停止して確かめる」へ進める。
     - **活性ペアが複数組**（例: マイク＋音楽、複数バス）→ **Step B（一時停止相関）** へ進む。
   - **Step B（一時停止→再再生相関・人間操作に十分な待ち時間）**:
     - 利用者が別ウィンドウへ移って一時停止を押せるよう、**最大 15 秒の待機または `[止めました]` ボタン**を設け、停止確認後の 1.5〜2 秒（先頭 0.5 秒のフェード余韻を除外）で `pause[p]` を記録し、再再生で `play2[p]` を確認する。
     - 停止応答条件: `pause[p] <= 0.005`（約 −46 dBFS）または `play1[p] / pause[p].max(1e-6) >= 4.0`（12 dB 以上低下）かつ `play2[p] / pause[p].max(1e-6) >= 4.0`。
     - 一致が複数残る場合は断定せず候補を並べて選択させる。

### 4.2 「Auralyn を通っているか確認する」テスト（エンジン側独立・安全制御）

目的: メーターは動くのに実際には原音を聴いている状態（**Voicemeeter の PATCH INSERT OFF** や二重再生）を、利用者の耳で 10 秒以内に切り分ける。

- **安全不変条件（緊急ミュート保護との非干渉）**:
  1. **既存の `muted`・`output_gain`・`gpui_levels.json` には一切触れない**（「退避→復帰」方式は、テスト中に利用者が緊急ミュートを入れた際に自動解除してしまう危険と、`gpui_levels.json` 汚染のリスクがあるため不採用）。
  2. `audio_engine` の RT 出力段に、ユーザー音量・緊急ミュートとは**完全に独立した「一時相対減衰（`-24 dB` のみ、完全ミュートは使わない）」乗算段**を新設する。
  3. 期限（最大 10 秒の TTL）・`stream_generation`・`test_id` は **エンジン側が所有**する（GPUI 側が固まったり IPC が切れても、エンジン側で確実に減衰を解除する）。
  4. 減衰の適用および解除は**短いゲインランプ**で行い、クリックノイズや急変を防ぐ。
  5. テスト中に `SetMute(true)`・`SetOutputGain`・`Stop`・用途切替・クラッシュが起きた場合、テストは即座に無効化され、減衰フラグだけ安全に解除される（緊急ミュートを解除したり、変更後の音量を上書きしたりすることは構造上不可能）。
  6. 新しい RT 経路の追加になるため、既存の **RT 無割当（0-alloc）試験および RT 境界の Clippy 検査（`GARDENING.md`）** を必須とする。
  7. 開始時に停止中・緊急ミュート中・出力音量 0%・入力無音のいずれかなら実行せず、先にその状態を案内する。

### 4.3 前回正常時スナップショット（Last-Known-Good）と差分診断

- **保存先**: 用途別フォルダの `gpui_known_good.json`（既存の `last_audio_config.json` とは分離）。スキーマバージョン付与・原子的書き込み（一時ファイル→リネーム）・破損時の `.bad` 退避と警告（既存ファイル規約と統一）。
- **2 層記録（壊れた経路による上書き防止）**:
  - 既存の `Meter::State::Live`（`meter.rs:88-93`）は `!all(== 0.0)` のみで微小ノイズでも成立し、さらに Voicemeeter PATCH INSERT OFF でも入出力メーターが動く。このため単なる `Live` 2 秒で「正常」を上書きしてはならない。
  - スナップショット内に以下を分離して複数世代保持する:
    1. **`last_verified_good`**: 利用者が通過確認テストで「ほぼ聞こえなくなった」を確認した構成（**未確認の `last_flowing_good` では絶対に上書き・降格しない**）。
    2. **`last_flowing_good`**: `Running`・緊急ミュート OFF・出力音量 > 0% かつ入出力ともに聴感上意味のある実信号（例: **−40 dBFS 以上を 60 秒以上継続**、または明示的な正常確認）を満たした構成。
  - **更新凍結**: チャンネル探索（プローブ）・通過確認テスト・バッファ試行中は LKG を一切更新しない。
- **記録内容**: `host`・正規化 `EndpointId` / 機器名（入出力）・`routing`（チャンネル対・Insert/Legacy）・`sample_rate`・`buffer_size`・Windows 既定出力 ID/名・アクティブ再生アプリ名と出力先 ID/名・記録日時。
- **差分診断エンジン**（純粋関数・`auralyn-ui-model` / `auralyn-core`）: 現在スナップショットと LKG（`last_verified_good` 優先、無ければ `last_flowing_good`）を比較し、`DeviceNotPresent`（USB 抜去） / `DeviceUnplugged`（端子抜け） / `DeviceDisabled` / `DefaultOutputChanged` / `AppOutputChanged` / `SampleRateMismatch` / `InputSilent` を優先度付きで返す。

### 4.4 音切れ診断とバッファ段階試行（非永続・公平比較・ロールバック）

- **対象データ**: `diagnostics::Stats`（`glitches`, `max_jitter_us`, `health: { recent_late, recent_underflow, window_secs }`）＋現在の `host` / `buffer_size` / `sample_rate` / 有効 VST 数。
- **試行時の安全・正確性要件**:
  1. **非永続の試行開始（`StartMode::Trial`）**: 試行開始では `last_audio_config.json`・履歴・LKG を書き換えない。途中でクラッシュ・終了しても次回起動は元の設定へ戻る。利用者が `[このまま使う]` を押したときだけ永続化する。
  2. **ASIO 固定バッファの検出**: `startup.rs:323` の `locked_buffer_override` は固定バッファ時にエラーを返さず黙って上書きするため、試行開始後に **`Started.buffer_size == 要求値`** を必ず照合する。一致しなければ「この ASIO ドライバーはアプリからバッファを変更できません（ドライバー側の設定画面で変更してください）」と案内し、比較試行へ進まない（`cpal 0.17.3` には ASIO パネル起動 API が無いため手動案内とする）。
  3. **公平な比較窓**: `glitches` は累積、`recent_late`/`recent_underflow` は再起動でリセットされ、WASAPI `Default` は `512` を報告する。したがって変更前後は**同じ実再生時間窓（例: 信号あり状態で 60 秒、または 1 分あたり発生率）**で比較し、無音区間を除外する。
  4. **次の一手**: バッファ増加で改善しない場合は、`[VST を一時オフにして比べる]` で特定 VST の負荷切り分けへ誘導する。

---

## 5. 将来のスキル・MCP サーバー連携を見据えたアーキテクチャ要件

将来の構想である**「インストーラーでスキル／MCP サーバーを導入選択し、MCP 経由で AI と相談しながら Auralyn を操作・設定する」**体験を安全に実現するため、今から以下の設計境界を織り込む。

### 5.1 レイヤー分離とクレート配置

- **`crates/auralyn-core`**（既に `serde` / `serde_json` を依存に持つ）: 構造化診断・提案・検証の JSON 契約型（`EndpointId`, `Confidence`, `HealthStatus`, `EnvironmentSnapshot`, `RouteEvaluation`, `DiagnosticIssue`, `ActionProposal`, `VerificationResult`）および、ホストと UI の両方で使う純粋判定関数（`without_rate`・`cable_family`・`cable_playback_name`・`cable_loops`）を試験ごと配置する。
- **`crates/auralyn-ui-model`**（GPUI 非依存・crates.io への直接依存を追加しない。`auralyn-core` へのローカル path 依存のみを許可し、`cable_loops` 等は互換のため再エクスポートする）: GPUI 非依存の純粋な状態機械・判定規則（チャンネル探索の相関判定、試行遷移、表示用要約）を配置する（`scripts/gardening/rust.mjs` の検査対象は GPUI への推移依存のみであり、検査器の緩和は不要）。
- **`crates/vst-host`**（既存の `auralyn-core` 依存をそのまま利用）: 環境観測（`AudioHost` 側の独立 MTA ワーカー）、直列コマンドキュー、**安全不変条件のハード強制**、サイドカー制御を担う。
  - **`cable_loops` ハードブロックの強制点・対象範囲**: 強制点はサイドカーの開始検証（`validate_input_start` の系統）に置き、対象は **`Config::Device { purpose: Music }` かつ WASAPI** のみに限定する（Voice と ASIO は現状維持）。判定には呼び出し側が渡す表示名だけでなく、ID から解決した**実デバイス名**を使う。GPUI 側の事前チェックは利用者に分かりやすい案内文言を出すために維持する。

```mermaid
flowchart TB
    subgraph Clients["操作クライアント"]
        GPUI["Auralyn GPUI\n（画面・可視化・信頼された承認ダイアログ）"]
        MCP["将来の Auralyn MCP サーバー\n（オプトイン・stdio / Named Pipe）"]
        Skill["将来の Agent Skill\n（手順・安全規約・用語知識）"]
    end

    Skill -.->|"参照"| MCP
    MCP -.->|"承認要求を提示"| GPUI

    subgraph Shared["共有モデル層"]
        CoreDTO["auralyn-core\n（serde JSON 契約・2軸型・EndpointId）"]
        UiModel["auralyn-ui-model\n（依存0・純粋状態機械・判定規則）"]
    end

    subgraph Host["制御・安全強制層（vst-host）"]
        Queue["単一コマンド直列化キュー\n（epoch / 世代検証で競合防止）"]
        Guard["ハード安全ガード\n（緊急ミュート・ピーク保護・循環・音量急増・Voice配信保護）"]
        Engine["audio_engine サイドカー\n（RT 無割当・独立一時減衰・VST3 ホスト）"]
    end

    GPUI --> CoreDTO
    GPUI --> UiModel
    MCP --> CoreDTO
    CoreDTO --> Queue --> Guard --> Engine
```

### 5.2 今から守る 5 つの設計契約

1. **データと文言の完全分離（Machine-Readable First）**:
   - すべての診断・提案・差分・検証結果は、自由文だけでなく **`code`（列挙子）・`confidence`・`health`・`evidence`（実測値）・`recommended_actions`（閉じた enum）** を持つ型として `auralyn-core` に定義する。
2. **「読む（Read）」と「提案（Propose）」と「GPUI 内承認つき適用（Apply）」の分離**:
   - 読み取り・診断・提案生成は副作用ゼロで実行できる。
   - **変更適用（`Apply`）の承認境界は外部 MCP クライアントに委ねない**（自動承認設定や間接プロンプトインジェクションを防ぐため）。必ず **Auralyn 自身の GPUI 画面内**にホスト生成の構造化差分を表示し、利用者の明示操作で単回利用・短 TTL・`epoch`/機器構成/用途/呼出元に紐づく承認トークンを発行し、適用直前に再検証する。
   - 適用可能な操作は**閉じた enum** に限定し、任意の DLL パス読み込み・任意ファイル書き込み・外部 OS/Voicemeeter 設定変更はプロトコル上存在させない。
3. **安全不変条件はすべて `vst-host` 側でハード強制する**:
   - 将来どのクライアントから呼ばれても、`vst-host` 側で以下をハードブロックする:
     - 緊急ミュートの無断解除・一時テストによる緊急ミュート干渉
     - ピーク保護（`PeakProtection`）の無断無効化
     - `output_gain` / `input_gain` の急激な引き上げ（安全上限・ミュート解除同時の上昇禁止）
     - **同一仮想ケーブル循環（`cable_loops`）の開始（現行の UI 側チェックを `vst-host` 側へも導入）**
     - Voice モードの `live_modes.armed`（配信保護中）への破壊的介入
     - 破損設定の上書きや `last_verified_good` の無断破棄
4. **オプトイン・ローカル限定通信・競合防止**:
   - MCP サーバーとスキルはインストーラーおよびアプリ設定で**既定 OFF（明示選択）**とする。
   - 通信は **`stdio` またはユーザー ACL 付き Windows Named Pipe** を優先する（localhost TCP の横取り・ブラウザ経由アクセスを避ける）。
   - 画面操作と MCP 操作は同一コマンドキューで直列化し、`epoch` / 世代番号で古い提案を拒否する。
5. **プライバシー境界とプロンプトインジェクション対策**:
   - アプリや VST のフルパス、ユーザー名を含むパス、OBS 資格情報などの機微情報は診断 JSON に出力しない（表示名・ハッシュ ID・分類情報のみ）。
   - 外部由来の機器名・アプリ名・VST 名は JSON フィールドとして厳密にデータ分離し、制御文字の無害化を行う。
   - MCP 有効化時に「接続中の機器名・再生中アプリ名・診断統計が外部 AI クライアントへ渡る」範囲を明示し同意を得る。

---

## 6. 技術的な未決事項・実機検証が必要な項目

| 項目 | 未決・要確認の内容 | 確認する段階 |
| --- | --- | --- |
| `IAudioMeterInformation` の実挙動 | Amazon Music / Chrome / Spotify 等で「一時停止中」と「再生中」のピーク差が短窓（150〜250ms）で安定して観測できるか。VB-CABLE 停止時の `CABLE Input` 観測精度 | Stage 1（実機検証） |
| `SetChannelScan` 音楽解放の影響 | 音楽入力（ASIO 64 サンプル / 48 kHz）で `ChannelScan` を ON にしたときの CPU・音切れへの影響と、無音プローブ開始時のドライバー復帰挙動 | Stage 1〜2（実機検証） |
| 一時相対減衰段（−24 dB）の RT 安全性 | 新設 RT 乗算段＋ゲインランプ＋TTL の 0-alloc 試験、Clippy RT 境界検査、実聴感でのクリックノイズ有無 | Stage 2（単体＋実機検証） |
| 32ch 超の ASIO 機器 | Voicemeeter Potato（34ch）等のために `ChannelScan` 上限を 32 → 64 に広げるか（RT 構造体サイズ増は微小だが事前確認） | Stage 2 設計時 |
| アプリ音声直接取り込みの制約 | 現在は「原音用の別出力先＋ミュート」が必須。二重再生を避けつつ、空き出力が無い環境での案内をどこまで分かりやすくできるか | Stage 3 設計時 |
| Voicemeeter 読み取り専用 DLL 連携 | GPL-3.0-only との互換性、信頼パス検証、別プロセス分離のコストに見合うか（不要なら方式 A のみで完結） | Stage 6 以降で判断 |
| MCP サーバーのプロセス形態 | `auralyn-gpui` 起動中にユーザー ACL 付き Named Pipe へ繋ぐブリッジ（`auralyn-mcp.exe`）にするか、停止中の読み取り専用診断も許すか | Stage 6（MCP 設計時） |
