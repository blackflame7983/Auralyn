# Issue #223の導入・公開準備

2026-11-03。ユーザーの追加操作なしで実行できるローカル準備をまとめる。
本体とプラグインは別成果物として管理し、本体にOBS SDKや受信DLLを同梱しない。
最新DLLの実ASIO 96→48kHzの1時間、ローカル配布候補、ソース再ビルド、隔離した導入・更新・復帰の準備は完了した。
通常OBSへの適用・正式な本体配布・署名・公開は未実施。利用者の試聴と映像同期を含め、最後の受入を別に残す。

## 本体の確認

実装の対象は `072c99c872b3355184ac87632a082aa1583ec94e`。
`obs-source` は既定でコンパイルし、直接送信の保存設定は既定OFFとする。
入力クロック補正の `input-clock-poc` は既定OFFを維持する。ASIOの96kHzを変更せず、OBS受信側で48kHzへ変換する。

| 確認 | 今回の結果 |
| --- | --- |
| フロントエンドの単体・DOM試験 | 141ファイル、1,507件成功 |
| Rustライブラリ | 制限環境wrapperの全ライブラリ試験618件成功、規定の4件はignored |
| Rust integration | 運転終了後、音声queue 2件・共存2件成功。通常設定や実音声を使う試験ではない |
| ブラウザー | IPCモックによる87件成功。実Tauri・実機音声とは別の確認 |
| 配布スクリプト試験 | 58件成功。専用worktreeの依存不足による初回2件失敗は、`npm ci --ignore-scripts` 後の再実行で解消 |
| TypeScript / Vite | 型チェック・画面ビルド成功。Vite出力は専用のignoredディレクトリ |
| 配布方針 | `npm run release:check` 成功。署名・実機・公開の合格を意味しない |
| 対応ソース生成 | clean HEADから固定ASIO SDKを含むZIP・manifest・checksumをローカル生成できた |

ログは `test-results/issue223/readiness-*.log` に保持する。
型チェックは `--extendedDiagnostics` の出力と終了コード0、ログのSHA-256も別JSONに記録した。
ブラウザー試験の初回は86/87成功。OBS直接送信の状態取得を試験用IPCへ明示し、接続欄の指定を新しい導入説明と区別する修正を行った。
未定義IPCを拒否する方針は維持し、設定の書き込みをこのfixtureで成功扱いにしない。修正後は87/87件が成功した。
Rustの既定の全検証は、実機運転中の同じtargetで実行ファイルを再ビルドしようとしてWindowsの保護で中断した。
対象ファイルは不変で、音声試験も正常継続した。ライブラリ専用の経路で618件を実行し、実行ファイルのSHA-256維持を確認した。queue・共存のintegration試験は運転終了後に分け、4件成功した。
ブラウザー試験用TypeScriptの `tsconfig.e2e.json` による型チェックも終了コード0。
`--input-clock` の有無で専用ログ名を分け、異なる検証条件を同じ内部ログ名へ保存しない。
対応ソース生成の確認物は別repoの `build/host-source-local-072c99c/` に保持する。
生成時点の設定番号は1.1.0だが、公開済みv1.1.0の差し替えには使用しない。次期番号・公開commitが確定した後に生成し直す。
この確認物と実機用debug engineを、正式な署名済み配布物とは扱わない。

## 最新DLLの1時間とr17候補

別repoの候補commitは `4b359fdb46d7d3d670262b0a1172a5fb19619e24`、候補版は `0.1.0-poc.20261103.r17`。
保存先は `obs223-readiness-20261103/Auralyn-OBS` worktreeの `build/packages/`。
従来のr16や追加rateの短時間結果を新しい1時間の証拠として転用していない。

