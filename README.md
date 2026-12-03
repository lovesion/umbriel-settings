# umbriel-settings

[umbriel](https://github.com/noctalia-dev/umbriel)（Wayland 合成器）的设置程序，有两个界面，共用同一套配置读写逻辑：

- `umbriel-settings`：图形界面，Rust + gtk4-rs + libadwaita；
- `umbriel-settings-tui`：终端界面，Rust + ratatui。

覆盖 umbriel 的全部 486 个配置项，中英文界面。怎么使用见 [docs/试用说明.md](docs/试用说明.md)。

## 安装

Arch / CachyOS 两个包各管一个界面，可以只装一个：

| 包 | 内容 | 依赖 |
| --- | --- | --- |
| `umbriel-settings` | GTK4 图形界面，含启动器入口和图标 | `gtk4` `libadwaita` |
| `umbriel-settings-tui` | 终端界面，全键盘操作 | `glibc` |

来自自建源（已 GPG 签名，不是官方 AUR）：

```bash
curl -O https://aur.mismiaow.icu/mismiaow.gpg
sudo pacman-key --add mismiaow.gpg
sudo pacman-key --lsign-key F22055A5A2C852DF
```

```ini
# /etc/pacman.conf
[mismiaow]
SigLevel = Required DatabaseOptional
Server = https://aur.mismiaow.icu/x86_64
```

```bash
sudo pacman -Sy
sudo pacman -S umbriel-settings        # 图形界面
sudo pacman -S umbriel-settings-tui    # 终端界面，不装 GTK
```

也可以用下面的 `PKGBUILD` 自己编。

## 编译

需要 Rust 1.88 以上。图形版另需 GTK ≥ 4.14、libadwaita ≥ 1.5 的开发文件，终端版不需要。

```bash
# Arch / CachyOS
sudo pacman -S --needed rust gtk4 libadwaita
# Ubuntu 24.04 及以上（Rust 用 rustup 装，apt 里的太旧）
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev
```

```bash
cargo build --release                          # 两个版本
cargo build --release -p umbriel-settings-tui  # 只编终端版
```

程序在 `target/release/`。

## 运行参数

两个版本通用：

| 参数 | 作用 |
|---|---|
| `-c 路径` | 打开指定的配置文件（默认 `~/.config/umbriel/config.toml`） |
| `--lang en` / `--lang zh_CN` | 指定界面语言（默认跟随系统，或用上次在程序里选的） |
| `--self-test` | 像用户一样操作界面，改一批设置并保存，逐项检查写进文件的结果。会真的保存，只在配置副本上用 |

图形版另有 `--screenshot 目录`（把每一页截成 PNG），终端版另有 `--dump 目录`（把每一页和弹窗渲染成文本）。

## 目录结构

```
crates/config-core/   配置读写核心，与界面无关
  provenance.rs         按 umbriel 的合并规则解析 include 链，算出每个配置项最终由哪个文件决定
  edit.rs               保留注释和排版的原位修改（toml_edit）
  session.rs            一次编辑会话：所有文件的内存副本、改动、撤销
  commit.rs             保存：写临时副本 → umbriel config validate → .bak 备份 → 原子替换
  backend.rs            调用 umbriel 命令行（config schema / validate / get / set、outputs）
  schema.rs             选项列表和路径模板（output.<name>、window_rule[] 等）
crates/model/         两个界面共用的部分：翻译、页面布局、当前值、快捷键模型、值的解析
crates/app/           图形界面
crates/tui/           终端界面
data/schema-snapshot.json  内置选项列表（找不到 umbriel 时使用）；可用 `umbriel config schema --json` 生成
data/actions.json          快捷键可用的动作及说明
data/ui-meta.toml          每个配置项在哪一页、哪一组，叫什么、说明是什么（英文原文）
po/zh_CN.po                配置项名称、说明和动作说明的中文翻译
po/app-zh_CN.po            界面文字的中文翻译
testdata/demo/             测试用配置（umbriel 示例配置 + 一个 include 文件）
scripts/wsl-test.sh        完整检查：编译两个版本、两种语言全部页面导出、两个自测；结果在 wsl-test-results/
scripts/make-bundle.sh     打包：编好的程序包和源码包，放在 dist/
```

## 怎么改

- **改某个设置项的名称、说明、所在页面或分组**：改 `data/ui-meta.toml`。名称和说明写英文，再在 `po/zh_CN.po` 里加中文。
- **改界面文字**：代码里用 `tr("英文")` / `trf("带 {} 的英文", &[参数])`，然后在 `po/app-zh_CN.po` 里加对应的中文。
- **umbriel 新增了配置项**：用 `umbriel config schema --json > data/schema-snapshot.json` 更新内置列表，再把新项加进 `data/ui-meta.toml`。程序运行时如果找得到 umbriel，会直接读它的实时列表。
- 两个界面都只通过 `crates/model` 和 `config-core` 读写配置，读写规则改一处，两边一起生效。

## 测试

```bash
cargo test --workspace     # 单元测试和集成测试
bash scripts/wsl-test.sh   # 完整检查（需要图形环境才能跑图形版那部分）
```

测试里有两条约束会挡住遗漏：选项列表里的每个配置项都必须在 `ui-meta.toml` 里有位置；两个界面里显示的每句话都必须有中文翻译。

程序自己的偏好（界面语言）存在 `~/.config/umbriel-settings/settings.toml`，两个版本共用。
