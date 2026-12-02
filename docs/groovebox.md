# 独立シーケンストラック / Independent sequencer tracks / 独立编排轨道

```sh
synth 20:0 hw:CARD=DAC,DEV=0 --groovebox song.json --sample-rate 384000
```

`song.json`

```json
{
  "bpm": 120,
  "steps_per_beat": 4,
  "pattern_steps": [4, 4],
  "song": {"loop": true, "sections": [{"pattern": 0, "repeats": 2}, {"pattern": 1}]},
  "tracks": [
    {
      "channel": 2,
      "instrument": "analog",
      "patterns": [
        [[{"note": 60, "velocity": 90, "gate_steps": 2}], [], [], []],
        [[{"note": 64, "velocity": 90, "gate_steps": 2}], [], [], []]
      ]
    },
    {
      "channel": 10,
      "instrument": "sampler",
      "sample_bank": "drums.json",
      "one_shot": true,
      "patterns": [
        [[{"note": 36, "velocity": 112}], [], [{"note": 38, "velocity": 98}], []],
        [[{"note": 36, "velocity": 112}], [], [{"note": 38, "velocity": 98}], [{"note": 42, "velocity": 72}]]
      ]
    },
    {
      "channel": 3,
      "instrument": "basic",
      "patterns": [
        [[{"note": 36, "velocity": 100, "gate_steps": 3}], [], [], []],
        [[{"note": 43, "velocity": 100, "gate_steps": 3}], [], [], []]
      ]
    }
  ]
}
```

### 日本語

最大8トラックまで、それぞれに音源、パターン、任意の `preset` JSON を指定できます。同じ番号のパターンを、全トラックで同時に開始します。`pattern_steps` はパターン番号ごとの共通ステップ数です。空のステップは休符、`gate_steps` の既定値は1です。サンプラーの `one_shot` はサンプル末尾まで再生します。ファイルパスはソング JSON を基準に指定できます。

先頭のライブ MIDI ルートに CC76 を送って内部クロックの開始・停止を操作します。CC77 でパターン、CC82 でソングを選択し、次のパターン境界で切り替わります。外部同期時は `"clock": "midi"` を追加し、先頭のライブルートと同じ UMP グループまたは ALSA MIDI 入力から Clock と Start／Stop を送ります。トラックのチャンネル番号はエフェクトルートやモニターの識別に使うため、ライブ入力と重複させず、トラック間でも一意にします。

### English

Up to eight tracks have independent instruments, patterns, and optional `preset` files. All tracks play the same pattern index on a shared clock. Each track supplies exactly the number of steps declared for that pattern by `pattern_steps`. Empty steps are rests. `gate_steps` defaults to 1. Sampler `one_shot` hits play to the end of their clips. Paths are relative to the song JSON.

Send CC76 on the first live MIDI route for internal start/stop. CC77 selects a pattern and CC82 selects the song at the next pattern boundary. To sync externally, set `"clock": "midi"` and send Clock and Start/Stop through ALSA MIDI or the first live route's UMP group. Each track channel identifies a distinct effects and monitor route. Use channels that are unique and separate from live inputs.

### 简体中文

最多八条轨道，每条可选择独立音源、节奏型和可选的 `preset` 文件。所有轨道共享同一个时钟和节奏型编号。每条轨道按 `pattern_steps` 为各节奏型提供相同数量的步。空步为休止。`gate_steps` 默认值为 1。采样器设为 `one_shot` 时播放至样本结束。文件路径以歌曲 JSON 为基准。

在第一条实时 MIDI 路由发送 CC76 可启动或停止内部时钟，CC77 选择节奏型，CC82 选择歌曲，于节奏型边界切换。外部同步使用 `"clock": "midi"`，由 ALSA MIDI 或首条实时路由所在 UMP 组发送时钟和启动／停止消息。各轨道频道用于标识独立的效果与监控路由，需保持唯一并与实时输入分开。

[ソングモードと MIDI Clock / Song mode and MIDI Clock / 歌曲模式与 MIDI Clock](rhythm.md)

## MIDI ループ録音 / MIDI loop recording / MIDI 循环录制

| MIDI CC | 操作 / Action / 操作 |
| --- | --- |
| 83 | 録音トラックを選択。設定ファイルの順番で0から / Select recording track by zero-based manifest order / 按清单顺序选择录音轨道，编号从 0 开始 |
| 84 | 録音待機のオン・オフ / Arm or disarm recording / 开启或关闭录音待命 |

先頭のライブ MIDI ルートから CC83・CC84 を送り、ソングまたはパターンの再生中に演奏します。既定では発音を次のステップにそろえます。ゲート長は実際の押鍵から離鍵までを1ステップの1/256単位で記録するため、次の境界までに弾き終えた短音も再現できます。同じパターンのステップへ戻ると録音したノートが鳴ります。既存の打ち込みに重ね録りでき、同じ発音位置・音程・MPEメンバーの録音は新しい演奏で置き換わります。打ち込みと録音を合わせて1ステップ最大8音です。録音を停止した際、次の境界を待っている押鍵は取り込みません。モニター音はライブ入力側の音源です。録音内容を残すには、終了前に下記の保存操作を行います。

Send CC83 and CC84 on the first live route, then play while the song or pattern runs. By default, playback aligns each onset to the next step. The gate measures time from the actual key press to release in units of 1/256 of a step, even when both arrive before the next boundary. The recording plays when the pattern revisits that step. Overdubs layer with the authored pattern. A recording replaces the same pitch at the same onset for the same member, and up to eight hits play per step with recorded notes taking precedence. Disarming drops notes still waiting for a step boundary. Live monitoring uses the live input instrument. Use the save control below to keep recordings across restarts.

