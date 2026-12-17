# 移植した音源とエフェクト / Ported instruments and effects / 移植的音源与效果

```sh
cargo run --release --locked --bin synth -- \
  --midi-names "Controller name" "Port name" hw:CARD=USB,DEV=0 \
  --instrument strings --chorus-mix 0.20 --reverb-mix 0.15 --sample-rate 48000
```

[サンプラーの録音・編集・再生 / Sampler recording, editing, and playback / 采样器录音、编辑与播放](sampler.md)

## Live MIDI routes

```sh
target/release/synth --ump /dev/snd/umpC1D0 hw:CARD=USB,DEV=0 \
  --live-route 0:1 piano --live-route 1:2 sampler samples/bank.json \
  --sample-rate 384000 --pcm-format s32 --monitor
```

```sh
target/release/synth 20:0 hw:CARD=USB,DEV=0 \
  --live-route 0:1 piano --live-route 0:2 sampler samples/bank.json --monitor
```

**日本語**　機器名とバンクのパスを置き換えて使います。`--live-route グループ:チャンネル 音源名` をルートごとに指定し、`sampler` の直後にはバンクJSONを指定します。UMPのグループは0〜15、ALSA Sequencerは0、チャンネルはどちらも1〜16です。UMPでは従来の `--ump-route` を併用でき、そのルートは全体の `--instrument` と `--sample-bank` を使います。

各ルートは起動時に準備され、同じWAVは共有します。同じ音程を同時に弾いても、Note Off、CC、ピッチベンドは受信ルートだけに作用します。`--program-bank` を指定した場合、Program Changeはそのルートの音源にプリセットを適用します。最初に指定したルートがパネル操作とソング録音の入力です。パネルを使う場合は先頭に `basic` または `analog` を指定します。ソングトラックにはライブ入力と異なるアドレスを割り当てます。`--rhythm` はサンプラールートで再生します。SSHトンネル経由の `GET /api/v1/snapshot` で `routes[].instrument`、グループ、チャンネル、発音数、選択中のプログラムを確認できます。

**English**　Replace the device names and bank path in the examples. Repeat `--live-route GROUP:CHANNEL INSTRUMENT`, with the bank JSON immediately after `sampler`. UMP accepts groups 0–15, ALSA Sequencer uses group 0, and both use channels 1–16. On UMP, additional `--ump-route` entries inherit the global `--instrument` and `--sample-bank`.

Routes are prepared at startup and share decoded WAVs. Note Off, CC and pitch bend affect the receiving route, including when routes play the same note. With `--program-bank`, Program Change applies a preset to that route’s instrument. The first live route receives panel controls and supplies notes for song recording. Select `basic` or `analog` first when using the panel. Assign song tracks distinct addresses. A `--rhythm` pattern plays on sampler routes. Read `routes[].instrument` alongside the group, channel, voice count and selected program via `GET /api/v1/snapshot` over the SSH tunnel.

**简体中文**　请替换示例中的设备名和采样库路径。为每个路由指定 `--live-route 组:通道 音源`，在 `sampler` 后紧跟采样库 JSON。UMP 的组范围为 0–15，ALSA Sequencer 使用组 0，两者的通道均为 1–16。UMP 还可以使用原有的 `--ump-route`，这些路由继承全局 `--instrument` 和 `--sample-bank`。

系统在启动时准备各路由并共享已解码的 WAV。即使多个路由演奏相同音高，Note Off、CC 和弯音也只作用于收到消息的路由。指定 `--program-bank` 后，Program Change 将预设应用到该路由的音源。首条实时路由接收面板操作并为歌曲录音提供音符。使用面板时将 `basic` 或 `analog` 设为首条路由。请为歌曲轨道分配独立地址。`--rhythm` 节奏型在采样器路由上播放。通过 SSH 隧道访问 `GET /api/v1/snapshot`，可在 `routes[].instrument` 查看各路由音源，并查看组、通道、发音数和选中的程序。

**Basic / Analog output level**

- 日本語　ベロシティを二重に正規化していた処理を修正しました。旧版で作ったプリセットを初めて鳴らす際は、再生機器の音量を下げてから調整してください。
- English　Basic and analog voices now normalize velocity once. Start with a low playback volume when first using presets created with the previous gain behavior.
- 简体中文　基础与模拟音源现在只对力度归一化一次。首次使用旧版音色时，请先调低播放设备的音量，再按需调整。

## Piano F1

```sh
target/release/synth 20:0 hw:CARD=USB,DEV=0 \
  --live-route 0:1 piano --live-route 0:2 piano-cfx \
  --sample-rate 384000 --pcm-format s32
```

| Instrument | Concert grand |
| --- | --- |
| `piano` | F1 |
| `piano-cfx` | CFX |
| `piano-d274` | D-274 |
| `piano-d282` | D-282 |

**日本語**　4種類は弦スケールと構造共鳴が異なります。DSPは響板・筐体・蓋からの放射も計算します。単独で使う場合は `--instrument piano-d274` のように指定します。弦と響板のバッファはルートごとに起動時に準備します。CC64で半ペダルを含むダンパーの位置、CC66で踏んだ時点に押さえている鍵のソステヌート、CC67でソフトペダルを操作します。MIDI 1.0とMIDI 2.0の打鍵・離鍵速度をハンマーと鍵盤・ダンパーの動作に反映します。DSPは出力レートで動作し、384 kHzでは収録済みの96 kHzの鍵盤別レベル校正を使います。

**English**　The four models differ in string scale and structural resonance. The DSP also models radiation from the soundboard, cabinet, and lid. Use `--instrument piano-d274` to select a single instrument. Each route prepares its string and soundboard buffers at startup. CC64 controls damper position including half-pedaling, CC66 sustains keys held when the pedal goes down, and CC67 operates the soft pedal. MIDI 1.0 and 2.0 attack and release velocities drive the hammer, key, and damper models. DSP runs at the output rate. At 384 kHz it uses the supplied 96 kHz per-key level calibration.

