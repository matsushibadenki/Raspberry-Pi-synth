# Raspberry Pi 5 synthesizer architecture

[日本語](#日本語) · [English](#english) · [简体中文](#简体中文)

## 日本語

Pi 5単体で演奏できる構成と48 kHzの既定値を維持し、384 kHz・S32を高負荷時の設計基準にする。演奏診断、サンプルバンク共有、ライブ入力のルート別音源割り当てを実装した。 [ロードマップ](roadmap.md#日本語)

| 境界 | 現在の実装と維持する方針 |
| --- | --- |
| 入力と演奏 | ALSA Sequencer／UMP入力から、時刻とルートを付けたイベントを有界キューでレンダラーへ渡す。グルーブボックスのトラックは内部クロックまたはMIDI Clockで同期する。発音やエフェクトの状態は各ルートが持ち、ファイル処理を演奏経路から切り離す。 [演奏経路](../src/alsa_runtime.rs) · [ソングとトラック](groovebox.md) |
| 音源とPCM | サンプラーはエフェクトを通さない条件で倍精度のままミックスできる。ディレイ、残響、グラフ切り替えなどの処理が入る経路はFloat32を経由して倍精度ミックスに戻る。S32はPCMの出力形式として扱い、エフェクトの精度変更は個別に判断する。 [サンプラー](sampler.md) · [出力処理](../src/alsa_runtime.rs) |
| 操作と保存 | GPIOパネルとSSHトンネル経由のモニターを操作窓口とする。スナップショットの配信、JSONの保存、グラフの準備は音声レンダリングから分離する。MIDI-CIの機器照会は機器一覧の取得時に行う。 [モニター](../src/monitor.rs) · [パネル](panel.md) · [機器照会](midi-ci.md) |

**実装順と判断根拠**

1. **第74段階 — MIDI取りこぼしとレンダリング時間の可視化。** 現状はキュー飽和で受信を抑止し、復旧時に滞留イベントを破棄する。PCMのxrun数だけではこの損失を把握できない。投入できなかった件数、復旧で破棄した件数、ALSAが通知した入力オーバーランの回数を区別する。音声ブロック処理時間の区間最大値と実際のPCM周期を既存スナップショットと比較用CSVに出す。集計は固定サイズとし、イベントごとのログ書き込みを避ける。比較スクリプトで基本シンセとサンプラーを選択でき、使用したバンクとエフェクトグラフも記録する。 [入力と復旧](../src/alsa_runtime.rs) · [比較スクリプト](../scripts/pi-compare.py)
2. **第75段階 — バンク共有と起動時のメモリ見積もり。** ライブ入力とソングの各トラックは起動時に準備したバンクを共有し、異なるバンクが参照する同一WAVも一度だけデコードする。再生位置、エンベロープ、エフェクト履歴は独立させる。起動時にサンプルの実体とルート別バッファの見積もりを分けて示す。例えば現在の2秒のステレオディレイは384 kHzで1ルート当たり約5.86 MiBを確保する。 [バンク読み込み](../src/sampler/mod.rs) · [トラック構築](../src/groovebox.rs) · [ディレイ](../src/effects.rs)
3. **第76段階 — ライブ入力のルート別音源割り当て。** ライブ入力では `--live-route` でグループ・チャンネル別に音源を指定する。起動時にバンクを共有し、演奏時は固定の対応表で受信ルートを選ぶ。Note OffとProgram Changeは各ルートで処理する。ALSA Sequencerはグループ0、UMPは全16グループを扱う。 [ルート構築](../src/alsa_runtime.rs) · [音源](../src/instruments/mod.rs)

**実機での判断基準。** Pi 5と384 kHz・S32対応のUSBオーディオ機器で、48／384 kHz・S32を同じ8音と連続CCで各30分比較する。基本シンセとサンプラーを別々に記録し、サンプラーは同じバンクでドライ／エフェクトありを区別する。実際のPCM設定、xrun、アプリ内のMIDI破棄、CPU負荷、温度、音声処理時間を残す。目標はxrunとアプリ内破棄がともに0。発音遅延はトリガーからライン出力までを100回測定し、p95が20 ms以下を目標とする。実機結果は保留。 [測定手順](docker-testing.md) · [比較スクリプト](../scripts/pi-compare.py)

## English

Keep the Pi 5 playable offline with 48 kHz as the default. Use 384 kHz/S32 to guide decisions under load. Playback diagnostics, shared sample banks and independent instruments on live MIDI routes are implemented. [Roadmap](roadmap.md#english)

Timestamped ALSA Sequencer and UMP input reaches the renderer through a bounded queue. Song tracks follow the internal clock or MIDI Clock. Each route owns its playing voices and effect history. Keep panel I/O, monitor publishing, JSON writes and graph preparation outside rendering. MIDI-CI queries belong to device listing. The dry sampler can mix in double precision. Active effects, tails or graph transitions use a Float32 stage before the double-precision mix. S32 selects the PCM output format. [Runtime](../src/alsa_runtime.rs) · [Groovebox](groovebox.md) · [Sampler](sampler.md) · [Monitor](../src/monitor.rs)

1. **Stage 74 — MIDI loss and render time.** Queue overflow suppresses input and recovery discards queued events. PCM xruns alone cannot reveal that loss. Count rejected events, queued events discarded during recovery and ALSA-reported input overruns separately. Publish the interval maximum block render time and negotiated PCM period in the existing snapshot and comparison CSV. Use fixed-size counters and avoid per-event logging. The comparison script can run the basic synth or sampler and records the selected bank and effects graph. [Input and recovery](../src/alsa_runtime.rs) · [Comparison script](../scripts/pi-compare.py)
2. **Stage 75 — Shared banks and startup memory estimates.** A startup cache shares prepared banks across live input and song tracks and deduplicates decoded WAVs across banks. Share immutable sample data and keep playback cursors, envelopes and effects per route. Report unique sample storage separately from per-route buffers. The current two-second stereo delay alone reserves about 5.86 MiB per route at 384 kHz. [Bank loader](../src/sampler/mod.rs) · [Track loading](../src/groovebox.rs) · [Delay](../src/effects.rs)
3. **Stage 76 — Instruments per live route.** The repeatable `--live-route` option prepares an instrument per group and channel using shared banks. A fixed address table dispatches input to the owning route, including Note Off and Program Change. ALSA Sequencer uses group 0 and UMP supports all 16 groups. [Route construction](../src/alsa_runtime.rs) · [Instruments](../src/instruments/mod.rs)

**Hardware decision criteria.** Compare 48 and 384 kHz/S32 on a Pi 5 and compatible USB interface for 30 minutes each with the same eight notes and continuous CC. Record basic synth and sampler workloads separately and distinguish dry and processed sampler runs using the same bank. Capture actual PCM settings, xruns, application MIDI discards, CPU, temperature and render time. Target zero xruns and application discards. Measure 100 trigger-to-line-output onsets separately and target p95 ≤ 20 ms. Hardware results are pending. [Measurement guide](docker-testing.md) · [Comparison script](../scripts/pi-compare.py)

## 简体中文

保留 Pi 5 离线演奏和默认 48 kHz 配置，以 384 kHz/S32 作为高负载设计基准。已实现演奏诊断、采样库共享以及按实时 MIDI 路由分配独立音源。 [路线图](roadmap.md#简体中文)

ALSA Sequencer 和 UMP 输入经有界队列将带时间戳的事件送入渲染器。歌曲轨道跟随内部时钟或 MIDI Clock。各路由独立持有发音状态与效果历史。面板 I/O、监控发布、JSON 写入和效果图准备均应与渲染分离，MIDI-CI 查询在列举设备时进行。采样器的干声路径可用双精度混音。启用效果器、处理残响或切换效果图时，信号经过 Float32 处理后回到双精度混音。S32 表示 PCM 输出格式。 [演奏路径](../src/alsa_runtime.rs) · [歌曲与轨道](groovebox.md) · [采样器](sampler.md) · [监控](../src/monitor.rs)

1. **第 74 阶段 — MIDI 丢失与渲染耗时。** 队列溢出会抑制输入，恢复时还会丢弃积压事件，单看 PCM 的 xrun 无法发现这些损失。分别统计未能入队的事件数、恢复时丢弃的事件数和 ALSA 报告的输入溢出次数。在现有快照和比较用 CSV 中发布每个统计周期的最大音频块渲染耗时及实际 PCM 周期。使用固定大小的计数器，避免逐事件写日志。比较脚本支持选择基础合成器或采样器，并记录所选采样库和效果图。 [输入与恢复](../src/alsa_runtime.rs) · [比较脚本](../scripts/pi-compare.py)
2. **第 75 阶段 — 共享采样库与启动内存估算。** 启动缓存跨实时输入和歌曲轨道共享采样库和只读采样数据，并对多个库引用的 WAV 去重。播放位置、包络与效果状态保持独立。分别报告采样数据和各路由缓冲区的预计内存。现有两秒立体声延迟线在 384 kHz 下每条路由约占 5.86 MiB。 [采样库加载](../src/sampler/mod.rs) · [轨道加载](../src/groovebox.rs) · [延迟线](../src/effects.rs)
3. **第 76 阶段 — 按实时路由分配音源。** 可重复使用 `--live-route` 按组和通道指定音源，启动时共享采样库。演奏时通过固定地址表分发事件，各路由独立处理 Note Off 和 Program Change。ALSA Sequencer 使用组 0，UMP 支持全部 16 个组。 [路由构建](../src/alsa_runtime.rs) · [音源](../src/instruments/mod.rs)

**实机判断标准。** 使用 Pi 5 和兼容 USB 音频设备，以相同的八个音和连续 CC 在 48 和 384 kHz/S32 下各运行 30 分钟。分别记录基础合成器和采样器的结果，用同一采样库比较干声和启用效果器的情况。记录实际 PCM 配置、xrun、应用内丢弃的 MIDI 事件、CPU、温度及渲染耗时，目标为零 xrun 和零应用内丢弃。另行测量 100 次触发到线路输出的起音延迟，目标为 p95 ≤ 20 ms。实机结果待测。 [测量指南](docker-testing.md) · [比较脚本](../scripts/pi-compare.py)
