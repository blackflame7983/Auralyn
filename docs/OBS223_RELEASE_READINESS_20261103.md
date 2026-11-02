# OBS直接送信の公開・組み込み前の判定

2026-11-03。Issue #223のローカル候補を対象とする。通常checkoutの別作業は含めず、公開済みのv1.1.0も変更していない。

| 段階 | 判定と証拠 |
| --- | --- |
| 本体と別repoの契約 | 通信版1.0の正本・固定snapshot・共通fixture、別成果物・別source配布で管理 |
| 本体の送信設定 | `obs-source` は既定でコンパイルし、利用者の保存設定は既定OFF。既存の仮想ケーブル経路を保持 |
| USB入力の準備 | 制御側の待ち1秒で実機開始を確認。音声callbackで待たない |
| 入力clock補正 | WASAPI 48kHzの試作。OFF 10分で6 callback/480 frame不足、ON 1時間で不足0。通常版への採用は未決 |
| 受信clock・帯域 | 48kHz限定Sincの同一入力測定と新DLL実機1時間を確認。入力/受信エラー増分・録音の時刻欠損・OBS追加バッファ0 |
| 停止・復帰 | 新DLLの15区間、無音保持・復帰、送信側の強制終了/再起動、機器スキャンを確認 |
| 本体の実画面 | 保存・再起動保持・実画面からの開始・USBマイク/OTT/OBSの60秒、動作中の設定禁止と停止導線を確認 |
| 配布配置 | 隔離portableの導入/更新/旧版復帰/削除/再導入を確認。ProgramData相対構成も、実libobsで探索1件・load成功・source登録を確認 |
| 対応ソースの準備 | pluginの全収録ファイルと固定OBS SDKの必要入力をZIP化。SDK除外リスト、ライセンス、build入力のhash、再ビルド手順を記録。別ディレクトリでpluginのビルドとCTest 2件が成功 |
| 独立レビュー | 既存runtime候補は独立レビュー済み。追加する配布準備ツールと検証config修正も、公開前に独立レビューする |
| 署名・本体の公開 | 未実施。証明書ストアで見つかったコード署名用証明書は自己署名の検証用1件。公式安定版に用いる信頼された署名手段は未確認 |
| 実利用ASIO | 対象は利用者指定のVoicemeeter Insert Virtual ASIO。下記の96kHz条件を解決してから試験する |
| 聴感・映像同期 | 利用者の試聴と、声/拍手による映像同期の受入は未確認 |

## 実利用ASIOで見つかった条件

Voicemeeter Bananaが起動中で、公式Remote APIの読み取りで現在96kHz、Insertの0-based channel 6/7が有効、観測時の入力levelは全て0だった。
Voicemeeterの周波数・パッチ・ミュート・ルーティングは変更していない。
現在のSinc試作の検証範囲は48→48kHzで、それ以外は従来の線形補間になる。96→48kHzの帯域・alias除去・実機受入を合格にしない。
96kHzを維持して高品質変換を追加するか、利用条件を48kHzへ統一するかを確認中。勝手にVoicemeeterの全体周波数を変更しない。
根拠は ignored `test-results/issue223/asio-insert-20261103/voicemeeter-before.json` と [VB-Audioの公式API文書](https://download.vb-audio.com/Download_CABLE/VoicemeeterRemoteAPI.pdf)。

## 配布の確認範囲

OBS 32.2.2 / Windows x64 / 48kHz Sincの候補を別repoで作る。実機と対応する既存DLLを同梱し、再ビルドした別hashのDLLへ長時間合格を転用しない。
ソースZIPのSDKはpluginの再ビルドに使う固定source/header/license/templateを含み、OBS全体を再ビルドするための全submodule・画像資産は収録しない。除外パスをmanifestへ明示する。
MSVC/Windows SDK等の前提と、生成import libraryの元となるOBS runtimeも記録する。生成時に観測したtoolchain hashを、過去のビルド時の同一性の証明へ読み替えない。

ProgramDataの配置確認は [OBS公式の手動導入構成](https://obsproject.com/kb/plugins-guide) と固定OBS sourceの探索処理に従う。
実libobsのmodule探索で確認したものであり、通常OBSへの書き込み・通常profileでの動作・権限昇格installerの実機受入とは区別する。
`npm run release:check` は成功したが、署名・実音声・公開を確認するcommandではない。

## 公開へ進む条件

1. ASIOの周波数方針を決め、その組み合わせで音質・操作・長時間運転を確認する。
2. 利用者の試聴、映像同期、必要な通常OBS導入の受入を完了する。
3. 入力補正の採用範囲と配布build設定、署名方法を確定する。
4. 前回の公開安定版v1.1.0から公開対象の全差分を評価し、本体の次期番号・対応表・リリースノートを確定する。公開済み番号の成果物を差し替えない。
5. 本体・別repoの候補差分、検証、未確認を提示し、リポジトリ規約に沿ってpush/PR/公開の承認を得る。

実画面の証拠は [製品操作の記録](OBS223_PRODUCT_ACCEPTANCE_20261103.md)、1時間と候補の対応は [ローカル候補](OBS223_LOCAL_CANDIDATE_20261103.md) を参照する。