**简体中文**　四种型号采用不同的弦列设计和结构共鸣。DSP 也模拟音板、琴体和琴盖的声音辐射。使用 `--instrument piano-d274` 可选择单一音源。各路由在启动时准备琴弦和音板缓冲区。CC64 控制制音器位置并支持半踏板，CC66 保持踩下踏板时已经按住的琴键，CC67 控制弱音踏板。MIDI 1.0 和 MIDI 2.0 的击键与松键力度驱动琴槌、琴键和制音器模型。DSP 按输出采样率运行，在 384 kHz 下使用已有的 96 kHz 逐键电平校准。

Source / 移植元 / 源码　`Piano/NativeEngine/F1` at `e9505f24e15c543d3fd43926aa5533ea13ecb146`. [MIT license](../engines/piano/LICENSE)

## MPE lower zone

```sh
target/release/synth 20:0 hw:CARD=USB,DEV=0 \
  --instrument analog --mpe-lower 8 --sample-rate 384000 --pcm-format s32 --monitor
```

**日本語**　MPEコントローラーをLower Zoneに設定し、上の例ではチャンネル1をマネージャー、2〜9をメンバーにします。`--mpe-lower N` は起動時のメンバー数（0〜15）です。先頭ライブルートのチャンネル1に `basic` または `analog` を指定してください。ALSA Sequencerと、UMP上のMIDI 1.0 Channel Voiceメッセージに対応します。ゾーン外のチャンネルには別の音源を割り当てられます。