Voicemeeterの96kHzを維持し、合成noise→WASAPI AUX→実ASIO/OTT→共有メモリ→隔離OBS 32.2.2/48kHzを3600.015秒運転した。
音声は3599.9147秒・172,795,904 frame、168,746 packetの時刻欠損0。
入力不足・zero fill・drop・受信エラー・OBS追加バッファの増分は0で、初回解析14項目が成功した。
固定比率と小数sampleの位置合わせで9窓の相関は最小0.9993721。事後affine解析は使用していない。
これは共有ringの待ち量・物理遅延0や、全時間の波形の完全一致を意味しない。

| 対象 | SHA-256 |
| --- | --- |
| 1時間を確認したDLL | `c5f3ebeee4d0182071c2207e15d1dd321c17ab6dd6802c351ff5d626d6709aff` |
| 1時間を確認したengine | `a61a416fb6d77792ab8764fb80632b668f3aa0e630315505fc4ce46d727b3151` |
| portable候補のsource ZIP | `c83275961fa32cd344f5fc1de14a0e71db619577b291d3eae703e63d911d3502` |
| 固定SDKを含むsource ZIP | `27dd48a9c6b6027aab3a0374e33cc0700c784a9bc9832f88b38b6e5b9995b759` |

凍結23ファイルは収録終了まで不変。追加の7ファイルは途中からの観測であり、開始時のmanifestへ書き戻していない。
Voicemeeterのpatch/muteを復元し、通常OBS設定も保持した。試験信号の再生不足・cleanup errorは0。
収録後にCargo targetを再使用する前に照合receiptを保存し、検証済みengineを `build/frozen-runtime-for-acceptance/audio_engine.exe` に保持した。
後続のintegrationビルドで通常targetのengineは `3292ba74…f8ba67` に変わったため、そのexeへ1時間の合格を転用しない。Cargo出力を古いexeへ戻す操作もしていない。

詳細は別repoの `docs/EXTENDED_RATES_VALIDATION_20261103.md` と `build/native-20261103-190908/runs/clock-off-20261103-190922/`。

## 配布物と導入の確認

`build/packages/0.1.0-poc-20261103-r17/` にportable用ZIP、`build/packages/release-ready-r17-20261103/` にProgramData相対構成の手動ZIPを生成した。
後者の対応sourceはplugin 57ファイルと固定OBS SDK 5028ファイル、除外134件と理由を収録する。
ソースの4ファイル・DLL・nativeEvidence・source ZIP・checksum・clean commitの対応を独立検証した。
正式な配布条件の充足は個別に確認する。生成時に観測したtoolchainの情報だけで、元のbuild時点の同一性を証明したとは扱わない。

同source ZIPを `build/source-rebuild-r17/` に展開し、configure/build/CTest 2件が成功した。
再ビルドDLLは `a6927efc…060457` と別hashで、再ビルド確認だけの成果物として区別する。

| 確認 | 実施範囲 |
| --- | --- |
| ProgramData形式の手動ZIP | 実ZIPの2 payloadを隔離配置。旧r16→r17→旧版復帰→r17→削除→再導入の6段階で内容を照合し、他plugin・設定のsentinelを保持 |
| 管理付きProgramData形式 | 実ZIPで同じ6段階。実Windowsファイルロックの拒否とrollback、構成した中断journalからのrecoverを確認。実ACLや電源断の受入ではない |
| portable | 実ZIPで同じ6段階、対象外2128ファイルと通常OBS設定を保持 |
| moduleの探索・登録 | 実ZIP由来の配置をlibobs 32.2.2で探索1件、source登録成功。読込中DLLのwrite openはWindows error 32で拒否 |
| OBSアプリの候補load | 新しい隔離OBSでr17 ZIPを導入し、source作成成功。音声や通常OBSでの受入とは別 |
| 自動試験・独立確認 | Python 52件成功。別担当がsource・hash・1時間証拠・再build・導入記録を確認し、阻害する指摘なし |

