<p align="center">
  <img src="docs/assets/readme-hero.svg" alt="Auralyn — マイクの音を整え、聴いて確かめ、配信へ。" width="100%">
</p>

<h1 align="center">いつものマイク、ちょっといい音に。</h1>

<p align="center">
  配信にも、通話にも。自分の声を、自分の好きな音へ。<br>
  <strong>Auralyn（オーラリン）</strong>は、Windows 向けのリアルタイム音声処理・VST3 ホストです。
</p>

<p align="center">
  <a href="https://kuro7983.com/apps/auralyn"><strong>ダウンロード ↗</strong></a> &nbsp; · &nbsp;
  <a href="#はじめる">はじめる</a> &nbsp; · &nbsp;
  <a href="#できること">できること</a> &nbsp; · &nbsp;
  <a href="#開発する">開発する</a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Windows_11-x64-22d3ee?style=flat-square&amp;labelColor=131b2c" alt="Windows 11 x64">
  <img src="https://img.shields.io/badge/Audio-WASAPI_%2F_ASIO-a78bfa?style=flat-square&amp;labelColor=131b2c" alt="WASAPI / ASIO">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0--only-94a3b8?style=flat-square&amp;labelColor=131b2c" alt="GPL-3.0-only"></a>
</p>

<br>

<p align="center">
  <img src="docs/assets/auralyn-rack.png" alt="Auralyn の VST 構成。2つの VST3 エフェクトを並べ、ゲインと有効状態を調整できるラック。" width="900">
</p>
<p align="center">
  <sub>開発版の実画面 · 900 × 600 · ゲーミングテーマ<br>画面内の他社製 VST3 プラグインは使用例です。Auralyn には付属しません。</sub>
</p>

<br>

## 音を整える。その違いを、聴いて決める。

<table>
  <tr>
    <td width="33%" valign="top">
      <h3>01<br>つなぐ</h3>
      <p>セットアップと接続チェックで、マイクから配信までの経路を確認。</p>
    </td>
    <td width="33%" valign="top">
      <h3>02<br>整える</h3>
      <p>内蔵エフェクトと VST3。用途に合わせて、音作りをシンプルにも細かくも。</p>
    </td>
    <td width="33%" valign="top">
      <h3>03<br>確かめる</h3>
      <p>音量はメーターで、聴こえ方は試聴で。調整前後を比べて決められます。</p>
    </td>
  </tr>
</table>

## できること

### いつものプレイヤーで音楽を聴く