在第一条实时路由发送 CC83 和 CC84，然后在歌曲或节奏型播放时演奏。默认将起音对齐到下一步。从实际按键到松键按每步的 1/256 记录时长，即使在下一步之前就松键，也能还原短音。节奏型再次经过该步时播放录音。录音可叠加到原节奏型，同一起音位置、同一成员的相同音高由新录音替换。每步最多播放八个音符，优先播放录音。解除录音时丢弃尚未到达步边界的按键。试听使用实时输入音源，要在重启后保留录音，请在退出前执行下面的保存操作。

### Recording timing

| `song.json` | 日本語 | English | 简体中文 |
| --- | --- | --- | --- |
| `"recording_timing": "grid"` | 次のステップにそろえる（既定） | Align new notes to the next step (default) | 新音符对齐到下一步（默认） |
| `"recording_timing": "as_played"` | 弾いた位置を1/256ステップ単位で残す | Keep played onsets to 1/256 of a step | 按每步的 1/256 保留实际起音位置 |

この項目はソングの最上位に指定し、新規録音に適用します。たとえばステップ後半で弾いた音は、CC89で保存すると `onset_fraction` が128〜255になります。同じ音程をステップ内の異なる位置で弾けば、連打として残ります。音の長さとMPE表現はそれぞれの発音から測り、次のステップにまたがっても再生します。

Set this field at the top level of the song. It applies to new recordings. For example, a hit halfway through a step is saved by CC89 with `onset_fraction` set to 128. Repeated strikes at different positions in the same step remain separate. Gate duration and MPE expression are relative to each onset and can extend into subsequent steps. An omitted `onset_fraction` plays at the step boundary.

此选项位于歌曲 JSON 的顶层，适用于新录制的音符。例如，半步时按下的音符通过 CC89 保存后，其 `onset_fraction` 为 128。一步内在不同时刻连击同一音高时，每次起音都单独保留。时长与 MPE 表情从各自的起音算起，可以跨步播放。省略 `onset_fraction` 时从步首播放。

### MPE loop expression

```sh
synth 20:0 hw:CARD=DAC,DEV=0 --instrument basic --mpe-upper 4 \
  --groovebox song.json --sample-rate 384000 --pcm-format s32
```

**日本語**　上のソング例では、チャンネル16に CC83=0、CC84=127、CC76=127 を順に送ると、チャンネル12〜15で弾いた演奏を先頭の `analog` トラックに録音できます。各音の押鍵時にメンバーのピッチベンド、ベンド幅、CC74、プレッシャーを記録し、押鍵からの経過を1ステップの1/256単位で記録します。次のステップ境界より前に離鍵した音でも、その間の変化を取り込みます。別のメンバーが同じ音程を弾いても、それぞれの表情と長さが残ります。

1音につき開始点を含めて最大8点です。同じ位置に届いた複数の操作は最終値にまとめます。上限を超えると開始点と最新点を残し、ベンド・音色・圧力の曲線形状への影響が小さい中間点を間引きます。内部クロックではスウィングを含むステップ長に、外部同期では受信したMIDI Clockのパルス間隔に合わせます。`basic` と `analog` は各点を既存の音源の平滑化で再生し、他の音源はノートとベロシティを再生します。CC89で表情も保存します。コピー・移動・アンドゥの対象には表情も含まれます。

**English**　With the example song above, send CC83=0, CC84=127 and CC76=127 on channel 16, then play channels 12–15 to record into the first analog track. Each note captures the member's pitch bend, bend range, CC74 and pressure at key-down. Changes are timed from key-down in units of 1/256 of a step, including gestures completed before the next quantized onset. Members playing the same pitch retain separate gates and expression.

Each note stores up to eight points including the onset. Controls arriving at the same position share their final values. When full, the recorder keeps the first and latest points and removes an interior point with the smallest effect on the shape of the bend, timbre and pressure curves. Internal playback follows the swung step duration. External playback estimates the interval between MIDI clocks and realigns at every pulse. Basic and analog tracks replay the points with synth smoothing. Other instruments play the notes and velocity. CC89 saves the curves, which also follow notes through copy, move and undo.

**简体中文**　在上面的歌曲示例中，通过通道 16 依次发送 CC83=0、CC84=127、CC76=127，然后在通道 12–15 演奏，即可录入第一条模拟音源轨道。按键时记录成员的弯音、弯音范围、CC74 和压力，以按键时刻为起点，按每步的 1/256 记录变化；在下一步开始前就松开的短音也能保留表情。不同成员演奏相同音高时，各自保留时长和表情。

每个音符最多保存八个控制点，包含起音。同一位置的多个操作合并为最终值。超过上限时保留起点和最新点，删减对弯音、音色和压力曲线形状影响较小的中间点。内部时钟按含摇摆的步长回放；外部同步根据 MIDI Clock 脉冲间隔估算步内时间，并在每个脉冲重新对齐。基础与模拟音源使用现有平滑处理回放表情，其他音源回放音符和力度。CC89 保存表情曲线，复制、移动和撤销也会保留曲线。

`fraction` はステップ内の位置（0〜255）で、省略時は0です。下の録音例では、半ステップ後にベンドとプレッシャーが変わり、3/4ステップ後に離鍵します。録音ノートの `release_fraction` は最後のステップに占める長さを1/256単位で表し、0または省略時は `gate_steps` の整数ステップすべてを使います。

The optional `fraction` ranges from 0 to 255 and defaults to zero for existing songs. Here the bend and pressure change halfway through the first step and the note releases at three quarters. On recorded notes, `release_fraction` gives the occupied part of the last gate step in units of 1/256. Zero or omission uses all of the final step. The member number counts outwards from either zone manager.

