# OBS向け変換の88.2／176.4／192kHz追加

2026-11-03。利用者の指示により、96kHz維持の方式を88.2／176.4／192kHzへ広げる。
既存の本体・モニターのrateを変えず、OBS受信だけを48kHzへ変換する。384kHz以上は今回は扱わない。

## 本体と通信

送信の `obs_bridge` は共通fixtureのレートからstream minorを選ぶ。
従来の44.1／48／96kHzはminor0のままにして旧受信を維持し、新3rateだけminor1を出す。
新受信は1.0と1.1を受け付け、未知minorや不正なrateとの組合せは無音で拒否する。
共有メモリの名・容量・tag形式は変えない。仕様正本とfixtureを変更し、別repoへ固定snapshotとSHAを同期する。
senderはcallback内の確保・解放・I/Oを追加せず、rate選択はmapping作成前の制御側だけで行う。

別repoは `D:/Programming/App/Auralyn-OBS-rates`、本体はこの専用worktreeを使う。
通常checkoutと、以前の96kHz試作のソース・実行ファイル・生データは保護する。

## 検証

Rust共有fixture/実mapping/minor選択/送信中の割当解放0は3件成功。
受信側のSinc ON/OFF CTest各2件、同じ70秒入力の40条件も成功。
新3rateで20kHzを含む測定点のpower差は絶対0.000041dB未満、測定した折り返し成分は−113.853dB以下。
詳細・生データの場所・追加の結合試験は別repoの `docs/EXTENDED_RATES_VALIDATION_20261103.md` に記録する。

これらを実デバイスの高rate開始、マイク/VST、聴感、新DLLの実時間1時間、通常OBS導入・公開の合格へ転用しない。
Voicemeeterの現在の96kHz設定を勝手に88.2／176.4／192kHzへ変更せず、実デバイスの受入は対応機器・rateを決めて別に行う。
