# OBS直接送信の実画面確認

2026-11-03。実Tauri・実sidecar・USBマイク・OTT・隔離OBSを使用した。ブラウザーのIPCモックではない。
本体の試験用設定以外に、製品のTauri設定や通常の利用者設定を変更していない。

## 前回のtimeoutの原因

製品設定は `app.withGlobalTauri=false`。通常のフロントエンドはmodule importで動くが、MCP bridgeは `window.__TAURI__` から結果を返す。
WebView2の公式デバッグ経路で、製品画面が描画され、`__TAURI_INTERNALS__` は存在し、`__TAURI__` が未定義であることを確認した。
前回の2秒timeoutを製品画面の停止と扱わない。

隔離Hostの生成設定だけに `withGlobalTauri=true` を追加し、制限環境のwrapperで再ビルドした。
MCPのidentifier、実行場所が今回の検証rootであることを照合して操作した。製品設定のfalseは維持する。
前回の記録は `test-results/issue223/host-20261103-060422/`、修正後は `host-20261103-065045/`。

## 保存と再起動

1. 実画面の設定→OBS連携から、直接送信のswitchをONにした。
2. 正規APIと隔離した `config/obs_output.json` に保存された有効状態・接続名を確認した。
3. Tauriの終了APIでHostを終了し、同じ隔離設定で別PIDのHostを起動した。
4. 設定画面のswitchがONであることと、正規APIで同じ有効状態・接続名が返ることを確認した。

画面の取得・操作記録は同rootの `ui-calls/`、画像は `obs-enabled.png` と `obs-after-stop.png` に保持する。

## 画面からの開始と実OBS到達

同じUSB 2.0 Cameraの機器IDを使い、画面でWASAPI・48kHz・512 frame・FS2333出力を選んで「保存して開始」を実行した。
selectは実WebView内のchange handlerを通して操作し、保存・開始は実画面のbuttonから行った。
入力routingは画面の既定 `[0,1]`。以前の1時間試験の `[0,0]` と同一条件とは扱わない。
OTTのload、NR OFF、物理モニターのmute/trim 0は正規Host APIで準備した。全設定を画面だけで行ったとはしない。

実Hostから実OBSへ60.031秒運転し、解析12項目が全て成功した。
録音音声59.968秒・2878464 frame、packetの時刻欠損0、入力不足・破棄・回復・受信エラー増分0、OBS追加バッファ0ms。
同じデジタル参照の3窓で波形相関は最小0.9991447、参照録音の取りこぼし0。通常OBSの設定内容と実行中のコードmanifestも不変だった。
証拠は別repoの `build/native-20261103-051925/runs/ui-20261103-065841/`。

動作中は直接送信のswitchが無効になり、停止が必要な理由を表示することを確認した。
「音声を停止して設定する」から確認dialogを経て停止し、待機状態・設定変更可能へ戻ることも確認した。

## 判定の範囲

本体画面での直接送信保存・再起動保持・実OBS到達・停止導線は、今回の試作構成で確認済み。
音声実装の1時間試験は別の固定実行ファイルで行っており、このdebug Hostそのものの1時間合格には読み替えない。
聴感、声と映像の同期、実際に使うASIO経路、正式な配布バイナリでの最終受入は別に残る。
