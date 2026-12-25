# AI 调用指南

支持终端的 AI 可以直接调用 `habitat-bim.exe`。给 AI 软件目录、任务文件路径和可写的输出目录。只支持对话的 AI 可以根据下列契约生成导入清单和布置 JSON，再交给本机命令执行。

## 可以直接发给 AI 的提示词

> 请先读筑图软件目录里的 AGENTS.md、docs/AI.md 和相关 Schema，再在终端运行 habitat-bim.exe --help。输入和输出路径如下。请保留原文件，先检查 CAD 单位、图层、楼层和轴网。图纸缺层高时使用 3.3 米，保留平面尺寸。按实际图纸建模或布置设备与管道。运行 validate 和 build，核对构件统计和复核提示，最后交付项目 JSON、网页预览和 Blender 可导入的 GLB。

## 命令和输出

| 命令 | 输入和副作用 | 适合自动化读取的结果 |
| --- | --- | --- |
| `--version` / `--help` | 查看程序版本及用法 | 文本 |
| `inspect drawing.dxf` | 检查 ASCII DXF 中的单位、图层及实体分布 | 标准输出 JSON |
| `convert-dwg input.dwg output.dxf` | 使用本机 AutoCAD Core Console 转 ASCII DXF | DXF 文件及标准输出 JSON |
| `extract-tch input.dwg output.tch` | 使用本机 AutoCAD 与天正读取原生对象 | TCH 文件，标准输出为进度文本 |
| `import drawings.json project.json` | 按楼层清单读取 DXF 或 TCH | 项目 JSON 文件 |
| `layout-schema` | 输出内嵌布置 Schema | 标准输出 JSON |
| `layout-dxf project.json routing.dxf mapping.json layout.json` | 按映射识别设备和管线 | 布置 JSON 文件及设备、管道统计 JSON |
| `apply-layout project.json layout.json output.json` | 应用布置并写出新项目，也可直接以 GLB、glTF、OBJ、FBX 作为建筑底模 | 项目 JSON 文件及构件统计 JSON |
| `validate project.json` | 完整构建内存模型，校验对齐、几何和设备引用 | 构件统计 JSON，含 `name`、`levels`、`elements`、`warnings` |
| `build project.json output-directory` | 写出离线网页和模型文件 | `index.html`、`scene.json`、`building.glb`、`building.obj`、`building.mtl` |
| `save-process project.json process-directory` | 将可编辑项目和引用资产复制到新目录 | 标准输出 JSON 的 `project` 指向可重新打开的 `project.json` |
| `view project.json 0 --open` | 启动本机工作台并打开浏览器，端口 `0` 表示自动选端口，按 Ctrl+C 结束 | 控制台打印本机 URL |

用退出码判断命令成功，错误消息在标准错误。`build` 成功时仍可能有需要复核的识别提示，具体内容见 `scene.json` 中的 `warnings`。使用单独的输出目录可避免旧导出文件混入结果。相对资产路径按声明该资产的 JSON 文件所在目录解析。移动项目时需要保留它引用的 CAD、族库和网格资产。

## CAD 建模

下面可以在软件目录从零跑通双层建筑和设备布置。便携包使用 `$bim = '.\habitat-bim.exe'`。源码目录执行 `cargo build --locked --release` 后使用 `$bim = '.\target\release\habitat-bim.exe'`。

```powershell
$bim = '.\habitat-bim.exe'
& $bim inspect .\examples\floor-1.dxf
& $bim import .\examples\drawings.json .\out\demo-project.json
& $bim validate .\out\demo-project.json
& $bim build .\out\demo-project.json .\out\demo
```

实际任务用 [drawings.json](../examples/drawings.json) 作为导入清单模板。每一项对应一个楼层，`file` 相对于清单所在目录。标明 `id`、图纸文件、需要手动覆盖的层高 `height`、标高 `elevation` 和轴网对齐方式。下层改变层高时，显式标高仍以项目值为准。单位未写入 DXF 时，通过 `millimeters_per_unit` 补充每图纸单位对应的毫米数。`layers` 使用“图层名到构件角色”的映射。