`fraction` 表示步内位置（0–255），省略时为 0。此例中的弯音和压力在半步时变化，音符在四分之三步时松开。录制音符的 `release_fraction` 以 1/256 步表示最后一步占用的时长，取 0 或省略时使用完整的最后一步。

```json
{
  "member": 1, "note": 60, "velocity": 51602, "gate_steps": 1, "release_fraction": 192,
  "expression": [
    {"step": 0, "value": {"bend": 0, "bend_range": 48, "timbre": 64, "pressure": 0}},
    {"step": 0, "fraction": 128, "value": {"bend": 2048, "bend_range": 48, "timbre": 64, "pressure": 80}}
  ]
}
```

## MIDI ループの保存 / Save MIDI loops / 保存 MIDI 循环

| MIDI CC | 操作 / Action / 操作 |
| --- | --- |
| 89 | オンで全トラックの録音とミックス状態を保存 / Send on to save recordings and mix state / 发送开启值以保存录音和混音状态 |

先頭のライブ MIDI ルートへ CC89 のオンを送ると、`--groovebox` で開いたソング JSON に全トラックの録音とミックス状態を保存します。もう一度保存するときはオフを送ってからオンにします。録音内容はトラック別の `recorded` に入り、次回起動時に復元されます。長押し中のノートも経過した長さまで保存対象に含まれ、次のステップを待っているノートは取り込み後に保存できます。書き込みはバックグラウンドで行うため、終了前にログの `Saved groovebox MIDI loops` を確認してください。起動後や直近の保存後に内容が編集されたファイルは、編集を保護するため保存エラーになります。

Send CC89 on through the first live MIDI route to save recordings and mix state from all tracks to the song JSON opened with `--groovebox`. Send off before triggering another save. Each track's `recorded` entries are restored at startup. Held notes are included with their elapsed duration, and changes made while a save is queued may also be included. Notes waiting for quantization can be saved after capture. Wait for `Saved groovebox MIDI loops` in the log before exiting. A changed song file on disk causes the save to fail, preserving the edit.

通过第一条实时 MIDI 路由发送 CC89 开启值，可将所有轨道的录音及混音状态保存到 `--groovebox` 打开的歌曲 JSON。再次保存前先发送关闭值。各轨道的 `recorded` 会在下次启动时恢复。仍按住的音符按已持续的时长写入，排队等待保存期间的改动也可能写入。待量化的音符可在录入后再保存。退出前请确认日志中的 `Saved groovebox MIDI loops`。如果磁盘上的歌曲文件在启动或上次保存后被修改，保存操作会失败并保留编辑内容。

```json
{
  "recorded": [
    {"pattern": 0, "step": 1, "notes": [{"note": 60, "velocity": 50000, "gate_steps": 2}]}
  ]
}
```

`pattern` / `step` はゼロ始まり、`velocity` は16ビットです。

`pattern` and `step` are zero-based. `velocity` is 16-bit.

`pattern` 和 `step` 从零开始，`velocity` 为 16 位。

### Recording and save status

```sh
curl -fsS http://127.0.0.1:8765/api/v1/snapshot |
  jq '{save: .status.groovebox_save, tracks: [.routes[] | select(.track_mix != null) | {track: .track_mix.index, rejected: .recording_capacity_rejections}]}'
```

**日本語**　既存のSSHトンネルで、CC89を送った後の `state` を確認できます。モニターは1秒間隔のため、短い保存では完了だけが見える場合があります。起動時は `idle`、保存待ちは `queued`、書き込み中は `writing`、成功は `saved`、失敗は `failed` です。`saved` でも `unsaved_changes` が `true` なら、その保存の後に編集が残っています。もう一度CC89をオフからオンにして保存してください。`error` が `file_conflict` の場合はソングJSONが外部で変更されています。`write_error` の詳細はログに出ます。各トラックの `recording_capacity_rejections` は起動後の累計で、1ステップの録音枠8音を超えて新しく記録できなかった回数です。同じ位置のノートを置き換える重ね録りは件数を増やしません。

**English**　Use the existing SSH tunnel. Short saves can finish between one-second snapshots. The CC89 save `state` starts at `idle` and progresses through `queued` and `writing` to `saved` or `failed`. A `saved` result with `unsaved_changes: true` means newer edits still need another CC89 off/on. A `file_conflict` error means the song changed on disk. See the log for details of a `write_error`. Each track’s `recording_capacity_rejections` counts new notes refused by the eight-hit recording limit per step since startup. Overdubs that replace an existing hit at the same onset do not increment it.

**简体中文**　通过现有 SSH 隧道可以查看 CC89 的保存状态。监控每秒采样一次，较快的保存可能只显示最终状态。`state` 初始为 `idle`，依次经过排队 `queued` 和写入 `writing`，最后为成功 `saved` 或失败 `failed`。若状态为 `saved` 而 `unsaved_changes` 为 `true`，说明仍有后续编辑需要保存，请再次将 CC89 从关切到开。`file_conflict` 表示歌曲文件已被外部修改，`write_error` 的详情见日志。每条轨道的 `recording_capacity_rejections` 从启动时开始累计，表示因每步八音上限而未能录入的新音符数。在同一起音位置覆盖已有音符不会增加计数。

## MIDI ループの消去 / Erase MIDI loops / 清除 MIDI 循环