メンバーのピッチベンドの初期値は±48半音、CC74は64を中心に音色のカットオフを1/8〜8倍、チャンネルプレッシャーは発音ゲインを1〜2倍にします。ベンドは5 ms、カットオフとゲインは10 msで平滑化します。マネージャーのベンド（±2半音）、サステインペダル、Program Changeはゾーン全体に作用します。ゾーン全体で8ボイスを共有し、同一メンバーで重ねた音には同じ表現がかかります。発音前のコントローラー値も反映します。モニターの `routes[].mpe_lower_members` で設定を確認できます。先頭ライブルートのメンバー表現をソングに録音できます。[録音手順](groovebox.md#mpe-loop-expression)

**English**　Set the controller to the lower zone. The example uses channel 1 as manager and channels 2–9 as members. Set `--mpe-lower N` to the initial size (0–15) and select `basic` or `analog` on channel 1 of the first live route. Use ALSA Sequencer or MIDI 1.0 Channel Voice packets over UMP. Channels outside the zone remain available for other live instruments.

Member pitch bend defaults to ±48 semitones. CC74 scales the patch cutoff from 1/8 to 8 times its value, centered at 64. Channel pressure scales note gain from 1 to 2. Bend ramps take 5 ms and cutoff and gain ramps take 10 ms. Manager bend (±2 semitones), sustain and Program Change affect the zone. The zone shares eight voices. Notes held on the same member share expression, including controller values sent before Note On. Read the configured size in `routes[].mpe_lower_members`. The first live route can record member expression into song loops. [Recording setup](groovebox.md#mpe-loop-expression)

**简体中文**　将控制器设为下部区域。示例中通道 1 为管理通道，通道 2–9 为成员通道。`--mpe-lower N` 指定初始成员数（0–15）。请在首条实时路由的通道 1 上选择 `basic` 或 `analog`。支持 ALSA Sequencer 和 UMP 上的 MIDI 1.0 通道语音消息。区域外的通道仍可分配其他音源。

成员通道的默认弯音范围为 ±48 个半音。CC74 以 64 为中心，将音色截止频率缩放至 1/8–8 倍。通道压力将发音增益缩放至 1–2 倍。弯音平滑时间为 5 ms，截止频率与增益为 10 ms。管理通道的弯音（±2 个半音）、延音踏板和 Program Change 作用于整个区域。全区共用八个声部，同一成员通道上按住的音符共享表情，起音前发送的控制值也会生效。通过 `routes[].mpe_lower_members` 查看区域大小。首条实时路由可将成员表情录入歌曲循环。[录制步骤](groovebox.md#mpe-loop-expression)

### Controller configuration during playback

| MIDI channel | CC101 | CC100 | CC6 | Result |
| --- | ---: | ---: | ---: | --- |
| 1 | 0 | 6 | 8 | Enable members on channels 2–9 |
| 1 | 0 | 0 | 12 | Set manager pitch bend to ±12 semitones |
| 2 | 0 | 0 | 24 | Set pitch bend on all active members to ±24 semitones |
| 1 | 0 | 6 | 0 | Disable the lower zone |

**日本語**　表の各行は、同じチャンネルで左から順に送る3つのMIDI CCです。`--mpe-lower 0` で起動すると、コントローラーからの設定を待ちます。RPN 6を受理するたびにベンド幅はマネージャー±2半音、メンバー±48半音に戻ります。RPN 0は0〜96半音を整数で指定します。ほかのライブルートやソングトラックをまたぐ拡張は拒否され、元の構成で演奏が続きます。縮小で外れたメンバーの音は5 msでフェードします。

**English**　Send the three CCs in each row from left to right on the indicated channel. Start with `--mpe-lower 0` to wait for the controller to activate the zone. Each accepted RPN 6 restores the manager/member bend defaults of ±2/±48 semitones. RPN 0 takes whole semitones from 0 to 96. A live route or song track limits expansion to the free channels before it. A rejected request preserves the active configuration. Notes on removed members fade over 5 ms.

**简体中文**　在指定通道上从左到右发送每行的三个 CC。使用 `--mpe-lower 0` 启动可等待控制器启用区域。每次接受 RPN 6 都会将管理与成员通道的弯音范围恢复为 ±2 和 ±48 个半音。RPN 0 接受 0–96 个整数半音。若扩展会占用其他实时路由或歌曲轨道，则保留原配置。缩小区域时，被移除成员上的音符在 5 ms 内淡出。

| Monitor field | 日本語 | English | 简体中文 |
| --- | --- | --- | --- |
| `routes[].mpe_lower_members` | 現在のメンバー数 | Active members | 当前成员数 |
| `routes[].mpe.capacity` | 拡張できるメンバー数の上限 | Available member channels | 可用成员数上限 |
| `routes[].mpe.manager_bend_semitones` / `member_bend_semitones` | ベンド幅（半音） | Bend ranges in semitones | 弯音范围（半音） |
| `routes[].mpe.rejected_zone_changes` | 容量を超えた要求の累計 | Requests exceeding capacity | 超出容量的请求总数 |

## MPE upper zone

```sh
target/release/synth 20:0 hw:CARD=USB,DEV=0 \
  --live-route 0:1 basic --live-route 0:16 analog \
  --mpe-lower 6 --mpe-upper 8 --sample-rate 384000 --pcm-format s32 --monitor
```

| Zone | Manager | Members in this example |
| --- | ---: | --- |
| Lower | 1 | 2–7 |
| Upper | 16 | 15–8 |

**日本語**　Upper Zoneだけなら `--instrument analog --mpe-upper 8` で起動できます。マネージャーはチャンネル16で、RPN 6（CC101=0、CC100=6、CC6=メンバー数）を受け付けます。RPN 0、サステイン、Program Changeはゾーンごとに独立します。RPN 0をチャンネル16へ送るとマネージャーのベンド幅、アクティブなメンバーへ送るとそのゾーンの全メンバーのベンド幅が変わります。

両ゾーンを使う場合は同じグループにマネージャーを2つ予約します。メンバーは合計14チャンネルまでです。拡張先をもう一方のゾーンが使用中なら、先にそのゾーンを縮小してから拡張します。既存のライブルートとソングトラックも保護します。ソング録音とパネルの操作対象は先頭ルートです。

**English**　For upper zone alone, start with `--instrument analog --mpe-upper 8`. Channel 16 accepts RPN 6 (CC101=0, CC100=6, CC6=member count). Each zone has its own bend ranges, sustain and Program Change. Send RPN 0 on channel 16 for the manager bend range, or on any active upper member for the bend range of all upper members.

With both zones configured, two managers in the same group leave up to 14 member channels in total. To expand into channels held by the other zone, shrink that zone first. Assigned live routes and song tracks also limit expansion. The first route supplies song recording and panel controls.

**简体中文**　单独使用上部区域时，可通过 `--instrument analog --mpe-upper 8` 启动。通道 16 接受 RPN 6（CC101=0、CC100=6、CC6=成员数）。两个区域分别处理弯音范围、延音踏板和 Program Change。在通道 16 发送 RPN 0 可设置管理通道的弯音范围，在任一活动成员通道发送则可设置该区域所有成员的弯音范围。

同时启用两个区域会在同一组内预留两个管理通道，共可使用 14 个成员通道。扩展前请先在另一区域释放所需通道。系统也会保留已分配的实时路由和歌曲轨道。歌曲录音与面板操作使用第一条路由。

| Monitor field | 日本語 | English | 简体中文 |
| --- | --- | --- | --- |
| `routes[].mpe.zone` | ゾーン種別 | Zone (`lower` or `upper`) | 区域类型 |
| `routes[].mpe.active_members` | 現在のメンバー数 | Active member count | 当前成员数 |
| `routes[].mpe.available_members` | 現時点で設定できる総メンバー数の上限 | Maximum total size with the other zone as configured | 考虑另一区域后的成员数上限 |

[MIDI Association MPE specification](https://midi.org/mpe-midi-polyphonic-expression)

## 日本語

Pi 5 で実行し、MIDI ポート名と DAC 名を環境に合わせて変更してください。UMP 入力では同じ音源とエフェクトのオプションを `--ump` に追加できます。音源は起動時に選択され、各 UMP ルートが独立した状態を持ちます。

| `--instrument` | 音源 | 主な演奏操作 |
| --- | --- | --- |
| `basic`（既定） | 既存の8音ポリフォニック音源 | 従来の CC・ピッチベンド |
| `piano`、`piano-cfx`、`piano-d274`、`piano-d282` | [Piano F1 の物理モデリング音源](#piano-f1) | CC64 ダンパー、CC66 ソステヌート、CC67 ソフトペダル、離鍵速度 |
| `spectral` | Spectral Dynamics Synthesis の倍音拡散・側帯波合成 | CC1 動き、CC64 サステイン、CC74 明るさ、ピッチベンド |
| `strings` | Strings の弓弦ウェーブガイド・胴鳴り・ルーム処理 | CC1 表現、CC64 サステイン、CC68 レガート、CC74 明るさ、CC80 ピチカート、CC81 スピッカート、ピッチベンド |
| `analog` | Synth の信号経路を参考にした2基のオシレーター・非線形4段ラダー・VCA | 既存の ADSR・カットオフ・波形 CC、ピッチベンド |

`--chorus-mix` は Dimension 由来のステレオコーラス、`--reverb-mix` は Sky 由来の8ディレイ FDN リバーブを有効にします。値は 0〜1 です。対応オプションを指定した場合、CC93 でコーラス、CC91 でリバーブのミックスを演奏中に変更できます。バッファは起動時に確保します。

プリセットと Program Change は選択中の音源に設定を適用します。ピアノ・スペクトル・ストリングスで共通に反映されるのは音源ゲイン、パン、ミックスゲイン、ディレイです。音源の種類、コーラスとリバーブのミックス、音源固有の演奏 CC はプリセットに保存されません。ピアノは固定調律です。

音源は ALSA の 44.1〜384 kHz 経路で動く構成です。Pi 5 実機での音色比較、384 kHz 時の発音数・xrun・CPU 負荷の測定は保留中です。追加エフェクトとパッチグラフは `--effects-graph` で指定できます。 [使用方法](effects-graph.md)

## English

Run the example on the Pi 5 with your MIDI port and DAC names. The same options work with `--ump`. The instrument is selected at startup and each UMP route has independent state.

| `--instrument` | Engine | Performance controls |
| --- | --- | --- |
| `basic` (default) | Existing eight-voice synth | Existing CC and pitch bend |
| `piano`, `piano-cfx`, `piano-d274`, `piano-d282` | [Piano F1 physical modeling](#piano-f1) | CC64 damper, CC66 sostenuto, CC67 soft pedal, release velocity |
| `spectral` | Spectral Dynamics Synthesis partial diffusion and sidebands | CC1 motion, CC64 sustain, CC74 brightness, pitch bend |
| `strings` | Strings bowed waveguide, body, and room | CC1 expression, CC64 sustain, CC68 legato, CC74 brightness, CC80 pizzicato, CC81 spiccato, pitch bend |
| `analog` | Synth-inspired dual oscillators, nonlinear four-pole ladder, and VCA | Existing ADSR, cutoff, and waveform CC, plus pitch bend |

`--chorus-mix` enables the Dimension-derived stereo chorus and `--reverb-mix` enables the Sky-derived eight-delay FDN reverb. Values range from 0 to 1. Providing the corresponding option also enables live mix control via CC93 for chorus and CC91 for reverb. Buffers are allocated at startup.

Presets and Program Change apply to the selected instrument. Piano, spectral, and strings share instrument gain, pan, mix gain, and delay settings. Presets do not store instrument selection, chorus/reverb mix, or instrument-specific performance controls. Piano uses fixed tuning.

The engines use the 44.1–384 kHz ALSA path. Listening comparisons and Pi 5 measurements for polyphony, xruns, and CPU load at 384 kHz are pending. Use `--effects-graph` for additional Synth effects and patch routing. [Usage](effects-graph.md)

## 简体中文

在 Pi 5 上运行示例时，请替换 MIDI 端口和 DAC 名称。`--ump` 同样支持这些选项。音源在启动时选择，各 UMP 路由拥有独立状态。

| `--instrument` | 音源 | 演奏控制 |
| --- | --- | --- |
| `basic`（默认） | 原有八复音合成器 | 原有 CC 和弯音 |
| `piano`、`piano-cfx`、`piano-d274`、`piano-d282` | [Piano F1 物理建模音源](#piano-f1) | CC64 制音踏板、CC66 持音踏板、CC67 弱音踏板、松键力度 |
| `spectral` | Spectral Dynamics Synthesis 的分音扩散和边带合成 | CC1 频谱运动、CC64 延音、CC74 亮度、弯音 |
| `strings` | Strings 的弓弦波导、琴体共鸣和房间效果 | CC1 表情、CC64 延音、CC68 连奏、CC74 亮度、CC80 拨弦、CC81 跳弓、弯音 |
| `analog` | 参考 Synth 的双振荡器、非线性四极梯形滤波器和 VCA | 原有 ADSR、截止频率和波形 CC，以及弯音 |

`--chorus-mix` 启用源自 Dimension 的立体声合唱，`--reverb-mix` 启用源自 Sky 的八延迟线 FDN 混响。取值为 0 至 1。指定对应选项后，可用 CC93 实时改变合唱混合比例，用 CC91 改变混响混合比例。缓冲区在启动时分配。

预设和 Program Change 应用于当前选定的音源。钢琴、频谱和弦乐共用音源增益、声像、混音增益和延迟设置。预设不会保存音源选择、合唱与混响比例或各音源特有的演奏控制。钢琴使用固定调律。

音源使用 44.1–384 kHz ALSA 路径。音色对比以及 Pi 5 上 384 kHz 的复音数、xrun 和 CPU 负荷仍待验证。使用 `--effects-graph` 加载更多 Synth 效果及连接图。 [使用说明](effects-graph.md)

[Piano F1 MIT license](../engines/piano/LICENSE) · [Roadmap](roadmap.md)

## Analog ladder filter

| MIDI | 日本語 | English | 简体中文 | Preset `parameters` |
| --- | --- | --- | --- | --- |
| CC74 | カットオフ／バンドパスの中心周波数 | Cutoff or band-pass center frequency | 截止频率或带通中心频率 | `cutoff_hz` (20–20000 Hz) |
| CC71 | レゾナンス | Resonance | 共振 | `filter_resonance` (0–1) |
| CC3 | フィルター入力のドライブ | Filter input drive | 滤波器输入驱动 | `filter_drive_db` (0–24 dB) |
| CC12 | 傾斜切り替え | Slope selection | 斜率切换 | `filter_slope` (`"12_db"` or `"24_db"`) |
| CC13 | フィルターの種類 | Filter mode | 滤波器类型 | `filter_mode` |

**日本語**　`--instrument analog`、または `--live-route` で指定した `analog` のルートに使います。4段ラダーの積分と飽和する帰還を同じサンプルで解き、各ボイスに独立した状態を持たせます。レゾナンス最大付近では発音中のボイスで自己発振が可能です。カットオフ、レゾナンス、ドライブは10 msで平滑化し、MIDI 1.0／2.0で操作できます。MPEではCC71とCC3をマネージャーチャンネルへ送ります。ドライブとレゾナンスの欄を省略した旧プリセットでは、0 dBと約0.321を使用します。フィルターを更新したため、旧プリセットの音色にも変化があります。

**English**　Use these controls on the `analog` instrument, including an analog live route. Each voice has its own four-pole ladder, with trapezoidal integrators and saturating feedback solved within the same sample. A held voice can self-oscillate near maximum resonance. Cutoff, resonance and drive ramp over 10 ms and are available over MIDI 1.0 and 2.0. Send CC71 and CC3 on the manager channel in MPE. Older presets without drive and resonance fields use 0 dB and about 0.321. The updated filter changes how those presets sound.

**简体中文**　这些控制适用于 `analog` 音源和使用该音源的实时路由。每个声部的四极梯形滤波器具有独立状态，梯形积分与饱和反馈在同一采样内求解。共振接近最大值时，持续发声的声部可以自激振荡。截止频率、共振和驱动参数均在 10 ms 内平滑变化，支持 MIDI 1.0 与 2.0。使用 MPE 时，请在管理通道发送 CC71 和 CC3。旧预设省略驱动和共振字段时，使用 0 dB 和约 0.321。滤波器更新会改变旧预设的音色。

| 傾斜 / Slope / 斜率 | MIDI 1.0 CC12 | MIDI 2.0 CC12 |
| --- | --- | --- |
| 12 dB/oct | 0–63 | `0x00000000`–`0x7FFFFFFF` |
| 24 dB/oct | 64–127 | `0x80000000`–`0xFFFFFFFF` |

| フィルターの種類 / Filter mode / 滤波器类型 | MIDI 1.0 CC13 | MIDI 2.0 CC13 | `parameters.filter_mode` |
| --- | --- | --- | --- |
| ローパス / Low-pass / 低通 | 0–42 | `0x00000000`–`0x55FFFFFF` | `"low_pass"` |
| ハイパス / High-pass / 高通 | 43–84 | `0x56000000`–`0xA9FFFFFF` | `"high_pass"` |
| バンドパス / Band-pass / 带通 | 85–127 | `0xAA000000`–`0xFFFFFFFF` | `"band_pass"` |

**日本語**　演奏中は対象のアナログ音源ルートへCC12とCC13を送ります。MPEではマネージャーチャンネルへ送ります。種類と傾斜を変えると、同じラダーの出力を10 msでクロスフェードし、発音やレゾナンスの状態を引き継ぎます。プリセットの `parameters.filter_mode` と `parameters.filter_slope` はProgram Changeで呼び出せます。省略時はローパス24 dB/octです。バンドパスでの12／24は2極／4極を表し、中心周波数から離れた帯域の両側でそれぞれ約6／12 dB/oct減衰します。

**English**　Send CC12 and CC13 to the analog route during playback. With MPE, send them on the manager channel. Mode and slope changes crossfade the outputs of a shared ladder over 10 ms while retaining voice and resonance state. Set `parameters.filter_mode` and `parameters.filter_slope` in a preset to recall them with Program Change. The default is 24 dB/oct low-pass. For band-pass, 12 and 24 denote two and four poles, with far-out attenuation of about 6 and 12 dB/oct on each side of the center frequency, respectively.

**简体中文**　演奏时向目标模拟音源路由发送 CC12 和 CC13。使用 MPE 时，请在管理通道发送。切换类型或斜率时，同一个梯形滤波器的输出在 10 ms 内交叉淡化，保留发声与共振状态。在预设中设置 `parameters.filter_mode` 和 `parameters.filter_slope` 后，可通过 Program Change 调用。省略时默认为 24 dB/oct 低通。带通模式下，12 和 24 分别表示两极和四极，在远离中心频率的两侧各以约 6 和 12 dB/oct 衰减。

**日本語**　96 kHz以下では2倍オーバーサンプリングとハーフバンドFIRでフィルター内部の非線形処理による折り返しを抑えます。この経路のFIR遅延は出力レートの7フレームです。96 kHzを超える場合はホストレートで処理します。実効カットオフは出力レートの42%以下です。

**English**　At rates up to 96 kHz, 2× oversampling and half-band FIRs reduce folding from the filter's nonlinear stages. The FIRs add seven frames at the output rate. Above 96 kHz the ladder runs at the host rate. The effective cutoff is capped at 42% of the output rate.

**简体中文**　采样率不超过 96 kHz 时，使用 2 倍过采样和半带 FIR 抑制滤波器非线性产生的混叠。FIR 引入输出采样率下的 7 帧延迟。超过 96 kHz 时，梯形滤波器以宿主采样率处理。实际截止频率最高为输出采样率的 42%。

[Nonlinear ladder modeling (Huovilainen)](https://www.dafx.de/paper-archive/details/UervgvkeeDC1a4sWDluM4Q) · [Bilinear ladder and self-oscillation (D’Angelo and Välimäki)](https://research.spa.aalto.fi/publications/papers/icassp13-moog/)

## Analog modulation

| MIDI CC | 操作 / Control / 控制 | Preset `parameters.modulation` |
| --- | --- | --- |
| 14 | クロスFM深度 / Osc B → Osc A linear FM depth / 振荡器 B → A 线性调频深度 | `cross_fm_depth` (0–2 × carrier frequency) |
| 15 | Osc Bの音程 / Osc B tuning / 振荡器 B 音高 | `oscillator_b_semitones` (−24–+24) |
| 48 | エンベロープ → Osc Aの音程 / Envelope → Osc A pitch / 包络 → 振荡器 A 音高 | `envelope_pitch_semitones` (−24–+24) |
| 49 | エンベロープ → カットオフ / Envelope → cutoff / 包络 → 截止频率 | `envelope_cutoff_octaves` (−8–+8) |
| 50 | Osc B → カットオフ / Osc B → cutoff / 振荡器 B → 截止频率 | `oscillator_cutoff_octaves` (−4–+4) |

**日本語**　アナログ音源のルートにCCを送り、MPEではマネージャーチャンネルを使います。CC15とCC48–50は中央で0になり、CC14は最小値でクロスFMを解除します。MIDI 2.0のCCは32ビットのまま変調量へ変換します。各ボイスは振幅用とは独立したADSRを持ち、変調量とOsc Bの音程は10 msで平滑化します。Osc Bの正弦成分でOsc Aを線形FMし、深度が十分なときは負の瞬時周波数も通過します。高音域では側波帯の余裕に応じてFM深度と鋸歯状波の倍音を抑えます。旧プリセットで `modulation` を省略したときの変調量は0です。

**English**　Send these CCs to an analog route or to the manager channel in MPE. CC15 and CC48–50 are zero at center. CC14 disables cross-FM at its minimum. MIDI 2.0 CCs retain their 32-bit resolution when mapped to modulation depth. Each voice carries a separate modulation ADSR, and depth and Osc B tuning ramp over 10 ms. The sine component of Osc B applies linear FM to Osc A. Its instantaneous frequency can cross zero when depth is high enough. At high pitches the DSP reduces FM depth and saw harmonics to leave room for sidebands. Older presets that omit `modulation` use zero depth.

**简体中文**　把这些 CC 发送至模拟音源路由，使用 MPE 时发送至管理通道。CC15 和 CC48–50 的中点为 0，CC14 在最小值关闭交叉调频。MIDI 2.0 CC 按 32 位精度映射到调制深度。每个声部拥有独立的调制 ADSR，调制量和振荡器 B 的音高在 10 ms 内平滑变化。振荡器 B 的正弦分量对 A 进行线性调频。深度足够时，瞬时频率可以穿过零点。高音区会按边带余量降低调频深度和锯齿波谐波。旧预设若省略 `modulation`，各调制深度为 0。

```json
{
  "envelope": {"attack_ms": 8.0, "decay_ms": 220.0, "sustain": 0.15, "release_ms": 160.0},
  "envelope_pitch_semitones": 2.0,
  "envelope_cutoff_octaves": 3.0,
  "oscillator_cutoff_octaves": 0.25,
  "cross_fm_depth": 0.55,
  "oscillator_b_semitones": 7.0
}
```

このオブジェクトは `parameters.modulation` に入れます。 / Put this object under `parameters.modulation`. / 将此对象放在 `parameters.modulation` 中。

[Poly Mod reference (Sequential)](https://www.sequential.com/wp-content/uploads/2021/02/Prophet-5-Users-Guide-1.3.pdf#page=45)

## オーケストラ物理モデル / Orchestral physical models / 管弦乐物理模型

```sh
cargo run --release --locked --bin synth -- \
  --midi-names "Controller name" "Port name" hw:CARD=USB,DEV=0 \
  --instrument clarinet --sample-rate 384000
```

| 楽器群 / Family / 类别 | `--instrument` |
| --- | --- |
| 木管 / Woodwinds / 木管 | `flute`, `clarinet`, `oboe`, `bassoon` |
| 金管 / Brass / 铜管 | `trumpet`, `horn`, `trombone`, `tuba` |
| 打楽器 / Percussion / 打击乐 | `timpani`, `snare-drum`, `bass-drum`, `xylophone`, `glockenspiel`, `cymbal` |

木管・金管は管の反射を遅延線で表現し、ジェット、リード、唇に着想を得た励振特性を切り替えます。CC2 は息の強さ、CC74 は管の音色、CC64 はサステイン、ピッチベンドは±2半音です。打楽器は打鍵で複数の共鳴を励振し、ベロシティに応じて打撃の強さと硬さを変えます。Note Off 後も自然に減衰します。

Woodwinds and brass model bore reflections with delay lines and jet-, reed-, or lip-inspired excitation. CC2 controls breath pressure, CC74 controls tone, CC64 controls sustain, and pitch bend spans ±2 semitones. Percussion triggers damped resonators with velocity-dependent strike strength and hardness. A strike continues to decay after Note Off.

木管和铜管用延迟线模拟管内反射，并使用参考气流、簧片或嘴唇的激励特性。CC2 控制气息，CC74 控制音色，CC64 控制延音，弯音范围为 ±2 个半音。打击乐由击键激发多个衰减共鸣，力度影响敲击强度和硬度。收到 Note Off 后仍自然衰减。

各エンジンの同時発音はルートごとに最大8音で、描画中にボイスや共鳴バッファを確保する処理はありません。これらは初期の近似モデルです。楽器ごとの音域、指使い、奏法、実測音色との比較、および Pi 5 上での384 kHz時の負荷は今後の検証対象です。

Each engine has eight voices per route and prepares voice and resonance storage before rendering. These are initial approximations. Instrument ranges, fingering, articulations, comparisons with recorded instruments, and 384 kHz performance on Pi 5 remain to be validated.

各引擎在每条路由支持最多八个发音，且在渲染前分配发音和共鸣存储。这些是初步近似模型。各乐器的音域、指法、奏法、与实录音色的比较以及 Pi 5 上 384 kHz 的运行负荷仍待验证。

### 独奏弦 / Solo strings / 独奏弦乐

| 楽器 / Instrument / 乐器 | `--instrument` | モデルの実音域 / Modeled sounding range / 模型实际音域 |
| --- | --- | --- |
| ヴァイオリン / Violin / 小提琴 | `violin` | G3–E7 (55–100) |
| ヴィオラ / Viola / 中提琴 | `viola` | C3–A6 (48–93) |
| チェロ / Cello / 大提琴 | `cello` | C2–C6 (36–84) |
| コントラバス / Double bass / 低音提琴 | `double-bass` | E1–C5 (28–72) |

4楽器は共通の弓弦ウェーブガイドを使い、胴の共鳴周波数と減衰、駒の応答、弓の立ち上がり、はじく位置を楽器ごとに変更します。表はこの実装の演奏範囲です。コントラバスも実音の MIDI ノートを入力します。各ルートで最大8音を処理し、対応音域に合わせて遅延線を起動時に確保します。

The four instruments share a bowed-string waveguide with individual body modes and decay times, bridge response, bow attack, and pluck points. The table lists the playable ranges of these models. Send sounding-pitch MIDI notes for the double bass as well. Each route supports up to eight voices and sizes its delay storage for the range at startup.

四种乐器共用弓弦波导，并分别配置琴体共鸣频率与衰减、琴桥响应、起弓时间和拨弦位置。表内为模型的可演奏音域。低音提琴也使用实际音高的 MIDI 音符。各路由最多支持八音复音，启动时按所需音域分配延迟线。

| MIDI CC | 操作 / Action / 操作 |
| --- | --- |
| 1 | 表現 / Expression / 表情 |
| 2 | 弓圧 / Bow pressure / 弓压 |
| 4 | 弓の位置。値が大きいほど駒寄り / Bow position. Higher values move toward the bridge / 运弓位置。数值越大越靠近琴桥 |
| 5 | 弓速と方向。中央で停止 / Signed bow speed. Center stops the bow / 弓速与方向。中点停止 |
| 64 | サステイン / Sustain / 延音 |
| 68 | レガート。押鍵が重なると同じ弓弦の状態で音程を移す / Legato. Overlapping keys retune the same sounding string / 连奏。重叠按键在同一发音弦上变调 |
| 74 | 明るさ / Brightness / 亮度 |
| 80 | ピチカート。Note Off 後も自然に減衰 / Pizzicato. Plucks decay after Note Off / 拨弦。收到 Note Off 后自然衰减 |
| 81 | スピッカート / Spiccato / 跳弓 |

従来の弦セクションは `--instrument strings` で選択できます。独奏弦の共鳴値は初期調整値です。録音との比較と Pi 5 実機での384 kHz測定は保留です。

Use `--instrument strings` for the existing section. The solo resonances are initial voicings. Comparison with recordings and measurement at 384 kHz on Pi 5 remain pending.

原有弦乐组使用 `--instrument strings`。独奏弦乐的共鸣使用初始调校值。实录对比与 Pi 5 上的 384 kHz 测量仍待验证。

独奏弦4楽器はMIDI 1.0のポリフォニック・キープレッシャーとMIDI 2.0の32ビット・ポリフォニック・プレッシャーを受け付けます。値を上げると対象の押鍵中の音だけ弓圧が増し、0でCC2の基準に戻ります。約12 msで平滑化し、弓返しやレガートで弦の振動を引き継ぎます。レガートから元の押鍵音へ戻ると、その音のプレッシャーも復元します。

The four solo strings accept MIDI 1.0 Polyphonic Key Pressure and MIDI 2.0 32-bit Poly Pressure. Higher values add bow force to the addressed held note. Zero returns it to the CC2 setting. Changes ramp over about 12 ms. Bow reversals and legato preserve the string vibration. Returning to a held note in legato restores its pressure.

四种独奏弦乐支持 MIDI 1.0 复音触后与 MIDI 2.0 的 32 位复音触后。提高数值只增加指定按住音符的弓压，设置为 0 则恢复 CC2 的基础弓压。变化在约 12 毫秒内平滑完成。换弓和连奏会保留弦振动。连奏返回仍按住的音符时恢复该音符的触后值。

### 木管の音域・運指と奏法 / Woodwind ranges, fingering, and articulation / 木管音域、指法与奏法

| 楽器 / Instrument / 乐器 | `--instrument` | モデルの実音域 / Modeled sounding range / 模型实际音域 |
| --- | --- | --- |
| フルート / Flute / 长笛 | `flute` | C4–D7 (60–98) |
| クラリネット / Clarinet / 单簧管 | `clarinet` | D3–B♭6 (50–94) |
| オーボエ / Oboe / 双簧管 | `oboe` | B♭3–A6 (58–93) |
| ファゴット / Bassoon / 巴松管 | `bassoon` | B♭1–E5 (34–76) |

表はこの実装の演奏範囲です。MIDI の入力には実音を使います。ノートから音孔の開口とレジスターを選び、管の損失、励振、音孔からの放射を変えます。運指は音響上の近似で、個々のキーや替え指はモデル化していません。

These are the playable ranges of the models. Send MIDI notes at sounding pitch. Notes select effective vent openings and registers that change bore loss, excitation, and tone-hole radiation. Fingering is an acoustic approximation. Individual keys and alternate fingerings remain outside this model.

表内为模型的可演奏音域。请发送实际音高的 MIDI 音符。音符选择等效开孔和音区，改变管内损耗、激励和音孔辐射。指法为声学近似，暂未建模单个按键和替代指法。

| MIDI | 操作 / Action / 操作 |
| --- | --- |
| CC2 | 息の強さ / Breath pressure / 气息强度 |
| CC64 | サステイン / Sustain / 延音 |
| CC68 | レガートのオン・オフ / Legato on/off / 连奏开关 |
| CC73 | タンギングの強さ / Tongue attack strength / 吐音强度 |
| CC74 | 管の明るさ / Bore brightness / 管体亮度 |
| Note On velocity | 息の立ち上がりとタンギングの強弱 / Attack and tongue emphasis / 起音及吐音强弱 |

レガートをオンにしてから押鍵を重ねると、同じ管の状態を引き継ぎながら新しい音程と運指へ移ります。最後の鍵を離すと、前に押した鍵が残っていればその音に戻ります。同音の再打鍵ではタンギングが入ります。音域に合わせて遅延線を確保し、ノートごとの係数は起動時に計算します。

With legato enabled, overlapping notes glide to the new pitch and fingering while keeping the bore history. Releasing the latest key returns to the previous held note. Repeated strikes of the same note trigger tonguing. Delay storage is sized to the playable range and per-note coefficients are computed at startup.

启用连奏后，重叠音符在保留管内历史的同时滑到新的音高和指法。松开最新按键时回到仍按住的前一个音。同音重复击键触发吐音。启动时按音域分配延迟线并预计算逐音符系数。

### 金管の管長と奏法 / Brass tube length and articulation / 铜管管长与奏法

| 楽器 / Instrument / 乐器 | `--instrument` | 基準実音域 / Base sounding range / 基准实际音域 |
| --- | --- | --- |
| トランペット / Trumpet / 小号 | `trumpet` | F♯3–C6 (54–84) |
| ホルン / Horn / 圆号 | `horn` | B♭1–F5 (34–77) |
| トロンボーン / Trombone / 长号 | `trombone` | E2–C5 (40–72) |
| チューバ / Tuba / 大号 | `tuba` | C1–F4 (24–65) |

MIDI ノートは開放バルブ・第1ポジションでの基準実音です。バルブとスライドは管を延長し、発音中の基準音を下げます。押鍵の音域は表の範囲です。唇の共鳴とベルの放射は楽器ごとに異なり、息の強さは音量と励振による倍音の出方を変えます。

Send the base sounding pitch with valves open or the slide in first position. Valve and slide controls lengthen the bore and lower the sounding pitch, including while notes are held. The table gives the accepted Note On range. Lip resonance and bell radiation vary by instrument. Breath pressure changes both level and harmonic content.

发送开阀或滑管处于第一把位时的基准实际音高。按阀或拉出滑管会延长管长并降低实际音高，持续发音时也可操作。表内为可接收的 Note On 音域。唇振共鸣及喇叭口辐射因乐器而异，气息会改变响度及谐波成分。

| MIDI CC | 操作 / Action / 操作 |
| --- | --- |
| 2 | 息の強さ / Breath pressure / 气息强度 |
| 3, 14, 15 | バルブ1、2、3のオン・オフ / Valve switches 1, 2, 3 / 第一、二、三阀开关 |
| 4 | トロンボーンの連続スライド / Continuous trombone slide / 长号连续滑管 |
| 64, 68 | サステインとレガート / Sustain and legato / 延音与连奏 |
| 73, 74 | タンギングと明るさ / Tongue attack and brightness / 吐音强度与亮度 |
| 121 | コントローラーを初期値に戻す / Reset controllers / 重置控制器 |

トランペット、ホルン、チューバは3バルブの近似モデルです。単独では順に約2、1、3半音下がり、同時押しでは延長分を加算します。トロンボーンは CC4 の最小値が第1ポジション、最大値が第7ポジション相当で約6半音下がります。レガートで押鍵を重ねると再タンギングを省き、唇と管の振動を引き継ぎます。同音の再打鍵ではタンギングが入ります。

The trumpet, horn, and tuba use a simplified three-valve model. Individually the valves lower pitch by about two, one, and three semitones. Combinations add tube lengths. Trombone CC4 spans first to seventh position, about six semitones. Overlapping notes in legato retain lip and bore vibration without triggering a new tongue attack. Repeated notes trigger tonguing.

小号、圆号与大号采用简化的三阀模型。单独操作时分别降低约二、一、三个半音。组合按阀时叠加延长管的长度。长号 CC4 从第一把位连续移动到第七把位，跨度约六个半音。连奏时重叠音符保留唇振和管内振动，不重新吐音。同音重复触发吐音。

管長変更の設計資料 / Tube-length references / 管长设计参考

[Yamaha Trumpet](https://www.yamaha.com/en/musical_instrument_guide/trumpet/mechanism/mechanism002.html) · [Yamaha Trombone](https://www.yamaha.com/en/musical_instrument_guide/trombone/mechanism/mechanism004.html)

### 打楽器の打点と奏法 / Percussion strike position and articulation / 打击乐击打位置与奏法

| 楽器 / Instrument / 乐器 | `--instrument` | モデル / Model / 模型 |
| --- | --- | --- |
| ティンパニ / Timpani / 定音鼓 | `timpani` | 膜と胴の調律された共鳴 / Tuned head and kettle resonances / 鼓膜与鼓腔的定音共鸣 |
| スネアドラム / Snare drum / 小军鼓 | `snare-drum` | 表裏の膜の共鳴と響き線 / Coupled head modes and snare-wire rattle / 双层鼓膜与响弦声 |
| バスドラム / Bass drum / 大鼓 | `bass-drum` | 膜の低域共鳴とビーターの打音 / Low head modes and beater attack / 鼓膜低频共鸣与鼓槌起音 |
| シンバル / Cymbal / 镲片 | `cymbal` | 金属板の非調和共鳴と広帯域の減衰 / Inharmonic plate modes and broadband decay / 金属板非谐共鸣与宽频衰减 |

| MIDI | 操作 / Action / 操作 |
| --- | --- |
| CC65 | ロールのオン・オフ / Roll on/off / 滚奏开关 |
| CC69 | ミュート・チョーク / Mute or choke / 制音 |
| CC71 | ロール速度、毎秒6〜30打 / Roll speed, 6–30 strikes/s / 滚奏速度，每秒 6 至 30 击 |
| CC75 | 打点、中央から外周へ / Strike position from center to edge / 击打位置，从中心到边缘 |
| Note On velocity | 打撃の強さと高域の出方 / Strike force and brightness / 击打力度与亮度 |

CC65 をオンにして鍵を押し続けると、打点と強さを交互に変えながらロールします。Note Off や CC65 オフで連打を止め、余韻は自然に減衰します。CC69 をオンにすると鳴っている音を短く減衰させ、新しい打撃も短い音になります。オフに戻すと次の打撃から通常の余韻に戻ります。ティンパニは MIDI の実音で調律し、スネア・バスドラム・シンバルはノートに応じてモデル内の範囲で音色を変えます。

Enable CC65 before holding a key to roll with alternating strike positions and forces. Note Off or CC65 off stops the strikes and lets the resonance decay. CC69 damps sounding voices and shortens subsequent strikes until released. The timpani follows MIDI sounding pitch. Snare drum, bass drum, and cymbal vary their tuning within bounded ranges across the keyboard.

开启 CC65 后按住音符可滚奏，交替改变击打位置和力度。Note Off 或关闭 CC65 后停止连续击打，余音自然衰减。开启 CC69 会缩短正在发声和后续击打的衰减，关闭后下一次击打恢复正常余音。定音鼓按 MIDI 实际音高定音，其余三种模型随音符在有限范围内改变调音。

膜・金属板と打点の資料 / Membrane, plate, and strike-position references / 鼓膜、金属板与击打位置参考

[Fletcher, The nonlinear physics of musical instruments](https://www.phys.unsw.edu.au/music/people/publications/Fletcher1999a.pdf) · [Yamaha Timpani](https://www.yamaha.com/en/musical_instrument_guide/timpani/play/play003.html)

## 第92段階の操作 / Stage 92 controls / 第 92 阶段控制

- 独奏弦4楽器 / Four solo strings / 四种独奏弦乐 — CC2 弓圧 / Bow pressure / 弓压 · CC4 弓の位置 / Bow position / 运弓位置 · CC5 弓速と方向 / Signed bow speed / 弓速与方向
- トランペット / Trumpet / 小号 — CC5 唇の張り / Lip tension / 唇部张力
- ティンパニ / Timpani / 定音鼓 — CC4 マレットの硬さ / Mallet hardness / 槌头硬度

[新旧モデルと比較結果 / Model revisions and measurements / 新旧模型与测量结果](instrument-lab.md#第92段階の比較--stage-92-comparison--第-92-阶段对比)

## MIDI pressure / MIDIプレッシャー / MIDI 压力

The basic and analog engines smooth MIDI 2.0 polyphonic key pressure per key and channel pressure per route, using the full 32-bit value for gain. MIDI 1.0 key pressure uses the same key mapping. An MPE member channel keeps its existing pressure control.

基本音源とアナログ音源は、MIDI 2.0のポリプレッシャーを鍵盤ごと、チャンネルプレッシャーをルートごとに32ビット値からゲインへ変換し、滑らかに適用します。MIDI 1.0のキープレッシャーも同じ鍵盤割り当てを使います。MPEのメンバーチャンネルでは従来のプレッシャー操作を利用できます。

基础与模拟音源将 MIDI 2.0 的复音按键压力按键位、通道压力按路由平滑映射到增益，并保留 32 位输入精度。MIDI 1.0 的按键压力使用相同的键位映射，MPE 成员通道支持原有压力控制。
