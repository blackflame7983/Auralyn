# GPUI の知見

GPUI で画面を書くときに、`src-gpui/`（右の列の試作から始めた GPUI 版）で確かめた書き方と落とし穴。
理由つきの決定は [decisions.md](decisions.md)、合否の証拠は [gpui-prototype-checklist.md](../plans/gpui-prototype-checklist.md) にある。
ここに書いた内容も、使う版（`AGENTS.md` の基準）が変わったら依存クレートのソースで確かめ直す。

## 版

- GPUI Kit 0.11.0。中身は `gpui-pre` 0.3.14 と `gpui-component` 0.11.0（`src-gpui/Cargo.lock`）。
- Zed 本体の `gpui` や、ほかの版の `gpui-component` の API とは名前と引数が違うことがある。例や記憶ではなく、`~/.cargo/registry/src/` にある上の版のソースで確かめる。

## 書き方

| 場面 | 書き方 | 場所 |
| :--- | :--- | :--- |
| 描画の周期 | 16ms の周期を1つだけ `cx.spawn_in` で持ち、全メーターで共有する。変化があったときだけ `cx.notify()` | `view.rs` の `tick` |
| 音声エンジン | `AudioHost` の命令は応答を待つので、画面のスレッドで呼ばない。専用のスレッドで受付順に実行し、続けて届いた音量は最後の値だけを送る | `engine/mod.rs` |
| メーターの値 | 届くたびに画面へ送らず、最新の値を置く。画面が周期で読む。短いピークを落とさない値（各段が下げた量・発声）は、画面が読む（`LevelSlot::take`）までのぶんを重ねる | `engine/events.rs`、`view.rs` の `tick`、`view/safety.rs` |
| 色 | 値を書かず、`auralyn_core::design::tokens()` から名前で取り、`rgb(..)` で `Hsla` にする。使う名前は試験で確かめる | `color.rs` |
| 振る舞いの規則 | 平滑化・保持・判定のような規則は GPUI に依存しないクレートに置き、時刻を引数で受けて試験する | `crates/auralyn-ui-model/` |
| スライダー | `part::Level` で持ち、`cx.subscribe(level.state(), ..)` で `SliderEvent::Change` と `Release` を受ける。届いた値は `Level::sync` で入れる（動かしている間は入れない） | `part.rs` の `Level`、`view.rs` の `new` |
| スライダーの塗り・目印 | 部品は左端から塗るだけ。`.bg(transparent)` で溝と塗りを消し（つまみの外周も消えるので `.text_color` でつまみを塗る）、同じ幅の層を下に敷いて溝・塗り・目印を描く。つまみの中心は値の割合の位置にある | `part::slider` |
| 読み上げ | 操作する要素に `.id(..)` と `.role(Role::..)` を付ける。ナレーターでの合格は AccessKit（UIA）による | `view.rs` |
| トレイとホットキー | `tray-icon` と `global-hotkey` は GPUI の主スレッドで作り、周期の中で `poll` する。登録の失敗は画面とログに出す | `desktop.rs` |
| 窓をトレイへ隠す | GPUI に窓を隠す手段が無い（`App::hide` は Windows では何もしない）。`window.on_window_should_close` で false を返して閉じるのを止め、`window.window_handle()`（`raw-window-handle`）の HWND に Win32 の `ShowWindow(SW_HIDE)`。出すときは `SW_SHOW` のあと `activate_window` | `desktop.rs` の `set_shown`、`view.rs` の `new` |
| 自前の描画 | `canvas(prepaint, paint)` の paint で `PathBuilder::fill()`／`stroke(px(..))` に `add_polygon` で点を渡し、`window.paint_path`。はみ出しは `with_content_mask` で切る。塗りには `linear_gradient` の `Background` も渡せ、グラデーションはパスの外接矩形に掛かる（2色まで） | `home.rs` の `paint_wave` |
| 動きを減らす設定 | `cx.reduce_motion()`（`App`）を渡し、時間の流れの描画を止めて今の値だけにする。Windows の設定は gpui-base が起動時に読み、tick が1秒ごとに `apply_system_reduce_motion` で読み直す（下の落とし穴） | `view.rs` の `tick`、`auralyn-ui-model` の `flow` |
| 領域の幅で余白を変える | `container_query` のコールバックが、割り当てられた大きさを受けて中身を作る。中身は配置のあとに別の根として組まれ、入れ物の大きさに影響しないので、縦に送る領域ごと中に入れる。窓の幅は読まない | `part::page` |
| 日本語入力 | GPUI Kit の `Input` / `InputState` を使う。自前の文字入力は作らない | `view.rs` |