| MIDI CC | 操作 / Action / 操作 |
| --- | --- |
| 83 | トラックを選択。設定順で0から / Select a track by zero-based manifest order / 按清单顺序选择轨道，编号从 0 开始 |
| 90 | 消去対象のパターンを選択。0から / Select a pattern to erase, numbered from 0 / 选择要清除的节奏型，编号从 0 开始 |
| 92 | オンで選択したトラックとパターンの録音を消去 / Send on to erase the selected track and pattern's recording / 发送开启值以清除所选轨道和节奏型的录音 |

先頭のライブ MIDI ルートへ CC83 と CC90 を送り、CC92 をオンにします。例としてトラック0・パターン1の録音を消すには、CC83=0、CC90=1、CC92=127 の順に送ります。両方の指定が有効なときに消去します。発音中の対象ノートはリリースし、すでに鳴り始めたワンショットは自然に減衰します。元の打ち込みや他の録音は維持されます。もう一度消去するには CC92 をオフにしてからオンにします。ソング JSON へ反映するには CC89 で保存します。

Send CC83 and CC90 on the first live MIDI route, then switch CC92 on. For example, CC83=0, CC90=1, and CC92=127 erase the recording for track 0, pattern 1. Both selections must be valid. Sounding gated notes from that recording are released. One-shots already triggered play out. Authored patterns and other recordings are preserved. Send CC92 off before another erase. Use CC89 to save the change to the song JSON.

在第一条实时 MIDI 路由发送 CC83 和 CC90，再开启 CC92。例如依次发送 CC83=0、CC90=1、CC92=127，可清除轨道 0、节奏型 1 的录音。两个选择均有效时才执行。正在发声的目标录制音符进入释放，已触发的单次采样自然播放至结束。原编排和其他录音保留。再次清除前先关闭 CC92。用 CC89 将变更保存到歌曲 JSON。

## MIDI ループのコピー / Copy MIDI loops / 复制 MIDI 循环

| MIDI CC | 操作 / Action / 操作 |
| --- | --- |
| 83, 90 | コピー元のトラック、パターンを選択 / Select source track and pattern / 选择源轨道和节奏型 |
| 117, 118 | コピー先のトラック、パターンを選択 / Select destination track and pattern / 选择目标轨道和节奏型 |
| 119 | オンでコピー / Send on to copy / 发送开启值以复制 |

先頭のライブ MIDI ルートへ送ります。たとえばトラック0・パターン1からトラック2・パターン0へコピーするには、CC83=0、CC90=1、CC117=2、CC118=0、CC119=127 の順に送ります。番号はゼロ始まりです。コピー先に録音がある場合や、元のステップ位置がコピー先に収まらない場合は処理を中止します。録音の音程・ベロシティ・ゲート長とステップ位置をコピーし、元の打ち込みは残します。直近の結果はログの `Groovebox MIDI loop copy` で確認できます。再度コピーするときは CC119 をオフにしてからオンにし、ソング JSON への反映は CC89 で保存します。

Send the controls on the first live MIDI route. For example, CC83=0, CC90=1, CC117=2, CC118=0, and CC119=127 copy track 0, pattern 1 to track 2, pattern 0. Indices are zero-based. The destination's recorded layer must be empty and have room for every source step at its original index. Copying preserves note, velocity, gate length, and all authored notes. The latest result appears in the `Groovebox MIDI loop copy` log. Send CC119 off before copying again and use CC89 to save to the song JSON.

通过第一条实时 MIDI 路由发送控制。例如依次发送 CC83=0、CC90=1、CC117=2、CC118=0、CC119=127，即可将轨道 0 的节奏型 1 复制到轨道 2 的节奏型 0。编号从 0 开始。目标录音层必须为空，且能够容纳源录音的步位置。复制保留音高、力度、时长及原编排。可在 `Groovebox MIDI loop copy` 日志中查看最近一次结果。再次复制前关闭 CC119，用 CC89 保存到歌曲 JSON。

## MIDI ループの移動 / Move MIDI loops / 移动 MIDI 循环

先頭のライブ MIDI ルートで、コピーと同じ CC83・CC90 で移動元、CC117・CC118 で移動先を選びます。CC9 をオンにすると移動し、次の移動にはオフに戻してからオンにします。たとえばトラック0・パターン1からトラック2・パターン0への移動は、CC83=0、CC90=1、CC117=2、CC118=0、CC9=127 です。

移動先に録音がある場合や、元のステップ位置が収まらない場合は、両方の録音をそのまま保持します。移動先へのコピーが完了すると元の録音を消去し、移動元で鳴っている録音ノートをリリースします。すでに鳴り始めたワンショットは最後まで鳴ります。両方の打ち込みは維持されます。ログの `Groovebox MIDI loop move` で結果を確認し、CC89 でソング JSON に保存します。

On the first live MIDI route, select the source with CC83 and CC90 and the destination with CC117 and CC118. Send CC9 on to move, then off before a subsequent move. A destination containing recordings or too short to fit the original step positions leaves both recordings intact. On success, the source recording is cleared and its sounding gated notes are released. One-shots already triggered play out. Authored notes are preserved at both positions. Check the `Groovebox MIDI loop move` log and use CC89 to save the result.

在第一条实时 MIDI 路由使用 CC83 和 CC90 选择源、CC117 和 CC118 选择目标。开启 CC9 执行移动。再次移动前先关闭 CC9。如果目标已有录音或长度无法容纳原步位置，保留两处录音。成功后清除原录音，并释放源处正在发声的录制音符，已触发的单次采样继续播放至结束。两处原编排均保留。通过 `Groovebox MIDI loop move` 日志确认结果，再用 CC89 保存到歌曲 JSON。

## MIDI ループのアンドゥ／リドゥ / Undo and redo MIDI loop edits / 撤销与重做 MIDI 循环编辑

