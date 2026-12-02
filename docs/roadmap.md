# Raspberry Pi シンセサイザー実装ロードマップ

[日本語](#日本語) · [English](#english) · [简体中文](#简体中文)

## 日本語

機能の実装は第90段階まで完了。追加したストリーミング、演奏用入出力、プレッシャーの設定は下表を参照。Pi 5 実機での測定と実録音による校正は保留。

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
| ⭕️ [Pending] | 楽器別の校正と奏法 | 弦の共鳴と奏法を実録で校正し、木管の運指と音色を校正し、金管の音色を校正し、打楽器の共鳴と減衰を録音と比較して校正する。 |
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
| ⭕️ [Pending] | 拡張機器の実機確認 | 実機入手後にI²S・分離出力、CV/Gateの電圧、センサー、RTP／BLE MIDI・OSC、MIDI 2.0機器間のプレッシャーとストリーミング中の欠落フレームを確認する。 |

### 外部モニタリング

- **接続** — 同一 LAN 上の PC から SSH ローカル転送で接続する。Pi の API は `127.0.0.1:8765` で待ち受ける。閲覧専用の非管理者 SSH アカウントを公開鍵認証に限定し、ホスト鍵を検証する。シェル、SFTP、その他の転送を無効にし、Pi の API へのローカル TCP 転送のみ許可する。別ネットワークからは、必要になった時点で VPN 経由の SSH を追加する。
- **API** — `GET /api/v1/snapshot` は状態と現在の音色を同じ JSON スナップショットで返す。状態は音源の稼働状態、MIDI 入力・PCM 出力の接続状態、発音中のボイス数、起動後の xrun 累計、実効サンプルレート（Hz）と周期（フレーム）。パラメーターはブロック境界で適用済みの波形、カットオフ（Hz）、ADSR（時間は ms、サステインは 0–1）、出力ゲイン（dB）、プリセット名（未選択なら `null`）。スナップショットへの書き込みは `405` を返す。エフェクトの操作には [専用 API](effects-graph.md) を使う。
- **更新と障害時の表示** — 制御スレッドが最大 1 Hz で最新のスナップショットを公開し、HTTP 処理は別スレッドでそのコピーを返す。ネットワーク処理や JSON 生成は音声スレッドの外で行う。応答に起動ごとの `instance_id`、単調増加する `sequence`、取得からの経過時間 `age_ms` を含める。初回データの準備前、またはデータが 3 秒以上古い場合は `503` を返す。クライアントは 1 秒間隔の取得を基本とし、タイムアウトや `503` 時は最終値を古い値として表示し、再試行間隔を延ばす。
- **完了条件** — Docker で模擬データの JSON、適用済みパラメーターの反映、`405` と `503` を検証する。Pi では許可鍵でのみ接続でき、SSH アカウントからシェル・SFTP・他ポートへの転送ができないことを確認する。演奏中に 1 Hz で取得し、ネットワークを切断・再接続しても発音が継続し、xrun が増えないことを確認する。

[OpenSSH sshd_config](https://man.openbsd.org/sshd_config.5)

## English

Software stages 1–90 are implemented. The rows below also cover streaming, performance I/O and pressure control. Pi 5 measurements and calibration against acoustic recordings are deferred.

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
| ⭕️ [Pending] | Instrument calibration and articulation | Calibrate solo-string resonances and articulations against recordings. Calibrate woodwind fingering and timbre, calibrate brass timbre, and calibrate percussion resonances and decays against recordings. |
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
| ⭕️ [Pending] | Expansion hardware and interoperability | Verify I²S and discrete outputs, CV/Gate voltages, sensors, RTP/BLE MIDI and OSC performance, MIDI 2.0 pressure across devices, and missing stream frames on the Pi. |

### Remote monitoring

- **Connection**. Connect from a PC on the same LAN via SSH local forwarding. The API listens on `127.0.0.1:8765` on the Pi. Use a dedicated non-admin SSH account with public-key authentication and verify the host key. Disable shell, SFTP, and other forwarding. Allow local TCP forwarding only to the API. Add SSH over a VPN if access from another network is needed.
- **API**. `GET /api/v1/snapshot` returns status and current patch parameters in one JSON snapshot. Status includes engine state, MIDI and PCM connection state, active voice count, xruns since launch, effective sample rate in Hz, and period in frames. Parameters reflect the values applied at a block boundary, including waveform, cutoff in Hz, ADSR with times in ms and sustain from 0 to 1, output gain in dB, and preset name or `null`. Writes to the snapshot return `405`. Use the [effects endpoint](effects-graph.md) to apply changes.
- **Updates and failures**. The control thread publishes the latest snapshot at up to 1 Hz. A separate HTTP thread copies and serializes it. Include a per-launch `instance_id`, monotonically increasing `sequence`, and snapshot `age_ms`. Return `503` before the first snapshot or when it is at least three seconds old. Clients normally poll once a second. On timeout or `503`, mark the last values as stale and back off.
- **Acceptance**. In Docker, verify the JSON with simulated data, applied parameter updates, and `405` and `503` responses. On the Pi, verify authorized-key access and that the account cannot open a shell, SFTP, or forward to other ports. Poll at 1 Hz during playback and disconnect and reconnect the client network. Playback should continue without additional xruns.

[OpenSSH sshd_config](https://man.openbsd.org/sshd_config.5)

## 简体中文

已实现第 1–90 阶段的软件功能。下表也列出流式采样、演奏输入输出及压力控制。Pi 5 实机测量及基于乐器实录的校准暂缓。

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
| ⭕️ [Pending] | 乐器校准与奏法 | 参考实录校准独奏弦乐的共鸣与奏法，并校准木管指法与音色、校准铜管音色并参考实录校准打击乐共鸣与衰减。 |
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
| ⭕️ [Pending] | 扩展设备与互操作实测 | 使用实机确认 I²S 和独立输出、CV/Gate 电压、传感器、RTP/BLE MIDI 与 OSC、跨设备 MIDI 2.0 压力及流式播放缺失帧。 |

### 远程监控

- **连接**。同一局域网内的电脑通过 SSH 本地端口转发访问 Pi。API 监听 Pi 的 `127.0.0.1:8765`。使用专用非管理员账户和公钥认证，并验证主机密钥。禁用 Shell、SFTP 和其他转发，仅允许转发到 API 的本地 TCP 连接。如需跨网络访问，再通过 VPN 建立 SSH 连接。
- **API**。`GET /api/v1/snapshot` 在同一份 JSON 快照中返回运行状态与当前音色。状态包括引擎运行状态、MIDI 输入与 PCM 输出连接状态、当前发音数、启动后累计 xrun、实际采样率（Hz）和周期（帧）。参数返回已在音频块边界生效的波形、截止频率（Hz）、ADSR（时间为 ms，延音电平为 0–1）、输出增益（dB）与预设名称（未选中时为 `null`）。写入快照接口会返回 `405`。请通过[效果接口](effects-graph.md)应用修改。
- **更新与异常处理**。控制线程以最高 1 Hz 发布最新快照，独立的 HTTP 线程复制并序列化数据。响应包含每次启动时生成的 `instance_id`、单调递增的 `sequence` 和快照年龄 `age_ms`。首份快照尚未生成或数据已超过或达到 3 秒时返回 `503`。客户端通常每秒查询一次。超时或收到 `503` 时，将上次数据标为过期并延长重试间隔。
- **验收**。在 Docker 中用模拟数据验证 JSON、已生效的参数更新，以及 `405` 和 `503` 响应。在 Pi 上验证只有授权密钥可以访问，且该账户无法打开 Shell、SFTP 或转发到其他端口。演奏时以 1 Hz 查询并断开、恢复客户端网络，确认播放持续且 xrun 计数没有增加。

[OpenSSH sshd_config](https://man.openbsd.org/sshd_config.5)
