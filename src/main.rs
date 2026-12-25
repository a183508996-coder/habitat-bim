mod cad;
mod export;
mod mep;
mod mesh;
mod model;
mod process;
#[cfg(test)]
mod tests;
mod tianzheng;
mod view;
mod wall_join;

use anyhow::{Context, Result, bail, ensure};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const USAGE: &str = "Habitat BIM\n\
  habitat-bim --version\n\
  habitat-bim inspect drawing.dxf\n\
  habitat-bim convert-dwg input.dwg output.dxf [accoreconsole.exe]\n\
  habitat-bim extract-tch input.dwg output.tch [acad.exe]\n\
  habitat-bim import drawings.json project.json\n\
  habitat-bim apply-layout project.json|building.glb layout.json output-project.json\n\
  habitat-bim layout-dxf project.json routing.dxf mapping.json layout.json\n\
  habitat-bim layout-schema\n\
  habitat-bim validate project.json\n\
  habitat-bim build project.json output-directory\n\
  habitat-bim save-process project.json process-directory\n\
  habitat-bim view project.json [port] [--open]\n";

fn main() {
    if let Err(error) = run() {
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let command = args.first().and_then(|a| a.to_str()).unwrap_or("help");
    match (command, args.len()) {
        ("help" | "--help" | "-h", _) => print!("{USAGE}"),
        ("--version" | "-V", 1) => println!("habitat-bim {}", env!("CARGO_PKG_VERSION")),
        ("inspect", 2) => println!(
            "{}",
            serde_json::to_string_pretty(&cad::inspect(Path::new(&args[1]))?)?
        ),
        ("convert-dwg", 3..=4) => {
            convert_dwg(Path::new(&args[1]), Path::new(&args[2]), args.get(3))?
        }
        ("extract-tch", 3..=4) => {
            extract_tch(Path::new(&args[1]), Path::new(&args[2]), args.get(3))?
        }
        ("import", 3) => {
            let input = Path::new(&args[1]);
            let root = parent(input);
            let mut plan = cad::import(load(input)?, root)?;
            if let Some(lib) = &mut plan.family_library {
                *lib = fs::canonicalize(root.join(&*lib))
                    .context("找不到族库")?
                    .to_string_lossy()
                    .into_owned();
            }
            model::placements(&plan)?;
            write_json(Path::new(&args[2]), &plan)?;
            println!(
                "已导入 {} 层 → {}",
                plan.levels.len(),
                args[2].to_string_lossy()
            );
        }
        ("layout-schema", 1) => print!("{}", include_str!("../layout.schema.json")),
        ("layout-dxf", 5) => {
            let plan: model::Plan = load(Path::new(&args[1]))?;
            let rules = Path::new(&args[3]);
            let mut converted = cad::layout_from_dxf(Path::new(&args[2]), &plan, load(rules)?)?;
            converted.resolve_assets(parent(rules))?;
            write_json(Path::new(&args[4]), &converted)?;
            println!(
                "{}",
                serde_json::json!({"equipment":converted.equipment.len(),"pipes":converted.pipes.len()})
            );
        }
        ("apply-layout", 4) => {
            let input = Path::new(&args[1]);
            let definition = Path::new(&args[2]);
            let mut layout: mep::Layout = load(definition)?;
            let mut plan = if input
                .extension()
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case("json"))
            {
                let mut plan: model::Plan = load(input)?;
                if let Some(families) = &mut plan.family_library {
                    *families = absolute(parent(input), families)?;
                }
                plan
            } else {
                let mesh = absolute(Path::new("."), &input.to_string_lossy())?;
                mep::plan_for_mesh(input, mesh)
            };
            layout.resolve_assets(parent(definition))?;
            if layout.base_models.is_empty() {
                layout.base_models = std::mem::take(&mut plan.layout.base_models);
                for asset in &mut layout.base_models {
                    asset.mesh = absolute(parent(input), &asset.mesh)?;
                }
            }
            plan.layout = layout;
            let scene = mesh::build(&plan, parent(Path::new(&args[3])))?;
            write_json(Path::new(&args[3]), &plan)?;
            println!("{}", model_summary(&scene));
        }
        ("validate", 2) => {
            let input = Path::new(&args[1]);
            let scene = mesh::build(&load(input)?, parent(input))?;
            println!("{}", model_summary(&scene));
        }
        ("save-process", 3) => {
            let input = Path::new(&args[1]);
            let path = process::save(&load(input)?, parent(input), Path::new(&args[2]), None)?;
            println!("{}", serde_json::json!({"project": path}));
        }
        ("build", 3) => {
            let input = Path::new(&args[1]);
            let scene = mesh::build(&load(input)?, parent(input))?;
            let output = Path::new(&args[2]);
            fs::create_dir_all(output)?;
            let (obj, mtl) = export::obj(&scene, Some("building.mtl"));
            fs::write(output.join("building.glb"), export::glb(&scene)?)?;
            fs::write(output.join("building.obj"), obj)?;
            fs::write(output.join("building.mtl"), mtl)?;
            write_json(&output.join("scene.json"), &scene)?;
            fs::write(output.join("index.html"), view::offline(&scene)?)?;
            println!(
                "{} 层 · {} 个构件 · {} 条复核提示 → {}",
                scene.levels.len(),
                scene.elements.len(),
                scene.warnings.len(),
                output.display()
            );
        }
        ("view", 2..=4) => {
            ensure!(args.get(3).is_none_or(|arg| arg == "--open"), "{USAGE}");
            let port: u16 = args
                .get(2)
                .map_or("8765", |a| a.to_str().unwrap_or(""))
                .parse()
                .context("端口号无效")?;
            view::serve(Path::new(&args[1]), port, args.get(3).is_some())?;
        }
        _ => bail!("{USAGE}"),
    }
    Ok(())
}