| MIDI CC | 操作 / Action / 操作 |
| --- | --- |
| 12 | オンで直前の編集を取り消す / Send on to undo the last edit / 发送开启值以撤销上次编辑 |
| 13 | オンで取り消した編集をやり直す / Send on to redo an undone edit / 发送开启值以重做撤销的编辑 |

先頭のライブ MIDI ルートに送ります。同じ操作を繰り返すには、一度オフにしてからオンにします。履歴は全トラック共通で、成功した消去・コピー・移動を合計16件保持します。元の打ち込みや新しい録音は維持します。対象の録音内容が履歴の前提と異なる場合は、その履歴項目をスキップします。新たな消去・コピー・移動が成功するとリドゥ履歴は消えます。CC89 で現在の録音を保存し、履歴は実行中のセッション内で使えます。

Send the controls on the first live MIDI route. Send off before triggering the same command again. The shared history holds up to 16 successful erases, copies, and moves. Authored notes are preserved. A history entry is skipped if the affected recording no longer matches the state needed for that operation, protecting later overdubs. A successful new edit clears redo history. CC89 saves the current recordings. Edit history is available for the current session.

通过第一条实时 MIDI 路由发送控制。重复同一操作前，先关闭再开启。全轨共享最多16条成功的清除、复制与移动记录，原编排保留。如果相关录音已与操作所需状态不同，则跳过该条历史，保护后续叠录。成功的新编辑会清除重做历史。CC89 保存当前录音，编辑历史可在当前运行会话内使用。

## トラックのミュート／ソロ / Track mute and solo / 轨道静音与独奏

| MIDI CC | 操作 / Action / 操作 |
| --- | --- |
| 83 | トラックを選択（0から） / Select a track (zero-based) / 选择轨道（从 0 开始） |
| 94 | ミュートを設定・解除 / Set or clear mute / 开启或关闭静音 |
| 95 | ソロを設定・解除 / Set or clear solo / 开启或关闭独奏 |

先頭のライブ MIDI ルートに送ります。CC94 と CC95 はオン／オフを指定します。複数トラックを同時にソロにでき、個別ミュートが優先されます。ソロはグルーブボックス内のトラックに適用されます。トラック出力はエフェクト後に約10 msで切り替わり、ミュート中も音源とエフェクトは処理を続けます。モニターの `routes[].track_mix` には個別の `muted`、`solo`、ソロを含めた `effective_muted` が表示されます。CC89 で録音と一緒にミックス状態も保存し、次回起動時の最初の発音前に復元します。

Send these controls on the first live MIDI route. CC94 and CC95 set or clear their flags. Multiple tracks can be soloed together, and explicit mute takes precedence. Solo applies within the groovebox. Track output fades over about 10 ms after effects, and muted tracks continue processing instruments and effects. The monitor exposes `muted`, `solo`, and `effective_muted` under `routes[].track_mix`. CC89 saves mix state with the recordings. It is restored before playback when the song is reopened.

通过第一条实时 MIDI 路由发送控制。CC94 和 CC95 分别开启或关闭对应状态。可同时独奏多条轨道，单轨静音优先。独奏作用于音乐工作站内的轨道。轨道输出在效果处理之后以约 10 ms 淡入淡出，静音期间音源和效果仍继续运行。监控接口在 `routes[].track_mix` 中显示 `muted`、`solo` 和 `effective_muted`。CC89 将混音状态和录音一同保存，下次打开歌曲时会在播放前恢复。

```json
{
  "mix": {"muted": false, "solo": true}
}
```

ソング JSON の各トラックに `mix` を指定できます。省略した状態はミュート・ソロともオフです。`effective_muted` は他のトラックのソロ状態も含めて再計算します。

Each song track can specify `mix`. Both flags default to off. `effective_muted` is derived from the saved flags across tracks.

歌曲 JSON 的每条轨道可包含 `mix`。静音与独奏默认关闭。`effective_muted` 根据各轨道的保存状态重新计算。

## トラックフェーダーとミックスシーン / Track faders and mix scenes / 轨道推子与混音场景

| MIDI CC | 日本語 | English | 简体中文 |
| --- | --- | --- | --- |
| 52 | CC83 で選んだトラックのゲイン | Gain of the track selected by CC83 | CC83 所选轨道的增益 |
| 53 | 選択トラックのステレオバランス | Stereo balance of the selected track | 所选轨道的立体声平衡 |
| 54 | シーンのスロットを選択（0〜7） | Select a scene slot (0–7) | 选择场景槽位（0–7） |
| 55 | オンで全トラックのミックスを選択スロットに記憶 | Capture all track mixes in the selected slot on press | 按下时将全部轨道的混音存入所选槽位 |
| 56 | オンで選択スロットを即時に呼び出す | Recall the selected slot on press | 按下时立即调用所选槽位 |
| 57 | 次のパターン先頭にスロット0〜7を予約。127で取消 | Queue slot 0–7 for the next pattern start. Send 127 to cancel | 预约在下一节奏型起点调用槽位 0–7，发送 127 取消 |

**日本語**　先頭のライブ MIDI ルートで操作します。MIDI 1.0 の CC52 は 0・64・127 がそれぞれ −60・0・+12 dB、CC53 は左端・中央・右端です。MIDI 2.0 の連続制御には32ビット値を使います。ソングの各トラックでは `"mix":{"gain_db":-6,"pan":0.25}` のように指定できます。既定値は 0 dB・中央です。

