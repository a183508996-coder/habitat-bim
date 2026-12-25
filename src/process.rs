use crate::{
    load,
    model::{Family, Plan, Workbench},
    parent, write_json,
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

pub fn save(plan: &Plan, source: &Path, target: &Path, view: Option<Workbench>) -> Result<PathBuf> {
    let mut plan = plan.clone();
    if view.is_some() {
        plan.workbench = view;
    }
    if let Some(saved) = &plan.workbench {
        saved.validate(&plan)?;
    }
    crate::model::placements(&plan)?;
    ensure!(!target.exists(), "过程目录已存在：{}", target.display());
    fs::create_dir_all(parent(target))?;
    let root = fs::canonicalize(parent(target))?;
    let stage = root.join(format!(
        ".habitat-process-{}-{}",
        std::process::id(),
        crate::nonce()
    ));
    fs::create_dir(&stage)?;
    let result = (|| {
        copy_project(&mut plan, source, &stage)?;
        fs::rename(&stage, target).with_context(|| format!("保存过程目录 {}", target.display()))?;
        Ok(target.join("project.json"))
    })();
    if result.is_err() && fs::canonicalize(&stage).is_ok_and(|p| p.parent() == Some(root.as_path()))
    {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

fn copy_project(plan: &mut Plan, source: &Path, stage: &Path) -> Result<()> {
    let resources = stage.join("assets");
    fs::create_dir(&resources)?;
    let mut copied = HashMap::new();
    if let Some(library) = &mut plan.family_library {
        let file = source.join(&*library);
        let mut families: Vec<Family> = load(&file)?;
        for mesh in families
            .iter_mut()
            .filter_map(|family| family.mesh.as_mut())
        {
            *mesh = copy_asset(&parent(&file).join(&*mesh), &resources, &mut copied)?;
        }
        write_json(&resources.join("families.json"), &families)?;
        *library = "assets/families.json".into();
    }
    for mesh in plan
        .layout
        .base_models
        .iter_mut()
        .map(|item| &mut item.mesh)
        .chain(
            plan.layout
                .equipment_types
                .iter_mut()
                .map(|item| &mut item.mesh),
        )
    {
        *mesh = format!(
            "assets/{}",
            copy_asset(&source.join(&*mesh), &resources, &mut copied)?
        );
    }
    for level in &mut plan.levels {
        if let Some(source) = &mut level.source
            && Path::new(source.as_str()).is_absolute()
        {
            *source = Path::new(source)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
        }
    }
    write_json(&stage.join("project.json"), plan)?;
    fs::write(
        stage.join("README.md"),
        "# 筑图过程项目\n\n在同一目录保留 project.json 和 assets。其他 AI 可用文本编辑 project.json，再调用 habitat-bim validate project.json 和 habitat-bim build project.json output。用 habitat-bim view project.json 0 --open 恢复工作台。\n\n[筑图与 AI 调用指南](https://github.com/a183508996-coder/habitat-bim)\n",
    )?;
    Ok(())
}

fn copy_asset(
    source: &Path,
    resources: &Path,
    copied: &mut HashMap<PathBuf, String>,
) -> Result<String> {
    let source = fs::canonicalize(source)
        .with_context(|| format!("找不到过程项目资产 {}", source.display()))?;
    if let Some(name) = copied.get(&source) {
        return Ok(name.clone());
    }
    let ext = source
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    ensure!(
        matches!(ext.as_str(), "obj" | "fbx" | "glb" | "gltf"),
        "不支持打包的模型格式：{ext}"
    );
    let dir = format!("mesh-{:04}", copied.len() + 1);
    let folder = resources.join(&dir);
    fs::create_dir(&folder)?;
    let file = format!("model.{ext}");
    let target = folder.join(&file);
    if ext == "gltf" || ext == "glb" {
        copy_gltf(&source, &target, ext == "glb")?;
    } else {
        fs::copy(&source, &target)?;
    }
    let name = format!("{dir}/{file}");
    copied.insert(source, name.clone());
    Ok(name)
}

fn copy_gltf(source: &Path, target: &Path, binary: bool) -> Result<()> {
    let raw = fs::read(source)?;
    let (json, trail) = if binary {
        ensure!(
            raw.len() >= 20
                && &raw[..4] == b"glTF"
                && &raw[4..8] == b"\x02\0\0\0"
                && &raw[16..20] == b"JSON",
            "GLB 文件头无效"
        );
        let end = (u32::from_le_bytes(raw[12..16].try_into()?) as usize)
            .checked_add(20)
            .context("GLB JSON 段长度无效")?;
        ensure!(end <= raw.len(), "GLB JSON 段不完整");
        (&raw[20..end], &raw[end..])
    } else {
        (raw.as_slice(), &[][..])
    };
    let mut doc: serde_json::Value = serde_json::from_slice(json)?;
    let mut dependencies = 0usize;
    for key in ["buffers", "images"] {
        let Some(entries) = doc[key].as_array_mut() else {
            continue;
        };
        for item in entries {
            let Some(uri) = item.get_mut("uri") else {
                continue;
            };
            let name = uri.as_str().context("glTF URI 无效")?;
            if name.starts_with("data:") {
                continue;
            }
            let path = local_uri(name)?;
            let input = parent(source).join(&path);
            dependencies += 1;
            let suffix = path
                .extension()
                .and_then(|s| s.to_str())
                .filter(|s| s.chars().all(|c| c.is_ascii_alphanumeric()));
            let new_name = match suffix {
                Some(ext) => format!("resource-{dependencies:04}.{ext}"),
                None => format!("resource-{dependencies:04}"),
            };
            fs::copy(&input, parent(target).join(&new_name))
                .with_context(|| format!("找不到 glTF 的本地资源 {}", input.display()))?;
            *uri = new_name.into();
        }
    }
    if dependencies == 0 {
        fs::write(target, raw)?;
    } else if binary {
        let mut json = serde_json::to_vec(&doc)?;
        while !json.len().is_multiple_of(4) {
            json.push(b' ');
        }
        let len = u32::try_from(20 + json.len() + trail.len())?;
        let mut output = raw[..8].to_vec();
        output.extend(len.to_le_bytes());
        output.extend(u32::try_from(json.len())?.to_le_bytes());
        output.extend(b"JSON");
        output.extend(json);
        output.extend(trail);
        fs::write(target, output)?;
    } else {
        write_json(target, &doc)?;
    }
    Ok(())
}

fn local_uri(uri: &str) -> Result<PathBuf> {
    let mut bytes = uri.as_bytes().iter().copied();
    let mut decoded = Vec::new();
    while let Some(c) = bytes.next() {
        if c == b'%' {
            let high = bytes
                .next()
                .and_then(|v| (v as char).to_digit(16))
                .context("glTF URI 转义无效")?;
            let low = bytes
                .next()
                .and_then(|v| (v as char).to_digit(16))
                .context("glTF URI 转义无效")?;
            decoded.push((high * 16 + low) as u8);
        } else {
            decoded.push(c);
        }
    }
    let decoded = String::from_utf8(decoded)?;
    let path = PathBuf::from(&decoded);
    ensure!(
        path.is_relative()
            && !decoded.starts_with(['/', '\\'])
            && !decoded.contains([':', '?', '#', '\0']),
        "过程文件仅打包 glTF 的相对本地资源"
    );
    Ok(path)
}
