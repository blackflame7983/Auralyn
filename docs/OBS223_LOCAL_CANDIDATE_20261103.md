# Issue #223のローカル候補と残件

2026-11-03。実装・実機検証までの記録。push、PR、リモート作成、公開Release、通常OBSへの導入は未実施。

## 本体とプラグインの管理

本体・プラグイン・通信仕様の版を分ける。仕様の正本は本体の `docs/protocols/OBS_PCM_V1.md`、別repoの `protocol/` は固定snapshot。
`protocol.lock.json` の本体commitは仕様の参照版であり、実機に使った実行ファイルや正式な最低対応版ではない。
互換性の判断には、通信版と試験した本体・プラグインの組み合わせを使う。ソースcommit、対応ソースarchive、実行ファイル、実機証拠のSHA-256を別に保持する。

| ローカル作業 | commit / 場所 |
| --- | --- |
| OBS直接送信・設定UIの統合 | `2afd23a`、`VSTHost-obs223-review` |
| WASAPI入力の準備待ち | `b22c683`、`VSTHost-input-startup`。本作業枝では `04b6c33` |
| WASAPI入力クロック補正 | `2e3d4a2`、`VSTHost-input-clock` |
| 別repoの48kHz Sinc受信 | `05bc632`、`Auralyn-OBS-sinc48`。検証文書は `dee3ee7` |

入力補正は `input-clock-poc`、Sinc受信は `AURALYN_SINC48_POC` の明示的な試作設定で、どちらも既定OFF。
この48kHz段階の結果にはASIOや異なるrateを含めない。後続の96→48kHz対応は末尾の記録と公開前判定を参照する。未コミット変更のある通常checkoutは編集せず、作業枝と別repoで管理した。

## 実機で確認したこと

USB 2.0 Camera → WASAPI 48kHz → OTT → 共有メモリ → 隔離OBS 32.2.2を使用し、物理モニターはミュートした。
USB入力の準備には546msかかり、従来100msの待ちでは補正OFF/ONとも失敗した。制御側の待ちを1秒へ広げて開始を確認した。

入力補正OFFの10分で6 callback・480 frameの不足があり、ONの1時間では不足・破棄・滞留回復0。
初期の10ms目標を20msへ変更し、既存の滞留回復もその正常待ち量を削らないよう揃えた。
詳細は [入力補正の検証](INPUT_CLOCK_CORRECTION_VALIDATION_20261103.md) を参照する。

受信側の線形補間には速度差のある条件で19kHz約4dBの減衰があった。
48kHz限定Sincへ切り替えた同一入力の測定では、0/±37/±500ppmの19kHz帯域内power差の絶対値が0.0001dB未満になった。
新DLLでも実時間1時間を完了し、172800000 frame・3600.0秒、入力不足・受信エラーの増分・録音packetの時刻欠損・OBS追加バッファ0。
8窓の参照波形相関は最小0.9990786。新DLLの操作録音も15区間全て成功した。
詳細と証拠の場所は [Sinc受信の検証](../../Auralyn-OBS-sinc48/docs/SINC48_VALIDATION_20261103.md) に残した。

## 配布候補

別repoの `build/packages/0.1.0-poc-20261103-r14/` にバイナリZIP・ソースZIP・manifest・SHA256SUMSを生成した。
`localOnly: true`、プラグインの対応ソースcommitは `dee3ee7`。
1時間に使った本体はSHA-256 `70cfb47255031353ec5b8217504f367a88a006613fa8a21f01d1e6b91d97973e`、
DLLは `6909d0e11a054501115801691be1e26bfea10777b1c229f7982093693f526335`。
対応ソースZIPは `e4150e06aa4a82740b9257bb39c1ff75993c0f61b38322fb4ed88ce73de05d8e`。
閉じた隔離portable配置で、r13導入→r14更新→r13復帰→r14更新→削除→r14再導入を確認した。
各段階のDLL hashが一致し、元の2114ファイルは全て不変。記録は別repoの `build/install-cycle-r14/result.json`。
これは通常OBS用インストーラーや、導入したZIPでの追加の1時間試験ではない。同じDLLの実機結果と区別する。
この候補を一般配布物として扱わず、SDKを含む対応ソース、再ビルド、通常OBS用の導入、署名は [配布の残件](../../Auralyn-OBS-sinc48/docs/DISTRIBUTION_READINESS.md) に従う。

## 後続の実画面確認と残件

本体の隔離debug Host・sidecarは制限環境のwrapperでビルド成功した。
前回は実TauriのWebView取得が製品UI・最小ページの両方で2秒timeoutし、画面の保存・再起動保持が未確認だった。
MCPの接続先identifierと実行場所、WebViewの保存先が検証root内であること、開発HTTPの200応答までは確認した。
Computer Useもランタイム初期化時のpathエラーで取得できなかった。これらを製品UIの不具合やUI合格の根拠にしない。
検証用プロセスは終了した。詳細は ignored `test-results/issue223/host-20261103-060422/`。
この追加ビルドのsidecarは別hashなので、そのバイナリで1時間運転したとは扱わない。

後続の試験で、製品設定の `withGlobalTauri=false` と自動操作bridgeの要件不一致を確認した。
検証用設定だけで有効にし、実画面の保存・再起動保持・停止導線と、画面から開始したUSBマイク→OTT→実OBSの60秒を確認した。
解析12項目は全て成功。詳細は [実画面の記録](OBS223_PRODUCT_ACCEPTANCE_20261103.md) を参照する。
別repoには固定SDKの必要入力を含む対応ソース候補と再ビルド手順を追加し、別ディレクトリでのビルド・CTest 2件が成功した。

1. 指定されたVoicemeeter Insert Virtual ASIOを96kHzのまま維持し、受信側96→48kHz Sincを追加した。新DLLの実機1時間は、欠損・追加バッファ0、既知clock範囲内の事後照合を含む14項目が成功。上記48kHz候補とは証拠を分け、詳細は [公開前判定](OBS223_RELEASE_READINESS_20261103.md) を参照する。
2. 同じデジタル入力の音量を揃えた試聴を利用者が評価する。映像同期も、利用条件を確認して実機で測る。
3. 対応を宣言するrateと一般配布の条件を確定し、対応ソース・導入・署名を仕上げる。
4. 対象差分・検証・残件を提示し、明示承認後にpush/PRへ進む。
