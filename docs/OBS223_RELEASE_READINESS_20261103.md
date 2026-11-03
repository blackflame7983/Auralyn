# OBS直接送信の公開・組み込み前の判定

2026-11-03。Issue #223のローカル候補を対象とする。通常checkoutの別作業は含めず、公開済みのv1.1.0も変更していない。

後続の88.2／176.4／192kHz対応は [追加rateの記録](OBS223_EXPANDED_RATES_20261103.md) を参照する。
以下の1時間・候補hashは従来の96kHz候補に固有であり、追加rateの新DLLへ転用しない。新DLLは短時間の結合試験・96kHz回帰までで、公開前の長時間/実機受入は別に残る。

後続更新: 新DLL自身の実ASIO 96→48kHz 1時間、r17配布候補、対応ソース・隔離導入と再ビルドの確認は [導入・公開準備](OBS223_DELIVERY_PREPARATION_20261103.md) を参照する。以下はr16までの記録として保持する。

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
| 実利用ASIO | 利用者指定のVoicemeeter Insert Virtual ASIOを96kHzのまま維持。新DLLで合成信号・実ASIO/OTT/OBSの1時間、96→48kHz、欠損・追加バッファ0を確認。既知clock範囲での波形照合14項目成功 |
| 聴感・映像同期 | 利用者の試聴と、声/拍手による映像同期の受入は未確認 |

## 実利用ASIOで見つかった条件

利用者の指示により、本体・試聴用の96kHzを維持し、別repoのOBS受信だけで48kHzへ変換する。
新しい256tap/256相Sincは既存の試作スイッチに追加し、通常ビルドの既定OFFは維持する。IPC構造や本体の音声処理は変更しない。
同一入力の0/±37/±500ppm測定で100Hz/1kHz/10kHz/19kHz/20kHzの帯域内power差は絶対0.000033dB未満、24.5/26/30/40kHzの折り返しは最大−113.589dB。
これはReaderのオフライン測定で、聴感や実機長時間を代替しない。

実機では `Option.sr` だけでなく実動作の `Bus[0].device.sr` と本体/共有メモリの96kHz、OBS録画の48kHzを確認する。
合成noiseを明示WASAPI AUXから流し、未使用AUXのInsert 14/15で実ASIO→OTT→共有メモリ→隔離OBSを通す。
実マイク・発声・96kHz素材の試聴ではない。通常の周波数・機器・音量は変えず、試験用パッチ・AUX muteの変更はjournalへ先行保存し終了後に所有値だけを復元する。
96→48kHzは実時間3600.078秒、録音音声3600.0427秒、packet時刻欠損・入力不足・受信エラー増分・OBS追加バッファ0。
固定比率の波形比較は1窓で基準未達だったが、約332ppmの連続した相対速度差を独立に確認した。
元の判定を保持し、既知±2000ppm内の単一affineと同一fit内6区間の整合で再評価した結果、14項目成功、8窓の相関最小0.9999915。
この事後解析はnominal rateの完全一致・全時間の波形無欠陥・聴感の保証ではない。解析sourceと録画/参照/初回判定のSHAを候補生成で照合する。
通常OBS設定と原23ファイルは不変、Voicemeeterは元の96kHz・Insert 6/7・AUX mute OFFへ復元済み。
新DLLの既存USB 48kHz経路60秒は12項目成功、48kHz操作回帰も15区間全て成功。利用者の試聴・映像同期・通常配信のGPU/encoder負荷は未確認。
詳細は別repo `Auralyn-OBS-src96/docs/SINC96_VALIDATION_20261103.md` と隔離した `build/native-20261103-100913/` に保持する。
APIの根拠は [VB-Audioの公式API文書](https://download.vb-audio.com/Download_CABLE/VoicemeeterRemoteAPI.pdf)。

## 配布の確認範囲

OBS 32.2.2 / Windows x64を対象に、48kHz候補と追加の96→48kHz候補を区別して別repoで作る。実機と対応するDLLを同梱し、再ビルドした別hashのDLLへ長時間合格を転用しない。
ソースZIPのSDKはpluginの再ビルドに使う固定source/header/license/templateを含み、OBS全体を再ビルドするための全submodule・画像資産は収録しない。除外パスをmanifestへ明示する。
MSVC/Windows SDK等の前提と、生成import libraryの元となるOBS runtimeも記録する。生成時に観測したtoolchain hashを、過去のビルド時の同一性の証明へ読み替えない。

ProgramDataの配置確認は [OBS公式の手動導入構成](https://obsproject.com/kb/plugins-guide) と固定OBS sourceの探索処理に従う。
実libobsのmodule探索で確認したものであり、通常OBSへの書き込み・通常profileでの動作・権限昇格installerの実機受入とは区別する。
`npm run release:check` は成功したが、署名・実音声・公開を確認するcommandではない。

## 96→48kHzの未公開候補

別repoのsource commitは `a0664f4ee9a3c8927885cb3e0bfc3ec07c9fd74a`、候補版は `0.1.0-poc.20261103.r16`。
`Auralyn-OBS-src96/build/packages/0.1.0-poc-20261103-r16/` にportable用ZIPを生成した。
固定SDKを含む別候補は `build/packages/release-ready-src96-20261103/`。plugin 48ファイル、SDK 5028ファイル、除外134件と理由を記録する。

| 対象 | SHA-256 |
| --- | --- |
| 実機1時間を確認したDLL | `da20884097699bb72d2afe4d0613e1c8122769d92475e61022046f3c40f99a08` |
| portable候補のplugin source ZIP | `673139d1ecf6a6a5e9caf1950ebc51722f0795682a6b9423656b3afe147f1f02` |
| 固定SDKを含むsource ZIP | `056a09647633b8695a55cb18c7233f098a171e6a30ed68d7d0b88ba6862ae4c5` |
| 1時間の事後解析JSON | `233d70e4dff1d1f79f4d48a96198b3f543e30a7c7695158478d189ef53043cfa` |

source ZIPを `build/release-src96-rebuild-20261103/` へ展開してconfigure/build/CTest 2件が成功した。
再ビルドDLLは `051ffb515fdad68f6f9630a97104a7993c83c403787580ed1831368461a697f9` と別hashであり、実機1時間の合格を転用しない。
候補ZIPの新規導入は実OBSでsource登録成功、旧版r15→r16→旧版復帰→r16→削除→r16再導入を隔離配置で確認した。
管理対象以外2127ファイルと通常OBS設定を保持した。記録は `build/native-20261103-114017/package-load.json` と `install-cycle.json`。
試験用OBS/engineは全て終了し、Voicemeeterの元の状態へ復元した。候補は `localOnly: true`、未署名・未公開で、通常ビルドの試作スイッチは既定OFF。

## 公開へ進む条件

1. 本体96kHz維持・OBS向け48kHz変換の長時間運転はローカル試作で確認済み。通常版への採用と宣言範囲、試聴・実配信条件の受入を確定する。
2. 利用者の試聴、映像同期、必要な通常OBS導入の受入を完了する。
3. 入力補正の採用範囲と配布build設定、署名方法を確定する。
4. 前回の公開安定版v1.1.0から公開対象の全差分を評価し、本体の次期番号・対応表・リリースノートを確定する。公開済み番号の成果物を差し替えない。
5. 本体・別repoの候補差分、検証、未確認を提示し、リポジトリ規約に沿ってpush/PR/公開の承認を得る。

実画面の証拠は [製品操作の記録](OBS223_PRODUCT_ACCEPTANCE_20261103.md)、1時間と候補の対応は [ローカル候補](OBS223_LOCAL_CANDIDATE_20261103.md) を参照する。
