# 小米协议栈上游基线说明（请勿随意升级）

> **稳定基线：`mi-hyperconnect-lite` v2.3.2（NiuDrop 定制版）**
>
> 当前 `crates/mi-core`、`crates/mi-proto` 及 `crates/niudrop-xiaomi` 已在 HyperOS 2 实际设备上验证稳定。
> **禁止把整个 `mi-core` / `mi-proto` 替换成上游新版或执行全量合并。**

## 固定规则

1. **冻结上游整体升级**：不整体跟随 `Aurum807/mi-hyperconnect-lite` 的版本升级，不直接覆盖 `crates/mi-core`、`crates/mi-proto`。
2. **只按需挑修复**：仅评估、合并与「纯局域网路线」直接相关的缺陷修复（超时、稳定性、安全、数据完整性等）；每次只合并单条改动并做回归测试。
3. **保持 NiuDrop 定制点**：
   - 账号模式 + 纯局域网 KCP，不切 Wi-Fi Direct / P2P、不主动切换网卡；
   - 保留 HyperOS 2 兼容处理（`DeviceType=4` 身份、BLE PCM 广播、能力声明等，见 `crates/niudrop-xiaomi/src/worker.rs`、`ble.rs`）；
   - 不启用跨设备剪贴板同步；
   - 保留 NiuDrop 的 worker 标准输入输出协议、发送取消/重试/悬浮窗联动。
4. **明确不要直接搬入的上游能力**（会改变网络主路径或扩大范围）：`p2p_win` / Wi-Fi Direct 升级、完整 BLE GATT 连接栈、跨设备剪贴板同步、PC 传 PC、系统代理、自动更新器等。
5. **合并前检查**：至少回归验证电脑→手机、手机→电脑、大文件、取消/重试、HyperOS 2 真机互传；不能通过就不合并。

## 已按需合并的上游修复

- 主机入站明文 `PeerPortRequest` 放行 + 重复请求密钥同步竞态修复（源自上游 v2.4.3；`session/actor/data.rs`、`logical.rs`、`channel.rs`、`sdk.rs`）
- 接收端大文件稳定性修复：空闲 lane 首字节不再套 60 秒超时、lane 等待放宽至 135 秒、磁盘预检去掉单文件最大文件预留、已发布文件不因尾块错误回删、发布前按 manifest 做 SHA-256 校验（源自上游 v2.4.3～v2.5.0；`features/mishare/receive.rs`）
- 接收端尾部稳定性修复：全部文件落盘并校验后，尾部 `end_receive` / 残留 lane 数据 / `TAG_COMPLETE` / 完成响应异常降级为告警日志；空闲 TCP lane 在帧间收到连接重置/中止/断开时静默退出该 lane（G-M1、G-M3，源自上游 v2.5.1；`features/mishare/receive.rs`）
- 发送端 MiExpress 多 TCP lane 并发建连（`JoinSet`，配合现有 `TCP_NODELAY` 与 4 MiB 收发缓冲；源自上游 v2.5.1；`features/mishare/express.rs`）
- 主机入站明文 `PeerPortRequest` 兼容部分 HyperOS 机型把 `full` 填成对端自身非零 ID（Issue #20，源自上游 v2.6.0；`session/actor/data.rs`）：校验帧类型、认证后、入站方向、非 `NETWORKING`/`CAMERA_METADATA`、`kind == 2` 与 32 字节 key，不再要求 `full` 匹配本地 `expected_full`
- 局域网建连遇到地址暂不可用（`AddrNotAvailable` / Windows 10049～10051）时按 50/100/200ms 最多重试 3 次（源自上游 v2.6.1；`transport/link.rs`）
- 接收端首条合规 TCP lane 就绪即返回并继续接收请求，其余最多 8 条 lane 并行建立；等待用户确认时额外 lane 保留 135 秒，确认后重置建连窗口，所有 reader 退出时释放接收端（源自上游 v2.6.1～v2.7.0；`features/mishare/receive.rs`）

## 后续可单独评估的上游修复（仅候选，未自动合并）

- 发送端 `ChannelCloseGuard` / 数据 socket 异常清理
- `net_bypass::interface_index_for_ipv4` 缓冲区不足重试
- 账号登录/账号目录事务与并发安全修复（`identity/account.rs`）
- 其他仅涉及纯局域网 KCP 稳定性与安全性的单点修复

合并任何候选前，请先确认它与 NiuDrop 当前精简后的纯局域网结构兼容。