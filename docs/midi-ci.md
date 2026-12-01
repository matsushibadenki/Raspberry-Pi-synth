# MIDI-CI Discovery / Profile Inquiry

```sh
cargo run --release --locked --bin synth -- --list-devices
cargo run --release --locked --bin synth -- --list-devices --no-midi-ci
```

| JSON status | 日本語 | English | 简体中文 |
| --- | --- | --- | --- |
| `replied` | 応答あり | Discovery reply received | 收到发现响应 |
| `no_reply` | 待機時間内に応答なし | No reply within the discovery window | 等待窗口内无响应 |
| `unavailable` | 往復経路を開けない、または送信失敗 | Reply path unavailable or send failed | 无可用回程路径或发送失败 |
| `incomplete` | 受信エラーで中断 | Receive error interrupted discovery | 接收错误导致发现中断 |

### 日本語

`midi_ci.probes` は問い合わせ先の ALSA アドレスと名前、状態を返します。`responders` には応答元アドレス、MUID、メッセージ形式、機器識別情報、受信可能な最大 SysEx サイズ、対応カテゴリが入ります。対応カテゴリには Profile Configuration、Property Exchange、Process Inquiry と旧 Protocol Negotiation の宣言を含みます。カテゴリは機器の自己申告です。プロファイルの状態は下記の追加問い合わせで取得します。

問い合わせは同じ ALSA クライアント内に送信先と応答経路がある場合に行い、送信できた場合は少なくとも3秒の受信時間を確保します。UMP は ALSA が公開するグループポートを使います。応答の Function Block 番号は `ump_endpoints` 内のブロック番号と照合できます。グループポートを利用できない UMP 機器でも、取得できたエンドポイント情報は表示します。`--no-midi-ci` を付けると問い合わせを省略します。

### English

`midi_ci.probes` reports the ALSA destination address, name, and discovery status. Responders report their source address, MUID, message format, device identity, maximum receivable SysEx size, and advertised categories. Categories include Profile Configuration, Property Exchange, Process Inquiry, and legacy Protocol Negotiation. A follow-up inquiry retrieves profile states as described below.

Discovery targets ALSA clients with send and reply paths on the same client and allows at least three seconds for replies after sending. UMP is probed through ALSA group ports. Discovery replies with a Function Block number can be matched against blocks in `ump_endpoints`. Endpoint metadata remains available for devices with no usable group port. Use `--no-midi-ci` for passive inventory.

### 简体中文

`midi_ci.probes` 返回查询目标的 ALSA 地址、名称及状态。`responders` 包含响应来源、MUID、消息格式、设备标识、可接收的最大 SysEx 长度及声明的能力类别，包括 Profile Configuration、Property Exchange、Process Inquiry 与旧版 Protocol Negotiation。配置文件状态通过下述后续查询获取。

发现请求要求发送目标与响应路径属于同一个 ALSA 客户端。发送后至少等待三秒。UMP 通过 ALSA 组端口查询，响应中的功能块编号可与 `ump_endpoints` 中的功能块对应。如果无法使用组端口，仍会显示已取得的端点元数据。使用 `--no-midi-ci` 可仅枚举设备。

