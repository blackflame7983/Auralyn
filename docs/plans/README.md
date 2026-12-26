# Auralyn の開発計画

**[製品ロードマップを開く](product-roadmap.md)**。現在地、次の作業、依存関係、完成条件をここにまとめている。
1つのアプリで音楽鑑賞（Listening）を先に仕上げ、配信・通話（Voice）へ広げる。

以下に[2026-11の優先順位](../archive/STRATEGY_REVISION_2026-11.md)、個別計画、検証の経緯、設計上の取り決めを残す。
実装・受入の状況は、現行コード、個別の検証記録、各 GitHub Issue を照合して判断する。
2026-11-03の追加試験で、過去の`test-results`の内容が消失した。[原因・出力先の修正・今回の再検証](../archive/EXTENDED_TEMPORARY_RESTORE.md#検証記録の消失と再作成を区別する)を参照し、過去の文書中の集計を現在残っている原データと混同しない。

## デザイン刷新（2026-11）

[デザイン刷新の実装計画](../archive/plans/DESIGN_RENEWAL_IMPLEMENTATION.md)は、`docs/DESIGN.md` 10章の規則を段階 A〜H に分けて実装する計画。2026-11-12 時点では計画だけで、実装していない。

## 利用者目線の画面評価の対応（2026-11-14）

[対応計画](../archive/plans/USER_EVAL_2026-11-14.md)は、#561 の指摘（#539〜#560）を段階 1〜7 に分けて直す計画。

## プロセス入力と固定二入力ミックス

[プロセス単独入力から、マイク＋オケとミックス後VSTへ拡張する](../archive/plans/PROCESS_LOOPBACK_AND_MIXING.md)は当時の実装計画。
別出力先を使える環境ではプロセス入力、使えない環境では仮想ケーブル入力を使い、ゲーセン配信素材での NR 評価につなげる方針だった。

- 段階0〜1のローカル実装とChrome・VLC各65分の記録は`74a3aba`に含む。[段階1の記録](../archive/PROCESS_LOOPBACK_STAGE1.md)を参照する。
- 後続の[原音比較の切替改善](../COMPARISON_SWITCH_TRANSITION.md)は、利用者の再試聴でクリックノイズ・音量低下が許容範囲と確認済み。
- [改善版の長時間運転と異常時確認](../archive/PROCESS_LOOPBACK_FOLLOWUP_2026-11-02.md)を追加した。callback遅延・音声待機の評価と、機器切断などの未確認条件は残る。
- [2026-11-03の再計測](../archive/PROCESS_INPUT_REMEASUREMENT_2026-11-03.md)でChrome・VLC各65分と、独立した出力を使う異常系試験の原データを取り直した。利用者の指示に従い、段階2〜3の実装へ進む。
- 利用者提供のゲーセン配信で[現行NRを比較](../NR_MATERIAL_EVALUATION_2026-11-02.md)し、「NRありで周囲の環境音が減り、好ましい」という聴感結果を得た。強度ごとの優劣と声の保持の評価は残る。
- [停止後に学習値を失う不具合を修正](../archive/PROCESS_INPUT_LEARNING_RETENTION_2026-11-03.md)し、実素材の声用途でのNR切替と、実WASAPI機器入力・プロセス入力間の学習値の保持を確認した。物理マイク・ASIOの確認は別に残す。
- 段階2の二入力ミックス・時間合わせをローカル実装し、2時間5秒の合成運転を確認した。段階3のミックス後VSTもローカル実装し、実Tauriで両ラックの全体復帰・Undo・一時利用からの手動復旧を確認した。出力callbackと入力不足の計測も訂正した。[原因修正・計測・残る受入](../archive/MIXING_STAGES_2_3_STATUS_2026-11-03.md)と[試聴手順](../MIXING_AUDITION_GUIDE.md)を参照する。

## 当時の後続課題と確認先

| 対応 | 追跡先 | 次に確認すること |
| --- | --- | --- |
| プロセス単独入力の残る受入 | [#233](https://github.com/blackflame7983/Auralyn/issues/233) | 遅延・待機と聴感を評価し、機器切断などを確認する。Chrome音声子プロセス終了後は元アプリ側の読み直しで復帰する条件を記録済み |
| ゲーセン配信素材でのNR比較 | [#220](https://github.com/blackflame7983/Auralyn/issues/220)・[#93](https://github.com/blackflame7983/Auralyn/issues/93) | NRありへの好評価と実Engineでの切替を確認済み。強度と声の保持、歌の回帰、物理マイクでの学習結果保護を確認する |
| 未保存状態の退避・復帰 | [#221](https://github.com/blackflame7983/Auralyn/issues/221) | [共通契約](../archive/UNSAVED_RUNTIME_RESTORE.md)から[分離出力・モード・プロセス入力の一時退避](../archive/EXTENDED_TEMPORARY_RESTORE.md)へ拡張。初期範囲の[確認記録](../archive/UNSAVED_RUNTIME_ACCEPTANCE_2026-11-03.md)と追加結果を区別し、V-03の共有PC・聴感の受入は別に残す |
| 全構成の保存・復帰 | [#222](https://github.com/blackflame7983/Auralyn/issues/222) | [分離出力・枝別処理・trim](../archive/OUTPUT_CONFIGURATION_RESTORE.md)、[歌／雑談・関連VST](../archive/LIVE_MODE_STATE_RESTORE.md)、[プロセス単独入力](../archive/PROCESS_STATE_RESTORE.md)と[一時退避](../archive/EXTENDED_TEMPORARY_RESTORE.md)に対応。機器入力の音楽用途、プロセス入力と処理分離・モードの組合せは非対応を維持し、V-04の実機受入を残す |
| 主シナリオの導線と実機評価 | [#109](https://github.com/blackflame7983/Auralyn/issues/109)・[#72](https://github.com/blackflame7983/Auralyn/issues/72) | 評価で特定した操作上の問題を改善し、同じ条件で再測定する |
| 歌枠の遅延・音切れの基準値 | [#211](https://github.com/blackflame7983/Auralyn/issues/211)・[#219](https://github.com/blackflame7983/Auralyn/issues/219) | 物理配線と歌の固定素材を使う。プロセス入力の65分を代用にしない |
| OBSソースプラグイン | [#223](https://github.com/blackflame7983/Auralyn/issues/223) | 先にライセンス・配布、クロック、停止・再接続、互換性を設計する |

保存・復帰の上記対応範囲のコード改修を完了し、次はV-03／V-04の受入条件を実機と実音声で確認する。
#221の[5条件との対応](../archive/UNSAVED_RUNTIME_RESTORE.md#221の5条件を今回の改修範囲へ対応付ける)を明記した。契約と初期範囲のコード改修に、#222の全構成保存と共有PCの実機受入を混ぜない。
非対応の入力用途・処理分離・モードの組合せを、対応範囲へ読み替えない。
NRの変更や二入力への拡張は、関連する受入条件を満たしたと確認してから判断する。

## 実装済みの設計契約

[本番モードとVSTラックの一体切替](LIVE_MODE_VST_TRANSACTION.md)は実装済み範囲の設計資料として保持する。
実機受入の状況は同文書から参照する実装・検証記録で確認する。

2026-07の旧6計画と文言棚卸しは削除した。実装前の前提や古い順序が現在の残件と混同されるためである。
既存機能の品質は現行コード・[検証手順](../TESTING.md)・[文言ガイドライン](../COPY_GUIDELINES.md)と各Issueで確認する。
旧文書が必要な場合は、`74a3aba`時点の`docs/plans/`をGit履歴から参照できる。

## 大きな作り直しの進め方（#825 で決めたこと）

根拠は[F1b-0a の設計の11章](audio-session-f1b0a-design.md#11-既知の狭い競合f1b-0b-の合格の条件)と[F1b-0 の方式の比較](../archive/plans/audio-session-f1b0-options.md)。特定のモデル名を決まりにしない。

- **段階を進める順**：事実の洗い出し → 利用者から見て変わる挙動の一覧（承認が要るものは利用者に諮る）→ 方式の比較（2〜3案）→ 設計（「切断・終了の瞬間の役者×状態×順序」の表、不変条件、試験の形）→ 実装 → 独立レビュー。前の段が済む前に次の段へ進まない。
- **レビューの判断の基準**：今直すのは、次のどれかに当たるものだけ。それ以外は「既知の競合」として、次の段の合格の条件に記録する。
  - 退行
  - 保存したデータの破損や喪失
  - 固まる、または回復できない
  - main では起きない誤った情報の残存
- **止め方**：同じ種類の指摘が2回続いたら、1件ずつ塞ぐのをやめる。構造を見直すか、範囲を分ける。
- **試験の形**：実プロセス・失敗の注入・実アプリのどれで確かめるかを、設計の時点で決める。直した処理を一時的に壊して、試験が失敗することを確かめる。
- **検証の依頼**：確かめる点を絞って頼む。範囲が広いと、レビュー担当の文脈が足りなくなり、終わらない。

## 音声セッションの設計（#825・#806、F0）

[設計](audio-session-controller.md)、[旧 API の互換の契約](audio-session-compat-contract.md)、[合格の条件の表](audio-session-acceptance.md)。設計のみで、実装・検証はしていない。