- 默认角色覆盖墙中心线、双线墙、外墙、楼梯梯段、门窗、闭合楼板和板洞、柱、轴网及幕墙。详见 [README 的 CAD 说明](../README.md#cad-图纸)。
- 使用 `grid_layers` 指定图层与轴号，或填写至少两个共名 `anchors`。锚点使用米制图纸坐标。多层必须对齐，旧 `alignment: shared` 也需要轴网。对齐失败时检查轴号、基准点与坐标单位，再调整清单。
- 建模会合并同层、等厚、上下标高相同的连续共线直墙，并保留门窗洞口。检查 `scene.json` 的墙体 `info.source_walls` 可追溯原墙段，门窗的 `info.host` 指向合并后的墙，`info.source_host` 保存原宿主。GLB 中这些字段在构件的 `extras.parameters` 下。
- `BIM-CURTAIN` 支持平面 DXF `ARC`。项目里的 `curtain_walls[].arc` 记录 `center: [x, y]` 和有符号 `sweep`，单位分别是米和弧度。端点 `a`、`b` 必须在同一圆弧上。用 [facade-drawings.json](../examples/facade-drawings.json) 可复现 2.8 m、90° 的转角、两侧直幕墙与楼板。
- 幕墙可选用 `finish: { "head_band": 0.4, "exterior_side": -1 }` 生成分缝板带和蓝灰玻璃。`head_band` 是顶部板带高度，`sill` 是底部板带高度，`panel_width` 是目标分格宽度，单位为米。从 `a` 朝 `b` 看时，`exterior_side` 的 `1` 表示左侧，`-1` 表示右侧。尺寸以立面图为准，只有照片时记录估算值。
- 天正 DWG 可以用 `extract-tch` 提取，或先导出建筑平面 ASCII DXF。每层图纸独立时优先用普通导入清单。单个 DXF 有多张图框时，`tools/prepare_t3.py` 可以按每层 `bounds` 和 `block` 预处理。图框范围使用图纸毫米坐标，手动填写的共名轴网交点 `anchors` 使用米。每张图纸都需要重新确认图框范围和轴网。
- 已知楼板闭合多段线句柄或需恢复天正幕墙弧线时，可用 `tools/prepare_envelope.py`。其配置 `levels` 是以楼层 ID 为键的对象，各层含毫米坐标 `bounds: [xmin, ymin, xmax, ymax]`，可选 `plates` 与 `holes` 填闭合多段线句柄。可用 `--curtains-only` 基于现有楼板更新幕墙。

```powershell
uv run .\tools\prepare_t3.py .\input\export.dxf .\input\sheets.json .\out\survey.json
uv run .\tools\prepare_envelope.py .\input\export.dxf .\out\survey.json .\input\envelope.json .\out\project.json
```

`sheets.json` 是该图纸的配置，常用结构如下。程序按各层轴线匹配。若无法从图纸唯一识别轴网，在每层补上至少两个共名实测交点 `anchors`。绑定门窗族时，在导入清单或项目中提供 `family_library`。图纸标注缺失时保留模型的复核提示。

```json
{
  "name": "建筑项目",
  "default_storey_height": 3.3,
  "levels": [
    { "id": "F1", "label": "首层", "bounds": [0, 0, 60000, 45000] },
    { "id": "F2", "label": "二层", "bounds": [70000, 0, 130000, 45000] }
  ]
}
```

## 设备与管道布置

先读取 [layout.schema.json](../layout.schema.json) 和 [设备布置样例](../examples/equipment-layout.json)。用 `apply-layout` 写新项目时，传入完整的设备、管道布置。原项目保留的设备和管道也需带到新布置中。省略底模时，已有的建筑底模会随项目保留。

```powershell
& $bim layout-schema
& $bim apply-layout .\out\demo-project.json .\examples\equipment-layout.json .\out\equipment-project.json
& $bim validate .\out\equipment-project.json
& $bim build .\out\equipment-project.json .\out\equipment-demo
```

已有布置 DXF 时，按图块和管线图层建立映射，然后使用生成的布置文件。参考 [DXF 设备与管线映射](../examples/equipment-dxf-mapping.json)。

```powershell
& $bim layout-dxf .\out\demo-project.json .\examples\equipment-routing.dxf .\examples\equipment-dxf-mapping.json .\out\layout-from-cad.json
& $bim apply-layout .\out\demo-project.json .\out\layout-from-cad.json .\out\routing-project.json
```

用现有三维网格做底模时，`apply-layout` 的第一个参数可以是 `building.glb` 等网格文件。默认楼层 ID 为 `L1`。从 CAD 建好的项目用其实际楼层 ID，例如 `F1`。

- 模型坐标、设备接口和管径用米，旋转角用度。设备接口以网格原点为基准。`at` 的 Z 是相对该层标高的高度。平面定位默认使用工作台建筑坐标。若图纸给出原 CAD 坐标，设备可声明 `coordinate_space: "drawing"` 以应用该层的轴网变换。
- 管线端点可以引用 `equipment` 与 `port`。自由端点和 `via` 的 XY 是归零后的建筑坐标，Z 使用项目建筑标高。将预览世界 Z 加上 `scene.json` 的 `elevation_origin` 即得到输入 Z。软件在导出时统一平移整栋建筑。
- 点检 `scene.json` 的楼层、设备接口和连接端点。在预览中检查布置位置、穿墙及高程。检查输出后交付 JSON、网页、GLB 和需复核事项。

## 最短的交付清单

- 项目 JSON 和它引用的外部资产。
- `index.html` 离线预览，以及包含节点和构件属性的 `building.glb`。
- 对齐、层高、幕墙接缝、门窗族、设备接口和管线路径的复核结果及采用的假定值。

程序会把首个含墙层的第一面墙定位线起点和墙底设为世界原点。`scene.json` 的 `origin`、`elevation_origin` 和 GLB 的 `plan_origin_m`、`elevation_origin_m` 记录偏移。工作台的「摄像机剪切」按相机方向裁掉近端或远端，距离以当前视图中心为零。点击「保存过程项目」会额外保存当前楼层、摄像机和剪切设定。外立面从测绘到出模的完整步骤见 [外立面制作与 AI 交接](facade-workflow.md)。