トラックを調整した後、たとえば CC54=2、CC55=127、CC55=0 で現在のゲイン・パン・ミュート・ソロをスロット2に記憶します。同じスロットに記憶すると前のシーンを置き換えます。CC57=2 で次のパターン先頭から呼び出せます。停止中の予約は次にステップ0を演奏するときに適用します。呼び出し時は各トラックの音源やエフェクトを動かしたまま、エフェクト後の左右ゲインを約10 msで変更します。CC89 で現在のミックスと全シーンをソング JSON に保存します。

**English**　Send these controls on the first live route. For MIDI 1.0, CC52 values 0, 64 and 127 give −60, 0 and +12 dB. The same CC53 values set hard left, center and hard right. MIDI 2.0 continuous controls use the full 32-bit value. A track can specify `"mix":{"gain_db":-6,"pan":0.25}`. The defaults are unity gain and center balance.

After setting the tracks, send CC54=2, CC55=127 and CC55=0 to capture their gain, pan, mute and solo in slot 2. Capturing again replaces the stored scene. Send CC57=2 to recall it at the next pattern start. A request queued while stopped takes effect when step zero next plays. Both clocks use the same boundary, including in song mode. Each affected route ramps its post-effects gains over about 10 ms while voices and effects continue. Use CC89 to write both the current mix and all scenes to the song JSON.

**简体中文**　在第一条实时 MIDI 路由发送控制。对于 MIDI 1.0，CC52 的 0、64、127 分别对应 −60、0、+12 dB，CC53 的相同取值分别对应最左、居中和最右。MIDI 2.0 连续控制使用完整的 32 位值。轨道可指定 `"mix":{"gain_db":-6,"pan":0.25}`，默认增益为 0 dB，声像居中。

调整轨道后，依次发送 CC54=2、CC55=127、CC55=0，将全部轨道的增益、声像、静音及独奏存入槽位 2。再次存入会覆盖该场景。发送 CC57=2 可在下一节奏型起点调用该场景。停止时预约的场景在下次播放第 0 步时生效。切换时各轨道在效果处理后用约 10 ms 平滑调整左右声道增益，音源与效果器持续运行。通过 CC89 将当前混音及全部场景写入歌曲 JSON。

| JSON / API | 日本語 | English | 简体中文 |
| --- | --- | --- | --- |
| `mix_scenes[slot]` | ソング JSON。空きは `null`、使用中はトラック順の `mix` 配列 | Song JSON. Each slot holds `null` or one mix per track in manifest order | 歌曲 JSON。空槽位为 `null`，已用槽位按轨道顺序保存混音数组 |
| `routes[].track_mix` | CC83 用の `index` と現在の `gain_db`・`pan`・ミュート／ソロ | Track index for CC83, gain and balance targets, and mute/solo flags | CC83 使用的轨道索引、增益与声像目标以及静音和独奏状态 |
| `status.mix_scenes` | `selected` は CC54 の選択、`queued` は予約、`occupied` は各スロットの使用有無 | `selected` is the CC54 selection, `queued` is the pending recall and `occupied` marks stored slots | `selected` 为 CC54 所选槽位，`queued` 为预约槽位，`occupied` 标记已用槽位 |

モニター / Monitor / 监控：`GET /api/v1/snapshot`

## セクション別のミックス / Section mix scenes / 段落混音场景

`--groovebox` · `song.sections[].mix_scene` · `status.mix_scenes.last_recalled`

```json
{
  "song": {
    "loop": true,
    "sections": [
      {"pattern": 0, "repeats": 2, "mix_scene": 0},
      {"pattern": 1, "mix_scene": 1}
    ]
  }
}
```

**日本語**　上の例はソング JSON の `song` 部分です。スロット0と1にシーンを記憶し、下記のCC操作で各セクションに割り当てられます。パターン0の最初のステップでシーン0に切り替わり、2回目の演奏中もフェーダーの手動調整が続きます。パターン1に入るとシーン1が適用されます。割り当てを省いたセクションは直前のミックスを引き継ぎます。空きスロットや範囲外の番号を指定したソングは起動時にエラーになります。

内部クロックと外部 MIDI Clock で同じ切り替え位置を使います。Song Position Pointer で途中へ移動した場合は、その位置までで直近の割り当てを、再生される最初のステップで呼び出します。停止後の Continue だけなら手動調整を維持します。同じ境界に CC57 の予約がある場合は予約を優先します。モニターの `last_recalled` は最後に実際に呼び出したスロットで、初回呼び出し前は `null` です。

**English**　The example shows the `song` part of a groovebox file. Capture scenes in slots 0 and 1, then assign them to sections with the controls below. Scene 0 starts on the first step of pattern 0. Fader edits carry through its repeat. Entering pattern 1 recalls scene 1. A section with no assignment continues the current mix. Startup validation rejects empty or out-of-range slot references.

Internal and external MIDI clocks use the same recall point. After a Song Position Pointer seek, the first played step recalls the most recent assignment up to that position. Stop followed by Continue preserves live edits. A CC57 recall queued for the same boundary takes precedence. The monitor’s `last_recalled` gives the last slot actually recalled, or `null` before the first recall.

**简体中文**　示例展示歌曲 JSON 的 `song` 部分。先将场景存入槽位 0 和 1，再用下方的 MIDI 控制分配到各段落。节奏型 0 的第一步调用场景 0，重复播放时保留手动推子调整。进入节奏型 1 时调用场景 1。未分配场景的段落沿用当前混音。启动时会检查引用的槽位是否存在且已存有场景。

内部时钟与外部 MIDI Clock 共用切换位置。通过 Song Position Pointer 跳转后，在实际播放的第一步调用截至该位置最近一次分配的场景。停止后直接继续播放会保留手动调整。如果同一边界有 CC57 预约，则优先调用预约场景。监控中的 `last_recalled` 显示最后实际调用的槽位，首次调用前为 `null`。