pub(crate) fn load<T: DeserializeOwned>(file: &Path) -> Result<T> {
    let data = fs::read(file).with_context(|| format!("读取 {}", file.display()))?;
    serde_json::from_slice(data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&data))
        .with_context(|| format!("解析 {}", file.display()))
}

fn absolute(root: &Path, file: &str) -> Result<String> {
    fs::canonicalize(root.join(file))
        .with_context(|| format!("找不到 {file}"))
        .map(|p| p.to_string_lossy().into_owned())
}

fn model_summary(scene: &mesh::Scene) -> serde_json::Value {
    let mut kinds = std::collections::BTreeMap::new();
    for element in &scene.elements {
        *kinds.entry(&element.kind).or_insert(0) += 1;
    }
    let grid_residuals: std::collections::BTreeMap<_, _> = scene
        .levels
        .iter()
        .map(|level| (&level.id, level.grid_error))
        .collect();
    serde_json::json!({"name":scene.name,"levels":scene.levels.len(),"elements":kinds,"warnings":scene.warnings.len(),
        "world_origin_in_project_m":[scene.origin[0],scene.origin[1],scene.elevation_origin], "grid_residuals_m":grid_residuals})
}

pub(crate) fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

pub(crate) fn write_json(path: &Path, data: &impl Serialize) -> Result<()> {
    fs::create_dir_all(parent(path))?;
    let temp = parent(path).join(format!(".habitat-{}-{}.tmp", std::process::id(), nonce()));
    let mut payload = serde_json::to_vec_pretty(data)?;
    payload.push(b'\n');
    fs::write(&temp, payload)?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error).with_context(|| format!("保存 {}", path.display()));
    }
    Ok(())
}