「音楽を聴く」を選び、再生音を取り込む機器と聴く機器を指定します。例えば VB-CABLE なら、プレイヤーの出力を CABLE Input、Auralyn の再生元を CABLE Output にします。Auralyn の出力にはヘッドホンなど別の機器を選びます。[音楽鑑賞の手順](user-docs/ja/setup.md#first-steps-music)

音楽では声向けの処理を省き、VST3 を通した音を聴けます。アプリの音声を直接取り込む方法には、原音用の別の出力先とそのミュートが必要です。

### 配信の準備を、ひとつずつ。

- **声の調整** — ホームで声の通り道を確認し、「音づくり」でノイズ低減や声の処理を調整します。外部プラグインは「VST」で編集できます。
- **音量チェック** — 右側のメーターと音量で入力・出力を確認します。音声処理の診断は設定の「システム」で確認できます。
- **聞き比べ** — ボイスチェックで加工前後の声を試聴できます。「VSTを外して比較」では外部 VST の効果を聴き比べます。
- **OBS の設定支援** — 変更予定を確認してから適用・復元。OBS 側で後から変更した設定を上書きしないための確認も行います。

### 音作りは、シンプルにも、細かくも。

- **内蔵ノイズ低減・エフェクト** — 外部プラグインなしでも使えます。ノイズ低減はファン・空調などの持続的な音が対象で、周囲の会話や BGM を完全に消すものではありません。
- **VST3 ラック** — エフェクトの追加、並べ替え、ON/OFF、ゲイン調整、対応プラグインの独自 GUI を利用できます。
- **保存と呼び出し** — ラックは次回起動時に復元されます。音楽のホームでは保存済みのプリセットを選べます。音楽と声では、接続・ラック・音量・プリセットを別々に保存します。
- **WASAPI / ASIO** — 環境に合わせて入力・出力を設定。遅延はデバイス、バッファ、プラグインによって変わります。

### 配信中の操作と、毎日の起動も。

- **グローバルホットキー** — 背面でもミュート・VST のバイパス・出力ゲインを操作。Stream Deck の標準「System → Hotkey」からも利用できます。専用プラグインやボタン表示との状態同期には未対応です。
- **音声エンジンを別プロセスへ** — エンジン・スキャナーを UI から分離し、障害時の案内と再試行を用意しています。エンジン停止時の音声継続を保証するものではありません。

> この README は現行ソースの機能を紹介しています。公開バイナリに含まれる機能は、各 [Release の説明](https://github.com/blackflame7983/Auralyn-Releases/releases)を確認してください。

## はじめる

**必要なもの：Windows 11 x64 と、音声入力デバイス。** 外部 VST3 は必要に応じて追加できます。

1. [公式配布ページ](https://kuro7983.com/apps/auralyn)からインストーラーを入手します。署名・SHA-256・注意事項は配布する版の案内を確認してください。
2. アプリのセットアップで入力と出力を選びます。マイクのアクセス許可が必要な場合は、Windows の設定で許可してから再試行します。
3. 音楽はプレイヤーで曲を流して「再生元」を確認します。声は内蔵エフェクトや VST3 で整え、ボイスチェックで試聴します。
4. OBS や Discord へ送る場合は仮想オーディオケーブルを用意し、接続チェック・アプリ内ガイドに沿って設定します。

<p align="center">
  <strong>マイク</strong> &nbsp; → &nbsp; <strong>Auralyn</strong> &nbsp; → &nbsp; <strong>仮想ケーブル</strong> &nbsp; → &nbsp; <strong>OBS / Discord</strong>
</p>

Auralyn 自体は仮想マイクを作成しません。他アプリへ送るには、仮想ケーブルなどの音声経路が必要です。仮想ケーブルのドライバーや他社製 VST3 は別途導入してください。

<details>
<summary><strong>配布形式と更新について</strong></summary>

- 画面を GPUI で作り直しました。新しい版の配布（インストーラー・自動更新）は準備中で、それまで新しい版は公開しません。公開済みの版は配布ページから入手できます。
- 配布形式は **MSIX** を主軸にする予定です。**MSI** は配布対象から外しています。過去の公開済みファイルは削除しません。

詳しくは [リリース方針](docs/RELEASE_PLAN.md)、[設定保存・移行](docs/archive/MSIX_STORAGE.md)を参照してください。

</details>

<details>
<summary><strong>対応範囲と、使う前に知っておきたいこと</strong></summary>

- Windows 11 x64 のみ対応。macOS・Linux・ARM64 は対象外です。最小ウィンドウサイズは 900 × 600 です。
- 外部プラグインは **VST3 のステレオ処理対応エフェクト**が対象です。VST2・モノラル専用プラグイン・MIDI 入出力・オートメーションには対応していません。
- プラグインの独自 GUI は、製品や DPI 設定により互換性が異なります。
- WASAPI は共有モードです。排他モードには対応していません。
- プラグインごとの遅延の完全な自動補正には対応していません。実際の遅延や安定性は、使用環境で確認してください。
- ASIO の通知間隔のばらつきと遅延カウンター増加、数日間の連続稼働、正式 Store での更新は、引き続き確認する項目です。カウンターの増加だけで実際の音切れを断定することはできません。

</details>

## 開発する

画面は **Rust** の **GPUI**（GPUI Kit）で作っています。音声処理と VST3 スキャンは別のプロセス（サイドカー）で実行し、JSON-RPC でつなぎます。

```text
GPUI の画面（auralyn-gpui）  ←→  JSON-RPC  ←→  音声エンジン（audio_engine）
                                              VST3 スキャナー（plugin_scanner）
```

<details>
<summary><strong>ローカル開発の準備とコマンド</strong></summary>

Windows 11 x64、Rust、Microsoft C++ Build Tools、LLVM/Clang、ASIO SDK が必要です。バージョンと環境変数は [ビルドガイド](docs/BUILD_GUIDE.md)を参照してください。

```powershell
cargo build
cargo run -p auralyn-gpui
```

リポジトリ直下の `cargo build` が、画面・音声エンジン・スキャナーの3つを同じ `target\debug` に作ります。GPUI 版の配布（インストーラー・更新）はまだありません。

ASIO SDK は GPLv3 の選択肢に基づいて利用しています（版と SHA-256 は `config/asio-sdk.json`）。過去の公式 Source ZIP から再ビルドする場合は、同梱 SDK を `CPAL_ASIO_DIR` に指定してください。

</details>

| 開発の入口 | 内容 |
| :--- | :--- |
| [ビルド](docs/BUILD_GUIDE.md) / [テスト](docs/TESTING.md) | 開発環境、ビルド方法、検証範囲 |
| [作業方針](AGENTS.md) / [コーディング規約](docs/CODING_GUIDELINES.md) | 変更・レビュー時の約束 |
| [バージョン](docs/VERSIONING.md) / [依存管理](docs/DEPENDENCY_MAINTENANCE.md) | 番号の判断とメンテナンス |
| [リリース](docs/RELEASE_PLAN.md) / [対応ソース](SOURCE-DISTRIBUTION.md) | 配布条件とソースの提供 |

不具合や改善案は [Issues](https://github.com/blackflame7983/Auralyn/issues)へ。利用中の版、デバイス・ドライバー、再現手順があると確認しやすくなります。Pull Request も歓迎します。

---

<p align="center">
  <img src="src-gpui/icons/icon.png" alt="" width="44"><br>
  <strong>Auralyn</strong><br>
  <sub>声を整える時間も、心地よく。</sub>
</p>

### ライセンス・クレジット

現行版は [GPL-3.0-only](LICENSE) です。複製・改変・再配布・有料配布は、対応ソースの提供義務を含む GPLv3 の条件に従って行えます。過去に MIT License を添付して配布した版の権利は取り消しません。

公式バイナリと同一コミットの対応ソース ZIP・SHA-256・manifest は、同じ GitHub Release から無償で取得できます。詳細は [SOURCE-DISTRIBUTION.md](SOURCE-DISTRIBUTION.md)を参照してください。

[GPUI](https://www.gpui.rs/) · [Rust](https://www.rust-lang.org/) · [vst3-rs](https://crates.io/crates/vst3) · [cpal](https://crates.io/crates/cpal) · [nnnoiseless](https://crates.io/crates/nnnoiseless) と、そのほかのオープンソースプロジェクトに支えられています。権利表示は [NOTICE.md](NOTICE.md) にあります（新しい画面には、まだライセンス一覧の画面がありません）。

VST® は Steinberg Media Technologies GmbH の登録商標です。<br>
ASIO is a trademark of Steinberg Media Technologies GmbH, registered in Europe and other countries.
