# 機能から実装と検証を探す

画面は `src-gpui/`（GPUI Kit）。左のレールの行き先は `src-gpui/src/shell.rs` の `Page`。声はホーム・音づくり・VST・接続・設定。音楽鑑賞はホーム・エフェクト・設定（接続は設定のタブ、VST はエフェクトの中）。
画面は描くだけにし、振る舞いの規則は `crates/auralyn-ui-model/`、音声とエンジンの操作は `crates/vst-host/` に置く。エンジンの命令は `src-gpui/src/engine/` の専用のスレッドで受付順に実行する。全体の構成図とプロセスの境界は [ARCHITECTURE](ARCHITECTURE.md)。

| 利用者の機能 | 行き先 | 画面（`src-gpui/src/`） | 規則（`crates/auralyn-ui-model/src/`） | 中核（`crates/vst-host/src/`） |
| --- | --- | --- | --- | --- |
| ホーム・開始停止・メーター・音の流れ | ホーム | `home.rs`、`view.rs`、`view/safety.rs`、`visuals_file.rs`、`autostart_file.rs` | `meter.rs`、`flow.rs`、`session.rs`、`chain.rs`、`music.rs` | `audio.rs`、`audio/` |
| 接続の確認（経路・送り先・履歴） | ホーム | `prep.rs`、`prep_file.rs` | `preparation.rs`、`diagnostics.rs` | `routing_diag.rs` |
| セットアップのマイクの確認（音量だけ） | 声のホームのセットアップ | `mic_check.rs`、`setup.rs` | `mic_check.rs` | `mic_check.rs`（`audio_engine --mic-check`） |
| 接続・ASIO・周波数とバッファ・入力のペア | 声は接続。音楽鑑賞は設定の接続 | `connect.rs`、`setup.rs`、`usage_file.rs` | `connect.rs`、`setup.rs`、`channel_signal.rs` | `audio_engine/devices.rs`、`audio_engine/channel_scan.rs` |
| 接続マップ・おすすめのつなぎ方・前回正常時との違い | 音楽鑑賞の設定の接続。ホームには問題があるときだけ | `connect_map.rs`、`connect_assist.rs`、`known_good_file.rs` | `connect_map.rs`、`guided_connect.rs`、`known_good.rs` | `crates/auralyn-core` の `route_eval.rs`、`known_good.rs` |
| 音切れの改善（1段大きいバッファを保存せずに試す） | 音楽鑑賞の設定の接続 | `settings.rs`、`view.rs` | `buffer_trial.rs` | `crates/auralyn-core` の `stability.rs` |
| 音づくり・ノイズ低減・ピーク保護・プリセット（歌／雑談を含む） | 声は音づくり。音楽鑑賞はエフェクト | `sound.rs`、`limiter.rs`、`measure.rs`、`presets.rs`、`preset_file.rs`、`modes.rs` | `sound.rs`、`peak.rs`、`chain.rs`、`measurement.rs`、`profile.rs`、`live_modes.rs` | `audio_engine/`、`profile/` |
| VSTの追加・並び・音量 | 声は VST。音楽鑑賞はエフェクト | `vst.rs`、`vst_folders.rs`、`scan_file.rs`、`recent_file.rs`、`favorite_file.rs`、`store.rs`、`recovery.rs` | `rack.rs`、`scan_folders.rs`、`recovery.rs` | `vst_host/`、`bundle/` |
| 配信ミックス・ミックス後の VST | ホーム | `mix.rs`、`post_mix.rs` | `mix.rs`、`post_mix.rs`、`music.rs`、`live_output.rs` | `audio_engine/mixing/`、`audio/post_mix.rs` |
| 自分用と配信用の分離出力 | 接続 | `live.rs` | `live_output.rs` | `audio_engine/live_output.rs` |
| ボイスチェック（録音・試聴） | 音づくり | `voice.rs` | `voice_check.rs` | `audio_engine/` |
| OBS連携・シーン | 設定 | `obs.rs`、`obs_link.rs`、`obs_changes.rs`、`obs_text.rs`、`obs_timing.rs`、`scenes.rs`、`scene_file.rs` | `obs.rs`、`obs_timing.rs`、`scene_routing.rs` | `obs.rs`、`obs_setup/`、`obs_credentials.rs` |
| 外観・言語・ショートカット・トレイ・演出 | 声は設定の外観・ホットキー・システム。音楽鑑賞は設定の一般 | `settings.rs`、`theme_file.rs`、`locale_file.rs`、`visuals_file.rs`、`desktop.rs`、`typeface.rs`、`color.rs` | `settings.rs`（区切りの並び）、`shortcuts.rs`、`music.rs` | `desktop_integration.rs` |
| 使い方 | 左のレールのヘルプ（F1） | `settings.rs` | `docs.rs`（`user-docs/`） | — |
| 日英の文言・色 | 全画面 | `i18n.rs`、`color.rs` | — | 文言は `crates/auralyn-core/locales/`、色は `crates/auralyn-core/tokens.json` |

