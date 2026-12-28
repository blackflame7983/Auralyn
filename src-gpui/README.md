# Auralyn の GPUI 版

Auralyn の画面（GPUI Kit）。窓の外枠（左のレール・先頭の帯の開始と停止）、右の列（本番中の操作）、ホームの音の流れの帯、接続の画面（機器・周波数・バッファを選んで開始）、音づくり（ノイズ低減と声を整える）、VST の並びがある。

- 決定と知見：[docs/gpui/decisions.md](../docs/gpui/decisions.md)、[docs/gpui/knowledge.md](../docs/gpui/knowledge.md)
- 試作の判定の記録：[docs/archive/plans/gpui-prototype-checklist.md](../docs/archive/plans/gpui-prototype-checklist.md)

## 構成

| ファイル | 役割 |
| :--- | :--- |
| `src/engine/` | `AudioHost` を専用のスレッドで動かす。命令は受付順に1本で実行し、続けて届いた音量は最後の値だけを送る。通知は `AudioHost::set_event_sink`（`auralyn_core::event::EventSink`）で受け、メーターは最新の値を置き、各段が下げた量と発声の判定は画面が読むまでのぶんを重ねる（`LevelSlot::take`）。`mod.rs` が命令の受付と開始・停止、`slots.rs` が VST の並び、`sound.rs` が音づくり・ピーク保護・測定、`profile.rs` が保存した構成、`events.rs` が中核の出来事の読み取り |
| `src/view.rs` | 窓の中身。レール・帯・行き先の画面と、右の列（本番中の操作。描画は `src/view/safety.rs`）。16ms の周期を1つ共有する（GPUI に窓が隠れているかを知る手段がなく、隠れている間も止めない） |
| `src/shell.rs` | 窓の外枠。左のレール（行き先）、先頭の帯（音声の状態と開始・停止）。開始・停止の状態は `auralyn-ui-model` の `session` |
| `src/connect.rs` | 接続の画面。接続方式・マイク・出力先・周波数・バッファを選び、その機器で開始する（開始できると設定が保存される）。最初に選ぶ項目は `auralyn-ui-model` の `connect` |
| `src/settings.rs` | 設定の画面。表示言語（日本語・English）と、Windows との連携（トレイ）が使えるかと、版。グローバルショートカットの変更は `src/hotkeys.rs`（行ごとに「変更」でキーを待ち、押したら保存して登録し直す）。診断（稼働統計：開いたときと「統計を更新」で読む）と、読み込みを止めた VST のリセット（確認の窓あり）。規則は `auralyn-ui-model` の `diagnostics` |
| `src/locale_file.rs` | 表示言語の保存（`gpui_locale.json`）。無ければ以前の `display-locale.json` を読むだけ |
| `src/window_file.rs` | 窓の位置・大きさ・最大化の保存（`gpui_window.json`）。戻し方の規則は `auralyn-ui-model` の `window_place` |
| `src/sound.rs` | 音づくりの画面。ノイズ低減（ON/OFF・弱／強・環境に合わせる（測定値・会場）・抑制の強さ・声を守る）と「声を整える」（ON/OFF・種類・整え具合）と、大きな音を抑える（ON/OFF・天井・復帰時間。アプリの中だけで持つ）。値の読み方は `auralyn-ui-model` の `sound`、保存は `engine/sound.rs` の `gpui_sound.json` |
| `src/measure.rs` | 周囲の音の測定（3秒測る・中止・話していないと確かめて採用）。測定値・会場のときに音づくりの詳細に出す。規則は `auralyn-ui-model` の `measurement` |
| `src/setups.rs` | 保存した構成（`presets/`）。選んで適用・直前の状態に戻す・名前を付けて保存・削除・ファイルへ書き出す／ファイルから読み込む。VST の並び・ノイズ低減・声を整える設定だけで、接続は変えない。規則は `auralyn-ui-model` の `profile` |
| `src/live.rs` | 接続の画面の「自分用と配信用に分ける」。加工後の声を別の WASAPI 出力（OBS が取り込む）へも送る出力先・自分用と配信用の音量・自分だけ聴かないを選び、二重取り込みを確かめてから保存する（`live_output.json`）。画面を出している間は 1 秒ごとに状態を読む。処理を分けるかも選べる（初めて分けるときは自分用の歌・雑談の加工を既定で入れ、その細かい値はまだ変えない）。エンジン側は `engine/live.rs`、規則は `auralyn-ui-model` の `live_output` |
| `src/mix.rs` | ホームの配信ミックス。別の WASAPI 入力機器（仮想ケーブルなど）の2チャンネルか、起動中のアプリの音をオケとして声に混ぜ、配信用の出力へ送る（`AudioHost::mixing`・`mixing.json`）。配信用の出力で処理を分けてあり、音声が止まっていて、経路を確かめたときだけ適用できる。適用中は声・オケの音量とミュート、本人への返しを変えられる（音量は動かしている間も送り、離したら保存する）。アプリの音は、そのアプリが音を出している出力先を選び、アプリの音がすべてその1つの出力先に出ていて、Windows でその出力先をミュートしてあるときだけ適用できる（ホストの確認と同じ）。アプリの一覧は「アプリ一覧を更新」を押したときだけ読む（Windows 10 では読めないため。`vst_host_lib::mixing::apps`）。保存に問題があれば読み直す。配信用の手動の時間差（±2000 ms）も変えられ、変えたときの機材の組み合わせを記録する（機材が変わると「未確認」と出し、「この機材で確認済みにする」で記録し直す）。エンジン側は `engine/mix.rs`、規則は `auralyn-ui-model` の `mix` |
| `src/post_mix.rs` | ホームの「配信音を仕上げる VST」。声とオケを混ぜた後の配信音だけに掛ける、声用とは別の並び（`AudioHost::post_mix` と保存）。追加・削除・並べ替え・有効の切り替えは音声を止めてから、ON/OFF・ミュート・音量・編集は動かしたままできる（音量はつまみを動かしている間も送り、離したら確定する）。並びと VST の中の設定は「配信VSTを保存」で保存し（動かしている途中の音量は、先に離したことにして確定する）、起動し直したあとは「保存したVSTを復元」で読み込む。有効にするにはオケを適用しておく。保存が読めないときは「保存設定を復旧する」で今の保存を脇へ保管して無効にする。並びの部品は `vst.rs` の `list`・`Gains` を使う。エンジン側は `engine/post_mix.rs`、規則は `auralyn-ui-model` の `post_mix` |
| `src/voice.rs` | ボイスチェック（音づくりの画面の下）。声を最大 10 秒録り、加工前・加工後を WAV で保存し、配信に乗らない別の出力先で聴き比べる（出力先が配信・通話に取り込まれていないと確かめるまで鳴らさない）。録音・保存・試聴は音声が流れているときだけで、画面を離れる・窓を隠すと録音を止め試聴を閉じる。試聴のセッションは `engine/voice.rs`。録り終えたら、この音声の間に録った録音の波形を出す（`voice_check::Wave`）。解析・候補の比較はまだ無い。規則は `auralyn-ui-model` の `voice_check` |
| `src/vst.rs` | VST の画面。並び（ON/OFF・音量・ミュート・ドラッグと上へ／下への並べ替え・右クリックのメニュー・編集・削除）と、スキャンした候補からの追加。候補の検索と入れ替えの規則は `auralyn-ui-model` の `rack`。並びは `engine/slots.rs` が設定のフォルダの `gpui_rack.json` に保存する |
| `src/assets.rs` | アイコン。GPUI Kit の既定の組に無いものだけを `icon_assets!` で足す |
| `src/home.rs` | ホームの区画。今は音の流れの帯（加工前の包絡線と、加工後＝`processed` の塗り）。出す条件は DESIGN.md 10.5 |
| `src/color.rs` | 色。`crates/auralyn-core/tokens.json` から名前で取る |
| `src/part.rs` | 画面どうしで同じ形の部品（見出しつきの区画・補足の文）と、動きのすべて（`fade`・`shift`・`Unfold`・`arrival`/`arrive`・`segment` の滑る印・`pulse`。時間は `tokens.json` の `motion`、DESIGN 5.6） |
| `src/store.rs` | 設定のファイルを、一時ファイルに書いてから置き換える |
| `src/desktop.rs` | トレイ（tray-icon）と、`shortcuts.json` のグローバルショートカット（global-hotkey。無ければ Alt+M・Alt+P。歌・雑談の切り替えも登録する。設定の画面で替えると保存して登録し直し、キーの取得中は登録を外す）と、窓の × でトレイへ隠す（Win32 の ShowWindow）。Windows だけ |
| `src/i18n.rs` | 日英の文言（正本は `crates/auralyn-core/locales/` の JSON。キーは `keys` の定数で渡す） |
| `src/main.rs` | 引数を読み、エンジンと窓を起動する |