## 落とし穴

- **`SliderState` は動かしている最中かを外に出さない（gpui-base 0.11.0）。** 動かしている間に `set_value` すると、つまみが届いた値へ飛ぶ。動かしている途中のつまみは自分で持つ（`part::Level`、決まりは `auralyn_ui_model::slider::Gesture`）。ドラッグが続いているか（`cx.has_active_drag()`、窓のどこで離しても終わる）も合わせて見る。`Release` は、前の描画で使える状態で描いたスライダーにしか届かない（`on_mouse_up`・`on_mouse_up_out` は使えるときだけ付き、描いた枠でだけ聞く）。画面を移るときだけでなく、同じ画面で区画を畳む・表示が替わるときも来ないので、描いたかで決める（`part::begin_pass`）。届かなかった操作を終えるには `SliderState::handle_release`（`pub` だが `#[doc(hidden)]`）を呼ぶ。押されている印（`dragging`）が立っているときだけ `Release` を出して印を下ろすので、2回出ない。印を下ろさずに `cx.emit(Release)` すると、戻ったあとマウスを離したときに（`on_mouse_up_out`）もう1回出る。合わせて `App::stop_active_drag` でドラッグも終える。終えないと、押したまま戻ったときに同じドラッグの `on_drag_move` が `update_value_by_position` で印を立て直し、離して2回目の `Release` が出る。`handle_release` が出す `Release` は effect として積まれ、今の処理（`on_click` など）が戻ったあとで購読へ届く（gpui-pre 0.3.14 の `flush_effects`、先に積んだ順）。購読が送る確定より後に送りたい命令は `cx.defer` で積む（`post_mix.rs` の保存のボタン）。キー・支援技術の操作（`step_thumb`）は `Change` のすぐあとに `Release` を出し、押されている印には触れない。`cx.has_active_drag()` は、最初の押下（まだドラッグでない）や、ほかのつまみのドラッグとキーの操作を見分けない。タッチのドラッグ（`touch_drag`）は外から終えられないが、gpui-pre-windows 0.3.14 はタッチを `PlatformInput::Touch` で送らない。
- **押せる行の中の `Button`・`Switch` を押すと、行のクリックも起きる（gpui-component 0.11.0、無効のときを除く）。** 中の部品を包む要素で `on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())` する（`part::Card` の見出し）。
- **`with_animation` の `id` を替えると、中の `Button` のフォーカスも消える（gpui-pre 0.3.14・gpui-component 0.11.0、ソースで確かめた）。** `Button` のフォーカスは `use_keyed_state` が親の `id` を連ねた鍵で持つので、親の `AnimationElement` の `id` が替わると別の部品になる。切り替えるたびに出し直す `part::fade` の中へ、その切り替えを選ぶタブを置かない（音楽鑑賞の設定のタブは外に置く）。
- **`.focusable()` の要素のフォーカスは、その要素を描いている間だけ残る（0.3.14）。** 描かない間に別の要素へ替えると消え、あとで戻しても別のフォーカスになる。替えたあとフォーカスを戻す要素は、自分で持つ `FocusHandle` を `track_focus` する（`part::Level` の値のボタン）。

- **閉じるときの「ウィンドウ ハンドルが無効です」（0.3.14、Windows）。** `WindowsWindow` の `Drop` は `ShowWindowAsync(SW_HIDE)` のあと、`RevokeDragDrop` と `DestroyWindow` を executor で後から呼ぶ。窓がもう壊れているとこれらが失敗し、`log_err` がモジュール名の無い ERROR（0x80070578・0x80040102 = `DRAGDROP_E_INVALIDHWND`）を出す。終了そのものは正常で、アプリ側で消す手段は無い。