規則は `cargo test -p auralyn-ui-model`、中核は `crates/vst-host` の `cargo test --locked --lib <対象名>`、まとめては `npm run verify -- --static --rust`。表は探す入口であり、そのファイルの試験の成功だけで機能全体を合格にしない。

配信ミックスとミックス後の VST は、ホームの2列のうち VST の短い一覧と同じ側に描く（`view.rs`。音楽ではミックスを使っているときだけ）。接続の画面にあるのは、自分用と配信用の分離出力と、アプリ入力の一覧（ミックスのオケと同じ候補）である。初回の案内は `setup.rs`。

## 用途別の棚卸し（A01）

2026-12-18 の静的読取。画面は `src-gpui`、処理はそこから呼ぶエンジン、保存は GPUI が書くファイルと、エンジン側モジュールが保存先と書くファイル。この表はコードを根拠とする。別途行った[実機確認とその範囲](verification/listening-foundation.md)を参照。この節は探す表の行き先を直し、README と設定反映文書との差を残す。廃止候補は無し。エンジンに残る処理と、画面に無い機能は、呼び出しと移行を見るまで消さない。

判断は次の意味で付ける。**継続利用**は今の画面と処理を残す。**改善**は残したまま Listening の完成に向けて直す。**再設計**は Voice を作り直す対象で、今の実装は残す。**開発保留**は画面が無いか、後の段階まで着手しない。

### README・設定反映文書との差

起点の版（`90e825bc`）の [README](../README.md) と現行 GPUI を照合した。README の説明はこの結果に合わせて更新。

| README の文 | 現行の画面と処理 |
| --- | --- |
| ノイズ低減と内蔵ボイスチェーンはホーム、外部 VST は VST のページ | 声のホームは声の通り道を出す。ノイズと声の調整は音づくり。音楽ではその子を出さない。VST のページは共通 |
| 遅延などの数値は外観の設定 | 外観は言語とテーマ。数値は設定のシステム（診断のジッタ・グリッチ、畳んだ配信ミックス診断のフレーム数）。true-peak の先読みサンプルは音づくりのピーク |
| LUFS・true peak をもとにゲインを提案・適用・復元 | `src-gpui` に自動ゲインとラウドネスの参照は無い。処理は `crates/vst-host` の `audio_engine`（`auto_gain`、`loudness`）。画面からは行えない |
| ボイスチェックや原音比較で調整前後を聞く | 原音比較は全ページ右列の VST バイパス（`SetBypass`）。ボタン名は「VSTを外して比較」に固定し、音楽で比較中は下の文で VST を一時オフにして原音と比較中であることとピーク保護の設定が変わらないことを示す。停止中と本番ロック中は比較を始められない。解除はいつでもできる。ボイスチェックは声の音づくりだけ。解析と候補の比較は未実装 |
| ラックを保存し、プリセットや用途別テンプレートから呼ぶ | プリセットはある。VST 画面の注釈は、テンプレートはまだこの画面に無い、と書く。接続、ラック、音量・ミュート・ピーク保護、プリセットは用途ごとに分ける（`workspaces/music` と `workspaces/voice`）。共通の `gpui_usage_devices.json` は接続候補の履歴 |
| 自動起動・更新 | Windows へのアプリ自動起動と更新の操作は、現行の GPUI の設定画面にない。音楽鑑賞の「一般」には、起動時に音声を始める「起動時に自動で開始」（はじめ OFF、`gpui_autostart.json`）がある。配布形式の案内と区別する |
| ホットキーでミュート・原音比較・出力ゲイン | `shortcuts.json` の操作はミュート、バイパス、ノイズ、ゲイン上下、プリセット。専用の Stream Deck 同期は README のとおり画面に無い |

