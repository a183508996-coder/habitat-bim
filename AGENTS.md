# 使用筑图 · Habitat BIM

收到 CAD、建筑底模、设备模型或布置任务时，先读 [AI 调用指南](docs/AI.md)。Windows 便携版的程序是 `habitat-bim.exe`，源码构建的程序位于 `target/release/habitat-bim.exe`。运行 `--version` 和 `--help` 确认当前版本和命令。

1. 新图纸先识别格式和单位。用 `inspect` 读取 DXF 图层和实体，随后按图框、轴网和层号建立导入配置。DWG 使用本机 AutoCAD 或天正转换入口。
2. 使用新的输出目录和项目文件，保留输入图纸和项目。图纸缺层高时用 3.3 m，保留平面坐标并在交付中列出采用的假定值。转角有圆弧幕墙时核对弧线和两端接缝。
3. 布置设备或管道时先读取 `layout.schema.json`，核对楼层 ID、坐标系、模型原点和设备接口。按原图或用户提供的路径布置，保留原项目中任务需要的布置对象。
4. 用 `validate` 检查项目，再运行 `build`。结合 `scene.json` 的楼层、构件、复核提示和预览检查结果。交付项目 JSON、`index.html` 和 `building.glb`，说明仍需复核的部位。
5. 连续直墙由程序按共线、墙厚和上下标高合并。检查 `source_walls` 可追溯原墙段，检查门窗的 `host` 和 `source_host` 可复核合并后的宿主和原宿主。
6. 多层项目必须使用共名轴网对齐。缺轴网或残差超限时停止，不要虚构控制点。世界坐标由构建器统一设定。交给其他 AI 时用 `save-process` 保存完整目录；制作外立面按 [外立面制作与 AI 交接](docs/facade-workflow.md) 执行。

运行源码改动的验证命令。

```powershell
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```