- **窓が見えているかを知る API がない（0.3.14）。** トレイへ隠すのはアプリ自身（`set_shown`）なので、その印でメーターを止めている（DESIGN.md 10.6）。最小化と、ほかの窓に覆われたときは分からず、計算を続ける。
- **`[patch.crates-io]` はワークスペースの根でしか効かない。** `cpal` の差し替えは直下の `Cargo.toml` にある。`third_party` はワークスペースから外している（入れると差し替えた依存の開発用依存まで解決される）。
- **フォルダ型の `.vst3` はそのまま渡せない。** スキャナーの `resolve_binary` で中の実体を探す。
- **エンジンとスキャナーは exe と同じフォルダーだけを探す。** 直下の `cargo build` が `auralyn-gpui.exe`・`audio_engine.exe`・`plugin_scanner.exe` を同じ `target\debug` に作る。`-p auralyn-gpui` だけのビルドではエンジンが古いまま残る。
- **ビルド領域が大きい。** GPUI 一式（debug と release）で約 20 GB（2026-11-25）。領域は直下の `target` 1つにする。
- **狭い窓では、状態が変わって文が増えると下が切れる。** 長い説明は読み上げの説明へ回し、見える文は短くする。
- **`gpui-component` の部品の既定はライト（`ThemeMode::Light`）。** 画面の地を暗く塗っても、ボタン・入力欄はライトの色のまま描かれる。`ghost` のボタンは暗い地に暗い文字になり、マウスを当てるまで見えなかった（2026-11-25）。`gpui_kit::init` の直後に `Theme::change(ThemeMode::Dark, None, cx)` を呼ぶ。地の色とテーマのモードは同じものから決める。
- **`ghost` のボタンは枠も地もなく、暗い地では文字だけに見える。** マウスを当てるまでボタンと分からなかった（2026-11-25）。押せることを見せたい操作は `outline` 以上にする。
- **`gpui_kit::assets::Assets` には Lucide の一部しか入っていない（0.11.0）。** `IconName` には全部の名前があるが、既定の組（`default-icons.txt`）に無いアイコン（`House`・`Cable` など）は、`Assets` だけでは何も描かれない。`icon_assets!` で使うものだけを足し、`Assets` と合わせた `AssetSource` を渡す（`src-gpui/src/assets.rs`）。全部入りの `AllAssets` は実行ファイルが大きくなる。
- **動きを減らす設定は gpui-base が読むが、Windows では変更を追わない（gpui-base 0.11.0）。** `gpui_kit::init` から `gpui_base::init` が `apply_system_reduce_motion` を呼び、`SPI_GETCLIENTAREAANIMATION` を `cx.set_reduce_motion` に渡す（gpui-pre 0.3.14 は自分では読まない）。Windows と macOS の `follow` は何もしないので、起動中の変更は自分で呼び直す（`view.rs` の tick、1秒ごと。値が変わったときだけ窓を描き直す）。アプリが `cx.set_reduce_motion` を直接呼ぶと、gpui-base は自分が書いた値と違う値をアプリの選択とみなし、以後追わない。印が立つと `with_animation` は描くたびにそれを読み、1回きりの動きは最後の状態、繰り返す動きは始まりの状態で描く（`part::pulse` は始まりを不透明度 1 にずらす）。gpui-base の `transition`（`transition_with_status`）と `Presence` は行き先の値を `Finished` で返し、`.loading()` の回る印も止まる。`MotionReveal` は渡された割合で切り取るだけで、設定を自分では読まない。設定を守るのは割合を作る側で、`part::Unfold` は `transition_with_status` が行き先を返すので、すぐ開く・閉じる（2026-12-03、#989）。
- **タイトルバーの明暗は、GPUI が OS の明暗で塗る。** 窓を作るときと、Windows の明暗が変わったとき（`WM_SETTINGCHANGE` の `ImmersiveColorSet`、外観の知らせを呼んだ**あと**）に `DWMWA_USE_IMMERSIVE_DARK_MODE` を書く。テーマに合わせるには `MainView::new`・テーマの変更・`observe_window_appearance` の `on_next_frame` で書き直す（知らせの中で書いても上書きされる）。
- **出し入れする部品で行の高さが変わる。** 条件で出すボタン（`xsmall` は 20px）は文字の行（`text_xs` は約 16px）より高く、出たときだけ行が伸びて下がずれる。行の高さを `h_5()` などで固定するか、同じ大きさの場所を常に取る（2026-11-28、右列の 100% 戻し）。
- **行全体を押せる枠や札は、`div` に `id`・`role(Role::Button)`・`focusable()`・`tab_stop(true)`・`on_click` を付ける。** gpui-pre 0.3.14 は、フォーカスした要素で Enter・Space を離すとクリックにする（`div.rs` の `KeyboardClickEvent`）。中に `Button` を入れると押す所が二重になるので、印は `Icon` にする。`aria_label` を付けると中の文は読まれないので、見えている値は `aria_description` に入れる（2026-11-28、「音質・遅延」の行と `part::alert_pill`）。
- **並びを変えずに枠を出すには、内側の影を使う（gpui-pre 0.3.14）。** `BoxShadow` の `inset: true`・ぼかし 0・`spread_radius: 2px` は、縁の内側だけを塗る。外側の影は要素の中まで塗るので、地が透ける部品では中が塗りつぶされる。`focus_visible` の `shadow` は元の影を丸ごと置き換えるので、残す影も一緒に渡す（`part::focus_ring`、2026-12-23、#1071）。`focus_visible` は最後の入力がキーのときだけ効き、マウスが動くと消える（gpui-component の部品の輪は消えない）。
- **フォーカスが移っても、`overflow_y_scroll` の領域は送られない（gpui-pre 0.3.14）。** `FocusHandle` から部品の位置を取る口も無い。下に隠れた部品へ Tab で移ると、画面には何も起きない（2026-12-23、設定の接続、窓 900px で確かめた）。位置は、並びの箱を中の部品のまま返す自前の `Element` で包み、prepaint で `set_focus_handle` した入れ物と `bounds` を控え、1枚描き終えた `on_next_frame` で `contains_focused` を引くと分かる。`Div` の `track_focus` と違い、押しても入れ物へフォーカスは移らず、読み上げの節も増えない（`control::Revealed`・`control::follow_focus`、2026-12-24、#1093）。
- **`overflow_y_scrollbar()` の送り位置は外から読めない（gpui-component 0.11.0）。** `Scrollable` は `ScrollHandle` を自分の id の keyed state に持つ。続きの印のように位置で描き分けるときは、画面が `ScrollHandle` を持ち、`track_scroll` した領域と同じ親に `vertical_scrollbar(&handle)` を付ける（`part::scroll_y`）。ホイールとつまみのドラッグでは gpui-pre が今の画面へ `notify` する。窓の大きさや中身だけが変わったときは知らせが来ないので、`canvas` の prepaint で配置後の値と比べ、食い違えば `on_next_frame` で `refresh` する。`overflow_y_scroll` だけでは横のスワイプが縦の送りになるので `restrict_scroll_to_axis` を付ける（2026-11-29、#1001）。
- **フォーカスが無いとき、キーは窓の根（gpui-component の `Root`）にしか届かない（gpui-pre 0.3.14）。** `focus_node_id_in_rendered_frame` はフォーカスが無い・消えた部品にあるとき根の節を使うので、画面の `key_context`・`on_action` は経路に入らない。画面全体のキーは範囲 `None` で結び、`cx.on_action` でアプリ全体に受ける（`shell::bind_keys`・`MainView::handle_keys`、2026-11-29、#985）。ただし範囲 `None` の割り当ては深さが最大の扱いで、部品の範囲つきの割り当て（Input・Select・Popover・Dialog の Esc）より先に試され、受け手が伝播を止めるので部品のキーを奪う（`keymap.rs` の `binding_enabled`）。部品が使うキーは範囲 `None` で結ばない。
- **ドラッグ中の見た目は、窓の根として別に描かれる（gpui-pre 0.3.14）。** `on_drag` が返す画面は `prepaint_as_root` で描かれ、gpui-component の `Root` が付ける文字色と書体を受け継がない（黒字・既定の書体になり、暗いテーマで読めない）。`text_color` と `font_family` を自分で付ける（`vst::Dragged`、2026-11-29、#987）。落とし先の `drag_over` の見た目と `on_drop` は、`can_drop` が偽なら効かない。
- **gpui-base の `MotionReveal` は、測った高さを自分の要素の状態にしか持たない（gpui-base 0.11.0）。** 中身は prepaint で `layout_as_root` で測り、次の描画の配置で使う。測った高さが無いうちは、割合が 0 より大きいと子の無い自動の高さ（0）で並べる。要素の状態は1枚描かれないと捨てられ（gpui-pre 0.3.14 の `Frame::finish`）、外から高さを渡す口も無い。止まっている間を同じ id の普通の `div` にすると、閉じ始めの1枚目が高さ 0 に落ちて下の区画が跳ねた。止まっている間も `MotionReveal` にすると、中身の高さが変わるたびに1枚遅れて切り取り、初めて描く開いた区画も1枚だけ高さ 0 になる。`part::Unfold` では `MotionReveal` を使わず、`on_children_prepainted` で中身の自然な高さを描くたびに測って keyed state に持ち、動いている間だけ block の入れ物を「高さ × 割合」と `overflow_hidden` にする。割合は `transition_with_status` で作る（開くと閉じるで時間を変えられ、途中で向きを変えると今の値から戻る。初めて読んだときは行き先をそのまま取る）。閉じ終えたら `Empty` にする（2026-12-03）。
- **描いている部品を Tab の順から外す口が無い（gpui-pre 0.3.14）。** tab stop は `Div` の paint で入る。`visibility: hidden` は中身を描かず tab stop も入れないが、読み上げの節は prepaint で作るので残る。閉じていく `part::Unfold` の中身は、閉じる間だけ入れ物に `track_focus` を付け、`contains_focused`（前の1枚の dispatch tree で見る）で中のフォーカスを見つけたら見出しの行（`Fold` が持つ handle）へ戻す。止まっている間の入れ物には付けない（空いた所を押すとフォーカスが移り、読み上げに Focus の操作を持つ節が増える）ので、閉じ始めは2枚目で戻り、動きを減らす設定ですぐ閉じたときは戻せない。描いている間の `window.focus` は描き直しを頼まない（`refresh` は描画中は何もしない）ので、`request_animation_frame` を足す（2026-12-03）。
- **出入りは gpui-base の `Presence` で作る（gpui-base 0.11.0）。** 最初に描くときから入りの動きをし、`should_render()` が偽になるまで描く。消える間に描く中身は自分で覚える（`view::Banner` は直前のお知らせを keyed state に1つ持つ。時計は持たない）。消える間の面は見た目だけにし、`block_mouse_except_scroll`・ボタン・`Role::Alert` を外す（`view::message_banner` の `live`）。子に渡した `String`・`SharedString` は読み上げの節を作らない（`a11y_role` を持つのは `Text`）ので、表示中は本文を `aria_label` で Alert の名前にする（gpui-pre 0.3.14）。
- **`on_children_prepainted` は `Div` にしかない（gpui-pre 0.3.14）。** `.id(..)` で `Stateful<Div>` にする前に呼ぶ。子の配置後の箱を受け取れるので、測って keyed state に入れ、次の描画で置く（`part::Segment` の滑る印。値が変わったら `request_animation_frame`）。
- **`Button` に付けた見た目は、選んだ・使えない状態の中でも最後に重ねられる（gpui-component 0.11.0）。** `.bg(..)` は選んだボタンの地も上書きする。ホバー・押した見た目は別の層なので残る。`border_corners` は crate の外から呼べないので、つながった列の角は `rounded_*_none()`、隣と重なる線は `border_l_0()` で消す。枠線のボタンの地は `theme.input_background()`、選んだ地は `theme.input.mix_oklab(theme.transparent, 0.7)`（`part::Segment`）。
- **`drag_over` は運んでいる値を受け取るが、`group_drag_over` は受け取らない（gpui-pre 0.3.14）。** `drag_over` の見た目は描くときだけ足され、配置には効かない。重ねた空の箱の縁の太さを変えても、枠の中身は動かない（`vst::drop_target` の差し込む線）。運んでいる値は持ち上げたときのままなので、位置は今の並びから ID で引き直す（`rack::drops_below`）。
- **文の最小の幅は、折り返さない1行の幅になる（gpui-pre 0.3.14 の `text.rs`）。** 文を測る関数は、幅が決まっているとき（`Definite`）だけ折り返し、最小・最大の内容の幅（`MinContent`・`MaxContent`）では1行で測る。flex の子の自動の最小幅は内容の最小幅なので、文を持つ子は全文の幅より縮まない。`min_w_0()` を付けると縮むが、`overflow_hidden` の無い中身は外へはみ出して隣と重なる（`part::Card` の見出しの ⓘ が要約に重なった、2026-12-03）。縮めてよい物（要約）だけに `min_w_0`・`truncate` を付け、縮めない物（見出し・項目名）は `flex_none` か最小の幅を持たせて、足りなければ `flex_wrap` で次の行へ回す。日本語は文字の間のどこでも折り返せるので、段の名前のように語の途中で切りたくない短い文も同じ扱いにする。
- **`Button` の中の文字は折り返さない（gpui-component 0.11.0）。** 中身の行に `whitespace_nowrap` が付き、子に受け継がれる。段の名前のように折り返したい文は、その要素に `whitespace_normal()` と `line_clamp(n)` を付ける（`home::voice_path`、2026-12-03）。日本語は字の間のどこでも折り返せるので、段の名前のような短い日本語は折り返させず、ボタンに `min_w_0` を付けずに名前の幅を最小にする（900px の窓で「大きな音を抑える」が語の途中で2行に割れた、2026-12-03）。
- **部品の `theme.input` は、入力欄・枠線のボタン・チェックボックスの縁と、暗いテーマの欄の地（30%）に使われる（gpui-component 0.11.0）。** 面の枠（`theme.border`）と同じ色を渡すと、枠を薄くしたときに押せる物の輪郭も消える。`color::control_border` を渡す（2026-12-03）。
- **`flex_wrap_reverse()` では `items_start()` が行の下端になる（gpui-pre 0.3.14 の taffy 0.15.1）。** 折り返しを逆にすると交差軸の flex-start と flex-end が入れ替わる。上端でそろえるには、`style().align_items = Some(AlignItems::Start)`（論理の上端）を書く。並びを変えずに、折り返した2つ目を1つ目の上に積める（`part::beside`。taffy で幅ごとの位置を確かめた、2026-12-03）。
- **重ねた要素の下にもマウスが届く（gpui-pre 0.3.14）。** `absolute` で上に重ねた面は、地を塗っても下の要素の当たり判定を隠さない（押すと下のボタンも押され、下にもホバーが付く）。重ねた面そのものに `block_mouse_except_scroll()` を付け、ホイールだけ下へ通す。止まるのはマウスだけで、Tab のフォーカスは下の部品へ移り、キーでは押せる。面を包む全幅の入れ物には付けない（横の空いた所まで下を押せなくなる）（`view::message_banner`、2026-12-03）。
- **絞り込みのある選ぶ欄（`searchable(true)` の `Select`）を開き、中の欄で Tab を押すと、レールの先頭（ホーム）へ移る（gpui-component 0.11.0・gpui-base 0.11.0・gpui-pre 0.3.14）。** 開いた一覧は `deferred` で描かれるので、中の絞り込みの欄の tab stop は1枚の最後に入る（`TabStopMap` は同じ道筋なら入れた順に並べる）。1行の `Input` は Tab（`IndentInline`）を処理せずに伝え、gpui-base の `Root` の `Tab` が `focus_next` を呼ぶ。最後の stop の次は先頭へ巡るので、窓で最初に描くレールの「ホーム」へ行く。一覧は focus trap を持たない。アプリで直すには、選ぶ欄を包む要素で Tab を横取りし、欄へフォーカスを戻して一覧を閉じてから次へ送ることになり、部品の中の動き（閉じる時機・選び途中の値）に頼るので入れていない（2026-12-03 の実機で、VST の検索・追加（`vst::new_catalog`）で見た。同じ作りの接続の機器の欄（`connect::devices`）は未確認）。
- **`SelectState` を `searchable(true)` にするなら、項目は `SearchableVec` に入れる（gpui-component 0.11.0）。** 絞り込み中の `selected_index` は絞り込んだ並びの位置なので、位置で値を引く欄には使わず、`selected_value`（名前）で引く欄だけにする（`connect::Devices`、#990）。
- **`use gpui_kit::*` を持つモジュールの試験で `use super::*` すると、`#[test]` が gpui の試験の属性になる（gpui-pre 0.3.14 は `gpui_macros::test` を `pub use` している）。** 標準の `#[test]` が隠れ、展開が再帰の上限に達して試験が組めない。試験のモジュールには使う物だけを入れる（`part.rs`・`home.rs` の `tests`、2026-12-03）。
