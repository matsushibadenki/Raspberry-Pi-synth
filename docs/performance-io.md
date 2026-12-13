# Performance I/O / 演奏用入出力 / 演奏输入输出

## Routes and outputs / ルートと出力 / 路由及输出

```sh
synth --list-devices --no-midi-ci
synth --probe-pcm hw:CARD=USB,DEV=0 --pairs 2
synth 20:0 hw:CARD=USB,DEV=0 --live-route 0:1 analog --live-route 0:2 piano --output-pair 0:2 2 --sample-rate 384000 --pcm-format s32
```

**English**　Pair 1 uses hardware channels 1–2. This example sends the piano on MIDI channel 2 to hardware channels 3–4. Repeat `--output-pair GROUP:CHANNEL PAIR` for live routes or song tracks. Routes on the same pair are summed and peak-limited. The snapshot reports `output_pair` per route. For an I²S DAC, enable its board-specific audio driver, select its ALSA card and probe the rate and pair count.

**日本語**　ペア1は物理チャンネル1・2です。上の例ではMIDIチャンネル2のピアノを物理チャンネル3・4へ送ります。`--output-pair` はライブ・ソングのルートごとに指定でき、同じ出力ペアの音を加算してピークを制限します。モニターの `output_pair` で割り当てを確認できます。I²S DACは基板指定のドライバーを有効にし、ALSAカード名でレートとペア数を照会します。

**简体中文**　第 1 对输出对应物理通道 1–2。上例将 MIDI 通道 2 的钢琴送到物理通道 3–4。可为实时路由或歌曲轨道重复指定 `--output-pair`。分配到同一对输出的信号先求和再限峰。监控快照中的 `output_pair` 显示各路由的分配。I²S DAC 需启用板卡指定的驱动，再按 ALSA 卡名查询采样率及输出对数。

## Stereo compressor

```sh
synth 24:0 hw:CARD=USB,DEV=0 --compressor-settings docs/examples/compressor.json
```

**日本語**　ライブの各ルートではコーラス、ディレイ、エフェクトグラフの前で動作します。ソングでは設定オブジェクトを各トラックの `compressor` に入れます。`--compressor-db -18` とトラックの `"compressor_db": -18` も利用でき、省略した設定は4:1、ニー6 dB、ピーク検出、アタック3 ms、リリース80 msです。左右の検出値の大きい方から求めた同じゲインを両チャンネルに適用し、先読み遅延を追加しません。アタックとリリースはゲインリダクションの時定数です。

**English**　The compressor runs per live route before chorus, delay and the effects graph. For a song track, place the settings object under `compressor`. The existing `--compressor-db -18` and track `"compressor_db": -18` use a 4:1 ratio, 6 dB knee, peak detection, 3 ms attack and 80 ms release. The louder detector channel drives the same gain on both channels, with no lookahead latency. Attack and release specify gain-reduction time constants.

**简体中文**　压缩器在每条实时路由的合唱、延迟和效果图之前运行。歌曲中可把配置对象放在轨道的 `compressor` 字段下。原有 `--compressor-db -18` 及轨道的 `"compressor_db": -18` 使用 4:1 比率、6 dB 拐点、峰值检测、3 ms 启动和 80 ms 释放。以检测值较大的通道计算统一增益并应用到两侧，无前瞻延迟。启动和释放为增益衰减的时间常数。

| Field | Range / 範囲 / 范围 |
| --- | --- |
| `threshold_db` | −60–0 dBFS |
| `ratio` | 1–40 |
| `knee_db` | 0–24 dB, 0 = hard knee |
| `attack_ms`, `release_ms` | 0–200 ms, 1–2000 ms |
| `detector`, `rms_ms` | `"peak"` or `"rms"`, 1–100 ms |
| `sidechain_hp_hz` | 0–300 Hz, 0 = off |
| `makeup_db`, `mix` | −24–+24 dB, 0–1 |

