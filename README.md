# Raspberry Pi シンセサイザー設計

![Raspberry Pi 5、USB MIDI 鍵盤、USB オーディオインターフェイスとスピーカーを並べたハードウェア構成イメージ](docs/images/raspberry-pi-5-hardware.png)

*ハードウェア構成イメージ（生成画像）*

![Raspberry Pi 5 シンセサイザーの全体構成。USB MIDI 鍵盤から Rust 音源と USB オーディオを経由してスピーカーへ出力し、外部 PC は SSH トンネル経由で状態とパラメーターを参照する。](docs/images/system-block-diagram.png)

日本語 · [English](docs/design.en.md) · [简体中文](docs/design.zh-CN.md) · [Docker テスト手順](docs/docker-testing.md)

USB MIDI 鍵盤で演奏し、USB オーディオ機器からステレオ出力する、オフライン動作のポリフォニック・シンセサイザーの初版設計案。基準機は Raspberry Pi 5 とし、音源を先に実装して実機で性能を測る。

## ハードウェアと OS

| 項目 | 初版の構成 |
| --- | --- |
| 本体と OS | Raspberry Pi 5、microSD、Raspberry Pi OS Lite 64-bit |
| 電源 | Raspberry Pi 公式 27 W USB-C PD 電源。5 V 系で 5 A を供給できる構成とする |
| 冷却 | Raspberry Pi Active Cooler。USB 機器を接続した状態で低電圧、温度、サーマルスロットリングを確認する |
| 演奏入力 | USB MIDI クラス準拠の鍵盤またはコントローラー |
| 音声出力 | USB Audio クラス準拠の機器。USB DAC のライン出力をアンプまたはアクティブスピーカーへ接続する。既定は 48 kHz。対応 DAC では最大 384 kHz を選択できる。[PCM 設定と検証手順](docs/docker-testing.md#384-khz-pcm) |

Raspberry Pi 5 のステレオ出力には外付け USB オーディオ機器を使う。本体に 3.5 mm アナログ音声端子はない。

[Raspberry Pi 5 のハードウェア仕様](https://www.raspberrypi.com/documentation/computers/raspberry-pi.html) · [Raspberry Pi 5 の製品発表](https://www.raspberrypi.com/news/introducing-raspberry-pi-5/) · [Raspberry Pi OS](https://www.raspberrypi.com/software/operating-systems/)

## ソフトウェア構成

```text
USB MIDI → ALSA Sequencer → 有界イベントキュー → Rust 音源 → ALSA PCM → USB オーディオ
プリセット・設定 ───────────→ 制御スレッド ──────→ 同じイベントキュー
```

- 制御スレッドで MIDI と設定変更を受け取り、単調時計の時刻を使って音声ブロック内の適用位置を決める。期限を過ぎたイベントは次に処理可能なフレームで適用する。
- 音源は各ボイスにオシレーター、ローパスフィルター、振幅 ADSR を持つ。正弦波と帯域制限した鋸歯状波から始め、8 ボイスを加算し、出力ゲインとピーク制限を適用する。空きがなければリリース中の最古のボイス、次に発音中の最古のボイスを再利用する。
- Note Off と Note On（velocity 0）を同じ終了処理へ渡す。同音の再打鍵は発音順で対応付け、ボイスを再利用した場合も古い Note Off が新しい発音を止めないよう管理する。入力切断時は該当入力のボイスを解放する。
- 音声生成処理ではボイスとバッファを事前確保し、動的確保・ロック・ディスクアクセス・ログを避ける。連続パラメーターの変更は平滑化する。キューが満杯になった場合はオーバーフローを通知し、音声側で滞留イベントを破棄して全ボイスを短いフェードで解放する。
- プリセットはバージョン番号付き JSON とし、波形、フィルター、ADSR、出力レベルを保存する。読み込み時に値域を検証し、設定全体をブロック境界で反映する。保存時は同じディレクトリの一時ファイルを書き終えてから置き換える。
- PCM のアンダーラン件数を記録し、回復可能なエラーには `snd_pcm_recover()` を使う。USB 出力の切断時は指定デバイスを再探索し、再接続時は無音から開始する。

[ALSA PCM リファレンス](https://alsa.alsa-project.org/alsa-doc/alsa-lib/pcm.html) · [ALSA Sequencer リファレンス](https://www.alsa-project.org/alsa-doc/alsa-lib/seq.html)

## 音源とエフェクト

ピアノ、スペクトル合成、弓弦、アナログシンセを `--instrument` で選択できます。 [起動方法と MIDI CC 対応表](docs/instruments.md)

## 実機検証

1. `aplay -l` と `aconnect -l` で機器を確認する。PCM は 48 kHz・ステレオ・128 フレーム周期・3 周期のバッファを初期値とし、ALSA が実際に受理した値を記録する。128 フレームは約 2.67 ms の処理周期で、演奏時の総遅延は別に測る。
2. 8 音の持続演奏と連続 CC を組み合わせて 30 分間動かす。初期の合格目標は xrun 0 件。安定しない場合は 256 フレーム周期で再測定し、遅延と安定性を比較する。
3. MIDI 送信と同時にトリガーを出す試験器を使い、トリガーとライン出力の立ち上がりを同じ計測器で記録する。短いアタックの音色で 100 回測定し、発音遅延の中央値と p95 を記録する。初期目標は p95 で 20 ms 以下。
4. 同音連打、9 音目の発音、MIDI・オーディオの抜き差し、破損プリセットを確認する。測定表には Pi の型番、OS、音声機器、実効 PCM 設定、電源・冷却構成、温度、低電圧とサーマルスロットリングの有無、xrun 件数を残す。

## ロードマップ

[実装順と完了条件](docs/roadmap.md)
