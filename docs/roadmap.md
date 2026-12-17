# Raspberry Pi シンセサイザー実装ロードマップ

[日本語](#日本語) · [English](#english) · [简体中文](#简体中文)

物理モデリング / Physical modeling / 物理建模 · [日本語](#物理モデリングの深化) · [English](#physical-modeling-refinement) · [简体中文](#物理建模深化)

Vophex · [日本語](#vophex-ボコーダー向けライブラリ) · [English](#vophex-vocoder-libraries) · [简体中文](#vophex-声码器库)

## 日本語

機能の実装は第92段階まで完了。追加したストリーミング、演奏用入出力、プレッシャーの設定は下表を参照。Pi 5 実機での測定と実録音による校正は保留。

[設計レビューと今後の方針](architecture-review.md#日本語) · [Docker テスト手順](docker-testing.md)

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
| 🟢 [Done] | 18. 音源・エフェクトの移植 | Piano F1、Spectral、Strings の DSP と、Synth を参考にしたアナログ音源・コーラス・FDN リバーブを ALSA 経路に接続する。Piano の現行エンジンから4種類のグランドピアノ、半ペダルとソステヌート、MIDI 1.0／2.0の離鍵速度を取り込む。 [起動方法](instruments.md#piano-f1) |
| 🟢 [Done] | アナログラダーフィルター | 非線形のゼロ遅延帰還、レゾナンスとドライブ、96 kHz以下での2倍オーバーサンプリングに対応。MIDI CC12・13とプリセットで傾斜とローパス・ハイパス・バンドパスを切り替える。 [Analog ladder filter](instruments.md#analog-ladder-filter) |
| 🟢 [Done] | アナログ音源のポリ・モジュレーション | ボイス別ADSRで音程とカットオフを変調し、Osc Bの正弦成分から線形クロスFMとカットオフ変調を適用する。MIDIとプリセットに対応。 [操作ガイド](instruments.md#analog-modulation) |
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
| ⭕️ [Pending] | 楽器別の校正と奏法 | 弦の共鳴と奏法を実録で校正し、木管の運指と音色を校正し、金管の音色を校正し、打楽器の共鳴と減衰を録音と比較して校正する。 [物理モデリングの深化](#物理モデリングの深化) |
| ⭕️ [Pending] | オーケストラ音源の実機検証 | Pi 5 の48／384 kHzで音程・音色・同時発音・xrun・MIDI遅延を測定する。 |
| 🟢 [Done] | 45. サンプラーの再生・録音・編集 | 起動時の WAV 読み込み、キーとベロシティ割り当て、ループ、8音再生、ALSA 録音とカット編集を Rust ライブラリに追加する。 [操作方法](sampler.md) |
| ⭕️ [Pending] | サンプラーの実機検証 | Pi 5 の384 kHzで同時発音、ループ、CPU負荷、xrun、録音入出力を確認する。 |
| 🟢 [Done] | 46. リズムマシンライブラリ | パターン、テンポ、スウィングを追加し、既存 MIDI ルートのサンプラーを PCM フレーム位置でトリガーする。 [操作方法](rhythm.md) |
| ⭕️ [Pending] | リズムマシンの実機検証 | Pi 5 の384 kHzで内外クロックの発音タイミング、CPU負荷、xrunを測定する。 |
| 🟢 [Done] | 47. リズムマシンの外部同期 | ALSA MIDI と UMP から MIDI Clock、Start、Continue、Stop、Song Position Pointer を受信する。 [操作方法](rhythm.md) |
| ⭕️ [Pending] | グラフの実機検証 | Pi 5 で重ね録りと並列エフェクトを動かし、48／384 kHz の CPU 負荷・xrun・MIDI 遅延を測定する。 |
| ⭕️ [Pending] | 実機での動作と性能 | 48 kHz を基準に、384 kHz 対応 USB DAC の `hw:` 出力で実効レート・形式を確認する。各レートで8音＋連続 CC＋監視を30分間動かし、xrun 0 件と発音遅延 p95 ≤ 20 ms を目標にする。384 kHz の初期周期は1024フレーム。必要に応じて2048で再測定する。USB の再接続、SSH のアクセス制限、温度、CPU 負荷も確認する。 |
| 🟢 [Done] | 48. MIDI-CI Discovery | `--list-devices` で対応カテゴリと応答元を表示する。 [操作方法](midi-ci.md) |
| ⭕️ [Pending] | MIDI-CI 実機検証 | MIDI 1.0／UMP 機器からの応答と演奏中の MIDI・PCM への影響を確認する。 |
| 🟢 [Done] | 49. MIDI-CI Profile Inquiry | 対応機器の有効・無効なプロファイルを応答スコープごとに `--list-devices` へ表示する。 [操作方法](midi-ci.md#プロファイルの状態--profile-states--配置文件状态) |
| ⭕️ [Pending] | MIDI-CI Profile Inquiry の実機検証 | MIDI 1.0／UMP 機器でプロファイル状態と演奏時の影響を確認する。 |
| 🟢 [Done] | 50. MIDI-CI Property Exchange 第1段階 | 交換能力と DeviceInfo を読み取り専用で取得して `--list-devices` に表示する。 [操作方法](midi-ci.md) |
| 🟢 [Done] | 51. MIDI-CI Property Exchange 第2段階 | ResourceList と読み取り可能な ChannelList を取得し、一覧ごとの結果を `--list-devices` に表示する。 [操作方法](midi-ci.md) |
| 🟢 [Done] | 52. MIDI-CI Property Exchange 第3段階 | 公開された ProgramList を読み取り、音色名とバンク／プログラム番号を表示する。 [操作方法](midi-ci.md#programlist) |
| 🟢 [Done] | 53. サンプラーの鍵盤マッピング | 基準音と鍵盤範囲、ゾーン別の発音・消音時間、MIDI ピッチベンドを追加する。 [Sampler](sampler.md) |
| 🟢 [Done] | 54. サンプラーの ADSR | ゾーン別にディケイとサステインレベルを設定し、現在の音量からリリースする。 [操作方法](sampler.md) |
| 🟢 [Done] | 55. サンプラーの帯域制限補間 | ダウンサンプリング時に使える窓付き sinc 補間を追加する。 [操作方法](sampler.md) |
| 🟢 [Done] | 56. GPIO 物理パネル | エンコーダ・ボタンと OLED を追加する。GPIO、画面更新、音声処理は別々に動かす。 [配線と操作](panel.md) |
| ⭕️ [Pending] | パネルの実機検証 | Pi 5 で GPIO・OLED、ノブ取りこぼし、384 kHz の xrun を確認する。 |
| 🟢 [Done] | 57. ソングモード | 内部クロックと MIDI Clock で、パターンを指定順と繰り返し回数で再生する。 [操作方法](rhythm.md) |
| 🟢 [Done] | 58. グルーブボックスの独立トラック | 共有クロックとソングで独立音源・パターンを再生する。 [設定](groovebox.md) |
| 🟢 [Done] | 59. トラック別 MIDI ループ録音 | ライブノートをステップに量子化し、共有ソング／MIDI Clock に同期して重ね録り・再生する。 [操作方法](groovebox.md) |
| 🟢 [Done] | 60. MIDI ループの保存と復元 | トラック別の録音をソング JSON にバックグラウンド保存し、起動時に復元する。 [操作方法](groovebox.md) |
| 🟢 [Done] | 61. トラック・パターン別 MIDI ループ消去 | 指定箇所の録音だけを消去し、CC89 でソング JSON に反映する。 [操作方法](groovebox.md) |
| 🟢 [Done] | 62. トラック・パターン間の MIDI ループコピー | コピー先の録音を保護して録音を複製し、CC89 でソング JSON に保存する。 [操作方法](groovebox.md) |
| 🟢 [Done] | 63. トラック・パターン間の MIDI ループ移動 | 録音のない移動先へ書き込んだ後に移動元だけを消去し、CC89 で保存する。 [操作方法](groovebox.md) |
| 🟢 [Done] | 64. MIDI ループ編集のアンドゥ／リドゥ | 消去・コピー・移動を取り消し、やり直せる。結果は CC89 で保存する。 [操作方法](groovebox.md) |
| 🟢 [Done] | 65. トラックのミュート／ソロ | 再生位置を維持して出力をフェードし、モニターに状態を出す。 [操作方法](groovebox.md) |
| 🟢 [Done] | 66. トラックのミックス状態の保存と復元 | CC89 でミュート／ソロをソング JSON に保存し、初回発音前に復元する。 [操作方法](groovebox.md) |
| 🟢 [Done] | 67. トラックの音量とパン | CC52・53 でエフェクト後のゲインとステレオバランスを調整し、CC89 で保存する。 [操作方法](groovebox.md) |
| 🟢 [Done] | 68. ミックスシーン | 最大8組の全トラック設定を記憶し、即時または次のパターン先頭で呼び出す。内部・外部クロックに対応し、使用スロットと予約をモニターに表示する。 [操作方法](groovebox.md) |
| 🟢 [Done] | 69. セクション別のミックスシーン | セクション開始と途中定位に合わせてシーンを呼び出す。リピート時は手動調整を引き継ぐ。 [操作方法](groovebox.md) |
| 🟢 [Done] | 70. セクションのシーン割り当てをライブ編集 | CC58・59で割り当てと解除を行い、CC89でソングに保存する。 [操作方法](groovebox.md) |
| 🟢 [Done] | 71. 再生位置の外部モニター | セクション・繰り返し・ステップとシーン割り当てを既存のスナップショットで公開し、途中定位と再生済みの位置を区別する。 [操作方法](groovebox.md) |
| 🟢 [Done] | 72. パターン境界でセクション移動 | CC60で移動先を予約し、CC61で取り消す。内部クロックと外部MIDI Clockで同期し、モニターに予約先を表示する。 [操作方法](groovebox.md) |
| 🟢 [Done] | 73. 384 kHz・32 bitサンプラー | PCM32の録音・編集、倍精度の8音再生とS32出力を実装。 [操作方法](sampler.md) |
| 🟢 [Done] | 74. 演奏中の取りこぼしと音声処理時間 | 既存モニターと比較CSVで、MIDI投入失敗・復旧時の破棄・ALSA入力オーバーラン・音声ブロック処理時間の区間最大値と実際のPCM周期を確認できる。基本音源と指定バンクのサンプラーを選択できる。 |
| 🟢 [Done] | 75. サンプルバンク共有とメモリ見積もり | ライブ入力と2トラックで同一バンクを指定すると読み込みは1回。再生状態は独立し、起動時にサンプル実体とルート別バッファの推定容量を確認できる。 |
| 🟢 [Done] | 76. ライブルート別の音源割り当て | 異なるグループ・チャンネルにピアノとサンプラーを割り当て、Note OffとProgram Changeを独立して扱う。単一音源の起動方法とMIDI 1.0入力も利用できる。 [操作例](instruments.md#live-midi-routes) |
| 🟢 [Done] | 77. MPEのノート別表現 | MIDI 1.0のLower Zoneで各メンバーチャンネルのピッチベンド、CC74、チャンネルプレッシャーを対応する発音へ適用する。 [演奏設定](instruments.md#mpe-lower-zone) |
| 🟢 [Done] | 78. MPEコントローラーからの構成 | MIDI 1.0のRPN 6でLower Zoneのメンバー数、RPN 0でベンド幅を設定する。ライブルートとの衝突を防ぎ、演奏中の再構成を扱う。 |
| 🟢 [Done] | 79. MPE Upper Zone | チャンネル16をマネージャーとして扱い、Lower Zone・既存ルートとの競合を防ぐ。 |
| 🟢 [Done] | 80. MIDIループのMPE表現 | 先頭ルートで録音したピッチベンド・CC74・プレッシャーをノートと同期して再生し、ソングJSONに保存する。 |
| 🟢 [Done] | 81. ステップ内のMPE表現 | 速いビブラートや短い音の変化を、MIDI Clockに同期したステップ内位置で録音・再生する。 |
| 🟢 [Done] | 82. MIDIループの離鍵タイミング | 録音した短音やスタッカートの長さをステップ内の離鍵位置で再現し、既存の整数ゲート長も読み込む。 |
| 🟢 [Done] | 83. MIDIループの発音タイミング | ソングの `as_played` で押鍵位置と同音連打を1/256ステップ単位で保存・再生。既定はステップ量子化。 [録音設定](groovebox.md#recording-timing) |
| 🟢 [Done] | 84. ループ録音の容量表示 | 録音枠8音を超えて追加できなかったノートをトラックごとに集計し、モニターに表示する。 [表示例](groovebox.md#recording-and-save-status) |
| 🟢 [Done] | 85. ソング保存状態の可視化 | CC89の待機・書き込み・結果、未保存の編集、外部編集との競合を既存のモニターで確認できる。 [表示例](groovebox.md#recording-and-save-status) |
| 🟢 [Done] | 86. 外部MIDI Clockが途切れたときの停止 | USB接続が生きたままクロックだけが止まった場合を、直近のパルス間隔から検出する。シーケンサーの持続音を解放し、ライブ入力は演奏を続けられるようにする。Start／Continueで再開する。 |
| 🟢 [Done] | 87. 直前の重ね録りの取り消し | 録音待機をオンにしてから解除するまでを1テイクとし、最初に変更した時点のステップを起動時に確保した履歴領域に残す。アンドゥで上書き前のノートとMPE表現を戻し、リドゥで録音を復元する。 |
| 🟢 [Done] | 88. サステインペダルを含むループ録音 | トラックごとにCC64のペダル操作を記録し、同じ鍵盤を踏み替えながら弾いたフレーズも再現する。ループ先頭のペダル状態を復元し、停止時には保持音を解放する。 |
| 🟢 [Done] | 89. サンプラーのラウンドロビン | 同じキーとベロシティ層に複数のテイクを割り当て、連打のたびに順番に鳴らす。WAVは起動時に共有し、再生順はルートごとに独立させる。候補が1つの既存バンクはそのまま再生する。 |
| 🟢 [Done] | 90. ソングのステレオWAV書き出し | ソングJSONから録音済みMIDI、ミックスシーン、エフェクトを含む演奏をオフラインで書き出す。ループ曲は反復回数を指定し、PCM機器を開かずに48／384 kHzのWAVを生成する。 |
| ⭕️ [Pending] | サンプラー実機測定 | Pi 5と384 kHz対応機器でS32録音・8音再生時の負荷とxrunを測定する。 |
| ⭕️ [Pending] | MIDI ループの実機検証 | Pi 5 の384 kHzで録音・再生時の xrun、MIDI 取りこぼし、同期精度を測る。 |
| 🟢 [Done] | FLAC バンクの事前読み込み | 起動時にFLACをPCMへ復号し、WAVと同じルート間キャッシュと上限を利用する。 |
| 🟢 [Done] | WAVストリーミングとグラニュラー | ゾーン単位のWAV先読みと、事前読込素材の2粒子オーバーラップ再生を追加。 [サンプラー設定](sampler.md) |
| 🟢 [Done] | 演奏用入出力 | 分離PCM、OSC、ALSAブリッジ経由のRTP／BLE MIDI、IIOセンサー入力と校正済みCV/Gate出力。 [接続と設定](performance-io.md) |
| ⭕️ [Pending] | Property Exchange の実機検証 | MIDI 1.0／UMP 機器の分割応答と演奏時の影響を確認する。 |
| 🟢 [Done] | MIDI 2.0プレッシャー | 基本・アナログ音源が32ビットのポリ／チャンネルプレッシャーを平滑化して反映。 [対象音源](instruments.md) |
| 🟢 [Done] | I²S DACと追加エフェクト | ALSAに登録されたI²S DACのペア数別形式照会と出力、左右連動コンプレッサーを実装。 [起動例](performance-io.md) |
| 🟢 [Done] | ステレオコンプレッサー | dB領域で平滑化するフィードフォワード圧縮、ソフトニー、ピーク／RMS検出、サイドチェーンHPF、パラレルミックスに対応。 [設定](performance-io.md#stereo-compressor) |
| 🟢 [Done] | ノイズ抑制 | 8〜384 kHzのRustストリーミング処理とWAV出力。自動推定と背景音の事前学習に対応。 [操作](noise-suppression.md) |
| ⭕️ [Pending] | 拡張機器の実機確認 | 実機入手後にI²S・分離出力、CV/Gateの電圧、センサー、RTP／BLE MIDI・OSC、MIDI 2.0機器間のプレッシャーとストリーミング中の欠落フレームを確認する。 |

### Vophex ボコーダー向けライブラリ

Vophex向けに、音声などのモジュレーターの帯域別エンベロープで、シンセなどのキャリアを変調するRustライブラリを整備する。まずWAV入力で動作を固め、演奏経路に接続する。 [フィルターバンク方式の参考](https://cycling74.com/tutorials/a-basic-vocoder-tutorial-part-2)

| 進捗 | 実装順 | 完了条件 |
| --- | --- | --- |
| 🟢 [Done] | 1. フィルターバンクとエンベロープ検出 | 中心周波数・帯域幅を指定できるフィルターバンクと、時定数を指定できるエンベロープ検出を実装。48／384 kHzで中心ゲイン、半電力帯域幅、アタックとリリースを確認。 |
| 🟢 [Done] | 2. ボコーダーDSP | 既定16帯域で、音声とステレオキャリアを変調・再合成。入力レベル、ウェット／ドライ、無声音を補う帯域制限ノイズを調整できる。 [WAVコマンドとRust API](vocoder.md) |
| 🟢 [Done] | 3. 入出力と演奏経路への接続 | マイクまたはループWAVをモジュレーター、選択したライブMIDIルートをキャリアに指定できる。別スレッドで読み込みとレート変換を行い、有界バッファで入力を同期する。マイクのクロック差補正とMIDI CCによるウェット比率の平滑化に対応。 [起動例と検証](vocoder.md#ライブ演奏--live-performance--实时演奏) |
| 🟢 [Done] | 3. 384 kHzの描画と入力復帰 | フィルター処理から再合成までを帯域ごとにまとめ、入力キューをまとめて読み出す。入力の中断・復帰を平滑化し、384 kHzのソフトウェア測定で描画時間のp95、最大値、PCM周期の超過回数を記録する。 [測定手順](vocoder.md#オフライン検証--offline-verification--离线验证) |
| 🟢 [Done] | 3. 384 kHzの負荷切り分け | ARM64 Dockerでアナログ8音と連続CCを使い、Vophexの有無と入力方式ごとにCPU時間・実経過時間を比較する。キャリア音源のラダーと出力飽和を軽量化した。 [測定手順](vocoder.md#描画時間の切り分け--render-profiling--渲染时间分析) |
| 🟢 [Done] | 3. マイク入力とクロック補正の計測 | 入力キューと±1,200 ppmのクロック補正のCPU時間を分離して測る。読み出しと補間の処理をまとめ、MIDIの分割点をまたいで位相とフェードを引き継ぐ。 [測定手順](vocoder.md#描画時間の切り分け--render-profiling--渲染时间分析) |
| 🟢 [Done] | 3. 既定の1024フレームの処理内訳 | MIDI・音源・VophexのCPU時間を測り、区間計測を外した描画時間と固定の整数演算を対照に使う。共通のラダー係数はサンプルごとに準備してボイス間で再利用する。 [測定手順](vocoder.md#1024フレームの処理内訳--1024-frame-stage-timing--1024-帧处理分项) |
| 🟢 [Done] | 3. 周期超過ブロックの記録 | MIDI・音源・VophexのCPU時間と実経過時間をブロック単位で出力し、固定演算のばらつきとゲストのスケジューリング情報を対照にする。変調が無効なアナログ音源のオシレーターを軽量化した。 [測定と記録](vocoder.md#周期超過ブロックの記録--per-block-deadline-trace--逐块超时记录) |
| 🟢 [Done] | 3. ゲストの実行待ちの切り分け | 周期超過に実行キュー待ちの差分を記録し、同じCPUでの競合あり・なしを比較した。音源のラダーフィルターはフィードバック計算に使った値を4段の出力計算に再利用する。 [較正手順と測定](vocoder.md#ゲストの実行待ちの切り分け--guest-scheduling-attribution--客户机调度分析) |
| 🟢 [Done] | 3. 実行待ち0の超過の調査 | 音源とVophexの短区間を記録し、固定演算の16区間と照合する。音源のラダーは非線形フィードバック補正の分母を整理し、各反復の除算を減らした。 [区間別測定](vocoder.md#実行待ち0の短区間--short-spans-with-zero-run-queue-wait--零运行队列等待的短区间) |
| 🟢 [Done] | 3. 低負荷な描画計測 | 区間の実経過時間を集計し、CPU時間はブロックごとに取る計測モードを追加した。区間計測なし・低負荷・詳細を全6順序で描画と固定演算に適用し、計測コストと超過の集中を比較した。 [計測負荷の比較](vocoder.md#計測負荷の比較--profiler-overhead--计时开销) |
| 🟢 [Done] | 4. 実機測定の準備 | モニターAPIで対象ルートの入力準備状態、バッファ量、不足回数、マイク取り込みxrun、転送キューの超過回数を確認できる。 [モニターの使い方](vocoder.md#モニター--monitoring--监控) |
| ⭕️ [Pending] | 4. Pi 5の実機検証 | 48／384 kHzでマイク入力から音声出力までの遅延、取り込み・再生xrun、CPU負荷、MIDI破棄を測る。 |

### 物理モデリングの深化

第40〜44段階のモデルを基準に、第91段階で比較の仕組みを作り、第92段階で各楽器群から1種ずつ改良する。奏法の違いが出やすい発音直後、弱音、音のつなぎ目を先に詰める。各群で効果を確認できたモデルを他の楽器へ展開する。 [現在の楽器とMIDI操作](instruments.md)

| 進捗 | 実装順 | 完了条件 |
| --- | --- | --- |
| 🟢 [Done] | 91. 音色と奏法の比較基盤 | 既存DSPをタイムスタンプ付きMIDIイベントで描画する `instrument-lab` を追加。版付き設定と固定シードを使い、ドライWAVと音程・起音・部分音のレベルと減衰を比較できる。先行4楽器の基準設定を同梱。 [使い方](instrument-lab.md) |
| 🟢 [Done] | 92. 4楽器で改良を先行 | ヴァイオリンの摩擦と駒、クラリネットのリードとレジスター孔、トランペットの唇とマウスピース、ティンパニの打撃と膜を改良。同じMIDIフレーズで新旧を48／384 kHzで比較した。 [測定結果](instrument-lab.md#第92段階の比較--stage-92-comparison--第-92-阶段对比) |
| 🟢 [Done] | 93. 独奏弦の弓と駒 | 4楽器に個別の駒の反射と弓の摩擦を設定し、CC2・4・5を共通化。MIDI 1.0／2.0のポリフォニック・プレッシャーで発音中の弦ごとに弓圧を操作する。 |
| 🟠 [Next] | 93. 楽器別プロファイルと奏法 | 下表の残りのモデルを順次追加し、弦・管・膜などの係数を起動時に検証・準備する。既存MIDI経路から対応するMPE／MIDI 2.0のノート単位のデータを活用する。現在のMIDI CCと音域を既定で保ち、管のレジスター遷移やロールで振動の状態を引き継ぐ。 |
| 🔴 [Later] | 94. 384 kHz向けの処理量と空間表現 | ライブ用はモード数・反復回数・バッファ量に上限を設ける。重い膜・板や放射の計算はオフラインで行い、ライブでは低次元モデルとして利用する。制御レートの補間とDSPの内部レートを検討し、エイリアシング、遅延、音色差を比較する。物理モデルの放射・マイク位置・弦セクションの個体差はドライ音源の比較後に追加する。 |
| 🔴 [Later] | 95. オーケストラの楽器追加 | ピッコロ、イングリッシュホルン、バスクラリネット、コントラファゴットに専用の管・音孔設定を作る。ハープの弦・響板・ペダル、マリンバとヴィブラフォンの音板・共鳴管、トライアングルとタムタムの金属共鳴を追加する。楽器ごとに音域、奏法、比較用フレーズをそろえる。 |
| ⭕️ [Pending] | 実録音を使った校正 | 参照音源がそろったら、調整用と評価用のテイクを分ける。音域と強弱ごとに指標と許容範囲を決め、旧モデルとの測定値を比較し、音量をそろえた試聴で奏法の違いを確認する。 |
| ⭕️ [Pending] | Pi 5での演奏性能 | 実機入手後、48／384 kHzで8音、連続CC、奏法切替を含む負荷をかけ、ブロック描画時間、MIDI破棄、xrun、CPU、温度、発音遅延を記録する。 [既存の比較手順](docker-testing.md#pi-5-benchmark) |

| 楽器 | 物理モデルと奏法の改良案 | 比較する音や動作 |
| --- | --- | --- |
| ヴァイオリン | 弓圧・弓速・駒からの距離を独立させ、弓が弦に付着・滑走する摩擦と駒の機械応答を調整する。 | 弱音の発音、弓返し、駒寄りと指板寄りの倍音差 |
| ヴィオラ | 独奏弦の共通モデルに弦別の損失と胴の放射を当てはめ、低音の立ち上がりと消音器を調整する。 | C線とA線の過渡、消音器の有無 |
| チェロ | 駒と胴の結合を強化し、ウルフトーン周辺のうなり、弦移動、弦ごとのポルタメントとビブラートをモデル化する。 | 強弱別のうなりと音程変化、弦をまたぐレガート |
| コントラバス | 太い弦の剛性・損失と胴の低域共鳴を推定し、ピチカートで指が弦を離す過程と開放弦の共鳴を加える。 | E線のピチカートと弓奏の立ち上がり、部分音の減衰 |
| フルート | 息のジェットの伝搬時間、エッジでの励振、歌口の放射をモデル化し、息の速さと角度で息音やオーバーブローを変える。 | 弱音の息成分、オクターブ移行、替え指での音色差 |
| クラリネット | 単簧の質量・剛性・閉鎖を管内圧と結合し、主運指とレジスター孔の音響を取り込む。 | 低音域から高音域への切替、弱音、強く吹いたときの倍音 |
| オーボエ | 複簧の開口と流量、ステープルと円錐管の入力インピーダンスをモデル化する。 | 弱音の発音、同音連打、音域をまたぐ倍音・雑音の比率 |
| ファゴット | ボーカルと折り返した管、長い音孔の損失を反映し、低音の発音と高音への切替を調整する。 | 低音のタンギング、高音レジスターへの移行、持続音の倍音 |
| トランペット | 息圧と唇の張りを独立させ、マウスピースと管の共鳴に結合する。バルブの組合せ別に音程を校正する。 | 唇だけで倍音を移るリップスラー、弱音から強音への倍音変化 |
| ホルン | 長い円錐管と密な共鳴を調整し、ベルに入れた手の位置による放射と反射の変化をモデル化する。 | 隣接する倍音間の移行、開放音とゲシュトップの音色差 |
| トロンボーン | スライド位置から連続的に管長を変え、唇の張りによる音程操作を独立させる。 | 同じ倍音上のグリッサンドと、倍音をまたぐリップスラー |
| チューバ | 大径の管とベルの低域放射、バルブ組合せの補正を取り込み、低音での発振に必要な息圧と振動の立ち上がりを調整する。 | ペダルトーンの弱音発音、強弱別の音程と倍音 |
| ティンパニ | 膜・内部空気・釜を結合し、ペダルによる張力変化とマレットの接触時間を反映する。 | 発音中のペダル操作、打点ごとの部分音とロールの連続性 |
| スネアドラム | 表裏の膜を胴内の空気で結合し、裏面と響き線の接触・離脱を近似する。 | 弱いゴーストノート、リムショット、響き線のオン・オフ |
| バスドラム | ビーターの質量・硬さ、表裏の膜と内部空気、ミュート材をモデル化する。 | 開放打と押し付け打、低域の立ち上がりと余韻 |
| シンバル | 金属板のモード形状を打点に結び付け、強打時にモード間へ広がるエネルギーと手による制振を近似する。 | ベル・弓部・縁の打音、強打後の余韻の膨らみとチョーク |
| シロフォン | 音板の曲げモードと共鳴管の結合を調整し、マレットの硬さ・打点・接触時間を反映する。 | 軟硬マレットの倍音差と共鳴管の有無による部分音のレベルと減衰 |
| グロッケンシュピール | 金属音板の部分音と支持点の損失を調整し、打具による過渡と手止めの減衰を加える。 | 異なる打具の打音、高次部分音の減衰と手止め |
| ピアノ | 既存のハンマー・弦・響板の連成モデルを活かし、鍵盤・強弱別のハンマー接触、弦のうなり、半ペダル時のダンパー減衰を校正する。 | 弱音連打、二段減衰、半ペダルと共鳴弦 |
| 弦セクション | 各奏者の発音・調弦・ビブラートの相関を調整し、席順と放射方向、ユニゾンとディヴィジの人数配分を反映する。 | 斉奏の輪郭、弱音での揺れ、ディヴィジでの広がり |

設計の参照資料。 [弓弦の摩擦モデルと測定](https://www.repository.cam.ac.uk/items/872131e9-6e51-4d90-a5ee-dde02409ebe3) · [弓弦楽器の駒のアドミタンス測定](https://pubmed.ncbi.nlm.nih.gov/25480081/) · [フルートの運指別インピーダンス](https://www.phys.unsw.edu.au/music/flute/) · [リード木管のインピーダンス測定](https://pubs.aip.org/asa/jasa/article-abstract/56/4/1266/764057/Input-impedance-curves-for-the-reed-woodwind) · [トロンボーンの唇と圧力・流量の測定](https://doi.org/10.1121/10.0001466) · [膜・響き線・金属板の数値モデル](https://era.ed.ac.uk/items/12dc31fc-227c-4396-b8b9-777b1fb23806/full) · [音板と共鳴管の実測・モデル比較](https://doi.org/10.1016/j.jsv.2022.117528)

### 外部モニタリング

- **接続** — 同一 LAN 上の PC から SSH ローカル転送で接続する。Pi の API は `127.0.0.1:8765` で待ち受ける。閲覧専用の非管理者 SSH アカウントを公開鍵認証に限定し、ホスト鍵を検証する。シェル、SFTP、その他の転送を無効にし、Pi の API へのローカル TCP 転送のみ許可する。別ネットワークからは、必要になった時点で VPN 経由の SSH を追加する。
- **API** — `GET /api/v1/snapshot` は状態と現在の音色を同じ JSON スナップショットで返す。状態は音源の稼働状態、MIDI 入力・PCM 出力の接続状態、発音中のボイス数、起動後の xrun 累計、実効サンプルレート（Hz）と周期（フレーム）。パラメーターはブロック境界で適用済みの波形、カットオフ（Hz）、ADSR（時間は ms、サステインは 0–1）、出力ゲイン（dB）、プリセット名（未選択なら `null`）。スナップショットへの書き込みは `405` を返す。エフェクトの操作には [専用 API](effects-graph.md) を使う。
- **更新と障害時の表示** — 制御スレッドが最大 1 Hz で最新のスナップショットを公開し、HTTP 処理は別スレッドでそのコピーを返す。ネットワーク処理や JSON 生成は音声スレッドの外で行う。応答に起動ごとの `instance_id`、単調増加する `sequence`、取得からの経過時間 `age_ms` を含める。初回データの準備前、またはデータが 3 秒以上古い場合は `503` を返す。クライアントは 1 秒間隔の取得を基本とし、タイムアウトや `503` 時は最終値を古い値として表示し、再試行間隔を延ばす。
- **完了条件** — Docker で模擬データの JSON、適用済みパラメーターの反映、`405` と `503` を検証する。Pi では許可鍵でのみ接続でき、SSH アカウントからシェル・SFTP・他ポートへの転送ができないことを確認する。演奏中に 1 Hz で取得し、ネットワークを切断・再接続しても発音が継続し、xrun が増えないことを確認する。

[OpenSSH sshd_config](https://man.openbsd.org/sshd_config.5)

## English

Software stages 1–92 are implemented. The rows below also cover streaming, performance I/O and pressure control. Pi 5 measurements and calibration against acoustic recordings are deferred.

[System design](design.en.md) · [Architecture review and priorities](architecture-review.md#english) · [Docker testing guide](docker-testing.md)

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
| 🟢 [Done] | 18. Instrument and effect ports | Connect the Piano F1, Spectral, and Strings engines and the Synth-derived analog engine, chorus, and FDN reverb to ALSA. Bring four concert grands, half-pedaling, sostenuto, and MIDI 1.0/2.0 release velocity from the current Piano engine. [Usage](instruments.md#piano-f1) |
| 🟢 [Done] | Analog ladder filter | The analog synth supports nonlinear zero-delay feedback, resonance and drive, and 2× oversampling through 96 kHz. Select the slope and low-pass, high-pass or band-pass mode with MIDI CC12 and CC13 or a preset. [Analog ladder filter](instruments.md#analog-ladder-filter) |
| 🟢 [Done] | Analog poly modulation | Apply a per-voice ADSR to pitch and cutoff. Use Osc B's sine component for linear cross-FM and cutoff modulation. Includes MIDI controls and presets. [Controls](instruments.md#analog-modulation) |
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
| ⭕️ [Pending] | Instrument calibration and articulation | Calibrate solo-string resonances and articulations against recordings. Calibrate woodwind fingering and timbre, calibrate brass timbre, and calibrate percussion resonances and decays against recordings. [Physical modeling refinement](#physical-modeling-refinement) |
| ⭕️ [Pending] | Orchestral instruments on Pi 5 | Measure tuning, timbre, polyphony, xruns, and MIDI latency at 48 and 384 kHz. |
| 🟢 [Done] | 45. Sampler playback, recording, and editing | Add startup WAV loading, key and velocity mapping, loops, eight-voice playback, ALSA capture, and clip editing. [Usage](sampler.md) |
| ⭕️ [Pending] | Sampler validation on hardware | Check polyphony, loops, CPU load, xruns, and capture I/O on Pi 5 at 384 kHz. |
| 🟢 [Done] | 46. Drum machine library | Add patterns, tempo, and swing with PCM frame-positioned sampler hits on existing MIDI routes. [Usage](rhythm.md) |
| ⭕️ [Pending] | Drum machine validation on hardware | Measure hit timing on both clocks, CPU load, and xruns on Pi 5 at 384 kHz. |
| 🟢 [Done] | 47. Drum machine synchronization | Receive MIDI Clock, Start, Continue, Stop, and Song Position Pointer over ALSA MIDI and UMP. [Usage](rhythm.md) |
| ⭕️ [Pending] | Graph validation on Pi 5 | Measure CPU load, xruns, and MIDI latency at 48 and 384 kHz with overdubbing and parallel effects. |
| ⭕️ [Pending] | Hardware and performance | Use 48 kHz as a baseline and verify the applied rate and format via `hw:` on a 384 kHz USB DAC. Test both rates for 30 minutes with eight voices, continuous CC, and monitoring. Target zero xruns and p95 note latency ≤ 20 ms. Start at 1024 frames at 384 kHz and retest at 2048 if needed. Verify USB reconnection and SSH access restrictions, and record CPU load and temperature. |
| 🟢 [Done] | 48. MIDI-CI Discovery | Report advertised categories and responders with `--list-devices`. [Usage](midi-ci.md) |
| ⭕️ [Pending] | MIDI-CI device validation | Confirm replies from MIDI 1.0 and UMP devices and measure MIDI/PCM impact during playback. |
| 🟢 [Done] | 49. MIDI-CI Profile Inquiry | Report enabled and disabled profiles by reply scope in `--list-devices`. [Usage](midi-ci.md) |
| ⭕️ [Pending] | MIDI-CI Profile Inquiry device validation | Confirm reported states and playback impact with MIDI 1.0 and UMP devices. |
| 🟢 [Done] | 50. MIDI-CI Property Exchange phase 1 | Read and report Property Exchange capabilities and DeviceInfo in `--list-devices`. [Usage](midi-ci.md) |
| 🟢 [Done] | 51. MIDI-CI Property Exchange phase 2 | Fetch ResourceList and advertised readable ChannelList with per-resource results in `--list-devices`. [Usage](midi-ci.md) |
| 🟢 [Done] | 52. MIDI-CI Property Exchange phase 3 | Read advertised ProgramList collections and display titles and bank/program addresses. [Usage](midi-ci.md#programlist) |
| 🟢 [Done] | 53. Sampler key mapping | Add root notes, key ranges, per-zone attack and release, and MIDI pitch bend. [Sampler](sampler.md) |
| 🟢 [Done] | 54. Sampler ADSR | Add per-zone decay and sustain level with release from the current gain. [Usage](sampler.md) |
| 🟢 [Done] | 55. Sampler band-limited interpolation | Add optional windowed-sinc interpolation for downsampling. [Usage](sampler.md) |
| 🟢 [Done] | 56. GPIO front panel | Add encoder, buttons, and OLED with separate GPIO and display workers. [Wiring and operation](panel.md) |
| ⭕️ [Pending] | Front-panel validation | Check GPIO, OLED, missed encoder steps, and 384 kHz xruns on Pi 5. |
| 🟢 [Done] | 57. Song mode | Chain patterns with repeat counts on the internal clock or MIDI Clock. [Usage](rhythm.md) |
| 🟢 [Done] | 58. Independent groovebox tracks | Sequence independent instruments and patterns on a shared song clock. [Usage](groovebox.md) |
| 🟢 [Done] | 59. Per-track MIDI loop recording | Quantize live notes to steps and overdub or play them on the shared song and MIDI clock. [Usage](groovebox.md) |
| 🟢 [Done] | 60. MIDI loop save and restore | Save per-track recordings to the song JSON on a worker and restore them at startup. [Usage](groovebox.md) |
| 🟢 [Done] | 61. Erase MIDI loops by track and pattern | Erase selected recordings and persist the result with CC89. [Usage](groovebox.md) |
| 🟢 [Done] | 62. Copy MIDI loops across tracks and patterns | Copy recordings to empty destinations and persist with CC89. [Usage](groovebox.md) |
| 🟢 [Done] | 63. Move MIDI loops across tracks and patterns | Write to an empty destination before erasing the source, then persist with CC89. [Usage](groovebox.md) |
| 🟢 [Done] | 64. Undo and redo MIDI loop edits | Undo or redo erase, copy, and move operations and persist the results with CC89. [Usage](groovebox.md) |
| 🟢 [Done] | 65. Track mute and solo | Fade track output without interrupting the transport and expose mix flags in the monitor. [Usage](groovebox.md) |
| 🟢 [Done] | 66. Save and restore track mix state | Save mute and solo flags with CC89 and restore them before playback. [Usage](groovebox.md) |
| 🟢 [Done] | 67. Track gain and balance | Adjust the post-effects track mix with CC52 and CC53 and save it with CC89. [Usage](groovebox.md) |
| 🟢 [Done] | 68. Mix scenes | Store eight full-track mixes, recall immediately or at a pattern boundary on either clock, and monitor occupied and queued slots. [Usage](groovebox.md) |
| 🟢 [Done] | 69. Section mix scenes | Recall assigned mixes on section entry and on seek. Preserve live adjustments across repeats. [Usage](groovebox.md) |
| 🟢 [Done] | 70. Live section scene assignments | Assign or clear a section’s scene with CC58 and CC59 and save the song with CC89. [Usage](groovebox.md) |
| 🟢 [Done] | 71. Groovebox playback monitoring | Publish section, pass, step and assigned scene in the monitor snapshot, including the cued position after a seek. [Usage](groovebox.md) |
| 🟢 [Done] | 72. Quantized section jumps | Queue a song section with CC60 and cancel with CC61. Follow either clock at the next pattern boundary and expose the pending destination in the monitor. [Usage](groovebox.md) |
| 🟢 [Done] | 73. 384 kHz / 32-bit sampler | Capture and edit signed PCM32, render eight voices in double precision and drive S32 output. [Usage](sampler.md) |
| 🟢 [Done] | 74. MIDI loss and render time | Expose rejected events, recovery discards, ALSA input overruns, interval maximum render time and actual PCM period in the monitor and comparison CSV. Allow basic synth or sampler workloads with an explicit bank. |
| 🟢 [Done] | 75. Shared sample banks and memory estimates | Load one bank once when referenced by live input and two tracks. Keep playback state independent and report estimated unique sample storage and per-route buffers at startup. |
| 🟢 [Done] | 76. Instruments per live route | Assign a piano and sampler to distinct group/channel addresses with independent Note Off and Program Change. Preserve the single-instrument CLI and MIDI 1.0 input. [Examples](instruments.md#live-midi-routes) |
| 🟢 [Done] | 77. MPE per-note expression | Apply pitch bend, CC74 and channel pressure from each MIDI 1.0 lower-zone member channel to its sounding note. [Setup](instruments.md#mpe-lower-zone) |
| 🟢 [Done] | 78. Controller-driven MPE configuration | Accept MIDI 1.0 RPN 6 for lower-zone size and RPN 0 for pitch-bend sensitivity. Handle reconfiguration during playback and protect existing live route assignments. |
| 🟢 [Done] | 79. MPE upper zone | Use channel 16 as the manager and protect lower-zone members and existing routes. |
| 🟢 [Done] | 80. MPE expression in MIDI loops | Record pitch bend, CC74 and pressure on the first live route, replay them in sync with notes and save them in song JSON. |
| 🟢 [Done] | 81. Sub-step MPE expression | Capture fast vibrato and short gestures at positions within each step and replay them in sync with MIDI Clock. |
| 🟢 [Done] | 82. Sub-step note releases in MIDI loops | Preserve short notes and staccato releases within a step while continuing to read songs with whole-step gates. |
| 🟢 [Done] | 83. MIDI loop onset timing | The song’s `as_played` setting preserves onsets and repeated strikes to 1/256 of a step. Step quantization remains the default. [Recording settings](groovebox.md#recording-timing) |
| 🟢 [Done] | 84. Loop recording capacity feedback | The monitor reports per-track counts of new notes rejected by the eight-hit step limit. [Snapshot example](groovebox.md#recording-and-save-status) |
| 🟢 [Done] | 85. Song save status | The monitor reports queued and active CC89 writes, completion, failures, file conflicts and outstanding edits. [Snapshot example](groovebox.md#recording-and-save-status) |
| 🟢 [Done] | 86. Recovery from missing MIDI Clock | Detect a silent external clock from recent pulse intervals even when USB stays connected. Release sustained sequencer notes, keep live input playable and resume sequencing on Start or Continue. |
| 🟢 [Done] | 87. Undo the last overdub | Treat the interval from arming to disarming as one take. Capture each affected step before its first edit using history storage allocated at startup. Undo restores overwritten notes and MPE curves. Redo restores the take. |
| 🟢 [Done] | 88. Sustain pedal in recorded loops | Record CC64 changes per track so that repeated notes and pedal changes play back together. Restore the pedal state at loop entry and release held notes on stop. |
| 🟢 [Done] | 89. Round-robin sampler layers | Allow several takes for one key and velocity layer. Cycle through them on successive strikes with a separate playback index per route and shared, preloaded WAV data. Existing single-take banks play as before. |
| 🟢 [Done] | 90. Offline stereo WAV export | Render a song JSON with its recorded MIDI, mix scenes and effects to a stereo WAV at 48 or 384 kHz without opening a PCM device. For looping songs, bound the export by repeat count. |
| ⭕️ [Pending] | Sampler hardware measurements | Measure capture overruns, playback xruns and eight-voice CPU load on Pi 5 at 384 kHz/S32. |
| ⭕️ [Pending] | MIDI loop hardware validation | Measure xruns, dropped MIDI events, and sync accuracy on Pi 5 at 384 kHz. |
| 🟢 [Done] | Preloaded FLAC banks | Decode FLAC at startup with the shared sample cache and decoded-frame budget. |
| 🟢 [Done] | WAV streaming and granular playback | Opt-in disk read-ahead for long WAVs and two overlapping grains per voice for preloaded material. [Sampler settings](sampler.md) |
| 🟢 [Done] | Performance I/O | Split PCM buses, OSC input, RTP/BLE MIDI through ALSA bridges, IIO sensors and calibrated CV/Gate output. [Setup](performance-io.md) |
| ⭕️ [Pending] | Property Exchange device validation | Confirm chunked replies and playback impact with MIDI 1.0 and UMP devices. |
| 🟢 [Done] | MIDI 2.0 pressure | Smooth 32-bit polyphonic key and channel pressure on the basic and analog engines. [Instruments](instruments.md) |
| 🟢 [Done] | I²S DAC and additional effects | Probe and play ALSA-registered I²S DACs at the selected channel count. Apply a stereo-linked compressor per route. [Usage](performance-io.md) |
| 🟢 [Done] | Stereo compressor | Feed-forward dynamics with dB-domain smoothing, soft knee, peak or RMS detection, a sidechain high-pass filter and parallel mix. [Settings](performance-io.md#stereo-compressor) |
| 🟢 [Done] | Noise suppression | Rust streaming engine and WAV processor for 8–384 kHz, with adaptive or calibrated noise profiles. [Usage](noise-suppression.md) |
| ⭕️ [Pending] | Expansion hardware and interoperability | Verify I²S and discrete outputs, CV/Gate voltages, sensors, RTP/BLE MIDI and OSC performance, MIDI 2.0 pressure across devices, and missing stream frames on the Pi. |

### Vophex vocoder libraries

Build Rust libraries for Vophex that use the band envelopes of a modulator, such as voice, to shape a carrier, such as a synth. Verify the effect with WAV inputs before connecting it to live performance. [Filter-bank vocoder reference](https://cycling74.com/tutorials/a-basic-vocoder-tutorial-part-2)

| Status | Implementation order | Acceptance criteria |
| --- | --- | --- |
| 🟢 [Done] | 1. Filter bank and envelope followers | Reusable band-pass filters support configurable center frequencies and bandwidths. Envelope followers support adjustable time constants. Verify center gain, half-power bandwidth, attack and release at 48 and 384 kHz. |
| 🟢 [Done] | 2. Vocoder DSP | Apply voice band envelopes to a stereo carrier with 16 bands by default. Expose input levels, wet/dry mix and band-limited noise for unvoiced sounds. [WAV command and Rust API](vocoder.md) |
| 🟢 [Done] | 3. Live audio routing | Use a microphone or looping WAV as the modulator and a selected live MIDI route as the carrier. Workers read and resample the input and pass it through a bounded buffer. Microphone clock drift is corrected and MIDI CC wet-mix changes are smoothed. [Usage and verification](vocoder.md#ライブ演奏--live-performance--实时演奏) |
| 🟢 [Done] | 3. 384 kHz rendering and input recovery | Filter and resynthesize each band in one pass, read input in batches and smooth input loss and recovery. The 384 kHz software benchmark reports p95 and maximum render time and counts blocks that exceed the PCM period. [Benchmark procedure](vocoder.md#オフライン検証--offline-verification--离线验证) |
| 🟢 [Done] | 3. Profile the 384 kHz workload | Compare CPU time and elapsed time for eight analog voices and continuous CC in ARM64 Docker, with and without Vophex and across input modes. Reduce the cost of the carrier's ladder and output saturation. [Benchmark procedure](vocoder.md#描画時間の切り分け--render-profiling--渲染时间分析) |
| 🟢 [Done] | 3. Profile microphone input and clock correction | Time FIFO reads and ±1,200 ppm clock correction separately. Batch reads and interpolation, carrying phase and fade state across MIDI event boundaries. [Benchmark procedure](vocoder.md#描画時間の切り分け--render-profiling--渲染时间分析) |
| 🟢 [Done] | 3. Profile the default 1024-frame period | Measure MIDI, instrument and Vophex CPU time alongside whole renders with stage timing disabled and a fixed integer workload. Prepare shared ladder coefficients each sample and reuse them across voices. [Benchmark procedure](vocoder.md#1024フレームの処理内訳--1024-frame-stage-timing--1024-帧处理分项) |
| 🟢 [Done] | 3. Trace missed blocks | Record MIDI, instrument and Vophex CPU and wall time per missed block alongside fixed-work timing and guest scheduling counters. Simplify the analog oscillator path at zero modulation. [Benchmark and trace](vocoder.md#周期超過ブロックの記録--per-block-deadline-trace--逐块超时记录) |
| 🟢 [Done] | 3. Attribute guest scheduling delays | Record per-miss run-queue wait and compare runs with and without a contender on the same CPU. Reuse feedback intermediates to compute all four ladder taps. [Calibration and benchmark](vocoder.md#ゲストの実行待ちの切り分け--guest-scheduling-attribution--客户机调度分析) |
| 🟢 [Done] | 3. Analyze misses with zero run-queue wait | Trace short instrument and Vophex spans and compare them with 16 fixed-work spans. Combine the denominators in the ladder's nonlinear feedback correction to reduce divisions per iteration. [Span benchmark](vocoder.md#実行待ち0の短区間--short-spans-with-zero-run-queue-wait--零运行队列等待的短区间) |
| 🟢 [Done] | 3. Lower-overhead render profiling | Aggregate wall time per stage and take CPU time once per block. Compare disabled, wall-only and detailed modes in all six orders using audio and fixed work. [Profiler overhead](vocoder.md#計測負荷の比較--profiler-overhead--计时开销) |
| 🟢 [Done] | 4. Hardware measurement preparation | The monitor API exposes input readiness, buffer occupancy, underflows, microphone capture xruns and capture queue overruns for the selected route. [Monitoring](vocoder.md#モニター--monitoring--监控) |
| ⭕️ [Pending] | 4. Pi 5 validation | Measure microphone-to-output latency, capture and playback xruns, CPU load and MIDI discards at 48 and 384 kHz. |

### Physical modeling refinement

Use stages 40–44 as the baseline. Stage 91 builds a comparison workflow and stage 92 refines one instrument per family. Start with attacks, quiet notes and transitions, where articulation is most apparent. Apply the changes that prove useful to the other instruments in each family. [Current instruments and MIDI controls](instruments.md)

| Status | Implementation order | Acceptance criteria |
| --- | --- | --- |
| 🟢 [Done] | 91. Timbre and articulation comparisons | Added `instrument-lab` for timed MIDI rendering through the existing DSP. Versioned settings and fixed seeds reproduce dry WAVs. Compare pitch, attack, partial levels and decay. Example cases cover four pilot instruments. [Usage](instrument-lab.md) |
| 🟢 [Done] | 92. Four pilot instruments | Refined violin bow and bridge, clarinet reed and register vent, trumpet lip and mouthpiece, and timpani strike and head. Compared both revisions with identical MIDI phrases at 48 and 384 kHz. [Measurements](instrument-lab.md#第92段階の比較--stage-92-comparison--第-92-阶段对比) |
| 🟢 [Done] | 93. Solo-string bow and bridge | Give the four instruments separate bridge reflection and bow friction profiles with shared CC2, CC4 and CC5 controls. MIDI 1.0 and 2.0 polyphonic pressure adjusts the bow force on each held note. |
| 🟠 [Next] | 93. Instrument profiles and articulations | Add the remaining models below in order of priority. Validate and prepare string, bore and membrane coefficients at startup. Use supported MPE and MIDI 2.0 per-note data through the existing MIDI path. Keep current MIDI CCs and ranges as defaults. Carry vibration state through register changes and rolls. |
| 🔴 [Later] | 94. Processing budget and spatial sound at 384 kHz | Cap mode counts, solver iterations and buffer sizes for live use. Compute expensive membrane, plate and radiation models offline and use reduced-order models live. Compare control interpolation and internal DSP rates for aliasing, latency and timbre. Add radiation, microphone perspective and player variation in sections after comparing dry renders. |
| 🔴 [Later] | 95. Extend orchestral coverage | Add dedicated bore and tone-hole profiles for piccolo, English horn, bass clarinet and contrabassoon. Model harp strings, soundboard and pedals, marimba and vibraphone bars and resonators, and triangle and tam-tam metal resonances. Define ranges, articulations and comparison phrases per instrument. |
| ⭕️ [Pending] | Calibration with recordings | Split reference takes into fitting and evaluation sets when the material is available. Set metrics and tolerances by register and dynamics, compare measurements against the baseline and use level-matched listening to assess articulations. |
| ⭕️ [Pending] | Pi 5 playback performance | With hardware available, run eight voices, continuous CC and articulation switches at 48 and 384 kHz. Record block render time, dropped MIDI events, xruns, CPU load, temperature and note latency. [Existing benchmark](docker-testing.md#pi-5-benchmark) |

| Instrument | Modeling and articulation ideas | What to compare |
| --- | --- | --- |
| Violin | Separate bow force, speed and distance from the bridge. Refine stick–slip friction and the bridge response. | Quiet attacks, bow reversals and the change in harmonics when bowing near the bridge or fingerboard |
| Viola | Fit string-specific losses and body radiation to the shared bowed-string model. Refine low-note attacks and add a mute. | C- and A-string transients, with and without the mute |
| Cello | Refine bridge–body coupling, including beating near the wolf note, string crossings and per-string portamento and vibrato. | Beating and pitch variation by dynamic, and legato across strings |
| Double bass | Fit stiffness and losses of thick strings and low body modes. Model finger release during pizzicato and sympathetic open-string vibration. | Pizzicato and bowed attacks on the E string, and partial decay |
| Flute | Model jet travel time, edge excitation and embouchure radiation. Vary breath noise and overblowing with jet speed and angle. | Breath noise at low dynamics, octave transitions and timbre with alternate fingerings |
| Clarinet | Couple single-reed mass, stiffness and closure to bore pressure. Model standard fingerings and the register vent. | Register breaks, quiet attacks and harmonic balance at high breath pressure |
| Oboe | Model double-reed opening and flow, and input impedance of the staple and conical bore. | Quiet attacks, repeated notes and the ratio of harmonic to noisy energy across registers |
| Bassoon | Account for the bocal, folded bore and losses in long tone-hole chimneys. Refine low attacks and upper register transitions. | Low-register tonguing, transitions into the upper register and steady harmonics |
| Trumpet | Couple independent breath pressure and lip tension to the mouthpiece and bore resonances. Calibrate tuning for valve combinations. | Lip slurs, and harmonic changes from soft to loud |
| Horn | Fit the long conical bore and closely spaced resonances. Model how hand position changes bell radiation and reflection. | Adjacent resonances and the difference between open and hand-stopped notes |
| Trombone | Preserve continuous tube length across slide positions and model pitch adjustment from lip tension independently. | Glissando within one partial and lip slurs across partials |
| Tuba | Model low-frequency radiation of the wide bore and bell and tune valve combinations. Refine breath pressure and attack in the low register. | Quiet pedal-tone onsets, pitch and harmonics across dynamics |
| Timpani | Couple head, enclosed air and kettle. Model pedal-driven tension changes and mallet contact time. | Pedal glides during decay, partials by strike location and roll continuity |
| Snare drum | Couple the two heads through the air cavity and approximate snare wires contacting and lifting off the lower head. | Ghost notes, rimshots and wires engaged versus disengaged |
| Bass drum | Model beater mass and hardness, the coupled heads and air cavity, and damping materials. | Open and buried-beater strokes, with low-frequency attack and decay |
| Cymbal | Tie plate mode shapes to strike locations. Approximate energy transfer between modes on hard hits and damping by hand. | Bell, bow and edge strikes, bloom after hard hits and chokes |
| Xylophone | Fit bar bending modes and their coupling to resonators, with mallet hardness, impact position and contact time. | Partial levels and decay across mallets, with and without resonators |
| Glockenspiel | Tune metal-bar partials and losses at their supports. Model mallet transients and damping by hand. | Transients with different mallets, decay of high partials and hand damping |
| Piano | Use the coupled hammer, strings and soundboard already in the engine. Calibrate hammer contact, string beating and partial-pedal damping across keys and dynamics. | Quiet repeated notes, two-stage decay, half pedaling and sympathetic resonance |
| String section | Model correlated attacks, tuning and vibrato among players, seating and radiation, and how players divide between unison and divisi. | Ensemble onset, low-dynamic variation and spatial spread in divisi |

Research on excitation, resonances and acoustic measurements. [Bowed-string friction and measurements](https://www.repository.cam.ac.uk/items/872131e9-6e51-4d90-a5ee-dde02409ebe3) · [Bowed-string bridge admittance measurements](https://pubmed.ncbi.nlm.nih.gov/25480081/) · [Flute fingering and impedance](https://www.phys.unsw.edu.au/music/flute/) · [Reed woodwind impedance measurements](https://pubs.aip.org/asa/jasa/article-abstract/56/4/1266/764057/Input-impedance-curves-for-the-reed-woodwind) · [Measurements of trombone lips, pressure and flow](https://doi.org/10.1121/10.0001466) · [Numerical models of membranes, snare wires and plates](https://era.ed.ac.uk/items/12dc31fc-227c-4396-b8b9-777b1fb23806/full) · [Experimental validation of bar–resonator coupling](https://doi.org/10.1016/j.jsv.2022.117528)

### Remote monitoring

- **Connection**. Connect from a PC on the same LAN via SSH local forwarding. The API listens on `127.0.0.1:8765` on the Pi. Use a dedicated non-admin SSH account with public-key authentication and verify the host key. Disable shell, SFTP, and other forwarding. Allow local TCP forwarding only to the API. Add SSH over a VPN if access from another network is needed.
- **API**. `GET /api/v1/snapshot` returns status and current patch parameters in one JSON snapshot. Status includes engine state, MIDI and PCM connection state, active voice count, xruns since launch, effective sample rate in Hz, and period in frames. Parameters reflect the values applied at a block boundary, including waveform, cutoff in Hz, ADSR with times in ms and sustain from 0 to 1, output gain in dB, and preset name or `null`. Writes to the snapshot return `405`. Use the [effects endpoint](effects-graph.md) to apply changes.
- **Updates and failures**. The control thread publishes the latest snapshot at up to 1 Hz. A separate HTTP thread copies and serializes it. Include a per-launch `instance_id`, monotonically increasing `sequence`, and snapshot `age_ms`. Return `503` before the first snapshot or when it is at least three seconds old. Clients normally poll once a second. On timeout or `503`, mark the last values as stale and back off.
- **Acceptance**. In Docker, verify the JSON with simulated data, applied parameter updates, and `405` and `503` responses. On the Pi, verify authorized-key access and that the account cannot open a shell, SFTP, or forward to other ports. Poll at 1 Hz during playback and disconnect and reconnect the client network. Playback should continue without additional xruns.

[OpenSSH sshd_config](https://man.openbsd.org/sshd_config.5)

## 简体中文

已实现第 1–92 阶段的软件功能。下表也列出流式采样、演奏输入输出及压力控制。Pi 5 实机测量及基于乐器实录的校准暂缓。

[系统设计](design.zh-CN.md) · [架构评审与开发方向](architecture-review.md#简体中文) · [Docker 测试指南](docker-testing.md)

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
| 🟢 [Done] | 18. 移植音源与效果 | 将 Piano F1、Spectral、Strings 音源，以及参考 Synth 的模拟音源、合唱和 FDN 混响接入 ALSA。从当前 Piano 音源移植四种音乐会三角钢琴、半踏板、持音踏板和 MIDI 1.0/2.0 松键力度。 [使用说明](instruments.md#piano-f1) |
| 🟢 [Done] | 模拟梯形滤波器 | 支持非线性零延迟反馈、共振与驱动，并在 96 kHz 及以下使用 2 倍过采样。可通过 MIDI CC12、CC13 或预设选择斜率及低通、高通或带通模式。 [Analog ladder filter](instruments.md#analog-ladder-filter) |
| 🟢 [Done] | 模拟音源复音调制 | 各声部使用独立 ADSR 调制音高与截止频率。振荡器 B 的正弦分量用于线性交叉调频及截止频率调制。支持 MIDI 控制与预设。 [操作](instruments.md#analog-modulation) |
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
| ⭕️ [Pending] | 乐器校准与奏法 | 参考实录校准独奏弦乐的共鸣与奏法，并校准木管指法与音色、校准铜管音色并参考实录校准打击乐共鸣与衰减。 [物理建模深化](#物理建模深化) |
| ⭕️ [Pending] | 在 Pi 5 上验证管弦乐音源 | 在 48 与 384 kHz 测量音准、音色、复音数、xrun 和 MIDI 延迟。 |
| 🟢 [Done] | 45. 采样器播放、录音与编辑 | 加入 WAV 预载、键位与力度映射、循环、八复音、ALSA 录音与剪切编辑。 [使用说明](sampler.md) |
| ⭕️ [Pending] | 采样器实机验证 | 在 Pi 5 上以 384 kHz 验证复音、循环、CPU 负载、xrun 和录音输入输出。 |
| 🟢 [Done] | 46. 鼓机库 | 加入节奏型、速度和摇摆，通过现有 MIDI 路由在 PCM 帧位置触发采样。 [使用说明](rhythm.md) |
| ⭕️ [Pending] | 鼓机实机验证 | 在 Pi 5 上以 384 kHz 测量内外时钟的触发时序、CPU 负载和 xrun。 |
| 🟢 [Done] | 47. 鼓机外部同步 | 通过 ALSA MIDI 和 UMP 接收 MIDI Clock、Start、Continue、Stop 与 Song Position Pointer。 [使用说明](rhythm.md) |
| ⭕️ [Pending] | 在 Pi 5 上验证连接图 | 在叠录和并行效果下测量 48 与 384 kHz 的 CPU 负荷、xrun 和 MIDI 延迟。 |
| ⭕️ [Pending] | 实机与性能 | 以 48 kHz 为基准，在支持 384 kHz 的 USB DAC 上通过 `hw:` 确认实际采样率和格式。两个采样率下均以 8 音、连续 CC 和监控运行 30 分钟，目标为零次 xrun、起音延迟 p95 ≤ 20 ms。384 kHz 从 1024 帧开始，必要时用 2048 帧复测。验证 USB 重连及 SSH 访问限制，并记录 CPU 负载和温度。 |
| 🟢 [Done] | 48. MIDI-CI Discovery | 通过 `--list-devices` 显示设备声明的能力类别与响应来源。 [使用说明](midi-ci.md) |
| ⭕️ [Pending] | MIDI-CI 实机验证 | 验证 MIDI 1.0／UMP 设备响应以及发现过程对 MIDI 与 PCM 播放的影响。 |
| 🟢 [Done] | 49. MIDI-CI Profile Inquiry | 在 `--list-devices` 中按作用范围显示已启用与已禁用的配置文件。 [使用说明](midi-ci.md) |
| ⭕️ [Pending] | MIDI-CI Profile Inquiry 实机验证 | 验证 MIDI 1.0／UMP 设备报告的状态及查询对播放的影响。 |
| 🟢 [Done] | 50. MIDI-CI Property Exchange 第一阶段 | 在 `--list-devices` 中只读获取并显示交换能力和 DeviceInfo。 [使用说明](midi-ci.md) |
| 🟢 [Done] | 51. MIDI-CI Property Exchange 第二阶段 | 获取 ResourceList 和设备声明可读的 ChannelList，在 `--list-devices` 中分别显示结果。 [使用说明](midi-ci.md) |
| 🟢 [Done] | 52. MIDI-CI Property Exchange 第三阶段 | 读取设备公开的 ProgramList 并显示音色名及音色库／程序编号。 [使用说明](midi-ci.md#programlist) |
| 🟢 [Done] | 53. 采样器键位映射 | 加入根音、键位范围、逐区域起音与释放及 MIDI 弯音。 [Sampler](sampler.md) |
| 🟢 [Done] | 54. 采样器 ADSR | 加入逐区域衰减与持续电平，并从当前电平开始释放。 [使用说明](sampler.md) |
| 🟢 [Done] | 55. 采样器带限插值 | 加入用于降采样的可选窗函数 sinc 插值。 [使用说明](sampler.md) |
| 🟢 [Done] | 56. GPIO 实体面板 | 加入编码器、按钮和 OLED，分别处理输入、屏幕刷新与音频。 [接线与操作](panel.md) |
| ⭕️ [Pending] | 面板实机验证 | 在 Pi 5 上验证 GPIO、OLED、编码器漏计与 384 kHz xrun。 |
| 🟢 [Done] | 57. 歌曲模式 | 在内部时钟和 MIDI Clock 下按顺序与重复次数播放节奏型。 [使用说明](rhythm.md) |
| 🟢 [Done] | 58. 独立编排轨道 | 使用共享歌曲时钟编排独立音源和节奏型。 [使用说明](groovebox.md) |
| 🟢 [Done] | 59. 逐轨 MIDI 循环录制 | 将实时音符量化到步进，按共享歌曲与 MIDI 时钟叠录及播放。 [使用说明](groovebox.md) |
| 🟢 [Done] | 60. MIDI 循环保存与恢复 | 后台保存各轨录音到歌曲 JSON，并在启动时恢复。 [使用说明](groovebox.md) |
| 🟢 [Done] | 61. 按轨道和节奏型清除 MIDI 循环 | 清除指定录音，并通过 CC89 保存到歌曲 JSON。 [使用说明](groovebox.md) |
| 🟢 [Done] | 62. 跨轨道和节奏型复制 MIDI 循环 | 将录音复制到空目标，并通过 CC89 保存到歌曲 JSON。 [使用说明](groovebox.md) |
| 🟢 [Done] | 63. 跨轨道和节奏型移动 MIDI 循环 | 写入空白目标后清除源录音，再通过 CC89 保存。 [使用说明](groovebox.md) |
| 🟢 [Done] | 64. MIDI 循环编辑的撤销和重做 | 撤销或重做清除、复制与移动，再通过 CC89 保存结果。 [使用说明](groovebox.md) |
| 🟢 [Done] | 65. 轨道静音与独奏 | 对轨道输出进行淡入淡出，保持播放位置并在监控中显示状态。 [使用说明](groovebox.md) |
| 🟢 [Done] | 66. 保存和恢复轨道混音状态 | 通过 CC89 保存静音与独奏状态，并在播放前恢复。 [使用说明](groovebox.md) |
| 🟢 [Done] | 67. 轨道增益与声像 | 通过 CC52 和 CC53 调整效果处理后的轨道混音，并用 CC89 保存。 [使用说明](groovebox.md) |
| 🟢 [Done] | 68. 混音场景 | 保存最多八组全轨混音，可立即或在下一节奏型起点调用。支持内部和外部时钟，在监控中显示已用及预约槽位。 [使用说明](groovebox.md) |
| 🟢 [Done] | 69. 段落混音场景 | 进入段落或跳转后调用已分配的场景，在段内重复播放时保留手动调整。 [使用说明](groovebox.md) |
| 🟢 [Done] | 70. 实时编辑段落场景分配 | 用 CC58 和 CC59 分配或解除场景，通过 CC89 保存到歌曲。 [使用说明](groovebox.md) |
| 🟢 [Done] | 71. 播放位置监控 | 在现有快照中显示段落、遍数、步及分配的场景，并区分定位待播与已播放的位置。 [使用说明](groovebox.md) |
| 🟢 [Done] | 72. 在节奏型边界跳转段落 | 通过 CC60 预约目标、CC61 取消，跟随内部或外部 MIDI 时钟切换，并在监控中显示预约段落。 [使用说明](groovebox.md) |
| 🟢 [Done] | 73. 384 kHz / 32 位采样器 | 实现 PCM32 录制与编辑、双精度八声部播放和 S32 输出。 [使用说明](sampler.md) |
| 🟢 [Done] | 74. MIDI 丢失与渲染耗时 | 通过现有监控和比较 CSV 查看未能入队的事件、恢复时丢弃的事件、ALSA 输入溢出次数、统计周期内最大渲染耗时与实际 PCM 周期。可选择基础合成器或指定采样库的采样器。 |
| 🟢 [Done] | 75. 共享采样库与内存估算 | 实时输入和两个轨道引用同一采样库时仅加载一次。各自保持独立播放状态，启动时分别报告采样数据与各路由缓冲区的预计容量。 |
| 🟢 [Done] | 76. 按实时路由分配音源 | 给不同的组和通道地址分配钢琴及采样器，独立处理 Note Off 和 Program Change。保留单音源命令行与 MIDI 1.0 输入。 [用法](instruments.md#live-midi-routes) |
| 🟢 [Done] | 77. MPE 逐音表现 | 在 MIDI 1.0 下部区域内，将各成员通道的弯音、CC74 和通道压力应用到对应的发音。 [演奏设置](instruments.md#mpe-lower-zone) |
| 🟢 [Done] | 78. 通过控制器配置 MPE | 通过 MIDI 1.0 RPN 6 设置下部区域成员数，通过 RPN 0 设置弯音范围。支持演奏期间重新配置并避免与实时路由冲突。 |
| 🟢 [Done] | 79. MPE 上部区域 | 使用通道 16 管理上部区域，并避免与下部区域或现有路由冲突。 |
| 🟢 [Done] | 80. MIDI 循环的 MPE 表情 | 录制首条实时路由的弯音、CC74 和压力，与音符同步回放，并保存到歌曲 JSON。 |
| 🟢 [Done] | 81. 步内 MPE 表情 | 在步内记录快速颤音和短音的表情变化，并与 MIDI Clock 同步回放。 |
| 🟢 [Done] | 82. MIDI 循环的步内松键 | 记录步内松键位置以还原短音和断奏时长，并继续读取整数步门长。 |
| 🟢 [Done] | 83. MIDI 循环的起音时刻 | 歌曲设为 `as_played` 时，按每步的 1/256 保存并回放起音和连击，默认按步量化。 [录音设置](groovebox.md#recording-timing) |
| 🟢 [Done] | 84. 循环录音容量提示 | 监控按轨道显示因每步八音上限而未录入的新音符数。 [监控示例](groovebox.md#recording-and-save-status) |
| 🟢 [Done] | 85. 显示歌曲保存状态 | 监控显示 CC89 保存排队、写入、完成、失败、文件冲突及尚未保存的编辑。 [监控示例](groovebox.md#recording-and-save-status) |
| 🟢 [Done] | 86. 外部 MIDI Clock 中断处理 | 即使 USB 仍连接，也能根据最近的脉冲间隔检测外部时钟停发。释放编排器的持续音，实时输入可继续演奏，收到 Start 或 Continue 后恢复编排。 |
| 🟢 [Done] | 87. 撤销最近一次叠录 | 从开启录音待命到解除视为一次叠录。使用启动时分配的历史缓冲区，在每一步首次被修改前保存原内容。撤销可恢复被覆盖的音符与 MPE 曲线，重做可恢复本次叠录。 |
| 🟢 [Done] | 88. 录制循环中的延音踏板 | 按轨道录制 CC64 踏板操作，使同音连击与换踏板的时机能够一起回放。在循环起点恢复踏板状态，停止时释放延音。 |
| 🟢 [Done] | 89. 采样器轮替采样 | 允许在同一键位和力度层配置多个录音，连击时依次播放。各路由独立记录轮替位置，共享启动时预载的 WAV。只有一个录音的现有采样库仍按原方式播放。 |
| 🟢 [Done] | 90. 离线导出立体声 WAV | 将歌曲 JSON 中的 MIDI 录音、混音场景和效果一起离线渲染为 48 或 384 kHz 的立体声 WAV，无需打开 PCM 设备。循环歌曲可用重复次数限定导出长度。 |
| ⭕️ [Pending] | 采样器实机测量 | 在 Pi 5 和支持 384 kHz 的设备上测量 S32 录音及八声部播放的负载与 xrun。 |
| ⭕️ [Pending] | MIDI 循环实机验证 | 在 Pi 5 上以 384 kHz 测量 xrun、MIDI 丢失和同步精度。 |
| 🟢 [Done] | FLAC 采样库预载 | 启动时解码 FLAC，使用与 WAV 相同的共享缓存与帧数上限。 |
| 🟢 [Done] | WAV 流式播放与粒子合成 | 长 WAV 支持按区域预读，预加载素材可用每声部两个重叠粒子播放。 [采样器设置](sampler.md) |
| 🟢 [Done] | 演奏输入输出 | 独立 PCM 输出、OSC 输入、经 ALSA 桥接的 RTP/BLE MIDI、IIO 传感器及校准的 CV/Gate 输出。 [设置](performance-io.md) |
| ⭕️ [Pending] | Property Exchange 实机验证 | 验证 MIDI 1.0／UMP 设备的分块响应及查询对播放的影响。 |
| 🟢 [Done] | MIDI 2.0 压力 | 基础与模拟音源支持平滑的 32 位复音按键压力及通道压力控制。 [音源](instruments.md) |
| 🟢 [Done] | I²S DAC 与新增效果 | 按通道数查询并播放 ALSA 已注册的 I²S DAC，可按路由启用立体声联动压缩。 [示例](performance-io.md) |
| 🟢 [Done] | 立体声压缩器 | 前馈压缩支持分贝域平滑、软拐点、峰值与 RMS 检测、侧链高通和并行混合。 [设置](performance-io.md#stereo-compressor) |
| 🟢 [Done] | 降噪 | Rust 流式引擎与 WAV 处理工具支持 8–384 kHz，可自适应估计或学习背景噪声。 [操作](noise-suppression.md) |
| ⭕️ [Pending] | 扩展设备与互操作实测 | 使用实机确认 I²S 和独立输出、CV/Gate 电压、传感器、RTP/BLE MIDI 与 OSC、跨设备 MIDI 2.0 压力及流式播放缺失帧。 |

### Vophex 声码器库

为 Vophex 开发 Rust 库，用人声等调制信号的各频带包络调制合成器等载波。先用 WAV 输入验证效果，再接入实时演奏通路。 [滤波器组声码器参考](https://cycling74.com/tutorials/a-basic-vocoder-tutorial-part-2)

| 进度 | 实现顺序 | 验收条件 |
| --- | --- | --- |
| 🟢 [Done] | 1. 滤波器组与包络检测 | 实现可配置中心频率和带宽的带通滤波器组，以及时间常数可调的包络跟随器。在 48／384 kHz 验证中心增益、半功率带宽、启动和释放时间。 |
| 🟢 [Done] | 2. 声码器 DSP | 默认用 16 个频带将人声包络施加到立体声载波。支持调整输入电平、干湿混合及补充清音的限带噪声。 [WAV 命令与 Rust API](vocoder.md) |
| 🟢 [Done] | 3. 实时音频路由 | 使用麦克风或循环 WAV 作为调制信号，并选定实时 MIDI 路由作为载波。独立线程读取并重采样，通过有界缓冲区传入播放通路。支持麦克风时钟漂移校正和 MIDI CC 湿声比例平滑。 [使用与验证](vocoder.md#ライブ演奏--live-performance--实时演奏) |
| 🟢 [Done] | 3. 384 kHz 渲染与输入恢复 | 每个频带一次完成滤波及重合成，批量读取输入，平滑处理输入中断和恢复。384 kHz 软件基准记录渲染时间的 p95、最大值和超过 PCM 周期的次数。 [基准测试步骤](vocoder.md#オフライン検証--offline-verification--离线验证) |
| 🟢 [Done] | 3. 分析 384 kHz 负载 | 在 ARM64 Docker 中使用八个模拟声部和连续 CC，比较启用 Vophex 前后及不同输入模式的 CPU 时间和实际经过时间。降低载波音源梯形滤波与输出饱和的开销。 [基准测试步骤](vocoder.md#描画時間の切り分け--render-profiling--渲染时间分析) |
| 🟢 [Done] | 3. 分析麦克风输入与时钟校正 | 分开测量队列读取和 ±1,200 ppm 时钟校正的 CPU 时间。批量读取和插值，跨 MIDI 事件边界保留相位及淡入淡出状态。 [基准测试步骤](vocoder.md#描画時間の切り分け--render-profiling--渲染时间分析) |
| 🟢 [Done] | 3. 分析默认的 1024 帧周期 | 分别测量 MIDI、音源和 Vophex 的 CPU 时间，同时测量关闭分项计时的完整渲染及固定整数运算。逐采样准备共享梯形滤波系数，供各声部复用。 [基准测试步骤](vocoder.md#1024フレームの処理内訳--1024-frame-stage-timing--1024-帧处理分项) |
| 🟢 [Done] | 3. 记录超时音频块 | 逐块记录 MIDI、音源和 Vophex 的 CPU 时间及实际经过时间，并对照固定运算耗时和客户机调度计数。精简模拟音源在零调制时的振荡器处理。 [基准测试与记录](vocoder.md#周期超過ブロックの記録--per-block-deadline-trace--逐块超时记录) |
| 🟢 [Done] | 3. 分析客户机运行等待 | 记录每个超时块的运行队列等待时间，对比同核竞争前后的测量结果。复用反馈计算的中间值，生成梯形滤波器的四级输出。 [校准与基准测试](vocoder.md#ゲストの実行待ちの切り分け--guest-scheduling-attribution--客户机调度分析) |
| 🟢 [Done] | 3. 分析运行队列等待为零的超时 | 记录音源与 Vophex 短区间，并与 16 个固定运算区间对照。合并梯形滤波器非线性反馈校正的分母，减少每次迭代的除法。 [区间基准测试](vocoder.md#実行待ち0の短区間--short-spans-with-zero-run-queue-wait--零运行队列等待的短区间) |
| 🟢 [Done] | 3. 降低渲染计时开销 | 汇总各阶段实际经过时间，按块测量 CPU 时间。对渲染与固定运算按六种顺序比较关闭分项计时、低开销和详细模式。 [计时开销比较](vocoder.md#計測負荷の比較--profiler-overhead--计时开销) |
| 🟢 [Done] | 4. 实机测量准备 | 监控 API 提供目标路由的输入就绪状态、缓冲量、欠载次数、麦克风采集 xrun 和传输队列溢出次数。 [监控用法](vocoder.md#モニター--monitoring--监控) |
| ⭕️ [Pending] | 4. Pi 5 实机验证 | 在 48／384 kHz 测量麦克风到输出的延迟、采集与播放 xrun、CPU 负载及 MIDI 丢弃数。 |

### 物理建模深化

以第 40–44 阶段的模型为基准。第 91 阶段先建立对比流程，第 92 阶段为每个乐器类别选一种乐器先行改进。优先处理最能体现奏法差异的起音、弱奏和音间过渡，再把有效的改动推广到同类乐器。 [现有乐器与 MIDI 控制](instruments.md)

| 进度 | 实现顺序 | 验收条件 |
| --- | --- | --- |
| 🟢 [Done] | 91. 音色与奏法对比 | 新增 `instrument-lab`，可通过现有 DSP 渲染带时间戳的 MIDI 序列。带版本的设置和固定种子可生成可复现的干声 WAV，支持对比音高、起音、分音电平和衰减，并提供四种先行乐器的案例。 [使用方法](instrument-lab.md) |
| 🟢 [Done] | 92. 四种乐器先行 | 改进小提琴的弓弦摩擦和琴桥、单簧管簧片与泛音孔、小号唇振和号嘴、定音鼓打击与鼓膜。以相同 MIDI 乐句在 48 与 384 kHz 对比新旧模型。 [测量结果](instrument-lab.md#第92段階の比較--stage-92-comparison--第-92-阶段对比) |
| 🟢 [Done] | 93. 独奏弦乐的琴弓与琴桥 | 四种乐器采用各自的琴桥反射与弓弦摩擦配置，并共用 CC2、CC4、CC5。MIDI 1.0 和 2.0 复音触后可单独调整每个按住音符的弓压。 |
| 🟠 [Next] | 93. 乐器声学参数与奏法 | 按优先级加入下表中其余模型，启动时验证并准备弦、管体和鼓膜系数。沿用现有 MIDI 路径处理受支持的 MPE 和 MIDI 2.0 逐音符数据。默认沿用目前的 MIDI CC 和音域，换音区和滚奏时保留振动状态。 |
| 🔴 [Later] | 94. 384 kHz 运算预算与空间音色 | 限制实时模式的模态数、迭代次数和缓冲区大小。鼓膜、金属板和辐射的重型计算放在离线阶段，实时采用降阶模型。比较控制插值和内部 DSP 采样率对混叠、延迟和音色的影响。完成干声对比后加入辐射、麦克风位置和乐手个体差异。 |
| 🔴 [Later] | 95. 扩大管弦乐器覆盖 | 为短笛、英国管、低音单簧管和倍低音巴松建立专用管体和音孔参数。加入竖琴的琴弦、音板和踏板，马林巴与颤音琴的音板与共鸣管，以及三角铁和锣的金属共鸣。为每种乐器定义音域、奏法和对比乐句。 |
| ⭕️ [Pending] | 使用实录校准 | 取得参考素材后，将录音划分为拟合和评估两组。按音区与力度设定指标和容差，对比新旧模型的测量值，并在音量匹配的条件下听辨奏法。 |
| ⭕️ [Pending] | Pi 5 演奏性能 | 取得实机后，在 48 和 384 kHz 下使用八声部、连续 CC 和奏法切换，记录音频块渲染时间、MIDI 丢失事件、xrun、CPU、温度和起音延迟。 [现有测量流程](docker-testing.md#pi-5-benchmark) |

| 乐器 | 物理模型与奏法的改进方案 | 对比的声音与动作 |
| --- | --- | --- |
| 小提琴 | 独立控制弓压、弓速和距琴桥位置，细化弓弦黏滑摩擦与琴桥响应。 | 弱起音、换弓，以及靠琴桥与靠指板演奏时的泛音变化 |
| 中提琴 | 为共用弓弦模型拟合各弦损耗和琴体辐射，改进低音起音并加入弱音器。 | C 弦与 A 弦瞬态，使用弱音器前后 |
| 大提琴 | 改进琴桥与琴体耦合，模拟狼音附近拍频、换弦、各弦的滑音与揉弦。 | 不同力度的拍频和音高变化，跨弦连奏 |
| 低音提琴 | 拟合粗弦刚度、损耗与琴体低频共鸣，模拟拨弦时手指离弦及空弦共振。 | E 弦拨奏和弓奏的起音、分音衰减 |
| 长笛 | 模拟气流传播时间、吹口边缘激励和辐射，用气流速度与角度改变气声和超吹。 | 弱奏气声、八度转换、替代指法引起的音色差 |
| 单簧管 | 将单簧片的质量、刚度和闭合与管内压力耦合，模拟常规指法和泛音孔。 | 音区转换、弱起音和强吹时的泛音平衡 |
| 双簧管 | 模拟双簧开口与流量，以及连接管和锥形管的输入阻抗。 | 弱起音、同音连奏、不同音区的谐波与噪声比例 |
| 巴松管 | 考虑吹管、折叠管体及长音孔的损耗，调校低音起音与高音区转换。 | 低音吐音、向高音区过渡及持续音的泛音 |
| 小号 | 将独立的气压和唇部张力与号嘴和管体共鸣耦合，校准各阀组合的音准。 | 唇部连奏，以及从弱到强时的泛音变化 |
| 圆号 | 拟合长锥管的密集共鸣，模拟手在喇叭口内的位置对辐射和反射的影响。 | 相邻共鸣间的过渡、开放音与阻塞音的音色差 |
| 长号 | 随滑管位置连续改变管长，独立建模唇部张力造成的音高变化。 | 同一分音上的滑音、跨分音的唇部连奏 |
| 大号 | 模拟宽管与喇叭口的低频辐射，校准阀组合，改进低音起振时的气压和振动。 | 基音区的弱起音、不同力度下的音高和泛音 |
| 定音鼓 | 耦合鼓膜、内部空气及鼓腔，模拟踏板张力变化和槌头接触时间。 | 衰减时的踏板滑音、各击点分音与滚奏连续性 |
| 小军鼓 | 通过内部空气耦合两面鼓膜，近似响弦与下鼓膜的接触和离开。 | 弱装饰音、边击、响弦开关 |
| 大鼓 | 模拟鼓槌质量和硬度、双层鼓膜与空气腔，以及制音材料。 | 开放击与压槌击、低频起音和余音 |
| 镲片 | 将金属板模态形状与击点关联，近似重击时的模态间能量传递和手部制音。 | 镲帽、镲面、镲边的击音、重击后余音增强及掐镲 |
| 木琴 | 拟合音板弯曲模态及与共鸣管的耦合，反映槌头硬度、击点和接触时间。 | 软硬槌的分音差异，以及有无共鸣管时的分音电平和衰减 |
| 钟琴 | 调校金属音板的分音和支撑点损耗，模拟击槌瞬态与手部制音。 | 不同槌头的瞬态、高阶分音衰减和手部制音 |
| 钢琴 | 沿用锤头、琴弦和音板耦合模型，按琴键和力度校准锤头接触、琴弦拍频和半踏板阻尼。 | 弱音连击、两阶段衰减、半踏板和共鸣弦 |
| 弦乐组 | 模拟乐手之间的起音、调弦和揉弦相关性，加入座位、辐射方向及齐奏或分奏的人数分配。 | 齐奏的起音轮廓、弱奏时的波动、分奏的空间分布 |

设计参考。 [弓弦摩擦及测量](https://www.repository.cam.ac.uk/items/872131e9-6e51-4d90-a5ee-dde02409ebe3) · [弓弦乐器琴桥导纳测量](https://pubmed.ncbi.nlm.nih.gov/25480081/) · [长笛指法与阻抗](https://www.phys.unsw.edu.au/music/flute/) · [簧片木管阻抗测量](https://pubs.aip.org/asa/jasa/article-abstract/56/4/1266/764057/Input-impedance-curves-for-the-reed-woodwind) · [长号唇振、压力和流量测量](https://doi.org/10.1121/10.0001466) · [鼓膜、响弦和金属板数值模型](https://era.ed.ac.uk/items/12dc31fc-227c-4396-b8b9-777b1fb23806/full) · [音板和共鸣管耦合的实验验证](https://doi.org/10.1016/j.jsv.2022.117528)

### 远程监控

- **连接**。同一局域网内的电脑通过 SSH 本地端口转发访问 Pi。API 监听 Pi 的 `127.0.0.1:8765`。使用专用非管理员账户和公钥认证，并验证主机密钥。禁用 Shell、SFTP 和其他转发，仅允许转发到 API 的本地 TCP 连接。如需跨网络访问，再通过 VPN 建立 SSH 连接。
- **API**。`GET /api/v1/snapshot` 在同一份 JSON 快照中返回运行状态与当前音色。状态包括引擎运行状态、MIDI 输入与 PCM 输出连接状态、当前发音数、启动后累计 xrun、实际采样率（Hz）和周期（帧）。参数返回已在音频块边界生效的波形、截止频率（Hz）、ADSR（时间为 ms，延音电平为 0–1）、输出增益（dB）与预设名称（未选中时为 `null`）。写入快照接口会返回 `405`。请通过[效果接口](effects-graph.md)应用修改。
- **更新与异常处理**。控制线程以最高 1 Hz 发布最新快照，独立的 HTTP 线程复制并序列化数据。响应包含每次启动时生成的 `instance_id`、单调递增的 `sequence` 和快照年龄 `age_ms`。首份快照尚未生成或数据已超过或达到 3 秒时返回 `503`。客户端通常每秒查询一次。超时或收到 `503` 时，将上次数据标为过期并延长重试间隔。
- **验收**。在 Docker 中用模拟数据验证 JSON、已生效的参数更新，以及 `405` 和 `503` 响应。在 Pi 上验证只有授权密钥可以访问，且该账户无法打开 Shell、SFTP 或转发到其他端口。演奏时以 1 Hz 查询并断开、恢复客户端网络，确认播放持续且 xrun 计数没有增加。

[OpenSSH sshd_config](https://man.openbsd.org/sshd_config.5)