### 演奏中の割り当て / Live assignment / 实时分配

| CC | 日本語 | English | 简体中文 |
| --- | --- | --- | --- |
| 58 | 編集するセクションを選択（先頭は0） | Select the section to edit, starting at 0 | 选择要编辑的段落，从 0 开始 |
| 59 | 記憶済みスロット0〜7を割り当て。127で割り当て解除 | Assign occupied slot 0–7. Send 127 to clear the assignment | 分配已存入场景的槽位 0–7，发送 127 解除分配 |
| 89 | オンで割り当てとシーンをソングJSONに保存 | Send on to save assignments and scenes to the song JSON | 发送开启值，将分配与场景写入歌曲 JSON |

**日本語**　先頭のライブ MIDI ルートで、たとえば CC58=1、CC59=0 と送ると、第2セクションにシーン0が割り当てられます。そのセクションの演奏中なら次に入り直したときから有効です。解除すると、そのセクションに入った時点のミックスを引き継ぎます。範囲外のセクションを選ぶと編集対象が外れ、空きスロットの指定は無視されます。モニターの `status.mix_scenes.edit_section` は編集対象、`assigned_scene` はそのセクションに明示的に割り当てたスロットです。

**English**　On the first live MIDI route, send CC58=1 followed by CC59=0 to assign scene 0 to the second section. An edit to the playing section takes effect on its next entry or seek. Clearing an assignment carries the current mix through that section boundary. An invalid section clears the edit selection. An empty slot leaves the assignment intact. In the monitor, `status.mix_scenes.edit_section` identifies the edit target and `assigned_scene` shows its explicit slot.

**简体中文**　在第一条实时 MIDI 路由上依次发送 CC58=1、CC59=0，即可将场景 0 分配到第 2 段。编辑正在播放的段落时，下次进入或重新定位后生效。解除分配后，进入该段落时沿用当前混音。选择越界段落会清空编辑目标，指定空槽位则保留原分配。监控中的 `status.mix_scenes.edit_section` 显示编辑目标，`assigned_scene` 显示该段明确分配的槽位。

### 再生位置の確認 / Playback position / 查看播放位置

`--groovebox` · `--monitor` · `GET /api/v1/snapshot`

```sh
curl -fsS http://127.0.0.1:8765/api/v1/snapshot |
  jq '.status | {groovebox_playback, mix_scenes}'
```

`status.groovebox_playback`

```json
{
  "clock": "midi",
  "state": "running",
  "queued_section": null,
  "position": {
    "kind": "played",
    "pattern": 0,
    "step": 3,
    "step_count": 4,
    "section": {"index": 1, "pass": 2, "passes": 3, "assigned_scene": 0}
  }
}
```

**日本語**　既存のSSHトンネル経由で上のコマンドを実行します。例では外部MIDI Clockで第2セクションを3回中の2回目まで進め、パターン0の第4ステップを再生しています。`section.assigned_scene` はそのセクションの現在の割り当てです。実際に呼び出したスロットは `mix_scenes.last_recalled`、CC58で選んだ編集対象は `mix_scenes.edit_section` で確認できます。

通常の停止では位置を保持します。MIDI StartやSong Position Pointerで定位すると `kind` が `cued` になり、ステップを演奏した時点で `played` に切り替わります。起動直後とループしない曲の終了後は `position` が `null`、単独パターンの再生中は `section` が `null` です。スナップショットは最大1 Hzで更新されます。

**English**　Run the command through the existing SSH tunnel. The example shows an external MIDI clock, the second section on pass two of three, and the fourth step of pattern 0. Pattern, step and section indices start at zero. The pass number starts at one. Compare the current section’s explicit `assigned_scene` with `mix_scenes.last_recalled` for the actual recall and `mix_scenes.edit_section` for the CC58 edit target.

The clock is `internal` or `midi`. Stop retains the position with state `stopped`. After MIDI Start or Song Position Pointer, `kind` is `cued` until the step plays. A new session and the `ended` state of a non-looping song have a null position. Single-pattern playback has a null section. Snapshots update at most once a second.

**简体中文**　通过现有 SSH 隧道运行上面的命令。示例使用外部 MIDI Clock，正在播放第 2 段的第 2 遍（共 3 遍），位于节奏型 0 的第 4 步。节奏型、步和段落的索引从 0 开始，遍数从 1 开始。`section.assigned_scene` 是当前段落明确分配的场景，`mix_scenes.last_recalled` 是实际调用的槽位，`mix_scenes.edit_section` 是通过 CC58 选择的编辑目标。

停止时保留位置。收到 MIDI Start 或 Song Position Pointer 定位后，`kind` 为 `cued`，实际播放该步后变为 `played`。刚启动及非循环歌曲结束时 `position` 为 `null`，单节奏型播放时 `section` 为 `null`。快照每秒最多更新一次。

### セクションのジャンプ予約 / Queue a section jump / 预约段落跳转

| CC | 日本語 | English | 简体中文 |
| --- | --- | --- | --- |
| 60 | セクション番号を予約（0〜127） | Queue a section by zero-based index (0–127) | 预约段落编号（0–127，从 0 开始） |
| 61 | オンでジャンプ予約を取り消す | Send on to cancel a queued jump | 发送开启值取消预约跳转 |

**日本語**　たとえばサビが第3セクションなら、再生中に先頭のライブMIDIルートへ `CC60=2` を送ります。現在のパターンを1回弾き終えた境界でサビの第1ステップへ移り、そこからソングの繰り返しと順序に従います。単独パターンの演奏中にも使えます。移動先のシーンは通常のセクション開始と同じ扱いで、未割り当てなら現在のミックスを引き継ぎます。同じ境界にCC57のシーン予約があればそちらを優先します。