[設定の反映・保存ルール](SETTINGS_APPLY_RULES.md) は、冒頭で規則を GPUI にも当てはめると書き、文中の `src/` は 2026-11-28 に除いた Tauri 版だと断っている。3節は 2026-11-09、HEAD `492213424d90e1f4006377a899015c2650028e95` の調査で、確認場所の `src/components/features/AudioSettings/*.tsx` は今のツリーに無い。

現行の適用との差は次のとおり。

- 3節は、音楽鑑賞では配信用 true-peak が OFF のあいだ区画を出さない、と書く。現行の `sound.rs` もこれに合わせており、音楽鑑賞では true-peak が ON で保存されているときだけ解除用に出す。音楽で隠すのはノイズ、声を整える、モード、ボイスチェック（`view.rs` の `sound_parts`）。
- 3節は、音量の保護の数値は適用するまで反映されない、と書く。現行はスライダーの変更で `PreviewPeakLimits` をエンジンへ送り、離したときに `SetPeakLimits` を送る（`view.rs`、`limiter.rs`）。
- 設定の子は外観、OBS、ショートカット、システム、ヘルプ。3節の高度な処理設定の画面はこの子に無い。`EngineTuningConfig` は `crates/vst-host/src/audio.rs` にある。
- 6節の実 Tauri での確認は、Tauri の画面が無い今の版の手順には使えない。

今の画面で読める反映は次のとおり。即時なのは、音づくりのノイズ・声・残響・ディエッサー、VST の ON/OFF・並び・音量、右列の入出力音量・ミュート・バイパス、言語とテーマ。接続の機器・周波数・バッファは開始か再起動で、失敗時は元の接続へ戻す試みがある（`Restart`）。分離出力、プリセット、ホットキー、ミックス後 VST の保存と復元、OBS のシーンは明示の操作。入出力音量とピークをアプリ再起動後に戻すファイルは、下表の保存欄。

### 機能

試験の列は `crates/auralyn-ui-model/src/` と `src-gpui` の単体試験、および中核の置き場所。合格は実機と聴感を含まない。

