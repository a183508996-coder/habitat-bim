use crate::{
    export, load,
    mesh::{self, Scene},
    model::Plan,
    parent, write_json,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    time::Duration,
};

const PAGE: &str = include_str!("viewer/index.html");
const ICON: &str = include_str!("viewer/icon-data-url.txt");
const THREE: &str = include_str!("viewer/three.min.js");
const UI: &str = include_str!("viewer/view.js");

fn page(bundle: &str) -> String {
    PAGE.replace("__APP_ICON__", ICON.trim())
        .replace("/* BUNDLE */", bundle)
}

pub fn offline(scene: &Scene) -> Result<String> {
    let source = serde_json::to_string(scene)?.replace('<', "\\u003c");
    Ok(page(&format!(
        "{THREE}\nwindow.HABITAT_SCENE = {source};\n{UI}"
    )))
}

pub fn serve(file: &Path, port: u16, open: bool) -> Result<()> {
    let mut saved = fs::canonicalize(file)?;
    let mut plan: Plan = load(&saved)?;
    let mut scene = mesh::build(&plan, parent(&saved))?;
    let listener = TcpListener::bind(("127.0.0.1", port)).context("本地预览端口不可用")?;
    let addr = listener.local_addr()?;
    let page = page(&format!("{THREE}\n{UI}"));
    println!("模型工作台 http://{addr}（Ctrl+C 关闭）");
    if open {
        let command = if cfg!(target_os = "windows") {
            "explorer.exe"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        if let Err(error) = std::process::Command::new(command)
            .arg(format!("http://{addr}"))
            .spawn()
        {
            eprintln!("浏览器未能自动打开：{error}");
        }
    }
    let mut working_copy = false;
    for connection in listener.incoming() {
        let Ok(mut stream) = connection else {
            continue;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
        let output = request(&mut stream, &addr.to_string()).and_then(|req| {
            match (req.method.as_str(), req.path.as_str()) {
                ("GET", "/") => reply(
                    &mut stream,
                    200,
                    "text/html; charset=utf-8",
                    page.as_bytes(),
                    None,
                ),
                ("GET", "/api/scene") => send_scene(&mut stream, &scene),
                ("POST", "/api/process") => {
                    let view = serde_json::from_slice(&req.body)?;
                    let next = parent(&saved)
                        .join("processes")
                        .join(format!("process-{}", crate::nonce()));
                    let file = crate::process::save(&plan, parent(&saved), &next, Some(view))?;
                    let body = serde_json::to_vec(&serde_json::json!({"project":file}))?;
                    reply(&mut stream, 200, "application/json", &body, None)
                }
                ("GET", "/building.glb") => reply(
                    &mut stream,
                    200,
                    "model/gltf-binary",
                    &export::glb(&scene)?,
                    Some("building.glb"),
                ),
                ("GET", "/building.obj") => reply(
                    &mut stream,
                    200,
                    "text/plain; charset=utf-8",
                    export::obj(&scene, Some("building.mtl")).0.as_bytes(),
                    Some("building.obj"),
                ),
                ("GET", "/building.mtl") => reply(
                    &mut stream,
                    200,
                    "text/plain; charset=utf-8",
                    export::obj(&scene, Some("building.mtl")).1.as_bytes(),
                    Some("building.mtl"),
                ),
                ("POST", "/api/heights") => {
                    let change: HashMap<String, Option<f64>> = serde_json::from_slice(&req.body)?;
                    let mut updated = plan.clone();
                    for (id, height) in change {
                        ensure!(
                            height.is_none_or(|h| (1.0..=30.0).contains(&h)),
                            "层高请输入 1 到 30 米"
                        );
                        let level = updated
                            .levels
                            .iter_mut()
                            .find(|l| l.id == id)
                            .context("楼层不存在")?;
                        level.height = height;
                    }
                    let new_scene = mesh::build(&updated, parent(&saved))?;
                    if !working_copy {
                        let stem = saved.file_stem().unwrap_or_default().to_string_lossy();
                        let base = stem.strip_suffix(".adjusted").unwrap_or(&stem);
                        let default = saved.with_file_name(format!("{base}.adjusted.json"));
                        let destination: PathBuf = if default != saved && default.exists() {
                            saved.with_file_name(format!("{base}.adjusted-{}.json", crate::nonce()))
                        } else {
                            default
                        };
                        write_json(&destination, &updated)?;
                        saved = destination;
                        working_copy = true;
                        println!("层高修改已保存到 {}", saved.display());
                    } else {
                        write_json(&saved, &updated)?;
                    }
                    plan = updated;
                    scene = new_scene;
                    send_scene(&mut stream, &scene)
                }
                _ => reply(
                    &mut stream,
                    404,
                    "text/plain; charset=utf-8",
                    b"Not found",
                    None,
                ),
            }
        });
        if let Err(error) = output {
            let _ = reply(
                &mut stream,
                400,
                "text/plain; charset=utf-8",
                format!("{error:#}").as_bytes(),
                None,
            );
        }
    }
    Ok(())
}

fn send_scene(stream: &mut TcpStream, scene: &Scene) -> Result<()> {
    reply(
        stream,
        200,
        "application/json",
        &serde_json::to_vec(scene)?,
        None,
    )
}

struct Request {
    method: String,
    path: String,
    body: Vec<u8>,
}

fn request(stream: &mut TcpStream, addr: &str) -> Result<Request> {
    let mut reader = BufReader::new(stream).take(32 * 1024);
    let mut buffer = String::new();
    reader.read_line(&mut buffer)?;
    let mut words = buffer.split_whitespace();
    let method = words.next().context("HTTP method")?.to_owned();
    let path = words.next().context("HTTP path")?.to_owned();
    let mut headers = HashMap::new();
    loop {
        buffer.clear();
        if reader.read_line(&mut buffer)? == 0 {
            bail!("HTTP headers incomplete");
        }
        let line = buffer.trim();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let host = headers.get("host").context("HTTP Host required")?;
    let local = addr.replacen("127.0.0.1", "localhost", 1);
    ensure!(host == addr || host == &local, "此工作台仅允许本机访问");
    let length = if method == "POST" {
        let origin = headers.get("origin").context("HTTP Origin required")?;
        ensure!(
            origin == &format!("http://{host}"),
            "请求来源必须为同一工作台"
        );
        ensure!(
            headers
                .get("content-type")
                .is_some_and(|v| v.split(';').next() == Some("application/json")),
            "必须提交 JSON"
        );
        let n = headers
            .get("content-length")
            .context("HTTP Content-Length required")?
            .parse::<usize>()?;
        ensure!(n <= 16 * 1024, "提交内容过长");
        n
    } else {
        0
    };
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Request { method, path, body })
}

fn reply(
    stream: &mut TcpStream,
    code: u16,
    mime: &str,
    data: &[u8],
    filename: Option<&str>,
) -> Result<()> {
    let message = match code {
        200 => "OK",
        404 => "Not Found",
        _ => "Bad Request",
    };
    write!(
        stream,
        "HTTP/1.1 {code} {message}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n",
        data.len()
    )?;
    if let Some(name) = filename {
        write!(
            stream,
            "Content-Disposition: attachment; filename=\"{name}\"\r\n"
        )?;
    }
    stream.write_all(b"\r\n")?;
    stream.write_all(data)?;
    Ok(())
}