[MIDI Association · MIDI-CI Specification](https://midi.org/midi-ci-specification)

## プロファイルの状態 / Profile states / 配置文件状态

`midi_ci.probes[].responders[].profiles`

```json
{
  "status": "replied",
  "error": null,
  "replies": [
    {
      "source": "24:1",
      "device_id": 0,
      "scope": "channel",
      "channel": 1,
      "enabled": [[125, 0, 0, 1, 0]],
      "disabled": []
    },
    {
      "source": "24:1",
      "device_id": 127,
      "scope": "function_block",
      "channel": null,
      "enabled": [],
      "disabled": [[125, 0, 0, 2, 0]]
    }
  ]
}
```

| JSON status | 日本語 | English | 简体中文 |
| --- | --- | --- | --- |
| `replied` | 最終応答まで受信 | Final reply received | 已收到最终响应 |
| `not_advertised` | 機器が Profile Configuration を宣言していない | Profile Configuration was not advertised | 设备未声明 Profile Configuration |
| `no_reply` | 待機時間内に有効な応答なし | No valid reply within the timeout | 超时前无有效响应 |
| `incomplete` | 部分応答、または受信エラー | Partial reply or receive error | 部分响应或接收错误 |
| `unavailable` | 問い合わせ送信に失敗 | Inquiry could not be sent | 查询发送失败 |
| `ambiguous_muid` | 同じ経路で MUID が重複 | Duplicate MUID on the path | 同一路径上的 MUID 重复 |
| `limit_reached` | 問い合わせ数または受信データ量の上限に到達 | Inquiry count or reply data limit reached | 查询数量或响应数据达到上限 |

### 日本語

Profile Configuration を宣言した機器に、Discovery と同じ経路で Function Block 宛ての Profile Inquiry を送ります。応答元の ALSA ポートとスコープを保持し、`enabled` と `disabled` に5バイトの Profile ID を表示します。空配列は、その応答スコープで機器が該当するプロファイルを報告しなかったことを示します。追加の待機は最大3秒です。問い合わせは読み取り専用で、演奏中の MIDI 入力処理やプロファイルの設定変更を伴いません。

### English

Devices that advertise Profile Configuration receive a Function Block Profile Inquiry on their Discovery path. Replies retain the ALSA source port and scope. The `enabled` and `disabled` lists contain five-byte Profile IDs. An empty list means the responder reported no profiles in that state at that scope. Allow up to three extra seconds for replies. This read-only inquiry runs outside playback and does not enable or disable profiles.

### 简体中文

向声明 Profile Configuration 的设备沿发现路径发送功能块查询。响应保留 ALSA 来源端口和作用范围，`enabled` 和 `disabled` 列出五字节的 Profile ID。空列表表示设备在该范围内未报告对应状态的配置文件。查询最多额外等待三秒。只读查询在播放路径之外运行，不更改配置文件状态。

[MIDI Association / AMEI · Common Rules for MIDI-CI Profiles](https://amei-music.github.io/midi2.0-docs/amei-pdf/M2-102-U_v1-1_Common_Rules_for_MIDI-CI_Profiles.pdf)

## Property Exchange / プロパティ交換 / 属性交换

`midi_ci.probes[].responders[].property_exchange`

```json
{
  "status": "replied",
  "error": null,
  "capabilities": {
    "simultaneous_requests": 1,
    "major_version": 0,
    "minor_version": 0
  },
  "response_status": 200,
  "device_info": {
    "manufacturerId": [125, 0, 0],
    "familyId": [0, 0],
    "modelId": [1, 0],
    "versionId": [1, 0, 0, 0],
    "manufacturer": "Example",
    "family": "Controllers",
    "model": "Example Keyboard",
    "version": "1.0"
  }
}
```

| JSON status | 日本語 | English | 简体中文 |
| --- | --- | --- | --- |
| `replied` | DeviceInfo 取得済み | DeviceInfo received | 已取得 DeviceInfo |
| `not_advertised` | 機器が対応を宣言していない | Property Exchange was not advertised | 设备未声明支持 |
| `no_capabilities_reply` | 交換能力への応答なし | No capabilities reply | 无交换能力响应 |
| `unsupported_capabilities` | 対応外のメジャー版、または同時要求数が0 | Unsupported major version or zero request slots | 主版本不受支持或请求槽位为零 |
| `no_device_info_reply` | DeviceInfo への応答なし | No DeviceInfo reply | 无 DeviceInfo 响应 |
| `device_info_error` | 機器が要求を拒否、または応答形式が不正・対象外 | Rejected, invalid, or unsupported response | 请求被拒绝、响应无效或格式不受支持 |
| `incomplete` | 部分応答、または受信エラー | Partial reply or receive error | 部分响应或接收错误 |
| `unavailable` | 問い合わせの送信失敗 | Inquiry send failed | 查询发送失败 |
| `ambiguous_muid` / `limit_reached` | 経路内の MUID 重複、または問い合わせ数の上限 | Duplicate MUID on path or inquiry limit reached | 路径内 MUID 重复或达到查询数量上限 |

### 日本語

対応を宣言した機器に交換能力を問い合わせ、利用可能なら DeviceInfo を1回取得します。応答は標準の ASCII JSON 形式を受け付け、分割応答は機器ごとに最大128チャンク、合計64 KiBまで組み立てます。DeviceInfo が得られない場合でも、受信済みの交換能力は表示します。Property Exchange の追加受信待ちは全機器で最大6秒です。`--no-midi-ci` はこの問い合わせも省略します。

### English

The inventory queries capabilities on devices that advertise Property Exchange, then requests DeviceInfo once when supported. It accepts the standard ASCII JSON encoding and assembles up to 128 chunks or 64 KiB per device. Reported capabilities are retained if DeviceInfo is unavailable. Property Exchange adds a shared reply window of up to six seconds. `--no-midi-ci` skips these inquiries.

### 简体中文

对声明支持 Property Exchange 的设备查询交换能力，随后按需读取一次 DeviceInfo。支持标准 ASCII JSON，每台设备最多拼接 128 个数据块或 64 KiB。DeviceInfo 不可用时仍显示已收到的交换能力。所有设备共用最长六秒的属性交换响应窗口。`--no-midi-ci` 可跳过查询。

[MIDI Association / AMEI · Property Exchange Foundational Resources](https://amei-music.github.io/midi2.0-docs/amei-pdf/M2-105-UM_v1-1-1_Property_Exchange_Foundational_Resources.pdf)

### ResourceList / ChannelList

`midi_ci.probes[].responders[].property_exchange.resource_list`
`midi_ci.probes[].responders[].property_exchange.channel_list`

各項目は取得状態、機器の応答コード、エラー、取得できた場合は `entries` の JSON 配列を返します。まず ResourceList を取得し、そこに読み取り可能な ChannelList がある場合だけチャンネルを照会します。空の配列は有効な応答です。一覧の受信待ちは全機器で最大6秒です。

Each result includes its status, the device response code, an error if applicable, and an `entries` array on success. The inventory fetches ResourceList first and requests ChannelList when it is advertised as readable. Empty arrays are valid replies. List queries share a reply window of up to six seconds.

每项结果包含查询状态、设备响应码、错误信息以及成功时的 `entries` 数组。先获取 ResourceList，只有其中声明 ChannelList 可读时才查询频道列表。空数组是有效响应。所有设备共用最长六秒的列表响应窗口。

### ProgramList

`property_exchange.program_lists` に、ChannelList のリンクから取得した音色コレクションを表示します。各音色の `title` は名前で、`bankPC` はゼロ始まりのバンク MSB・LSB・Program Change です。コレクションは機器ごとに最大4件、ページ対応機器では各コレクションの先頭32件を問い合わせます。機器が報告する総数は `total_count`、上限で省略したコレクション数は `omitted_program_lists` に出ます。問い合わせは既存の一覧取得の時間枠内で順番に行います。

`property_exchange.program_lists` reports collections linked from ChannelList. Each program contains a `title` and zero-based `bankPC` values for Bank MSB, Bank LSB, and Program Change. The inventory requests up to four collections per responder and the first 32 entries of each paginated collection. It reports the device's `total_count` when supplied and the number of collections omitted in `omitted_program_lists`. Requests run sequentially within the shared list reply window.

`property_exchange.program_lists` 显示 ChannelList 链接中的音色集合。`title` 是音色名，`bankPC` 依次为从零开始的 Bank MSB、Bank LSB 和 Program Change。每个响应端最多查询四个集合，支持分页时每个集合查询前 32 项。设备提供的总数显示在 `total_count`，省略的集合数显示在 `omitted_program_lists`。查询在列表共用时间窗口内依次执行。

[MIDI Association / AMEI · ProgramList Resource](https://amei-music.github.io/midi2.0-docs/amei-pdf/M2-107-UM_v1-01_Property_Exchange_ProgramList_Resource.pdf)