fn nonce() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        for name in [
            "input.dwg",
            "input.dwl",
            "input.dwl2",
            "convert.scr",
            "plan.dxf",
            "console.log",
            "extract.lsp",
            "plan.tch",
            "family.py",
            "family.obj",
        ] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn convert_dwg(input: &Path, output: &Path, exe: Option<&OsString>) -> Result<()> {
    ensure!(!output.exists(), "输出文件已存在：{}", output.display());
    let program = exe
        .map(PathBuf::from)
        .or_else(|| env::var_os("HABITAT_ACCORECONSOLE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("C:/Autodesk/AutoCAD 2023/accoreconsole.exe"));
    ensure!(
        program.is_file(),
        "找不到 AutoCAD Core Console：{}",
        program.display()
    );
    let temp =
        Scratch(env::temp_dir().join(format!("habitat-cad-{}-{}", std::process::id(), nonce())));
    fs::create_dir(&temp.0)?;
    let drawing = temp.0.join("input.dwg");
    fs::copy(input, &drawing).with_context(|| format!("复制 {}", input.display()))?;
    let script = temp.0.join("convert.scr");
    let generated = temp.0.join("plan.dxf");
    fs::write(
        &script,
        format!(
            "FILEDIA\r\n0\r\n_DXFOUT\r\n\"{}\"\r\n16\r\n_.QUIT\r\n_N\r\n",
            generated.display()
        ),
    )?;
    let log = fs::File::create(temp.0.join("console.log"))?;
    let mut command = Command::new(program);
    command
        .current_dir(&temp.0)
        .arg("/i")
        .arg(drawing)
        .arg("/s")
        .arg(script)
        .args(["/readonly"])
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn()?;
    let deadline = Instant::now() + Duration::from_secs(75);
    let data = loop {
        if let Ok(data) = fs::read(&generated)
            && data
                .iter()
                .rev()
                .copied()
                .skip_while(u8::is_ascii_whitespace)
                .take(3)
                .eq(b"FOE".iter().copied())
        {
            let _ = child.kill();
            let _ = child.wait();
            break data;
        }
        if child.try_wait()?.is_some() || Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("AutoCAD 未生成完整的 ASCII DXF。请检查图纸版本、授权和 Core Console");
        }
        thread::sleep(Duration::from_millis(300));
    };
    fs::create_dir_all(parent(output))?;
    fs::write(output, data)?;
    let inv = cad::inspect(output)?;
    println!("{}", serde_json::to_string_pretty(&inv)?);
    eprintln!("已保存 {}", output.display());
    Ok(())
}

fn extract_tch(input: &Path, output: &Path, exe: Option<&OsString>) -> Result<()> {
    ensure!(!output.exists(), "输出文件已存在：{}", output.display());
    let program = exe
        .map(PathBuf::from)
        .or_else(|| env::var_os("HABITAT_ACAD").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("C:/Autodesk/AutoCAD 2023/acad.exe"));
    ensure!(program.is_file(), "找不到 AutoCAD：{}", program.display());
    let profile = env::var_os("HABITAT_TCH_PROFILE").unwrap_or_else(|| "TArch30V2".into());
    let temp =
        Scratch(env::temp_dir().join(format!("habitat-tch-{}-{}", std::process::id(), nonce())));
    fs::create_dir(&temp.0)?;
    let drawing = temp.0.join("input.dwg");
    fs::copy(input, &drawing).with_context(|| format!("复制 {}", input.display()))?;
    let lisp = temp.0.join("extract.lsp");
    fs::write(&lisp, include_str!("tianzheng.lsp"))?;
    let scr = temp.0.join("convert.scr");
    let generated = temp.0.join("plan.tch");
    let path = |f: &Path| f.to_string_lossy().replace('\\', "/");
    let d = path(&temp.0);
    let blocks = if env::var_os("HABITAT_TCH_BLOCKS").is_some() {
        "T"
    } else {
        "nil"
    };
    let script = format!(
        "(setq hb-old (getvar \"TRUSTEDPATHS\"))\r\n(setvar \"TRUSTEDPATHS\" (strcat hb-old \";{d}\"))\r\n(load \"{}\")\r\n(setvar \"TRUSTEDPATHS\" hb-old)\r\n(hb:survey \"{}\" {blocks})\r\n_.QUIT\r\n_N\r\n",
        path(&lisp),
        path(&generated)
    );
    fs::write(&scr, script)?;
    let mut launcher = Command::new("powershell.exe");
    launcher.args(["-NoProfile","-NonInteractive","-Command",r#"
$ErrorActionPreference = 'Stop'
$argsForAcad = @('"' + $env:HABITAT_TCH_INPUT + '"', '/product', 'ACAD', '/language', 'zh-CN', '/p', '"' + $env:HABITAT_TCH_WORK_PROFILE + '"', '/b', '"' + $env:HABITAT_TCH_SCRIPT + '"')
$acad = Start-Process -FilePath $env:HABITAT_TCH_PROGRAM -ArgumentList $argsForAcad -WorkingDirectory $env:HABITAT_TCH_WORK -WindowStyle Hidden -PassThru
try { if (!$acad.WaitForExit(110000)) { Stop-Process -Id $acad.Id -Force } }
finally { $acad.Dispose() }
"#]).env("HABITAT_TCH_INPUT", drawing).env("HABITAT_TCH_WORK_PROFILE", profile)
        .env("HABITAT_TCH_SCRIPT", scr).env("HABITAT_TCH_PROGRAM", program)
        .env("HABITAT_TCH_WORK", &temp.0).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        launcher.creation_flags(0x0800_0000);
    }
    let mut child = launcher.spawn()?;
    let deadline = Instant::now() + Duration::from_secs(118);
    let data = loop {
        if let Ok(data) = fs::read(&generated)
            && data.starts_with(b"HABITAT-TCH-1")
            && data
                .iter()
                .rev()
                .copied()
                .skip_while(u8::is_ascii_whitespace)
                .take(3)
                .eq(b"DNE".iter().copied())
        {
            let _ = child.wait();
            break data;
        }
        if child.try_wait()?.is_some() || Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!(
                "天正未完成对象读取。请检查 AutoCAD 2023、天正工作配置 {0} 和授权",
                env::var("HABITAT_TCH_PROFILE").unwrap_or_else(|_| "TArch30V2".into())
            );
        }
        thread::sleep(Duration::from_millis(300));
    };
    ensure!(
        data.windows(b"TCH_WALL|".len()).any(|v| v == b"TCH_WALL|"),
        "当前图纸或 AutoCAD 配置没有返回天正墙对象"
    );
    fs::create_dir_all(parent(output))?;
    fs::write(output, data)?;
    println!("已读取天正建筑构件 → {}", output.display());
    Ok(())
}

fn asset_to_obj(file: &Path) -> Result<String> {
    let input = fs::canonicalize(file).with_context(|| format!("找不到族 {}", file.display()))?;
    let blender = env::var_os("HABITAT_BLENDER")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:/Blender/blender.exe"));
    ensure!(
        blender.is_file(),
        "读取 FBX 或 glTF 需要 Blender，请设置 HABITAT_BLENDER：{}",
        blender.display()
    );
    let tmp =
        Scratch(env::temp_dir().join(format!("habitat-fbx-{}-{}", std::process::id(), nonce())));
    fs::create_dir(&tmp.0)?;
    let script = tmp.0.join("family.py");
    let dest = tmp.0.join("family.obj");
    fs::write(&script, include_str!("family_fbx.py"))?;
    let log = fs::File::create(tmp.0.join("console.log"))?;
    let mut command = Command::new(blender);
    command
        .args([
            "--background",
            "--factory-startup",
            "--disable-autoexec",
            "--python-exit-code",
            "5",
            "--python",
        ])
        .arg(script)
        .arg("--")
        .arg(input)
        .arg(&dest)
        .stdout(log.try_clone()?)
        .stderr(log)
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().context("启动 Blender 导入网格")?;
    let deadline = Instant::now() + Duration::from_secs(180);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("网格转换超时：{}", file.display());
        }
        thread::sleep(Duration::from_millis(150));
    };
    if !status.success() {
        let log = fs::read_to_string(tmp.0.join("console.log")).unwrap_or_default();
        bail!("读取网格失败：{}\n{}", file.display(), log);
    }
    fs::read_to_string(dest).with_context(|| format!("转换网格 {}", file.display()))
}