メーターの読み（平滑化・2秒のピーク保持と毎秒 20 dB の下降・1秒での更新停止・一言の判定・−60〜0 dBFS の目盛り）と音の流れの帯の規則（`flow`）は、GPUI に依存しない [`crates/auralyn-ui-model`](../crates/auralyn-ui-model) に置く（[decisions.md](../docs/gpui/decisions.md)）。

## 動かし方（Windows）

```powershell
cargo build
cargo test -p auralyn-ui-model -p auralyn-gpui
cargo run -p auralyn-gpui
```

リポジトリ直下の `cargo build` が、画面（`auralyn-gpui.exe`）と同じフォルダーに音声エンジン（`audio_engine.exe`）と VST の走査（`plugin_scanner.exe`）を作る。`cargo run -p auralyn-gpui` だけではエンジンを作り直さない。

引数：`--lang ja|en`（指定しなければ保存した表示言語）、`--config-dir <フォルダ>`（既定は `%APPDATA%\com.kuro7983.auralynhost`）。

## 確かめ方

`npm run verify -- --static --rust`（Windows）が、ワークスペース全体の fmt・Clippy と試験を回す。CI は Linux で `auralyn-core`・`auralyn-ui-model` の Clippy・試験と全体の書式を、Windows で `auralyn-gpui` の試験（`cargo test --locked -p auralyn-gpui`）、`vst-host` の試験、`vst-host`・`auralyn-gpui` の Clippy を見る。実機での合否は、確かめた日・手順・結果を PR に書く。

描画の負荷を測るときは、環境変数 `AURALYN_FRAME_STATS=1` を付けて起動する。1秒ごとに target `frame` の info ログへ `window_ms=1001 renders=61 render_avg_us=850 render_max_us=2400 tick_notifies=61` の形の1行を出す（`MainView::render` を組んだ回数と、組む時間の平均・最長、周期が `cx.notify()` した回数。`renders` は notify 以外の描き直しも含む）。リリースビルドは窓だけのアプリでコンソールを持たないので、標準エラーをファイルへ向けて起動する。

```powershell
$env:AURALYN_FRAME_STATS = "1"
Start-Process target\release\auralyn-gpui.exe -RedirectStandardError frame.log
```

ビルド領域はリポジトリ直下の `target`（ワークスペースで1つ、`Cargo.lock` も1つ）。
