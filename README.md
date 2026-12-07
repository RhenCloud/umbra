# Umbra

Umbriel 合成器的状态驱动插件守护进程。架构借鉴 [piri](../piri)，通过 Umbriel 的 IPC 事件流驱动插件系统。

## 插件

| 插件 | 说明 |
|---|---|
| **fcitx5** | 窗口焦点变化时按规则自动切换输入法模式（中英） |
| **sleepy** | 焦点窗口/MPRIS 媒体状态上报到 Sleepy 服务端 |

> Umbriel 原生已覆盖 scratchpads / window rule / sticky 等功能，无需在 umbra 中重复实现。

## 工作原理

Umbriel IPC（`$XDG_RUNTIME_DIR/umbriel-*.sock`）是换行分隔 JSON 协议。
umbra 订阅 `windows`/`workspaces` 事件流（**全量快照**），通过快照 diff
归一化出语义事件（当前为 `FocusChanged`），分发给各插件。

```
umbriel ──快照流──> EventNormalizer ──UmbraEvent──> PluginManager (actor)
                                                      ├─ fcitx5 → fcitx5-remote
                                                      └─ sleepy → HTTPS / MPRIS
```

- 单连接订阅，断线 1s 自动重连
- 配置热重载：文件 watcher + 300ms 防抖，无需重启
- 无 IPC socket / CLI 客户端（插件均为被动响应型）

## 安装

### Nix

```bash
nix profile install /path/to/umbra
# 或
nix build .
```

### Cargo

```bash
cargo install --path .
```

## 配置

`~/.config/umbriel/umbra.toml`（首次运行自动生成，含注释示例），参考
[config.example.toml](config.example.toml)。修改后自动热重载。

验证配置：

```bash
umbra validate-config
```

## 运行

```bash
umbra daemon          # 前台运行（配合 systemd）
umbra -d daemon       # debug 日志
```

### systemd user service

```ini
[Unit]
Description=umbra daemon
After=graphical-session.target
PartOf=graphical-session.target
ConditionEnvironment=XDG_CURRENT_DESKTOP=umbriel

[Service]
ExecStart=%h/.nix-profile/bin/umbra daemon
Restart=on-failure

[Install]
WantedBy=graphical-session.target
```

## 与 piri 的关系

| | piri | umbra |
|---|---|---|
| 目标合成器 | niri | Umbriel |
| 事件源 | niri 细粒度事件 | Umbriel 全量快照 + diff |
| 窗口 ID | u64 | hex string |
| IPC 客户端 | 有（插件需外部触发） | 无（v1 插件均被动） |

事件枚举预留了 `WindowOpened`/`WindowClosed`/`WorkspaceEmptied` 等变体，
后续可按需移植 empty / mark / swallow / singleton 等插件。
