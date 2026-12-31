# vicerpf：类似 OpenIV 的 GTA VI RPF9 归档工具（中文说明）

> 本文是 [英文 README](README.md) 的中文翻译，对应 2026-12-24 的英文版（vicerpf 0.15.0）。如两者不一致，请以英文版为准。

[![Latest release](https://img.shields.io/github/v/release/0x000NULL/vicerpf?label=release)](https://github.com/0x000NULL/vicerpf/releases/latest) [![GitHub downloads](https://img.shields.io/github/downloads/0x000NULL/vicerpf/total?label=GitHub%20downloads)](https://github.com/0x000NULL/vicerpf/releases) [![License: MIT](https://img.shields.io/github/license/0x000NULL/vicerpf)](LICENSE)

![在 vicerpf 桌面窗口里做第一个模组：用 PNG 替换一张贴图，然后 Build and install](https://vicehook.com/vicerpf/screenshots/first-mod.gif)

| 3D 模型预览，可导出 glTF | 地图文件以 XML 打开，可直接编辑 |
|---|---|
| ![vicerpf 窗口中打开的 3D 模型](https://vicehook.com/vicerpf/screenshots/window-model.png) | ![vicerpf 窗口中以 XML 打开的地图文件](https://vicehook.com/vicerpf/screenshots/window-xml.png) |

项目页面、发布镜像和 RPF9 格式说明：**[vicehook.com/vicerpf](https://vicehook.com/vicerpf/)**

**同一作者的其他 GTA VI 工具：**

- [ViceHook](https://github.com/0x000NULL/vicehook)：GTA VI 故事模式的脚本钩子、.asi 插件加载器和 ViceMenu 内置菜单（修改器），适用于任意 Xbox 兼容层下的 Xbox Series 版。[项目页面](https://vicehook.com/)
- [GTA VI 存档编辑器](https://vicehook.com/save-editor/)：在浏览器中编辑 GTA VI 故事模式存档，无需安装（[源代码](https://github.com/0x000NULL/gta6-save-editor)，MIT）。
- 格式解析（英文）：[RPF9 归档](https://vicehook.com/vicerpf/FORMAT.txt.html)（也见 [docs/FORMAT.md](docs/FORMAT.md) 和博文 [Reverse-engineering GTA VI's RPF9 archive format](https://ethanaldrich.org/blog/rpf9-format)）、[NATIVES.txt](https://vicehook.com/NATIVES.txt.html)（GTA VI 的原生函数和脚本虚拟机）、[存档文件](https://vicehook.com/save-editor/FORMAT.txt.html)

一个类似 OpenIV 的工具，用于 GTA VI（Xbox Series 1.0.2.1）的 RPF9 归档：包括桌面窗口和命令行程序，可以提取、
搜索、挂载、转换和重新打包游戏文件。它解密归档的文件表和文件数据，解压缩，遍历嵌套归档，按名称显示条目，并写出
修改后的归档副本。

密钥和密码表在工具运行时从你自己的 `game_scarlett_master.exe` 读取（在归档上层目录中查找，或用 `--exe` 指定）。
本仓库中不包含任何来自游戏的内容。

## 下载地址

程序只从两个地方发布：[GitHub 上的 releases](https://github.com/0x000NULL/vicerpf/releases) 和
[vicehook.com/vicerpf/releases](https://vicehook.com/vicerpf/releases/) 上的镜像。两处都在
`SHA256SUMS` 里列出每个文件的 SHA-256。从其他地方拿到的副本不是我发布的。

写代码时还可以用 crates.io 上的 Rust crate `vicerpf-core` 和 PyPI 上的 Python 模块 `vicerpf`。

GitHub 上有几个仓库排在真正的 GTA VI 工具旁边，看起来像恶意软件：两个叫 OpenIV，一个自称 PC 移植版。它们链接到安装程序。不要运行。

## 安装别人做的模组

这一节写给想玩下载来的模组的人。你需要 Windows 和 Xbox Series 版 GTA VI（1.0.2.1），并且游戏已经能在你的启动器
（VIctory、larp、darner 或 VODKA）里运行。

1. 从 [releases](https://github.com/0x000NULL/vicerpf/releases) 下载 `vicerpf-v<version>-windows-x64.zip`。右键点击它，
   选择“全部解压缩”。打开得到的文件夹，再打开里面的那个文件夹。
2. 关闭游戏。双击 `vicerpf.exe`。它询问时，选择游戏文件夹，也就是包含 `game_scarlett_master.exe` 的文件夹。
   vicerpf 自己的窗口会打开。第一次启动时，它还会在后台构建文件名列表，在一台很快的电脑上大约用了 5 分钟，只有这一次。不用等它完成，但不要关闭窗口。
3. 点击 **Changes**。它问 “Which launcher do you play with?”（你用哪个启动器？）时，点击你的启动器。选择 VODKA 时，
   它会让你指定 `vodka.exe` 所在的文件夹。
4. 如果它警告模组加载器缺失，点击 **Download the mod loader**。游戏需要它才能打开模组。
5. 点击 **Install a mod...**，选择模组的 `.zip`。不要解压。也可以把 zip 拖放到窗口的任意位置。
6. 等到它说模组已安装。如果它说没有安装，同一行会写明原因和解决办法。这时你的游戏没有任何改变。
7. 像平常一样在启动器中启动游戏。

**为 GTA V 制作的模组：** 点击“Add a GTA V mod”，把模组拖放进去，再点击“Add to GTA VI”。它接受汽车、厢式车、摩托车、人物和操控数据。这个版本会拒绝大多数下载来的地图。并不是所有内容都能转换过来。[指南](https://vicehook.com/vicerpf/wiki/gta5-window.html)（英文）写明了哪些地方不同。

如果模组是为另一个游戏版本做的，窗口会先问你。点击 **Cancel**，去找这个模组的新版本。如果没有新版本，可以点击
**Install it anyway**，但游戏可能因此无法启动。

**删除模组：** 关闭游戏，点击 **Changes**，在 **Installed mods** 下点击该模组旁边的 **Uninstall**。以上操作都不会改动
你的游戏文件夹。模组只在启动器的 mods 文件夹里。

**游戏更新之后：** 先下载最新的 vicerpf。打开它，点击 **Changes**，再点击 **Redeploy all**。它会用更新后的游戏重新生成你的模组。
如果游戏启动时仍然停止，就逐个卸载模组，直到游戏能运行。最后卸载的那个模组需要作者发布新版本。

如果更新后的游戏在新文件夹里，而旧文件夹还在，vicerpf 仍会打开旧的。关闭 vicerpf，删除
`%LOCALAPPDATA%\vicerpf\gui-folder.txt`，再启动它。它会重新询问文件夹。

如果模组页面说它需要 ViceHook，或者下载的是 `.asi` 或 `.lua` 文件，那它不是给 vicerpf 用的。请按模组页面上的步骤操作。

### 用命令行完成同样的操作

打开 vicerpf 文件夹，点击地址栏，输入 `cmd` 并按回车。把下面的文件夹换成你自己的。最后一个是启动器的 mods 文件夹：

| 启动器 | mods 文件夹 |
|---|---|
| VIctory | `%LOCALAPPDATA%\victory\mods`；如果设置了 `VICTORY_HOME`，则是 `%VICTORY_HOME%\mods` |
| larp | `%LOCALAPPDATA%\larp\mods` |
| darner | `%LOCALAPPDATA%\darner\mods`。如果设置了 `DARNER_HOME`，vicerpf 0.18.0 及更早版本请加上 `--mods "%LOCALAPPDATA%\darner\mods"`，之后的版本不需要。如果 `darner.exe` 就在 `DARNER_HOME` 文件夹里或它的下一级文件夹里，darner 会从 `DARNER_HOME\mods` 加载模组，不用加 `--mods` |
| VODKA | `vodka.exe` 旁边的 `mods` 文件夹 |

这里的命令用于 `cmd` 窗口。PowerShell 不会替换 `%LOCALAPPDATA%`，vicerpf 0.18.0 及更早版本会新建一个就叫这个名字的文件夹，之后的版本会停下并给出提示。在 PowerShell
里请改用 `$env:LOCALAPPDATA` 和 `$env:USERPROFILE`，例如 `--mods "$env:LOCALAPPDATA\darner\mods"`。

模组加载器只需下载一次，然后安装模组。`--yes` 表示不询问，直接下载加载器：

```
vicerpf mod loader --yes --mods "%LOCALAPPDATA%\larp\mods"
vicerpf mod install "D:\Games\GTA6" "%USERPROFILE%\Downloads\some-mod.zip" --mods "%LOCALAPPDATA%\larp\mods"
```

下面三条命令依次列出你的模组、按列表中的名称删除一个，以及在游戏更新后重新生成全部模组：

```
vicerpf mod list --mods "%LOCALAPPDATA%\larp\mods"
vicerpf mod uninstall "D:\Games\GTA6" "Some mod" --mods "%LOCALAPPDATA%\larp\mods"
vicerpf mod redeploy "D:\Games\GTA6" --mods "%LOCALAPPDATA%\larp\mods"
```

## 做出第一个模组

适用于在 Windows 上通过任意 Xbox 兼容层（VIctory、darner、larp 及其分支）运行的 Xbox Series 版 GTA VI（1.0.2.1）。

1. 从 [releases](https://github.com/0x000NULL/vicerpf/releases) 下载 `vicerpf-v<version>-windows-x64.zip`，
   解压到任意位置。
2. 双击 `vicerpf.exe`。按提示选择游戏文件夹（包含 `game_scarlett_master.exe` 的文件夹）；它会被记住。第一次启动
   还会在后台构建一次名称列表（在一台很快的电脑上大约用了 5 分钟），这样条目会按名称显示。不用等它完成。
3. 在窗口中点击 **Changes**，选择你使用的启动器：VIctory、larp、darner 或 VODKA。选择 VODKA 时，它会让你指定 `vodka.exe`
   所在的文件夹。它会记住你的选择。如果它随后警告模组加载器缺失，点击 **Download the mod loader**（下载加载器并校验）：mods 文件夹中没有
   `vicerpf_mods.dll` 时，游戏不会使用你的模组。
4. 在搜索框中输入 `pausemenu_textures`，打开这个纹理字典。点击某个纹理的 **PNG** 把它保存下来。
5. 修改这个 PNG（保持尺寸不变），然后把它拖放到该纹理的图片上。**Changes** 现在显示 1。
6. 在 Changes 面板中为模组命名，然后点击 **Build and install**。它会被放进你所选启动器的 mods 文件夹。
   要换成另一个启动器，点击 **Installed mods** 下的 **Change**。
7. 像平常一样在你的兼容层下启动游戏并打开暂停菜单：菜单第一页的图标来自这个字典，所以你修改过的图标会显示在那里。

要撤销，在 Changes 面板中点击该模组旁边的 **Uninstall**。文本（某个表的标签）、声音（WAV、Ogg、FLAC 或 MP3 文件）和其他条目也用同样的方法替换，`new_<名称>.wav` 则往声音包里加一个新声音（`.patch.json` 文件只改条目的一部分，所以两个模组可以往同一个列表里各加一项；ragetools、LML 和 forge9 的包也能这样安装）：
[Desktop app](docs/REFERENCE.md#desktop-app) 和 [Mods](docs/REFERENCE.md#mods)（英文）说明了每种条目接受什么。

## 用法

```
vicerpf names build D:\Games\GTA6     # once: collect names from your copy (about 9 min on a fast PC)
vicerpf names stats D:\Games\GTA6     # how many entries of each archive have a name
vicerpf names stats D:\Games\GTA6 --unnamed   # archives and entry types by unnamed entries

vicerpf info  common.rpf
vicerpf ls    levels.rpf -r -l              # -r: inside nested archives, -l: sizes and storage
vicerpf cat   common.rpf/data/version.txt
vicerpf cat   --raw appdata0.rpf/092df78629f7833a   # stored bytes, undecoded; unnamed entries by hash
vicerpf extract data.rpf -o out -r          # -r: nested archives' contents instead of the .rpf files
vicerpf extract common.rpf -p "*.meta"
vicerpf find  D:\Games\GTA6 "*picador*"
vicerpf verify D:\Games\GTA6        # signatures, layout, names; --data decodes everything, --deep reads it
```

上面各命令的作用：`names build` 从你的游戏副本收集名称（只需一次，在很快的电脑上约 9 分钟）；`names stats` 显示每个归档有多少
条目已命名（`--unnamed` 按未命名条目列出归档和条目类型）；`info` 显示归档信息；`ls` 列出条目（`-r` 进入嵌套归档，
`-l` 显示大小和存储方式）；`cat` 输出一个条目（`--raw` 输出未解码的存储字节，未命名条目按哈希指定）；`extract`
提取条目（`-r` 提取嵌套归档的内容而不是 .rpf 文件本身，`-p` 按模式筛选）；`find` 在整个游戏文件夹中查找；`verify`
检查签名、布局和名称（`--data` 解码全部内容，`--deep` 读取全部内容）。

路径先指定磁盘上的归档，然后是其中的条目，可以穿过嵌套归档：
`levels.rpf/levels/americas/vehicles/vehicles_cars_sedan.rpf/stanierg2_roofext_taxi_cv_01.zft`。
路径中最短的、是文件的前导部分就是归档，因此系统接受的任何形式都可以（驱动器、相对于当前目录的文件夹、
`/home/...`、`\\server\share\...`、`\\?\H:\...`）。提取的条目会放到输出文件夹下各自的路径中。

其余内容都在 [docs/REFERENCE.md](docs/REFERENCE.md)（英文）：[Names](docs/REFERENCE.md#names)、[Browse](docs/REFERENCE.md#browse)、[In the browser](docs/REFERENCE.md#in-the-browser)、[Desktop app](docs/REFERENCE.md#desktop-app)、[Convert](docs/REFERENCE.md#convert)、[Plugins](docs/REFERENCE.md#plugins)、[Mount](docs/REFERENCE.md#mount)、[Search and compare](docs/REFERENCE.md#search-and-compare)、[Scripting and AI agents](docs/REFERENCE.md#scripting-and-ai-agents)、[Writing](docs/REFERENCE.md#writing)、[Mods](docs/REFERENCE.md#mods)、[Verify](docs/REFERENCE.md#verify)、[Performance](docs/REFERENCE.md#performance)、[Testing](docs/REFERENCE.md#testing)、[Limits](docs/REFERENCE.md#limits)。
想为用户安装 vicerpf 模组的启动器和模组网站请看 [docs/LAUNCHERS.md](docs/LAUNCHERS.md)（英文）。调用 vicerpf 的程序（退出代码、错误、JSON）请看
[docs/TOOLS.md](docs/TOOLS.md)（英文）。计划见 [ROADMAP.md](ROADMAP.md)（英文）。

限制摘要：在 Xbox Series 1.0.2.1 上测试过；PS5 01.002.001 也能读取（归档和贴图），但 PS5 的模组没有试过；游戏只能通过模组加载器接受重建的归档，而加载器
会关闭游戏的签名检查（每个条目大小不变的模组会原位写入，签名检查保持开启）；模型从 glTF 写回时只能保持相同的三角形；动画片段写回时须保持相同的骨骼和帧数。完整列表见 [Limits](docs/REFERENCE.md#limits)（英文）。

## 开发者部分（摘要）

- [Library and Python](README.md#library-and-python)：`core/` 是 `vicerpf-core` crate，提供除命令行之外的全部功能
  （打开、解码、命名、验证、重建），供其他工具在其上构建；`py/` 是基于它的 Python 模块（用
  `pip install vicerpf` 安装，或用 `maturin build --release -m py/Cargo.toml` 自己构建）。英文版有 Rust 和 Python 的示例代码。
- [Build](README.md#build)：用 `cargo build --release` 构建。格式说明在 [docs/FORMAT.md](docs/FORMAT.md)（英文），
  包括每种条目类型、其处理程序在游戏中的地址，以及 `convert` 读取的格式；`tools/rpfdump` 是用来导出解密后文件表、
  以确认格式的一次性 VIctory 模组。

## 帮助

在 [Discord 服务器](https://discord.gg/JMUHz5CDF3) 提问。如果你确定是程序错误，请提交
[issue](https://github.com/0x000NULL/vicerpf/issues)。模组加载器的问题请附上 `mods\vicerpf_mods.log`。

## 这个项目是怎么做的

大部分代码由 AI 编程代理编写。我定目标和规则，自己写一部分代码，并审查其余部分。每个版本发布前我都会在游戏里测试。