各結果は `build/manual-package-cycle-r17/`、`build/managed-programdata-cycle-r17/`、`build/native-20261103-190908/install-cycle-r17.json`、`build/native-20261103-201647/candidate-load.json` に保持する。
試験用OBSは、所有するPIDと実行パスを照合して終了した。通常OBSと通常の本体checkoutの別作業には適用していない。

## 次期番号の提案

[VERSIONING.md](VERSIONING.md)に従い、OBSの追加だけでなく、前回公開版からの全変更を確認した。

| 項目 | 判定 |
| --- | --- |
| 基準 | [Auralyn-Releasesの公開安定版v1.1.0](https://github.com/blackflame7983/Auralyn-Releases/releases/tag/v1.1.0)、2026-08-10公開。タグと公開Source manifestのcommitは `21550591763f6feef47dc705251338a008dad907` で一致 |
| 対象 | `072c99c`。v1.1.0以後395 commit・760ファイルの差分を確認。行数やcommit数から番号を決めない |
| 候補 | 既存用途の互換性を確認できれば、本体1.2.0 / タグv1.2.0 |
| minor候補 | 歌・雑談とVST構成の切替、歌唱モニター、配信診断、設定移行、自動更新、OBS直接送信 |
| patch相当 | ASIOの配線、音声経路・復元・資格情報の修正、安定性と性能の改善 |
| 保留 | 旧設定・プリセット、表示モード変更後の操作経路、CPALとring buffer変更後の実ASIO/WASAPI・VST互換性 |

1.2.0への同期はdry-runだけを実施し、5ファイルの変更予定を確認した。
番号は未反映、タグ・push・PR・公開は未実施。互換性が確認できない状態で最終分類を確定しない。
新しい保存機能や経路の説明は、[リリース候補の試験手順](RELEASE_CANDIDATE_TRIAL.md)も参照する。

## CIと署名

リモートmain `1c49fbb1ae4a660577d8342e160591482b521282` のFrontend qualityとRustSecは成功している。
今回の未push候補はGitHub上で対象commitを確認できず、そのCI成功は未確認。
現在のCIは画面・配布スクリプト・依存監査を扱うが、実機音声・署名済み成果物・1時間運転は別に確認する。

この端末には有効期限2026-11-20の自己発行コード署名証明書が1件あり、端末内の証明書チェーン検証は通る。
これで他の利用者の端末から信頼される発行者であるとは判断しない。正式公開用の署名手段は未確定で、今回のDLLに署名は付けない。

## 最後に必要な受入

試聴、声・拍手による映像同期、普段の配信負荷での確認は利用者の操作を必要とする。
通常OBSの導入先へ書き込む前には、対象ZIP、配置先、バックアップと復帰手順、確認済みの条件を提示する。
push・PR・正式公開も、候補差分と検証結果を提示してから、リポジトリ規約に沿った明示承認を得る。

88.2／176.4／192kHzは合成送信と実OBSの結合確認を済ませた範囲に留める。
Voicemeeterを勝手に切り替えず、対応する実デバイスの長時間受入が必要な場合は別条件として扱う。

| 残る工程 | 担当と条件 |
| --- | --- |
| 試聴・声/拍手の映像同期・普段の配信条件 | 利用者の操作が必要。合成信号の結果で代替しない |
| 通常OBSへの導入と確認 | 利用者の承認後にCodexが実行。候補手動ZIPの対象は `%ProgramData%/obs-studio/plugins/auralyn-obs`。読取確認では同名の新旧配置は見つからず、実権限は未確認 |
| 本体版・正式署名の選択 | 利用者の判断が必要。番号反映、同一HEADからの正式build・source生成・新バイナリでの受入は、その後にCodexが行う作業 |
| 別repoの作成・push・PR・公開 | 対象・可視性・差分・成果物を示して明示承認を得る。ローカルpluginにはremoteを設定せず、公開操作は行っていない |

残工程がすべて利用者自身の作業になったわけではない。利用者の受入・判断・承認を待つ工程と、その後に実行する工程を分けて管理する。