有効なCC60をもう一度送ると予約先が変わります。停止中や存在しない番号へのCC60は無視されます。CC61はジャンプだけを取り消します。後から有効なCC77・82を送ったとき、停止、MIDI StartまたはSong Position Pointerによる定位、入力リセットでもジャンプ予約が解除されます。`status.groovebox_playback.queued_section` は予約先で、予約がなければ `null` です。予約は演奏中のみ有効です。

**English**　If the chorus is the third song section, send `CC60=2` on the first live MIDI route during playback. At the end of the current pattern pass, the chorus begins at step zero of its first pass. The song continues in arrangement order. This also works during single-pattern playback. The destination recalls its assigned scene, or carries the current mix if it has none. A CC57 scene queued for the same boundary takes precedence.

A new valid CC60 replaces the jump. A stopped transport or an out-of-range section ignores CC60. CC61 cancels only the jump. A later valid CC77 or CC82 selection, Stop, MIDI Start, Song Position Pointer or input reset clears the jump. The monitor exposes the pending index in `status.groovebox_playback.queued_section`, or `null` when no jump is queued. Jumps are session-only.

**简体中文**　例如副歌在歌曲第 3 段，播放时向第一条实时 MIDI 路由发送 `CC60=2`。当前节奏型播完这一遍后，会从副歌第 1 遍的第 0 步继续，并按歌曲编排播放。在单节奏型模式下也可以跳入歌曲。目标段落会调用已分配的场景，未分配则沿用当前混音。同一边界有 CC57 场景预约时优先使用该预约。

再次发送有效的 CC60 会更新跳转目标。停止期间或编号越界时忽略 CC60。CC61 仅取消段落跳转。后续有效的 CC77 或 CC82 选择、停止、MIDI Start、Song Position Pointer 定位或输入重置也会清除跳转预约。监控字段 `status.groovebox_playback.queued_section` 显示目标编号，无预约时为 `null`。预约仅在本次演奏中有效。

## テイク・ペダル・書き出し / Takes, pedal and export / 叠录、踏板与导出

| 操作 / Action / 操作 | 日本語 | English | 简体中文 |
| --- | --- | --- | --- |
| CC84 → CC46 / CC47 | CC84オンからオフまでが1テイク。解除後、CC46で直前のテイクを取り消し、CC47で戻す。 | Arm and disarm with CC84 to delimit a take. While disarmed, send CC46 to undo or CC47 to redo the last take. | CC84 开启到关闭为一次叠录。解除待命后用 CC46 撤销或用 CC47 重做最近一次叠录。 |
| CC64 | 選択中の録音トラックにペダルの踏み替えを1/256ステップ単位で記録。 | Record pedal transitions on the selected track to 1/256 of a step. | 在所选轨道以每步 1/256 的精度录制踏板变化。 |
| CC89 | 取り消し・やり直しやペダルを含む現在の演奏を保存。 | Save the current take and pedal edits, including undo or redo results. | 保存当前叠录与踏板编辑，包括撤销或重做后的结果。 |

各操作は先頭のライブルートに送り、CC46・47はオフからオンで実行します。テイクは複数のトラックとパターンにまたがれます。後の編集が対象ステップと重なる場合、取り消しは見送ります。ペダルはソングの録音ステップに `"pedal":[{"fraction":128,"down":true}]` の形式で保存し、ループ先頭ではその位置の状態を復元、停止時には解放します。外部MIDI Clockが12パルス分（最短250 ms）途絶えると、シーケンサーを停止して保持音を解放します。ライブ入力は演奏を続けられます。再開はStartまたはContinueです。

Send the controls on the first live route. CC46 and CC47 act on rising edges. A take can span tracks and patterns. An overlapping later edit prevents the take swap. Recorded steps store pedal changes as `"pedal":[{"fraction":128,"down":true}]`. Playback restores the pedal state at loop entry and releases it on stop. After twelve missing external clock intervals (at least 250 ms), the sequencer stops and releases its held notes. Live input remains playable. Send Start or Continue to resume.

通过第一条实时路由发送控制，CC46 和 CC47 在从关到开时生效。一次叠录可跨轨道和节奏型。若后续编辑涉及同一步，系统会保留编辑并跳过撤销。录制步以 `"pedal":[{"fraction":128,"down":true}]` 保存踏板事件。循环入口恢复踏板状态，停止时释放。外部时钟中断十二个脉冲间隔（至少 250 ms）后，编排器停止并释放持续音。实时输入仍可演奏，发送 Start 或 Continue 可恢复。

```sh
synth --export-song song.json performance.wav --sample-rate 384000 --repeats 2
synth --export-song song.json mix.wav --effects-graph effects.json
```

ALSA機器を開かずにステレオPCM32 WAVを書き出します。既定は48 kHz、ソング全体を1回です。ソングがない場合はパターン0を使います。外部クロック用の曲もファイル内のテンポとスウィングを使用します。出力は指定回数の終端までで、既存の出力ファイルは保護します。

Export writes a stereo PCM32 WAV without opening an ALSA device. The defaults are 48 kHz and one pass through the arrangement, or pattern zero when there is no song. External-clock songs use their stored tempo and swing. The file ends at the requested pass boundary. Choose a new output filename.

离线导出无需打开 ALSA 设备，输出立体声 PCM32 WAV。默认 48 kHz，完整播放编排一次，无歌曲编排时使用节奏型 0。外部时钟歌曲按文件中的速度和摇摆值导出。文件在指定的重复次数结束时截止，请使用新的输出文件名。
