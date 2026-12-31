# 全体の構成

画面・規則・音声エンジン・VST スキャン・保存先・OBS のつながりを、2026-12-23 のコードで確かめて描いた。機能ごとのファイルは [feature-map](feature-map.md) を見る。

```mermaid
flowchart TB
    subgraph app["画面のプロセス auralyn-gpui"]
        ui["画面 src-gpui"]
        host["AudioHost<br/>vst-host の audio.rs・audio/"]
        model["規則 auralyn-ui-model<br/>（GPUI に依存しない）"]
        core["共通の部品 auralyn-core"]
        scan["VST の走査と一覧<br/>vst_host/scanner.rs・catalog.rs"]
        obslink["OBS との接続<br/>obs.rs・obs_setup.rs"]
        ui -->|専用のスレッドで受付順に命令| host
        ui -->|判断を聞く| model
        model --> core
        ui --> core
        ui --> obslink
        ui --> scan
    end

    main["音声エンジンのプロセス audio_engine<br/>入出力・内蔵処理・声の VST"]
    dev["音声機器・仮想ケーブル<br/>WASAPI / ASIO"]
    postvst["配信ミックス用のプロセス<br/>audio_engine --post-mix-worker<br/>ミックス後の VST"]
    devscan["機器の一覧のプロセス<br/>audio_engine --scan"]
    miccheck["マイクの確認のプロセス<br/>audio_engine --mic-check（音量だけを読む）"]
    vstscan["VST の走査のプロセス<br/>plugin_scanner（VST ごとに起動）"]

    files[("設定フォルダ<br/>workspaces/・gpui_*.json など")]
    obs["OBS"]

    main <-->|音声| dev
    host <-->|"stdin：1行の JSON<br/>stdout：IPC: で始まる1行の JSON"| main
    host <-->|同じ形式| postvst
    main <-->|"音声：共有メモリ"| postvst
    main -->|"起動して stdout の JSON を読む"| devscan
    scan -->|"起動して stdout の JSON を読む"| vstscan
    ui -->|"起動して stdout の JSON を読む"| miccheck
    dev -->|"音声（確認の間だけ）"| miccheck
    app --> files
    dev -.->|"音声（利用者が OBS で選ぶ）"| obs
    obslink <-->|"WebSocket（制御と確認。音声は通さない）"| obs
```

## プロセスの境界

- VST の DLL を読むのは `audio_engine` と `plugin_scanner` だけ。落ちても固まっても、画面のプロセスは残る。
- セットアップの「マイクを確認」は、画面が `mic_check.rs` から確認ごとに `audio_engine --mic-check` を起動し、止めるときはプロセスごと終わらせる（どちらも専用のスレッドで行い、画面を止めない）。渡すのは音量だけで、音は渡さない。
- `audio_engine` と `plugin_scanner` は、画面の実行ファイルと同じフォルダーから起動する（`audio.rs` の `spawn_engine_process`、`vst_host/scanner.rs` の `get_scanner_path`）。
- 配信ミックス用のプロセスは、ミックス後の VST を使うときだけ動く。音声は固定長の共有メモリで `audio_engine` と直接やり取りし、画面のプロセスを通さない（`audio_engine/post_mix/transport.rs`）。
- エンジンのプロセスは Windows の Job に入れ、画面のプロセスが終わったら残さない（`audio/engine_life.rs`）。

## 通信の形

ほかの文書が「JSON-RPC」と呼ぶものは、この独自の形式を指す。**JSON-RPC 2.0 ではない**（`jsonrpc`・`id`・`method` は無い）。型は `crates/vst-host/src/ipc.rs`。

- 画面 → エンジン：標準入力へ、`Command` を1行の JSON で書く。前置きは付けない（`audio/writer.rs`）。
- エンジン → 画面：標準出力へ、`IPC:` に続けて `{"kind":"Response","data":…}` か `{"kind":"Event","data":…}` を1行で書く。`IPC:` で始まらない行は、VST などの出力として読み捨てる（`audio/reader.rs`）。
- エンジンのログは標準エラーへ出す。

## メーターの通知

エンジンの通知 `LevelMeter` の形と意味。`crates/vst-host/src/ipc.rs`・`audio_engine/core/meter.rs`・`audio_engine/core.rs`・`audio/reader.rs` と照合した。

```text
IPC:{"kind":"Event","data":{"type":"LevelMeter","payload":{"input":[左,右],"output":[左,右],"stream_generation":3}}}
```

- `input`・`output` は、送る周期のあいだのピークの最大（1.0 が 0 dBFS のリニア値。1.0 を超えることがあり、10.0 で止める）。`output` は最終の音量・ピーク保護の後。
- `stream_generation` は開始の試行の番号で、無いこともある。`AudioHost` は `audio-level` として画面へ渡すときに `"親の世代:子の世代"` の文字列へ直し、分からなければ省く。
- 次の値は `input` と同じ階層に加わる。値が無いときは項目ごと省き、画面は推測で埋めない。
  - `processed`：内蔵処理・VST・比較の後、出力音量・ピーク保護の前のピーク。テスト音・往復測定・ボイスチェックの再生中は無い。
  - `reduction_db`：各段が下げた量（dB、0 は下げていない）。`noise` は段の前後のエネルギーの比で、段が働いていないときと、原音が約 -70 dBFS 未満のときは無い。段の後のほうが大きければ正になる。`voice`・`peak` は、周期のあいだの最小のゲイン。
  - `speech`：発声の判定。音楽鑑賞と、マイクを流していないあいだは無い。
- 新しい値があれば、最短 16 ms の間隔で送る。値が 75 ms を超えて届かず、直前に送った値がゼロでなければ、ゼロを1回だけ送る。無音が続くあいだも、ゼロは最初の1回だけ送る。
- 音声コールバックでは足し算と比較だけを行い、確保・ロック・待ちを足さない。周期のまとめと dB への変換は、エンジンの制御側で行う。
