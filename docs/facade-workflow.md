# 筑图外立面制作与 AI 交接

这份手册适用于已经有 CAD 平面、立面图或现场照片的建筑。输入源文件保留原样。输出使用独立项目目录，保存可继续编辑的 `project.json`、`assets/` 和三维导出文件。

## 1. 先确定平面与标高

- 用平面图确定楼板边线、外墙定位线、门窗洞口、幕墙转角和圆弧。立面图提供窗台、窗顶、板带、女儿墙和雨棚标高，剖面图提供进退和出挑尺寸。
- 按每层的 CAD 单位和图层读取图纸。天正多图框可使用 `tools/prepare_t3.py`，每层给出毫米坐标 `bounds`。若无法识别轴网，在每层填写至少两个与基准层同名的实测轴网交点 `anchors`，单位为米。轴网不全时记录缺少的轴号并暂停叠层。不要从照片或几何质心推定轴网。
- 所有楼层按轴网进行刚性平移和旋转。按项目 `grid_tolerance` 验收，缺省 0.035 m，超差先查轴号、单位与楼层来源。标高按图纸输入，缺层高可以先用 3.3 m 并在交付时标明。程序以首个含墙层第一面墙的定位线起点和墙底为世界零点，整栋一起平移。

## 2. 恢复已存在的围护几何

普通 DXF 可将外墙、幕墙、楼板和板洞分别放在 `BIM-EXTERIOR-WALL`、`BIM-CURTAIN`、`BIM-SLAB`、`BIM-SLAB-HOLE`，也可用导入清单的 `layers` 映射。幕墙的 DXF `ARC` 保留圆心和扫角。天正图纸可用 `tools/prepare_envelope.py` 按楼层补建围护。规则文件的 `levels` 按层 ID 键入，每层写毫米坐标 `bounds`，`plates` 和 `holes` 填可核实的闭合多段线句柄。既有楼板已经核对时，可用 `--curtains-only` 只更新幕墙。

```powershell
$bim = '.\habitat-bim.exe'
& $bim import .\examples\facade-drawings.json .\out\facade-base.json
& $bim validate .\out\facade-base.json
& $bim save-process .\out\facade-base.json .\out\facade-working
```

多图框且已有轴网处理结果时，可按项目情况运行下面的程序。`sheets.json` 和 `envelope.json` 需要分析实际图框后编写。

```powershell
uv run .\tools\prepare_t3.py .\input\export.dxf .\input\sheets.json .\out\survey.json
uv run .\tools\prepare_envelope.py .\input\export.dxf .\out\survey.json .\input\envelope.json .\out\facade-base.json
```

核对各层外边界、板洞和窗洞。围护外侧判断优先看楼板多边形和图纸方向，内院的幕墙也有自己的朝外方向。直墙分段和丁字连接交给筑图处理，避免手工把独立隔墙合并到主墙。窗和门使用实际墙洞与族文件，洞口位置、尺寸和门扇数保持可追溯。

## 3. 按参考立面做板带、玻璃和分格

在保存的 `project.json` 中编辑对应楼层的 `curtain_walls`。圆弧的 `a`、`b`、`arc.center` 和 `arc.sweep` 沿 CAD 保留，扫角为带符号的弧度，逆时针为正。下面以 2.8 m 半径的四分之一圆为例。项目编辑采用模型原始图纸坐标，最终世界原点由程序统一处理。

```json
{
  "id": "FACADE-CORNER-01",
  "a": [2.8, 0.0],
  "b": [0.0, 2.8],
  "arc": { "center": [0.0, 0.0], "sweep": 1.5707963267948966 },
  "sill": 0.64,
  "panel_width": 1.13,
  "finish": { "head_band": 0.4, "exterior_side": -1 },
  "source": "CAD 圆弧和现场照片，板带高度暂估"
}
```

`sill` 是底部板带高度，`head_band` 是顶部板带高度，`panel_width` 是目标分格宽度，单位为米。沿幕墙从 `a` 朝 `b` 看，左侧为 `1`，右侧为 `-1`。照片里的浅灰板带、蓝灰玻璃和深色边框采用同一个幕墙轨迹生成，检查相邻直段和圆弧两端是否贴合，以及同一条横带是否跨窗分格连续。普通层约 0.64 m 底带、0.40 m 顶带和 1.13 m 分格是先前照片方案的估算示例，应按实际图纸改值。仅凭照片无法确定的入口、女儿墙和板缝尺寸，标为待核。

## 4. 校验和交接

```powershell
& $bim validate .\out\facade-working\project.json
& $bim build .\out\facade-working\project.json .\out\facade-exports
& $bim view .\out\facade-working\project.json 0 --open
```

- 检查 `scene.json` 的轴网残差、世界零点偏移、楼层高差和幕墙参数。在外观、对应立面方向、平面和摄像机剪切视图逐层核对。用摄像机剪切只改变检查视图，完整 GLB 保留围护结构。
- Blender 可导入 GLB 进行灯光、镜头和材质表现。尺寸和构件关系回到 `project.json` 修改，再重新构建，让下一个 AI 能继续编辑。
- 在工作台点击「保存过程项目」，或调用 `save-process`。交接时复制整个目录，保留 `project.json` 和 `assets/`。另附需要继续工作的原 CAD、立面图、照片和核对清单。过程项目包含引用的建模资产和 CAD 参考线，原始测绘文件由交付方另外提供。

AI 可以从 `project.json` 修改板带、分格或族引用，先 `validate`，再 `build`，用新的过程目录交还。通用命令和数据格式见 [AI 调用指南](AI.md)。