| 機能 | 分類 | 判断 | 画面と処理 | 保存 | 試験 | 制約・未確認 |
| --- | --- | --- | --- | --- | --- | --- |
| 右列の音量・メーター・緊急ミュート | 共通 | 継続利用 | 全ページ `view/safety.rs`。`SetInputGain`、`SetOutputGain`、ミュート。音楽の入力見出しは再生元 | 用途別の `gpui_levels.json`。開始前に入出力音量とミュートを送る | `meter.rs`、`session.rs`、`preparation.rs`。中核 `audio_engine/core/meter.rs` | ミュートは切替で解除しない。停止中の表示・解除操作は[実機確認済み](verification/listening-foundation.md) |
| 聴き比べ | 共通 | 継続利用 | 右列の比較は VST だけを外す。ボタン名は固定し、音楽で比較中は下の文で VST 一時オフとピーク保護の設定が変わらないことを示す。ホットキーは `BypassToggle` ほか | 実行時。設定ファイルは未検出 | `session.rs` の `compare_blocker`、`shortcuts.rs` | 停止中とロック中は比較の開始のみ不可。遅延を揃えた比較は未実装（開発保留） |
| 遅延の数値 | 共通 | 改善 | 設定のシステム。true-peak の先読みサンプルは音づくりのピーク | 表示のみ | `diagnostics.rs`。中核の計測は `audio_engine` | 経路全体の遅延をミリ秒で出す画面は未確認。実測は未実施 |
| 自動ゲイン | 声 | 開発保留 | GPUI に入口なし。エンジンは `auto_gain` と `loudness` | 画面の保存なし。エンジン内の履歴の寿命は未確認 | `audio_engine/core/auto_gain_commands.rs` ほか。ui-model には無い | README の提案・適用・復元は画面からできない。呼び出しを見るまで残す |
| ホームと初回 | 音楽・声 | 改善 | 保存が無い初回は `setup.rs` だけ（「音楽を聴く」が先頭。選ぶとその場で使い道が替わる。WASAPI を勧め、ASIO は接続へ）。音楽は多層のオーロラと波形の舞台（相対的な強弱、停止後約 1.8 秒の余韻、舞台の「演出」）、再生元の案内、プリセットの1押し切替・「直前に戻す」・「保存・管理」。声は流れ、声の通り道、接続の確認 | 演出の ON/OFF は共通の `gpui_visuals.json`。音楽の起動時自動開始は共通の `gpui_autostart.json`（はじめ OFF）。ほかは各行の保存に従う | `flow.rs`、`music.rs`、`home.rs`、`setup.rs`、`visuals_file.rs`、`autostart_file.rs` | Listening の3画面と舞台は GPUI に入れた。実音声・聴感は未実施。初回設定は日英で実機確認 |
| 接続と前回の機器 | 共通 | 改善 | `connect.rs`。開始と再起動。ASIO は入力ペアと、音が来ているペアの案内。音楽鑑賞の接続では「入力の使い道」を出さず、「配信・通話に切り替える」で替える | 用途別の `last_audio_config.json`。共通の `gpui_usage_devices.json` は接続候補の履歴 | `connect.rs`、`setup.rs`、`channel_signal.rs`、`usage_file.rs`。中核 `audio_engine/devices.rs`、`channel_scan.rs` | 二重再生、終了後の機器、聴感は未確認。アプリ入力は原音の出力先を選ぶ。別の出力先で原音のミュートが必要。`process_capture/sessions.rs` と `process_capture/mod.rs` が開始前と稼働中に確認する |
| 分離出力 | 声 | 継続利用 | 接続の `live.rs`。下書きを確認して `LiveOutput` | `live_output.json` | `live_output.rs`。中核 `audio_engine/live_output.rs` | 自分用の歌・雑談の値はこの画面で変えない。受け側への到達は未確認 |
| 接続の確認 | 声 | 継続利用 | ホーム `prep.rs`。音楽のホームには出さない | `gpui_preparation.json`（場所、入力の種類、送り先）。確認の成否はこのセッションだけ | `preparation.rs`、`prep_file.rs`、`diagnostics.rs` | 実音声の手順は未実施 |
| 音づくり | 声 | 再設計 | 音づくり。操作のたびにエンジンへ送り、受理した結果で描く。測定は3秒、中止、採用。その子を離れると測定を止める | `gpui_sound.json`（声だけ。ノイズ、声、歌、残響、ディエッサー） | `sound.rs`、`measurement.rs`、`chain.rs`、`engine/sound.rs` | 音楽入力は `output.rs` がノイズ、声のチェーン、残響をスキップする。画面もその子を出さない。ラックは用途別 |
| ピーク保護と true-peak | 共通。true-peak は配信向け | 改善 | 声は音づくりのピーク。音楽鑑賞はエフェクトの大きな音を抑える。音楽の説明は配信用の出力に触れず、true-peak は ON で保存されているときだけ解除用に出す。ON/OFF は即時。数値はドラッグ中もエンジンへ送り、離して確定する。ロック中は無効 | 用途別の `gpui_levels.json`。確定した設定を開始前に復元 | `peak.rs`。中核 `peak_protection`、`true_peak_limiter` | 音楽での実音聴感は未確認 |
| プリセット | 用途別。歌と雑談の役目は声 | 改善 | 声は音づくり、音楽鑑賞はエフェクトで保存、上書き、改名、複製、並べ替え、書き出し、削除（行の中で確認）。音楽のホームは、かかっている名前、1押しで切り替わるプリセットのボタン、「直前に戻す」、「保存・管理」（エフェクトのプリセットへ）を出す。プリセットが無くてもこの欄は出る | `gpui_presets.json`（並びと歌・雑談の名前）と `presets/` | `profile.rs`、`preset_file.rs`、`engine/profile.rs` | テンプレートの画面は無い（開発保留）。複製は10個の上限ではできない。モジュール注釈の対象は VST、ノイズ低減、声の処理。ファイルの全フィールドは未展開 |
| VST | 共通 | 継続利用 | VST のページと、ホームの短い一覧。追加、削除、並べ替え、ON/OFF、音量、ミュート、編集。候補はお気に入り、最近（8件）、詳細。★／☆ は並びの行で付け外しし、候補の先頭に ★ 付きで残る。スキャン失敗は1件ずつ再試行。編集画面が開けないときは「このVSTをOFFにする」と「VSTの画面へ」。欠けた VST がある開始は「欠けたVSTを除いて開始」で、保存した並びは残す | `gpui_rack.json`（起動・切替前に形式を確認し、破損時は上書きせず中止）。追加フォルダは `gpui_scan_folders.json`。最近は `gpui_recent_plugins.json`。お気に入りは使い道共通の `gpui_favorite_plugins.json` | `rack.rs`、`scan_folders.rs`、`recovery.rs`、`engine/slots.rs`。中核 `vst_host/` | 音楽入力でもラック処理は、声向け処理を飛ばす分岐の外にある。VST2 と MIDI は README が対象外と書く。設定を開けないときは「壊れたファイルを退避して続ける」で `.bad` へ退ける。音声が途切れたあとは「同じ設定で再開」 |
| 配信ミックス | 声 | 継続利用 | ホーム `mix.rs`。声に、機器かアプリの音を混ぜて配信用の出力へ送る。音楽では使っているときだけ出す | `mixing.json` | `mix.rs`、`engine/mix.rs`。中核 `audio_engine/mixing/` | アプリ一覧は接続のアプリ入力と共有。再設計は後の候補で、今は残す。実ミックスは未確認 |
| ミックス後の VST | 声 | 継続利用 | ホーム `post_mix.rs`。追加、削除、並べ替え、有効化は止めてから。ON/OFF、ミュート、音量、編集は動かしたまま。見た世代と違えばホストが断る | `post-mix.json`。起動後は保存した VST の復元。読めない保存は復旧で脇へ退ける | `post_mix.rs`、`engine/post_mix.rs`。中核 `audio/post_mix.rs` | 拡張は後の候補。音楽ではミックスを使っているときだけ、同じ条件で出る |
| ボイスチェック | 声 | 改善 | 音づくり。最大10秒録り、加工前と加工後を WAV にし、配信に乗らない出力で聴く。失敗理由を残す | 利用者が WAV を書く。録音状態の設定ファイルはモジュールに無い | `voice_check.rs`。中核 `audio_engine/voice_check.rs` | 解析と候補の比較は無い。録音試聴の音量補正（`voice_check_preview.rs`）とは条件が違う。実録音は未実施 |
| OBS とシーン | 声 | 継続利用 | 設定の OBS。接続と、シーンに応じた切り替え | `gpui_scene_routing.json`。資格情報は `obs-credentials.dpapi` | `obs.rs`、`obs_timing.rs`、`scene_routing.rs`、`scene_file.rs`。中核 `obs.rs` | 接続の成功と、受け側への到達は別。実 OBS は未確認 |
| ホットキーとトレイ | 共通 | 継続利用 | 声は設定のショートカットとシステム、音楽鑑賞のトレイの状態は設定の一般。キー取得中の Esc は取得の中止。窓の閉じる操作はトレイへ隠し、音は止めない | `shortcuts.json` | `shortcuts.rs`、`desktop.rs` | OS への登録失敗は実機未確認。専用の Stream Deck は開発保留 |
| 外観・言語・使い方 | 共通 | 継続利用 | 声は設定の外観と、左のレールのヘルプ。音楽鑑賞は設定の一般（オーロラと波形の演出の ON/OFF も）と、左のレールのヘルプ。同じ切り替えはホームの舞台の「演出」でもできる | `gpui_theme.json`。`gpui_locale.json`（無ければ `display-locale.json` を読むだけ。そこへは書かない）。演出は共通の `gpui_visuals.json` | `theme_file.rs`、`locale_file.rs`、`visuals_file.rs`、`docs.rs`、`i18n.rs` | 日英・狭い窓は初回設定と接続を中心に確認。読み上げは未実施 |

用途別のファイルは `workspaces/music` と `workspaces/voice` に置く。共通の `gpui_usage_devices.json` は接続候補の履歴。起動時の音声の自動開始は共通の `gpui_autostart.json`（はじめ OFF）。窓の位置・大きさ・最大化は共通の `gpui_window.json` に、終了の直前に書く。用途変更後は停止している。起動直後は、音楽鑑賞で自動開始を入れ、前回の機器が使えるときだけ始まる。[保存と復元](features/presets.md)を参照。

未確認は、実機と実音声、聴感、長時間、実音声を伴う再起動後の音量とピーク、自動ゲインの履歴の寿命、プリセットの全フィールド、OBS と配信先への到達。

## 実機が必要な境界

規則の試験とクラウドの型検査は、描画・フォーカス・狭い窓・日英・実音声を証明しない。画面は Windows の実機で [src-gpui/README.md](../src-gpui/README.md) の手順で確かめ、実機・聴感・ASIO/WASAPI・長時間運転は [TESTING](TESTING.md) の該当手順を使う。
音声開始・既定機器・OBSの設定変更を通常の検証CLIへ混ぜない。
