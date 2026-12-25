# 筑图 · Habitat BIM

筑图把 CAD 平面、门窗族和设备布置生成可逐层查看的模型。Rust 负责轴网对齐、开洞、圆弧幕墙和楼板建模，以及 GLB、OBJ 导出。浏览器工作台支持三维查看、平面剖切、叠加 CAD 参考线和编辑层高。

## 下载和启动

下载最新版的 `habitat-bim-<版本>-windows-x64.zip`，解压到可写的文件夹。便携包自带程序与示例，查看示例和导出 GLB、OBJ 时只需要本机浏览器。[GitHub Releases](https://github.com/a183508996-coder/habitat-bim/releases/latest)

- 双击 `open-demo.cmd`，查看双层住宅样例。在 PowerShell 运行 `.\open-demo.cmd facade` 可查看圆弧幕墙与楼板样例。
- 双击 `open-project.cmd` 选择已有的筑图项目 JSON，也可以把该文件拖到 `open-project.cmd` 上。工作台在浏览器中打开，关闭命令窗口会停止本机工作台。
- 已导出的 `index.html` 可直接离线打开。编辑层高请在工作台使用「应用层高」，它会保存为独立的 `*.adjusted.json` 项目。图纸未给层高时默认 3.3 m。
- 在「外观」模式点选楼层会切换到该层的完整三维，底部显示当前可见的门和窗。已有项目可用新版重新运行 `build`，生成更新后的离线预览和模型。
- 三维和外观可用「摄像机剪切」调整显示深度。本地工作台的「保存过程项目」会保存当前视图、参数和引用资产。把整个过程目录交给其他 AI 即可继续编辑，也可以在命令行运行 `save-process project.json process-directory`。

命令行可在解压目录直接运行。

```powershell
.\habitat-bim.exe --version
.\habitat-bim.exe --help
.\habitat-bim.exe import .\examples\drawings.json .\out\demo-project.json
.\habitat-bim.exe validate .\out\demo-project.json
.\habitat-bim.exe build .\out\demo-project.json .\out\demo
.\habitat-bim.exe view .\out\demo-project.json 0 --open
```

## CAD 图纸

对 ASCII DXF 先运行 `inspect` 检查单位和图层，按 [drawings.json](examples/drawings.json) 声明楼层、图纸文件、层高、轴网与图层映射，再运行 `import`。楼层使用共名轴线或锚点对齐，支持平移和旋转。`validate` 会检查对齐结果和构件几何，详细复核项见导出的 `scene.json`。

多层项目缺少共名轴网或残差超限时会停止建模。软件以首个含墙层的第一面墙定位线起点和墙底为世界原点，保留楼层之间的相对位置与高差。

建模时自动合并同层、共线、墙厚和上下标高一致的连续直墙，丁字接头由横墙或原图墙边线确认连续。无洞口且两端平齐的墙用一个长方体，有门窗的合并墙保留原洞口。转角仍按墙边线接合。`scene.json` 和 GLB 的 `source_walls` 保存合并前的墙段编号。

| 默认 DXF 图层 | 建模角色 |
| --- | --- |
| `BIM-WALL` / `BIM-WALL-FACE` | 墙中心线 / 双线墙 |
| `BIM-EXTERIOR-WALL` | 外墙中心线 |
| `BIM-DOOR` / `BIM-WINDOW` | 门 / 窗 |
| `BIM-STAIR` / `BIM-COLUMN` | 梯段 / 柱 |
| `BIM-SLAB` / `BIM-SLAB-HOLE` | 闭合楼板轮廓 / 板洞 |
| `BIM-CURTAIN` | 直线和水平圆弧幕墙 |
| `BIM-GRID-轴号` | 有名轴线 |

幕墙的玻璃与窗框沿 CAD 弧线生成。选中圆弧幕墙可查看半径和扫角。普通项目可用 `layers` 把自有 CAD 图层映射到 `wall`、`wall_face`、`exterior_wall`、`door`、`window`、`stair`、`column`、`slab`、`slab_hole`、`curtain_wall`。`grid_layers` 用于绑定图层与轴号。

### AutoCAD 与天正图纸

```powershell
$env:HABITAT_ACCORECONSOLE = 'C:\path\to\accoreconsole.exe'
$env:HABITAT_ACAD = 'C:\path\to\acad.exe'
$env:HABITAT_TCH_PROFILE = 'TArch30V2'
.\habitat-bim.exe convert-dwg .\input.dwg .\out\input.dxf
.\habitat-bim.exe extract-tch .\input.dwg .\out\input.tch
```

DWG 转换需要本机 AutoCAD Core Console。天正原生对象提取还需要本机天正和相匹配的工作配置，当前已验证的是 AutoCAD 2023 和天正 `TArch30V2`。也可先在 CAD 中导出 ASCII DXF，再按图层导入。不同天正版本、代理对象和多图框图纸的识别范围取决于导出内容。多图框划分及楼板、幕墙辅助处理需要 `uv`，用法和配置示例见 [AI 调用指南](docs/AI.md#cad-建模)。

## 族文件、设备和导出

- 门窗族库通过 `family_library` 引用，支持 OBJ 和 FBX。门窗按图块、门窗表和族信息匹配，族网格会按洞口宽高调整并随宿主墙定位。OBJ 可用 `usemtl glass`、`usemtl door_leaf` 和 `usemtl door_hardware` 区分玻璃、门板与五金。示例见 [families.json](examples/families.json)。
- 设备或建筑底模支持 OBJ、FBX、GLB、glTF。读取 FBX、GLB、glTF 网格需要本机 Blender，可以用 `$env:HABITAT_BLENDER = 'C:\path\to\blender.exe'` 指定程序。设备接口以模型原点为基准，复制设备实例时会随其位置、朝向和楼层一起变换。
- 导出后在 Blender 中可导入 `building.glb` 以保留材质、楼层节点和构件属性。需要保留长方体的四边面时，导入 `building.obj` 并保留同目录的 `building.mtl`。导出以米为单位，OBJ 使用 Z 向上。
- 用 `apply-layout` 应用设备、管道和建筑底模布置。已有布置 DXF 时，用 `layout-dxf` 从图块和线段生成布置文件。管线沿指定端点和经过点生成，管径和路径以输入为准。[布置 Schema](layout.schema.json) · [设备管道样例](examples/equipment-layout.json)

## 让 AI 调用

把软件目录、图纸或模型路径，以及可写输出目录告诉有终端权限的 AI。让它读 `AGENTS.md` 和 `docs/AI.md`，用 CLI 执行导入、验证和导出。指南包含可直接复制的提示词、命令的输入输出，以及楼层、族文件和设备接口示例。[AI 调用指南](docs/AI.md)

外立面从 CAD 轴网、现场照片和立面尺寸到板带、玻璃及转角的制作步骤见 [外立面制作与 AI 交接](docs/facade-workflow.md)。

## 从源码构建和打包

使用支持 Rust 2024 和当前标准库的 Rust 工具链。本版在 Rust 1.100.1、Windows x64 验证。

```powershell
cargo build --locked --release
cargo test --locked
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\tools\package-windows.ps1
```

打包脚本需要 Rust 的 `x86_64-pc-windows-msvc` 目标、MSVC 工具链及用于编译程序图标的 Windows SDK。在 `dist` 生成 ZIP 与 SHA-256 校验文件。项目实例、用户图纸及本地导出目录留在本地。便携包附带第三方依赖许可。
