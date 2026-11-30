# Raspberry Pi シンセサイザー実装ロードマップ

[日本語](#日本語) · [English](#english) · [简体中文](#简体中文)

## 日本語

[システム設計](../README.md) · [Docker テスト手順](docker-testing.md)

| 進捗 | 実装順 | 完了条件 |
| --- | --- | --- |
| 🟢 [Done] | ARM64 開発環境 | Docker で Rust のコンパイルと実行、ALSA の検出、48 kHz ステレオ PCM の仮想出力を確認済み。 |
| 🟢 [Done] | 1. 単音の Rust 音源 | ALSA に依存しない正弦波音源を実装済み。Linux ARM64 の Docker で、48 kHz の MIDI ノート 69 が 440 Hz となり、Note Off 後に無音へ戻ることを確認した。 |
| 🟢 [Done] | 2. MIDI 入力から PCM 出力まで接続 | ALSA Sequencer、有界イベントキュー、音源、ALSA PCM をつなぐ。模擬イベントで Note On・Off、velocity 0、ブロック内の発音位置、キュー飽和後の消音を検証し、ALSA `null` へ出力する。 |
| 🟢 [Done] | 3. 8 音ポリフォニーと音色 | 帯域制限した鋸歯状波、ローパス、ADSR、出力ゲイン、ピーク制限を実装。ARM64 Docker で 9 音目のボイス再利用、同音連打、古い Note Off、パラメーター平滑化を確認した。 |
| 🟢 [Done] | 4. プリセットと復旧処理 | バージョン付き JSON の保存・再読込、MIDI 切断時のフェード、PCM の xrun 計数・復旧と再接続を実装。ARM64 Docker で破損ファイルの拒否、設定保持、模擬 xrun、ALSA `null` の再オープンと無音からの復帰を確認した。 |
| 🟢 [Done] | 5. 外部参照 API | ループバックの読み取り専用 API を実装。ARM64 Docker で JSON、プリセット再読込の反映、`405`、`503` を確認した。 |
| 🟢 [Done] | 6. 高サンプルレート出力 | 音源・MIDI・ALSA・監視 API が最大 384 kHz に対応。ARM64 Docker で 8 レート × 3 形式の ALSA `null` 出力、384 kHz での8音レンダリングと監視 API を確認した。 |
| 🟢 [Done] | 7. 実機比較スクリプト | 48 kHz と 384 kHz の8音＋CC負荷、xrun・CPU・温度の記録、基準パルスを使った発音遅延の集計を自動化。 [Pi 5 実機比較](docker-testing.md#pi-5-benchmark) |
| 🟢 [Done] | 8. 音源とデバイス管理の共通ライブラリ | サンプル位置付き MIDI 処理、ピッチベンド、サステインペダル、ALSA の列挙・形式確認・名前指定を実装。 |
| 🟢 [Done] | 9. 音源ライブラリの拡張 | 再利用可能なステレオミキサー、交差フィードバックディレイ、左右連動のピーク制限を 384 kHz までの PCM 再生経路に接続した。 |
| 🟢 [Done] | 10. 出力設定のプリセットとライブ制御 | パン、ミックスゲイン、ディレイを v2 プリセットと MIDI CC に接続。v1 読込を保持し、ディレイ時間をバッファ再確保せずに切り替える。 |
| 🟢 [Done] | 11. Program Change バンク | 起動時に最大128音色を検証・読み込み、演奏中はボイスを保ったまま同じサンプル位置で音源と出力設定を切り替える。 |
| 🟢 [Done] | 12. MIDI Bank Select | CC0・CC32 で次のバンク番号を保持し、Program Change で読込済みの音色を適用する。旧ディレクトリ形式はバンク0として利用できる。 |
| 🟢 [Done] | 13. プリセットバンクの再読み込み | 別スレッドで検証し、有効なバンクだけを交換する。現在の音色を保ち、次の Program Change に適用する。 |
| 🟢 [Done] | 14. MIDI 2.0 の第1段階 | ALSA raw UMP 受信とバンク付き Program Change を既存のバンクと再生経路に接続した。MIDI 1.0 の入力も利用できる。 |
| 🟢 [Done] | 15. MIDI 2.0 の第2段階 | 16 bit のベロシティと32 bit の CC・ピッチベンドを音源まで保持し、連続制御を倍精度で計算する。 |
| 🟢 [Done] | 16. MIDI 2.0 の第3段階 | UMP ルートごとにボイス、CC、ピッチベンド、バンク／プログラムと出力処理を独立させ、共通のステレオ出力に合成する。 |
| 🟢 [Done] | 17. MIDI 2.0 の第4段階 | `--list-devices` に UMP エンドポイント、対応プロトコル、Function Block、有効なグループを表示する。演奏中の UMP 再接続は MIDI ワーカーで行う。 |
| 🟢 [Done] | 18. 音源・エフェクトの移植 | Piano F1、Spectral、Strings の DSP と、Synth を参考にしたアナログ音源・コーラス・FDN リバーブを ALSA 経路に接続する。 [起動方法](instruments.md) |
| ⭕️ [Pending] | 移植音源の実機検証 | Pi 5 で音色を比較し、48 kHz と384 kHz の発音数、xrun、CPU 負荷を測定する。 |
| 🟢 [Done] | 19. Synth のエフェクトとパッチグラフ | リング変調、ルーパー、追加ディレイと、起動時に検証・準備するパッチグラフを384 kHz対応の ALSA 経路に接続する。 [使用方法](effects-graph.md) |
| 🟢 [Done] | 20. エフェクトグラフの演奏中切り替え | 別スレッドで新しいグラフを準備し、成功時のみ PCM ブロック境界で全ルートを切り替える。 [使用方法](effects-graph.md) |
| 🟢 [Done] | 21. エフェクト状態と余韻の引き継ぎ | 同じ設定・上流経路のノードは履歴と録音ループを保持する。外したエフェクトの余韻を最大4秒で処理する。 |
| 🟢 [Done] | 22. エフェクトのパラメーター再読み込み | 同じ配線・モードの状態を維持し、ディレイ時間はクロスフェード、ゲインとミックスは平滑化して変更する。 |
| 🟢 [Done] | 23. エフェクトの演奏中 MIDI CC 操作 | ルートごとに時間・ゲイン・ミックスを既存の履歴を維持して調整する。 [CC 対応表](effects-graph.md#演奏中の-midi-cc--live-midi-cc--实时-midi-cc) |
| 🟢 [Done] | 24. エフェクトの演奏中設定を保存 | CC112 で対象ルートの設定を取り出し、別スレッドでグラフ JSON に保存して次回起動時に復元する。 |
| 🟢 [Done] | 25. エフェクトプリセット | ルート別に CC113 で保存し、事前に読み込んだ値を Program Change で既存 DSP 状態に適用する。 |
| 🟢 [Done] | 26. エフェクト専用プリセット選択 | CC114〜116 でルート別にエフェクトのみを呼び出し、音色と DSP 履歴を維持する。 |
| 🟢 [Done] | 27. エフェクトの外部モニター | 既存 API にルート別の適用済みプリセットとノードごとの時間・ゲイン・ミックスを追加する。 |
| 🟢 [Done] | 28. エフェクトの外部操作 | SSH トンネル経由の API でルート別のプリセットを呼び出し、時間・ゲイン・ミックスを調整する。 |
| 🟢 [Done] | 29. エフェクトプリセットの外部保存 | API でルートとスロットを指定し、別スレッドで保存して演奏中に呼び出せるようにする。 |
| 🟢 [Done] | 30. 保存済みエフェクトプリセットの一覧 | 既存のモニター API でルートごとのバンク・番号・設定を取得する。 |
| 🟢 [Done] | 31. エフェクトプリセットの外部削除 | JSON と一覧、呼び出し用登録を更新し、現在の音色とエフェクト状態を維持する。 |
| 🟢 [Done] | 32. エフェクトプリセットのコピー・移動 | ルート・バンク・番号を指定して別スロットに保存し、一覧と呼び出し用登録に反映する。 |
| 🟢 [Done] | 33. エフェクトプリセット名 | API で保存済みスロットを命名し、一覧と適用中の表示へ反映する。 |
| 🟢 [Done] | 34. エフェクトプリセット検索 | モニター API でルート内の保存済みプリセットを名前・バンク・番号で絞り込む。 |
| 🟢 [Done] | 35. エフェクトプリセット一覧の並べ替えとページ分割 | ルート内の検索結果を指定の順序とページサイズで返す。 |
| 🟢 [Done] | 36. エフェクトプリセットの書き出し・読み込み | ルート別に名前付き JSON を入出力し、重複を検証してから別スレッドで保存する。 |
| 🟢 [Done] | 37. エフェクトインポートの事前確認 | ドライランで重複と追加可能件数を返し、明示された場合に限り重複を除いて取り込む。 |
| 🟢 [Done] | 38. インポート時の番号振り替え | 明示指定で重複を同一バンクの空き番号へ振り替え、ドライランで対応を返す。 |
| 🟢 [Done] | 39. インポート計画の確定 | ドライランの確認トークンで同じ振り替え先を確定し、条件が変わった場合は再確認を求める。 |
| 🟢 [Done] | 40. オーケストラ物理モデルの基盤 | 木管・金管のウェーブガイドと打楽器のモード共鳴を既存の MIDI／ALSA 経路へ追加する。 |
| 🟢 [Done] | 41. 独奏弦の物理モデル | ヴァイオリン、ヴィオラ、チェロ、コントラバスに音域と胴共鳴を割り当て、レガートとピチカートを MIDI で演奏する。 [操作方法](instruments.md) |
| 🟢 [Done] | 42. 木管の音域と奏法 | フルート、クラリネット、オーボエ、ファゴットに音域・運指別の音響設定と息、タンギング、レガートを追加する。 [操作方法](instruments.md) |
| 🟢 [Done] | 43. 金管の管長と奏法 | トランペット、ホルン、トロンボーン、チューバに音域、可変管長、唇の共鳴、息、タンギング、レガートを追加する。 [操作方法](instruments.md) |
| ⭕️ [Pending] | 金管の実機検証 | Pi 5 の384 kHzで CPU 負荷、xrun、発音遅延を測定し、録音と比較する。 |
| 🟢 [Done] | 44. 打楽器の共鳴と奏法 | ティンパニ、スネアドラム、バスドラム、シンバルに打点・打撃強度に応じた共鳴、ロール、ミュートを追加する。 [操作方法](instruments.md) |
| ⭕️ [Pending] | 打楽器の実機検証 | Pi 5 の384 kHzでロール中の CPU 負荷、xrun、発音遅延を測定し、録音と比較する。 |
| 🟠 [Next] | 楽器別の校正と奏法 | 弦の共鳴と奏法を実録で校正し、木管の運指と音色を校正し、金管の音色を校正し、打楽器の共鳴と減衰を録音と比較して校正する。 |
| ⭕️ [Pending] | オーケストラ音源の実機検証 | Pi 5 の48／384 kHzで音程・音色・同時発音・xrun・MIDI遅延を測定する。 |
| 🟢 [Done] | 45. サンプラーの再生・録音・編集 | 起動時の WAV 読み込み、キーとベロシティ割り当て、ループ、8音再生、ALSA 録音とカット編集を Rust ライブラリに追加する。 [操作方法](sampler.md) |
| ⭕️ [Pending] | サンプラーの実機検証 | Pi 5 の384 kHzで同時発音、ループ、CPU負荷、xrun、録音入出力を確認する。 |
| 🔴 [Later] | リズムマシンライブラリ | パターン、ステップ、テンポ、スウィングを扱い、既存の MIDI ルートとサンプル位置に合わせて発音できる Rust ライブラリを実装する。 |
| ⭕️ [Pending] | グラフの実機検証 | Pi 5 で重ね録りと並列エフェクトを動かし、48／384 kHz の CPU 負荷・xrun・MIDI 遅延を測定する。 |
| ⭕️ [Pending] | 実機での動作と性能 | 48 kHz を基準に、384 kHz 対応 USB DAC の `hw:` 出力で実効レート・形式を確認する。各レートで8音＋連続 CC＋監視を30分間動かし、xrun 0 件と発音遅延 p95 ≤ 20 ms を目標にする。384 kHz の初期周期は1024フレーム。必要に応じて2048で再測定する。USB の再接続、SSH のアクセス制限、温度、CPU 負荷も確認する。 |
| 🔴 [Later] | MIDI 2.0 | MIDI 2.0 の機器間の相互運用性を拡張する。 [MIDI Association UMP](https://midi.org/universal-midi-packet-ump-and-midi-2-0-protocol-specification) |
| 🔴 [Later] | 操作・出力の拡張 | 物理ノブ、小型表示器、I²S DAC、エフェクト。画面を追加する場合は英語・日本語・简体中文に対応する。 |

### 外部モニタリング

- **接続** — 同一 LAN 上の PC から SSH ローカル転送で接続する。Pi の API は `127.0.0.1:8765` で待ち受ける。閲覧専用の非管理者 SSH アカウントを公開鍵認証に限定し、ホスト鍵を検証する。シェル、SFTP、その他の転送を無効にし、Pi の API へのローカル TCP 転送のみ許可する。別ネットワークからは、必要になった時点で VPN 経由の SSH を追加する。
- **API** — `GET /api/v1/snapshot` は状態と現在の音色を同じ JSON スナップショットで返す。状態は音源の稼働状態、MIDI 入力・PCM 出力の接続状態、発音中のボイス数、起動後の xrun 累計、実効サンプルレート（Hz）と周期（フレーム）。パラメーターはブロック境界で適用済みの波形、カットオフ（Hz）、ADSR（時間は ms、サステインは 0–1）、出力ゲイン（dB）、プリセット名（未選択なら `null`）。スナップショットへの書き込みは `405` を返す。エフェクトの操作には [専用 API](effects-graph.md) を使う。
- **更新と障害時の表示** — 制御スレッドが最大 1 Hz で最新のスナップショットを公開し、HTTP 処理は別スレッドでそのコピーを返す。ネットワーク処理や JSON 生成は音声スレッドの外で行う。応答に起動ごとの `instance_id`、単調増加する `sequence`、取得からの経過時間 `age_ms` を含める。初回データの準備前、またはデータが 3 秒以上古い場合は `503` を返す。クライアントは 1 秒間隔の取得を基本とし、タイムアウトや `503` 時は最終値を古い値として表示し、再試行間隔を延ばす。
- **完了条件** — Docker で模擬データの JSON、適用済みパラメーターの反映、`405` と `503` を検証する。Pi では許可鍵でのみ接続でき、SSH アカウントからシェル・SFTP・他ポートへの転送ができないことを確認する。演奏中に 1 Hz で取得し、ネットワークを切断・再接続しても発音が継続し、xrun が増えないことを確認する。

[OpenSSH sshd_config](https://man.openbsd.org/sshd_config.5)

## English

[System design](design.en.md) · [Docker testing guide](docker-testing.md)

| Status | Implementation order | Acceptance criteria |
| --- | --- | --- |
| 🟢 [Done] | ARM64 development environment | Docker verified Rust compilation and execution, ALSA detection, and virtual output of 48 kHz stereo PCM. |
| 🟢 [Done] | 1. Single-voice Rust engine | Implemented the ALSA-independent sine engine. Linux ARM64 Docker tests confirmed that MIDI note 69 produces 440 Hz at 48 kHz and Note Off returns to silence. |
| 🟢 [Done] | 2. MIDI-to-PCM path | Connect ALSA Sequencer, a bounded event queue, the engine, and ALSA PCM. Test Note On and Off, velocity zero, event placement within the block, and silence after queue overflow with simulated events. Output to ALSA `null`. |
| 🟢 [Done] | 3. Eight voices and sound shaping | Implemented band-limited sawtooth, low-pass filtering, ADSR, output gain, and peak limiting. ARM64 Docker tests verified ninth-note voice stealing, repeated notes, stale Note Off events, and parameter smoothing. |
| 🟢 [Done] | 4. Presets and recovery | Implemented versioned JSON save and reload, fade on MIDI disconnect, PCM xrun counting and recovery, and reconnection. ARM64 Docker verified rejection of corrupt files, settings retention, simulated xruns, and silent restart after reopening ALSA `null`. |
| 🟢 [Done] | 5. Remote read API | Implemented the loopback read-only API. ARM64 Docker verified JSON, live preset reload, `405`, and `503` responses. |
| 🟢 [Done] | 6. High sample rate output | The engine, MIDI scheduler, ALSA, and monitoring API support up to 384 kHz. ARM64 Docker verified eight rates across three formats on ALSA `null`, plus eight-voice rendering and live monitoring at 384 kHz. |
| 🟢 [Done] | 7. Hardware comparison script | Automates eight voices plus continuous CC at both rates, metrics capture, and note latency analysis against reference pulses. [Pi 5 comparison](docker-testing.md#pi-5-benchmark) |
| 🟢 [Done] | 8. Reusable synthesis and device management | Added sample-offset MIDI processing, pitch bend, sustain pedal, and ALSA enumeration, format probing, and selection by name. |
| 🟢 [Done] | 9. Audio library expansion | Integrated reusable stereo mixing, cross-feedback delay, and linked peak limiting into PCM playback up to 384 kHz. |
| 🟢 [Done] | 10. Output presets and live controls | Added version 2 presets and MIDI CC for pan, mix gain, and delay, with version 1 reads and allocation-free delay time changes. |
| 🟢 [Done] | 11. Program Change bank | Preloads and validates up to 128 patches. Changes synth and output settings at the same sample position while preserving active voices. |
| 🟢 [Done] | 12. MIDI Bank Select | Latches the next bank with CC0 and CC32, then applies a preloaded patch on Program Change. The original directory layout remains bank 0. |
| 🟢 [Done] | 13. Live program bank reload | Loads and validates banks on a worker thread. Keeps the current patch and uses the replacement on the next Program Change. |
| 🟢 [Done] | 14. MIDI 2.0 phase 1 | Connected ALSA raw UMP reception and bank-aware Program Change to the existing banks and playback path. The MIDI 1.0 input remains available. |
| 🟢 [Done] | 15. MIDI 2.0 phase 2 | Carries 16-bit velocity and 32-bit CC and pitch bend to the engine, with double-precision continuous controls. |
| 🟢 [Done] | 16. MIDI 2.0 phase 3 | Keeps voices, CC, pitch bend, bank/program selection, and output processing independent per UMP route before the stereo mix. |
| 🟢 [Done] | 17. MIDI 2.0 phase 4 | Lists UMP endpoints, supported protocols, Function Blocks, and active groups with `--list-devices`. The MIDI worker handles UMP reconnection during playback. |
| 🟢 [Done] | 18. Instrument and effect ports | Connect the Piano F1, Spectral, and Strings engines and the Synth-derived analog engine, chorus, and FDN reverb to ALSA. [Usage](instruments.md) |
| ⭕️ [Pending] | Instrument validation on Pi 5 | Compare the sound and measure polyphony, xruns, and CPU load at 48 and 384 kHz. |
| 🟢 [Done] | 19. Synth effects and patch graph | Connect ring modulation, the looper, additional delay modes and the startup-compiled patch graph to the 384 kHz ALSA path. [Usage](effects-graph.md) |
| 🟢 [Done] | 20. Live effects graph reload | Prepare new graphs on a worker and switch all routes at a PCM block boundary after successful preparation. [Usage](effects-graph.md) |
| 🟢 [Done] | 21. Effects state and tail carryover | Keep history and recorded loops for nodes with matching settings and upstream paths. Render removed effects’ tails for up to four seconds. |
| 🟢 [Done] | 22. Effects parameter reload | Retain state when wiring and modes match, crossfade delay changes, and smooth gain and mix changes. |
| 🟢 [Done] | 23. Live effects MIDI CC | Change time, gain, and mix per route while retaining existing history. [CC mapping](effects-graph.md) |
| 🟢 [Done] | 24. Save live effects controls | Use CC112 to snapshot the receiving route and save to graph JSON on a worker for restoration on startup. |
| 🟢 [Done] | 25. Effect programs | Save by route with CC113 and apply preloaded settings to existing DSP state on Program Change. |
| 🟢 [Done] | 26. Effect-only preset recall | Recall effects per route via CC114–116 while keeping the instrument patch and DSP history. |
| 🟢 [Done] | 27. Remote effects monitoring | Add each route’s recalled effect preset and node time, gain, and mix targets to the existing API. |
| 🟢 [Done] | 28. Remote effects control | Recall per-route presets and adjust time, gain, and mix through the existing SSH tunnel. |
| 🟢 [Done] | 29. Remote effect preset saving | Save a route to a specified preset slot on a worker and register it for live recall. |
| 🟢 [Done] | 30. Saved effect preset catalog | List each route’s saved program addresses and settings through the monitor API. |
| 🟢 [Done] | 31. Remote effect preset deletion | Update the JSON, catalog, and recall table while preserving the current patch and effect state. |
| 🟢 [Done] | 32. Copy and move effect presets | Transfer a saved preset between slots and refresh the catalog and live recall table. |
| 🟢 [Done] | 33. Effect preset names | Name saved slots through the API and show names in the catalog and active preset display. |
| 🟢 [Done] | 34. Effect preset search | Filter a route’s saved presets by name, bank, and program number through the monitor API. |
| 🟢 [Done] | 35. Effect preset sorting and pagination | Return a route’s filtered catalog in the requested order and page size. |
| 🟢 [Done] | 36. Effect preset export and import | Exchange named route archives and reject duplicates before worker-side writes. |
| 🟢 [Done] | 37. Effect import preview | Report duplicate slots and addable counts, with an explicit option to skip duplicates. |
| 🟢 [Done] | 38. Import slot remapping | Opt in to remap duplicate programs within each bank and preview the mapping. |
| 🟢 [Done] | 39. Import plan confirmation | Confirm the previewed remap with a token and request a new preview if the inputs change. |
| 🟢 [Done] | 40. Orchestral physical modeling foundation | Add woodwind and brass waveguides and modal percussion to the MIDI/ALSA path. |
| 🟢 [Done] | 41. Solo string models | Give violin, viola, cello, and double bass distinct ranges and body modes, with MIDI legato and pizzicato. [Usage](instruments.md) |
| 🟢 [Done] | 42. Woodwind ranges and articulation | Add modeled ranges and fingering, breath, tonguing, and legato for flute, clarinet, oboe, and bassoon. [Usage](instruments.md) |
| 🟢 [Done] | 43. Brass tube length and articulation | Add modeled ranges, variable tube length, lip resonance, breath, tonguing, and legato for trumpet, horn, trombone, and tuba. [Usage](instruments.md) |
| ⭕️ [Pending] | Brass validation on hardware | Measure CPU load, xruns, and note latency at 384 kHz on Pi 5 and compare with recordings. |
| 🟢 [Done] | 44. Percussion resonance and articulation | Add strike-dependent resonance, rolls, and muting for timpani, snare drum, bass drum, and cymbal. [Usage](instruments.md) |
| ⭕️ [Pending] | Percussion validation on hardware | Measure CPU load, xruns, and note latency during rolls at 384 kHz on Pi 5 and compare with recordings. |
| 🟠 [Next] | Instrument calibration and articulation | Calibrate solo-string resonances and articulations against recordings. Calibrate woodwind fingering and timbre, calibrate brass timbre, and calibrate percussion resonances and decays against recordings. |
| ⭕️ [Pending] | Orchestral instruments on Pi 5 | Measure tuning, timbre, polyphony, xruns, and MIDI latency at 48 and 384 kHz. |
| 🟢 [Done] | 45. Sampler playback, recording, and editing | Add startup WAV loading, key and velocity mapping, loops, eight-voice playback, ALSA capture, and clip editing. [Usage](sampler.md) |
| ⭕️ [Pending] | Sampler validation on hardware | Check polyphony, loops, CPU load, xruns, and capture I/O on Pi 5 at 384 kHz. |
| 🔴 [Later] | Drum machine library | Build a Rust library for patterns, steps, tempo, and swing, with sample-positioned triggers on existing MIDI routes. |
| ⭕️ [Pending] | Graph validation on Pi 5 | Measure CPU load, xruns, and MIDI latency at 48 and 384 kHz with overdubbing and parallel effects. |
| ⭕️ [Pending] | Hardware and performance | Use 48 kHz as a baseline and verify the applied rate and format via `hw:` on a 384 kHz USB DAC. Test both rates for 30 minutes with eight voices, continuous CC, and monitoring. Target zero xruns and p95 note latency ≤ 20 ms. Start at 1024 frames at 384 kHz and retest at 2048 if needed. Verify USB reconnection and SSH access restrictions, and record CPU load and temperature. |
| 🔴 [Later] | MIDI 2.0 | Extend MIDI 2.0 interoperability across devices. [MIDI Association UMP](https://midi.org/universal-midi-packet-ump-and-midi-2-0-protocol-specification) |
| 🔴 [Later] | Controls and output options | Physical controls, compact display, I²S DAC, and effects. Support English, Japanese, and Simplified Chinese if a UI is added. |

### Remote monitoring

- **Connection**. Connect from a PC on the same LAN via SSH local forwarding. The API listens on `127.0.0.1:8765` on the Pi. Use a dedicated non-admin SSH account with public-key authentication and verify the host key. Disable shell, SFTP, and other forwarding. Allow local TCP forwarding only to the API. Add SSH over a VPN if access from another network is needed.
- **API**. `GET /api/v1/snapshot` returns status and current patch parameters in one JSON snapshot. Status includes engine state, MIDI and PCM connection state, active voice count, xruns since launch, effective sample rate in Hz, and period in frames. Parameters reflect the values applied at a block boundary, including waveform, cutoff in Hz, ADSR with times in ms and sustain from 0 to 1, output gain in dB, and preset name or `null`. Writes to the snapshot return `405`. Use the [effects endpoint](effects-graph.md) to apply changes.
- **Updates and failures**. The control thread publishes the latest snapshot at up to 1 Hz. A separate HTTP thread copies and serializes it. Include a per-launch `instance_id`, monotonically increasing `sequence`, and snapshot `age_ms`. Return `503` before the first snapshot or when it is at least three seconds old. Clients normally poll once a second. On timeout or `503`, mark the last values as stale and back off.
- **Acceptance**. In Docker, verify the JSON with simulated data, applied parameter updates, and `405` and `503` responses. On the Pi, verify authorized-key access and that the account cannot open a shell, SFTP, or forward to other ports. Poll at 1 Hz during playback and disconnect and reconnect the client network. Playback should continue without additional xruns.

[OpenSSH sshd_config](https://man.openbsd.org/sshd_config.5)

## 简体中文

[系统设计](design.zh-CN.md) · [Docker 测试指南](docker-testing.md)

| 进度 | 实现顺序 | 验收条件 |
| --- | --- | --- |
| 🟢 [Done] | ARM64 开发环境 | 已在 Docker 中验证 Rust 编译与运行、ALSA 库检测和 48 kHz 立体声 PCM 虚拟输出。 |
| 🟢 [Done] | 1. Rust 单音引擎 | 已实现独立于 ALSA 的正弦波引擎。在 Linux ARM64 Docker 中确认 48 kHz 采样率下 MIDI 音符 69 对应 440 Hz，Note Off 后恢复静音。 |
| 🟢 [Done] | 2. MIDI 到 PCM 的信号路径 | 连接 ALSA Sequencer、有界事件队列、音频引擎和 ALSA PCM。用模拟事件验证 Note On、Note Off、力度为 0、事件在音频块内的位置和队列溢出后的静音，并输出到 ALSA `null`。 |
| 🟢 [Done] | 3. 8 音复音与音色 | 已实现带限锯齿波、低通滤波、ADSR、输出增益和峰值限制，并在 ARM64 Docker 中验证第 9 个音符的发音单元复用、同音连击、旧 Note Off 和参数平滑。 |
| 🟢 [Done] | 4. 预设与故障恢复 | 已实现带版本号的 JSON 保存与重新加载、MIDI 断开时淡出，以及 PCM xrun 计数、恢复和重连。在 ARM64 Docker 中验证了损坏文件被拒绝、当前设置得以保留、模拟 xrun，以及重开 ALSA `null` 后从静音恢复。 |
| 🟢 [Done] | 5. 远程只读 API | 已实现环回地址上的只读 API。在 ARM64 Docker 中验证了 JSON、预设重新加载及 `405`、`503` 响应。 |
| 🟢 [Done] | 6. 高采样率输出 | 引擎、MIDI 调度、ALSA 和监控 API 最高支持 384 kHz。在 ARM64 Docker 中验证了 ALSA `null` 的 8 种采样率与 3 种格式组合，以及 384 kHz 的 8 音渲染和实时监控。 |
| 🟢 [Done] | 7. 实机对比脚本 | 自动执行两种采样率下的 8 音与持续 CC 负载，记录指标，并根据参考脉冲分析起音延迟。 [Pi 5 实机对比](docker-testing.md#pi-5-benchmark) |
| 🟢 [Done] | 8. 可复用音源与设备管理 | 已实现采样位置 MIDI 处理、弯音、延音踏板，以及 ALSA 枚举、格式查询和按名称选取。 |
| 🟢 [Done] | 9. 音频库扩展 | 已将可复用的立体声混音、交叉反馈延迟及联动峰值限制接入最高 384 kHz 的 PCM 播放路径。 |
| 🟢 [Done] | 10. 输出预设与实时控制 | 已加入声像、混音增益和延迟的 v2 预设与 MIDI CC 控制，兼容 v1 读取，切换延迟时间时无需重新分配缓冲区。 |
| 🟢 [Done] | 11. Program Change 音色库 | 启动时预载并验证最多 128 个音色，演奏中保留持续发音，在同一采样位置切换音源和输出设置。 |
| 🟢 [Done] | 12. MIDI Bank Select | 通过 CC0 与 CC32 暂存待选音色库，在 Program Change 时应用预载音色。原目录结构仍作为音色库 0。 |
| 🟢 [Done] | 13. 音色库热重载 | 在独立线程中验证音色库，仅替换有效数据。保留当前音色，在下一次 Program Change 时使用更新后的音色库。 |
| 🟢 [Done] | 14. MIDI 2.0 第一阶段 | 已将 ALSA 原始 UMP 接收与带音色库的 Program Change 接入现有音色库及播放路径，并保留 MIDI 1.0 输入。 |
| 🟢 [Done] | 15. MIDI 2.0 第二阶段 | 将 16 位力度及 32 位 CC 和弯音传递至音源，并以双精度计算连续控制。 |
| 🟢 [Done] | 16. MIDI 2.0 第三阶段 | 各 UMP 路由独立处理发音、CC、弯音、音色库／程序选择与输出，最终统一混音。 |
| 🟢 [Done] | 17. MIDI 2.0 第四阶段 | 使用 `--list-devices` 查看 UMP 端点、支持的协议、功能块和有效组。播放期间由 MIDI 工作线程负责 UMP 重连。 |
| 🟢 [Done] | 18. 移植音源与效果 | 将 Piano F1、Spectral、Strings 音源，以及参考 Synth 的模拟音源、合唱和 FDN 混响接入 ALSA。 [使用说明](instruments.md) |
| ⭕️ [Pending] | 在 Pi 5 上验证音源 | 对比音色并测量 48 kHz 与 384 kHz 下的复音数、xrun 和 CPU 负荷。 |
| 🟢 [Done] | 19. Synth 效果与连接图 | 将环形调制、循环录音、更多延迟模式及启动时编译的连接图接入 384 kHz ALSA 路径。 [使用说明](effects-graph.md) |
| 🟢 [Done] | 20. 实时重载效果连接图 | 在工作线程准备新图，成功后在 PCM 块边界切换所有路由。 [使用说明](effects-graph.md) |
| 🟢 [Done] | 21. 效果状态与余音延续 | 保留参数和上游路径相同节点的历史及录音循环。移除效果的余音最多处理 4 秒。 |
| 🟢 [Done] | 22. 效果参数重载 | 连线和模式相同时保留状态，交叉淡化延迟时间变更并平滑调整增益和干湿比。 |
| 🟢 [Done] | 23. 效果实时 MIDI CC | 按路由调整时间、增益和干湿比，同时保留现有历史。 [CC 对照表](effects-graph.md) |
| 🟢 [Done] | 24. 保存效果实时参数 | 使用 CC112 获取接收路由的参数，在工作线程写入连接图 JSON 并在启动时恢复。 |
| 🟢 [Done] | 25. 效果预设 | 通过 CC113 按路由保存，在 Program Change 时将预加载参数应用到现有 DSP 状态。 |
| 🟢 [Done] | 26. 仅调用效果预设 | 通过 CC114 至 CC116 按路由独立调用效果，保留乐器音色和 DSP 历史。 |
| 🟢 [Done] | 27. 远程效果监控 | 在现有 API 中返回各路由已调用的效果预设以及节点的时间、增益和干湿比目标。 |
| 🟢 [Done] | 28. 远程效果控制 | 通过现有 SSH 隧道按路由调用预设并调整时间、增益和干湿比。 |
| 🟢 [Done] | 29. 远程保存效果预设 | 通过 API 指定路由和槽位，由工作线程写入并登记以供实时调用。 |
| 🟢 [Done] | 30. 已保存效果预设列表 | 通过监控 API 按路由列出已保存的库号、程序号和参数。 |
| 🟢 [Done] | 31. 远程删除效果预设 | 更新 JSON、列表和调用表，同时保留当前音色及效果状态。 |
| 🟢 [Done] | 32. 复制与移动效果预设 | 在槽位之间复制或移动已保存预设，并更新列表及实时调用表。 |
| 🟢 [Done] | 33. 效果预设名称 | 通过 API 为已保存槽位命名，并更新列表和当前预设显示。 |
| 🟢 [Done] | 34. 效果预设搜索 | 通过监控 API 按名称、库号与程序号筛选路由的已保存预设。 |
| 🟢 [Done] | 35. 效果预设排序与分页 | 按指定顺序和页大小返回路由筛选后的预设列表。 |
| 🟢 [Done] | 36. 效果预设导出与导入 | 按路由交换带名称的归档，并在工作线程写入前验证重复项。 |
| 🟢 [Done] | 37. 效果导入预检 | 返回重复槽位和可添加件数，仅在显式指定时跳过重复项。 |
| 🟢 [Done] | 38. 导入槽位重分配 | 显式启用后重分配同库中的重复程序，并预览对应关系。 |
| 🟢 [Done] | 39. 导入方案确认 | 使用预检令牌确认重分配；条件变化时要求重新预检。 |
| 🟢 [Done] | 40. 管弦乐物理建模基础 | 将木管、铜管波导和打击乐模态共鸣接入 MIDI／ALSA。 |
| 🟢 [Done] | 41. 独奏弦乐模型 | 为小提琴、中提琴、大提琴和低音提琴设置独立音域与琴体共鸣，并通过 MIDI 演奏连奏及拨弦。 [使用说明](instruments.md) |
| 🟢 [Done] | 42. 木管音域与奏法 | 为长笛、单簧管、双簧管及巴松管加入音域、指法、气息、吐音和连奏。 [使用说明](instruments.md) |
| 🟢 [Done] | 43. 铜管管长与奏法 | 为小号、圆号、长号、大号加入音域、可变管长、唇振共鸣、气息、吐音与连奏。 [使用说明](instruments.md) |
| ⭕️ [Pending] | 铜管实机验证 | 在 Pi 5 上以 384 kHz 测量 CPU 负载、xrun 和起音延迟，并与实录对比。 |
| 🟢 [Done] | 44. 打击乐共鸣与奏法 | 为定音鼓、小军鼓、大鼓及镲片加入随击打位置和力度变化的共鸣、滚奏与制音。 [使用说明](instruments.md) |
| ⭕️ [Pending] | 打击乐实机验证 | 在 Pi 5 上以 384 kHz 测量滚奏时的 CPU 负载、xrun 和起音延迟，并与实录对比。 |
| 🟠 [Next] | 乐器校准与奏法 | 参考实录校准独奏弦乐的共鸣与奏法，并校准木管指法与音色、校准铜管音色并参考实录校准打击乐共鸣与衰减。 |
| ⭕️ [Pending] | 在 Pi 5 上验证管弦乐音源 | 在 48 与 384 kHz 测量音准、音色、复音数、xrun 和 MIDI 延迟。 |
| 🟢 [Done] | 45. 采样器播放、录音与编辑 | 加入 WAV 预载、键位与力度映射、循环、八复音、ALSA 录音与剪切编辑。 [使用说明](sampler.md) |
| ⭕️ [Pending] | 采样器实机验证 | 在 Pi 5 上以 384 kHz 验证复音、循环、CPU 负载、xrun 和录音输入输出。 |
| 🔴 [Later] | 鼓机库 | 实现 Rust 库，支持节奏型、步进、速度与摇摆，并沿用现有 MIDI 路由按采样位置触发。 |
| ⭕️ [Pending] | 在 Pi 5 上验证连接图 | 在叠录和并行效果下测量 48 与 384 kHz 的 CPU 负荷、xrun 和 MIDI 延迟。 |
| ⭕️ [Pending] | 实机与性能 | 以 48 kHz 为基准，在支持 384 kHz 的 USB DAC 上通过 `hw:` 确认实际采样率和格式。两个采样率下均以 8 音、连续 CC 和监控运行 30 分钟，目标为零次 xrun、起音延迟 p95 ≤ 20 ms。384 kHz 从 1024 帧开始，必要时用 2048 帧复测。验证 USB 重连及 SSH 访问限制，并记录 CPU 负载和温度。 |
| 🔴 [Later] | MIDI 2.0 | 扩展 MIDI 2.0 设备间的互操作性。 [MIDI Association UMP](https://midi.org/universal-midi-packet-ump-and-midi-2-0-protocol-specification) |
| 🔴 [Later] | 操作与输出扩展 | 实体旋钮、小型显示屏、I²S DAC 和效果器。若添加界面，支持英语、日语与简体中文。 |

### 远程监控

- **连接**。同一局域网内的电脑通过 SSH 本地端口转发访问 Pi。API 监听 Pi 的 `127.0.0.1:8765`。使用专用非管理员账户和公钥认证，并验证主机密钥。禁用 Shell、SFTP 和其他转发，仅允许转发到 API 的本地 TCP 连接。如需跨网络访问，再通过 VPN 建立 SSH 连接。
- **API**。`GET /api/v1/snapshot` 在同一份 JSON 快照中返回运行状态与当前音色。状态包括引擎运行状态、MIDI 输入与 PCM 输出连接状态、当前发音数、启动后累计 xrun、实际采样率（Hz）和周期（帧）。参数返回已在音频块边界生效的波形、截止频率（Hz）、ADSR（时间为 ms，延音电平为 0–1）、输出增益（dB）与预设名称（未选中时为 `null`）。写入快照接口会返回 `405`。请通过[效果接口](effects-graph.md)应用修改。
- **更新与异常处理**。控制线程以最高 1 Hz 发布最新快照，独立的 HTTP 线程复制并序列化数据。响应包含每次启动时生成的 `instance_id`、单调递增的 `sequence` 和快照年龄 `age_ms`。首份快照尚未生成或数据已超过或达到 3 秒时返回 `503`。客户端通常每秒查询一次。超时或收到 `503` 时，将上次数据标为过期并延长重试间隔。
- **验收**。在 Docker 中用模拟数据验证 JSON、已生效的参数更新，以及 `405` 和 `503` 响应。在 Pi 上验证只有授权密钥可以访问，且该账户无法打开 Shell、SFTP 或转发到其他端口。演奏时以 1 Hz 查询并断开、恢复客户端网络，确认播放持续且 xrun 计数没有增加。

[OpenSSH sshd_config](https://man.openbsd.org/sshd_config.5)