[Settings example](examples/compressor.json) · [Feed-forward compressor design (Giannoulis, Massberg & Reiss)](https://aes.org/publications/elibrary/elibrary-page/?id=16354)

## Network MIDI and OSC / ネットワークMIDIとOSC / 网络 MIDI 与 OSC

```sh
synth --midi-names "CLIENT" "PORT" hw:CARD=USB,DEV=0
synth --osc-listen 127.0.0.1:9000 hw:CARD=USB,DEV=0 --live-route 0:1 analog
python3 scripts/sensor-cc.py /sys/bus/iio/devices/iio:device0/in_voltage0_raw --range 0 4095 --cc 74
```

| OSC address | Type tag | Arguments |
| --- | --- | --- |
| `/note` | `,iii` | MIDI channel 1–16, key 0–127, velocity 0–127 (0 releases) |
| `/cc` | `,iii` | MIDI channel 1–16, controller 0–127, value 0–127 |
| `/midi` | `,m` | Four bytes: group 0–15, status, data 1, data 2 |
| `/ump` | `,i` or `,ii` | One 32-bit system/MIDI 1.0 message or one 64-bit MIDI 2.0 channel voice message |

**English**　For RTP-MIDI or BLE MIDI, connect the peer using rtpmidid or a MIDI-enabled BlueZ installation and use the ALSA client and readable port names from device listing. The bridge owns the network session. For OSC, choose the receiving IP explicitly. Send one immediate OSC message per UDP datagram, using network byte order. `/note` and `/cc` use group 0. Sensor input reads a Linux IIO attribute in a separate process and sends CC only when its mapped value changes. Set the range to the sensor's measured endpoints. The SSH monitor continues to use its own loopback TCP port. [rtpmidid](https://github.com/davidmoreno/rtpmidid) · [BlueZ MIDI profile](https://github.com/bluez/bluez/blob/master/profiles/midi/midi.c) · [OSC 1.0](https://opensoundcontrol.stanford.edu/spec-1_0.html)

**日本語**　RTP-MIDIはrtpmidid、BLE MIDIはMIDI対応のBlueZで機器を接続し、一覧に出たALSAのクライアント名と読み取り可能なポート名を指定します。OSCは待ち受けるIPを指定し、UDPデータグラム1個に即時メッセージを1個、ネットワークバイト順で送ります。`/note` と `/cc` はグループ0です。センサーは別プロセスでIIO属性を読み、実測範囲を0〜127に変換し、値が変わった時だけCCを送ります。モニターには従来のSSHトンネルを使います。

**简体中文**　RTP-MIDI 通过 rtpmidid、BLE MIDI 通过启用 MIDI 的 BlueZ 连接设备，然后使用设备列表中的 ALSA 客户端名和可读端口名。OSC 需指定监听 IP，每个 UDP 数据报发送一条立即生效的消息，采用网络字节序。`/note` 和 `/cc` 使用组 0。传感器由独立进程读取 IIO 属性，按实测范围映射至 0–127，仅在值变化时发送 CC。监控仍使用原有 SSH 隧道。

## CV/Gate

```sh
synth --midi-cv 20:0 1 calibration.json
```

| JSON field | English | 日本語 | 简体中文 |
| --- | --- | --- | --- |
| `pitch_raw`, `gate_raw` | Distinct writable DAC raw attributes (paths) | ピッチ用・ゲート用の異なるDAC出力属性のパス | 两个独立可写的 DAC 输出属性路径 |
| `reference_note`, `reference_code` | Reference MIDI key and its measured DAC code | 基準のMIDIノートと実測したDACコード | 参考 MIDI 音符及其实测 DAC 码值 |
| `codes_per_octave`, `max_code` | Measured codes per octave and maximum valid code | 実測した1オクターブ分のコード差と有効な最大値 | 每八度实测码值之差及最大有效码值 |
| `gate_off`, `gate_on` | Calibrated codes for both gate states | ゲートのオフ・オンに対応する校正値 | 门控关闭、开启的校准码值 |

**English**　Run the bridge alongside playback. The selected MIDI 1.0 channel drives a monophonic last-note-priority output with ±2-semitone bend. Releasing the newest key restores the previous held pitch. Gate returns to its off code on disconnect or orderly shutdown. Calibrate both outputs for the DAC, output circuit and destination.

**日本語**　演奏プロセスと並行して起動します。指定したMIDI 1.0チャンネルを後着優先の単音に変換し、ベンド幅は上下2半音です。最後に押した鍵盤を離すと直前の保持音に戻り、切断・通常終了時にゲートをオフにします。両出力のコード値は使用するDAC、出力回路、接続先に合わせて校正してください。

**简体中文**　此桥接进程可与播放并行运行。选定的 MIDI 1.0 通道使用后按音优先的单音输出，弯音范围为上下两个半音。松开最近按下的键会回到上一个按住的音高，断开连接或正常退出时关闭门控。两个输出均需根据 DAC、输出电路及目标设备进行校准。
