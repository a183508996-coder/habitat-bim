(() => {
  "use strict";
  const $ = (id) => document.getElementById(id);
  const viewport = $("viewport");
  const names = { wall:"墙体", exterior_wall:"外墙", curtain_wall:"幕墙",door:"门", window:"窗", stair:"楼梯", slab:"楼板", column:"柱", grid:"轴网",
    base_model:"建筑底模",equipment:"设备",pipe:"管道" };
  const colors = { wall:0xe4dfcc, exterior_wall:0xc9d0d8, curtain_wall:0x70aec3,door:0xc7814d, door_frame:0x804725, glass:0x83bdce,
    door_leaf:0xb9b4a9, door_hardware:0x777e87, facade_panel:0xc9cdd0, facade_frame:0x414b52, facade_glass:0x456179,
    window_frame:0x496773, stair:0x75a8a0, slab:0x82929e, column:0xa6bec6, grid:0x5d8a87,
    base_model:0xb1b4b8,equipment:0x53a8b0,pipe:0xe37352 };
  const labels = { length:"长度", width:"宽度", height:"高度", thickness:"厚度", sill:"窗台高", host:"宿主墙",
    family:"族类型", leaves:"门扇", openings:"洞口数", rise:"楼梯高差", risers:"梯级数", runs:"梯段数",
    riser_height:"级高", to:"目标标高", cad_point:"图纸位置", cad_a:"图纸起点", cad_b:"图纸终点",
    equipment_type:"设备类型", position:"布置位置", rotation_deg:"转角",system:"管道系统",diameter:"外径",from:"起点",
    area:"板面面积",source:"来源",panels:"竖向分格",radius:"圆弧半径",sweep_deg:"扫角",head_band:"顶部板带" };
  const distanceKeys = new Set(["length","width","height","thickness","sill","rise","riser_height","diameter","radius","head_band"]);
  const offline = typeof window.HABITAT_SCENE !== "undefined";
  let data, engine, floor = "", selected = null, top = false, envelope = false, dragging = null;
  let meshes = [], gridLines = [], cutLines = [], referenceLines = [];
  const filters = new Map(Object.keys(names).map(k => [k,true]));
  const view = { centre:new THREE.Vector3(), theta:-0.92, pitch:0.63, range:22 };
  const scene = new THREE.Scene();
  scene.background = new THREE.Color(0x121e28);
  const camera = new THREE.OrthographicCamera(-1,1,1,-1,0.05,100000);
  const clipToggle = $("camera-clip");
  const clipNear = $("clip-near");
  const clipFar = $("clip-far");
  let clipping = null;
  let clipValid = true;
  const solid = new THREE.Group();
  const section = new THREE.Group();
  const reference = new THREE.Group();
  const grid = new THREE.Group();
  scene.add(solid,section,grid,reference);
  scene.add(new THREE.HemisphereLight(0xf5fbff,0x495962,2.0));
  const key = new THREE.DirectionalLight(0xfff2d8,2.25);
  key.position.set(-4,-7,12);
  scene.add(key);
  const fill = new THREE.DirectionalLight(0xb9e0fa,0.85);
  fill.position.set(9,4,6);
  scene.add(fill);
  const materials = {};
  Object.entries(colors).forEach(([k,color]) => {
    const isGlass = k==="glass" || k==="facade_glass";
    materials[k] = new THREE.MeshStandardMaterial({color,roughness:k==="facade_glass"?0.23:0.8,
      transparent:isGlass,opacity:isGlass?(k==="facade_glass"?0.75:0.55):1,
      depthWrite:!isGlass,side:isGlass?THREE.DoubleSide:THREE.FrontSide});
  });
  const outline = new THREE.LineBasicMaterial({color:0x21363b,transparent:true,opacity:0.39});
  const guide = new THREE.LineDashedMaterial({color:0x71c4ad,dashSize:0.26,gapSize:0.14,transparent:true,opacity:0.5});
  const groundMat = new THREE.LineBasicMaterial({color:0x30414e,transparent:true,opacity:0.37});
  const cadMaterial = new THREE.LineBasicMaterial({color:0x58cfe1,transparent:true,opacity:0.76,depthTest:false});
  const highlight = new THREE.MeshStandardMaterial({color:0x93f5d0,emissive:0x114f3b,roughness:0.7,side:THREE.DoubleSide});
  const selectedLine = new THREE.LineBasicMaterial({color:0x93f5d0});
  const cutMaterials = {};
  Object.entries(names).forEach(([k]) => {
    cutMaterials[k] = new THREE.LineBasicMaterial({color:colors[k] || colors.glass});
  });
  let ground = null;

  function render() {
    if (!engine) return;
    const aspect = Math.max(1,viewport.clientWidth)/Math.max(1,viewport.clientHeight);
    camera.left = -view.range*aspect/2;
    camera.right = -camera.left;
    camera.top = view.range/2;
    camera.bottom = -camera.top;
    const clip = top ? null : clipping;
    const distance = Math.max(view.range*3,clip ? 0.05-clip[0] : 0);
    camera.near = clip ? distance+clip[0] : 0.05;
    camera.far = clip ? distance+clip[1] : 100000;
    if (top) {
      camera.position.copy(view.centre).add(new THREE.Vector3(0,0,distance));
      camera.up.set(0,1,0);
    } else {
      const c = Math.cos(view.pitch);
      camera.position.copy(view.centre).addScaledVector(new THREE.Vector3(c*Math.cos(view.theta),c*Math.sin(view.theta),Math.sin(view.pitch)),distance);
      camera.up.set(0,0,1);
    }
    camera.lookAt(view.centre);
    camera.updateProjectionMatrix();
    engine.render(scene,camera);
  }

  function clear(group) {
    for (const child of [...group.children]) {
      child.traverse(node => { if (node.geometry) node.geometry.dispose(); });
      group.remove(child);
    }
  }

  function loadMeshes() {
    clear(solid);
    clear(section);
    clear(reference);
    clear(grid);
    cutLines = [];
    const elevations = Object.fromEntries(data.levels.map(l => [l.id,l.elevation]));
    meshes = data.elements.map(e => {
      const group = new THREE.Group();
      group.userData.element = e;
      const elevation = elevations[e.level]+1.1;
      const projection = [];
      for (const p of e.parts) {
        if (!p.i.length) continue;
        const geometry = new THREE.BufferGeometry();
        geometry.setAttribute("position",new THREE.Float32BufferAttribute(p.v.flat(),3));
        geometry.setIndex(p.i);
        geometry.computeVertexNormals();
        const mesh = new THREE.Mesh(geometry,materials[p.material] || materials.wall);
        mesh.userData.material = mesh.material;
        mesh.userData.element = e;
        group.add(mesh);
        if (!["glass","facade_glass"].includes(p.material) && (data.elements.length<=2200 || e.kind==="equipment")) {
          const edgeGeometry = new THREE.EdgesGeometry(geometry,28);
          if (e.kind==="equipment") {
            const vertices = edgeGeometry.getAttribute("position").array;
            for (let i=0;i<vertices.length;i+=3) projection.push(vertices[i],vertices[i+1],elevation);
          }
          group.add(new THREE.LineSegments(edgeGeometry,outline));
        }
      }
      solid.add(group);
      let lines;
      if (e.kind==="pipe") {
        const route = e.info.path;
        lines = [];
        for (let i=1;i<route.length;i++) lines.push(route[i-1][0],route[i-1][1],elevation,route[i][0],route[i][1],elevation);
      } else if (e.kind==="equipment") {
        lines = projection;
      } else if (e.kind==="slab" && e.info.outline) {
        lines = [];
        for (const ring of [e.info.outline,...e.info.holes]) {
          ring.forEach((start,i) => {
            const end = ring[(i+1)%ring.length];
            lines.push(...start,elevation,...end,elevation);
          });
        }
      } else {
        lines = e.parts.flatMap(p => cutAt(p,elevation));
      }
      if (lines.length) {
        const geometry = new THREE.BufferGeometry().setAttribute("position",new THREE.Float32BufferAttribute(lines,3));
        const line = new THREE.LineSegments(geometry,cutMaterials[e.kind]);
        line.userData = {element:e,material:line.material};
        cutLines.push(line);
        section.add(line);
      }
      return group;
    });
    gridLines = data.levels.map(level => {
      const points = (data.grids[level.id] || []).flatMap(g => [...g.a,level.elevation+0.015,...g.b,level.elevation+0.015]);
      const line = new THREE.LineSegments(new THREE.BufferGeometry().setAttribute("position",new THREE.Float32BufferAttribute(points,3)),guide);
      line.computeLineDistances();
      line.userData.level = level.id;
      grid.add(line);
      return line;
    });
    referenceLines = data.levels.map(level => {
      const points = (data.reference?.[level.id] || []).flatMap(line => [...line.a,level.elevation+1.105,...line.b,level.elevation+1.105]);
      const renderLine = new THREE.LineSegments(new THREE.BufferGeometry().setAttribute("position",new THREE.Float32BufferAttribute(points,3)),cadMaterial);
      renderLine.userData.level = level.id;
      renderLine.renderOrder = 5;
      reference.add(renderLine);
      return renderLine;
    });
    select(null);
    visible();
  }

  function cutAt(part,z) {
    const out = [];
    for (let i=0;i<part.i.length;i+=3) {
      const triangle = [part.v[part.i[i]],part.v[part.i[i+1]],part.v[part.i[i+2]]];
      const crossings = [];
      for (let j=0;j<3;j++) {
        const a = triangle[j], b = triangle[(j+1)%3];
        if ((a[2]<z)===(b[2]<z)) continue;
        const f = (z-a[2])/(b[2]-a[2]);
        crossings.push(a[0]+(b[0]-a[0])*f,a[1]+(b[1]-a[1])*f,z);
      }
      if (crossings.length===6) out.push(...crossings);
    }
    return out;
  }

  function visible() {
    const level = top ? (floor || data.levels[0].id) : floor;
    const belowGround = new Set(data.levels.filter(item => item.elevation+(data.elevation_origin || 0) < -0.01).map(item => item.id));
    solid.visible = !top;
    section.visible = top;
    reference.visible = top && !!filters.get("reference");
    meshes.forEach(m => {
      const e = m.userData.element;
      const isEnvelope = ["exterior_wall","curtain_wall","slab"].includes(e.kind) || e.info.exterior;
      m.visible = (!level || level === e.level) && filters.get(e.kind) && (!envelope || (isEnvelope && !belowGround.has(e.level)));
    });
    cutLines.forEach(line => {
      const e = line.userData.element;
      line.visible = level === e.level && filters.get(e.kind);
    });
    gridLines.forEach((m,i) => {
      m.visible = filters.get("grid") && (level ? m.userData.level === level : i === 0);
    });
    referenceLines.forEach(line => { line.visible = level === line.userData.level; });
    if (selected && !meshes.some(m => m.visible && m.userData.element === selected)) select(null);
    const shown = (top ? cutLines : meshes).filter(m => m.visible);
    const doors = shown.filter(m => m.userData.element.kind === "door").length;
    const windows = shown.filter(m => m.userData.element.kind === "window").length;
    $("state").textContent = `${shown.length} 个可见构件 · 门 ${doors} · 窗 ${windows}`;
    render();
  }

  function fit() {
    const box = new THREE.Box3();
    for (const m of meshes) if (m.visible) box.expandByObject(m,true);
    if (box.isEmpty()) return;
    const size = box.getSize(new THREE.Vector3());
    box.getCenter(view.centre);
    const aspect = viewport.clientWidth/Math.max(1,viewport.clientHeight);
    view.range = Math.min(20000,Math.max(0.2,(Math.hypot(size.x,size.y)*(top?1.01:0.85)+size.z*(top?0:0.6))*Math.max(1,1/aspect)*1.12));
    if (ground) {
      scene.remove(ground);
      ground.geometry.dispose();
    }
    const axis = Math.max(2,Math.ceil(Math.max(size.x,size.y)*0.8));
    const step = Math.max(0.5,Math.ceil(axis/26));
    const floorZ = box.min.z - 0.03;
    const pts = [];
    for (let tick=-axis;tick<=axis;tick+=step) {
      pts.push(view.centre.x+tick,view.centre.y-axis,floorZ,view.centre.x+tick,view.centre.y+axis,floorZ,
        view.centre.x-axis,view.centre.y+tick,floorZ,view.centre.x+axis,view.centre.y+tick,floorZ);
    }
    ground = new THREE.LineSegments(new THREE.BufferGeometry().setAttribute("position",new THREE.Float32BufferAttribute(pts,3)),groundMat);
    scene.add(ground);
    render();
  }

  function node(tag,text,cls) {
    const el = document.createElement(tag);
    if (text != null) el.textContent = text;
    if (cls) el.className = cls;
    return el;
  }
  function select(element) {
    selected = element;
    for (const m of meshes) for (const p of m.children) if (p.isMesh) {
      p.material = m.userData.element === selected ? highlight : p.userData.material;
    }
    for (const line of cutLines) line.material = line.userData.element === selected ? selectedLine : line.userData.material;
    const target = $("selection");
    target.replaceChildren();
    if (!element) {
      target.append(node("p","单击模型查看尺寸与构件关系。"));
    } else {
      target.append(node("div",`${names[element.kind]} · ${element.label}`,"selection-title"));
      const dl = node("dl");
      const level = data.levels.find(l => l.id===element.level);
      dl.append(node("dt","楼层"),node("dd",level?.label || element.level),node("dt","构件编号"),node("dd",element.id));
      for (const [k,v] of Object.entries(element.info)) {
        if (v == null || !labels[k]) continue;
        const value = k==="area" ? Number(v).toFixed(2)+" m²" :
          k==="sweep_deg" ? Number(v).toFixed(1)+"°" :
          Array.isArray(v) ? v.map(n=>n.toFixed(3)).join(", ")+" m" :
          typeof v==="object" ? (v.equipment ? `${v.equipment} · ${v.port}` : v.point.map(n=>n.toFixed(3)).join(", ")+" m") :
          distanceKeys.has(k) ? Number(v).toFixed(3)+" m" : String(v);
        dl.append(node("dt",k==="to" && element.kind==="pipe" ? "终点" : labels[k]),node("dd",value));
      }
      for (const [port,point] of Object.entries(element.info.ports || {})) {
        dl.append(node("dt",port),node("dd",point.map(n=>n.toFixed(3)).join(", ")+" m"));
      }
      target.append(dl);
    }
    render();
  }
  function panel() {
    $("project").textContent = data.name;
    document.title = `${data.name} · 筑图`;
    const floors = $("floors");
    floors.replaceChildren();
    const options = [{id:"",label:"整栋建筑"},...data.levels];
    for (const l of options) {
      const btn = node("button",null,"floor");
      btn.type = "button";
      btn.append(node("span",l.label));
      if (l.id) {
        btn.append(node("small",`${l.elevation>=0?"+":""}${l.elevation.toFixed(2)}`));
        btn.title = l.grid_error == null ? (l.source ?? "") : `轴网对齐最大残差 ${(l.grid_error*1000).toFixed(1)} mm`;
      }
      btn.setAttribute("aria-pressed", String(l.id===floor));
      btn.addEventListener("click",() => {
        floor=l.id;
        if ((top && !floor) || (envelope && floor)) { setMode(false); return; }
        panel(); visible(); fit();
      });
      floors.append(btn);
    }
    const warning = $("warnings");
    warning.replaceChildren(...data.warnings.map(w=>node("li",w)));
    $("warning-count").textContent = data.warnings.length ? String(data.warnings.length) : "";
    $("clean").hidden = data.warnings.length > 0;
    const form = $("heights");
    form.replaceChildren();
    for (const [i,l] of data.levels.entries()) {
      const row = node("div",null,"field");
      const label = node("label",l.label+(l.assumed_height?" · 估":""));
      label.htmlFor = "height-"+i;
      const input = node("input");
      input.id = label.htmlFor;
      input.type = "number";
      input.min = "1";
      input.max = "30";
      input.step = "0.001";
      input.name = l.id;
      input.value = String(l.height);
      input.readOnly = offline;
      input.required = true;
      row.append(label,input,node("small","m"));
      form.append(row);
    }
    if (!offline) {
      const save = node("button","应用层高","btn save");
      save.type = "submit";
      form.append(save);
    } else {
      $("edit-state").textContent = "从本地工作台打开项目即可调整层高。";
    }
  }

  $("heights").addEventListener("submit",async event => {
    event.preventDefault();
    const state = $("edit-state");
    const button = event.currentTarget.querySelector("button");
    const values = Object.fromEntries([...new FormData(event.currentTarget)].map(([key,value])=>[key,Number(value)])
      .filter(([key,value]) => data.levels.find(l=>l.id===key).height !== value));
    if (!Object.keys(values).length) return;
    button.disabled = true;
    state.textContent = "正在重建模型…";
    state.classList.remove("error");
    try {
      const response = await fetch("/api/heights",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify(values)});
      if (!response.ok) throw Error(await response.text());
      data = await response.json();
      loadMeshes(); panel(); fit();
      state.textContent = "保存了调整副本，并重建模型。";
    } catch (err) {
      state.textContent = err.message;
      state.classList.add("error");
    } finally { button.disabled = false; }
  });

  function setMode(value, outside = false) {
    if (!data) return;
    top = value;
    envelope = outside;
    if (outside) floor = "";
    if (!outside) $("elevation").value = "";
    if (top && !floor) floor=data.levels[0].id;
    $("top").setAttribute("aria-pressed",String(top));
    $("orbit").setAttribute("aria-pressed",String(!top && !envelope));
    $("envelope").setAttribute("aria-pressed",String(envelope));
    clipToggle.disabled = top;
    updateClip();
    $("hint").textContent = top ? "1.10 m 剖切 · 拖动平移 · 滚轮缩放" :
      envelope ? "整栋外观 · 选择楼层查看室内门窗" : "拖动旋转 · 右键平移 · 滚轮缩放 · 单击选取";
    panel();
    visible();
    fit();
  }
  $("orbit").onclick = () => setMode(false);
  $("top").onclick = () => setMode(true);
  $("envelope").onclick = () => {
    $("elevation").value = "";
    view.theta = -0.92;
    view.pitch = 0.63;
    setMode(false,true);
  };
  $("elevation").onchange = (event) => {
    const direction = event.target.value;
    view.theta = direction ? Number(direction)*Math.PI/180 : -0.92;
    view.pitch = direction ? 0 : 0.63;
    setMode(false,true);
  };
  $("fit").onclick = fit;

  function updateClip() {
    $("clip-fields").hidden = top || !clipToggle.checked;
    const near = clipNear.valueAsNumber;
    const far = clipFar.valueAsNumber;
    clipValid = !clipToggle.checked || (Number.isFinite(near) && Number.isFinite(far) && near >= -100000 && far <= 100000 && far-near >= 0.01-1e-9);
    if (!clipToggle.checked) clipping = null;
    else if (clipValid) clipping = [near,far];
    $("clip-note").textContent = top ? "切换到三维或外观即可调节。" : !clipValid ?
      "请输入有效深度，远端至少比近端大 0.01 m。" : "以视图中心为 0，正值朝远处。";
    $("clip-note").classList.toggle("error",!top && !clipValid);
    render();
  }
  clipToggle.onchange = updateClip;
  clipNear.oninput = updateClip;
  clipFar.oninput = updateClip;

  $("process-save").onclick = async () => {
    const button = $("process-save");
    const status = $("process-state");
    if (!clipValid) {
      status.textContent = "请在三维或外观中修正剪切深度后保存。";
      status.classList.add("error");
      return;
    }
    button.disabled = true;
    status.textContent = "正在保存…";
    status.classList.remove("error");
    try {
      const body = {floor, mode:top ? "plan" : envelope ? "envelope" : "orbit", center:view.centre.toArray(),
        theta:view.theta, pitch:view.pitch, range:view.range, clipping};
      const reply = await fetch("/api/process",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify(body)});
      if (!reply.ok) throw Error(await reply.text());
      status.textContent = (await reply.json()).project;
    } catch (error) { status.textContent = error.message; status.classList.add("error"); }
    finally { button.disabled = false; }
  };

  function controls(canvas) {
    const ray = new THREE.Raycaster();
    canvas.addEventListener("contextmenu", e=>e.preventDefault());
    canvas.addEventListener("pointerdown",e=>{
      canvas.setPointerCapture(e.pointerId);
      dragging = { x:e.clientX,y:e.clientY,mouse:e.button, moved:0 };
    });
    canvas.addEventListener("pointermove",e=>{
      if (!dragging) return;
      const dx=e.clientX-dragging.x,dy=e.clientY-dragging.y;
      dragging.x=e.clientX; dragging.y=e.clientY; dragging.moved+=Math.hypot(dx,dy);
      if (dragging.moved<2) return;
      if (top || dragging.mouse!==0 || e.shiftKey) {
        const k=view.range/Math.max(1,canvas.clientHeight);
        const h=new THREE.Vector3().setFromMatrixColumn(camera.matrixWorld,0);
        const v=new THREE.Vector3().setFromMatrixColumn(camera.matrixWorld,1);
        view.centre.addScaledVector(h,-dx*k).addScaledVector(v,dy*k);
      } else {
        view.theta-=dx*0.008;
        view.pitch=Math.max(0.06,Math.min(1.51,view.pitch+dy*0.008));
      }
      render();
    });
    canvas.addEventListener("pointercancel",()=>{dragging=null;});
    canvas.addEventListener("pointerup",e=>{
      if (dragging && dragging.moved<4 && dragging.mouse===0) {
        const b=canvas.getBoundingClientRect();
        ray.setFromCamera(new THREE.Vector2((e.clientX-b.left)/b.width*2-1,1-(e.clientY-b.top)/b.height*2),camera);
        ray.params.Line.threshold = 5*view.range/Math.max(1,canvas.clientHeight);
        const pick = top ? cutLines.filter(l=>l.visible) : meshes.filter(m=>m.visible).flatMap(m=>m.children.filter(c=>c.isMesh));
        const hit = ray.intersectObjects(pick,false).find(hit => {
          const depth = -hit.point.clone().applyMatrix4(camera.matrixWorldInverse).z;
          return depth >= camera.near && depth <= camera.far;
        });
        select(hit?.object.userData.element ?? null);
      }
      dragging=null;
    });
    canvas.addEventListener("wheel",e=>{
      e.preventDefault();
      view.range=Math.max(0.2, Math.min(20000,view.range*Math.exp(e.deltaY*0.001)));
      render();
    },{passive:false});
  }

  async function init() {
    data = window.HABITAT_SCENE || await (await fetch("/api/scene")).json();
    const firstDevice = data.elements.find(element => element.kind==="equipment");
    if (firstDevice) {
      floor=firstDevice.level;
    } else if (data.elements.length>2200) {
      floor=(data.levels.find(l=>Math.abs(l.elevation+(data.elevation_origin || 0))<0.001) || data.levels[0]).id;
    }
    $("process-panel").hidden = offline;
    if (offline) for (const [id,file] of [["mtl","building.mtl"],["obj","building.obj"],["glb","building.glb"]]) {
      $(id).href = file;
    }
    const present = new Set(data.elements.map(e=>e.kind));
    if (Object.values(data.grids).some(rows=>rows.length)) present.add("grid");
    const showEnvelope = present.has("exterior_wall") || present.has("curtain_wall");
    $("envelope").hidden = !showEnvelope;
    $("elevation").hidden = !showEnvelope;
    for (const [k, label] of Object.entries(names)) {
      if (!present.has(k)) continue;
      const row = node("label",null,"check");
      const box = node("input");
      box.type = "checkbox"; box.checked = true;
      box.onchange = () => { filters.set(k,box.checked); visible(); };
      const swatch = node("i",null,"swatch");
      swatch.style.setProperty("--swatch","#"+(colors[k] ?? colors.glass).toString(16).padStart(6,"0"));
      row.append(box,swatch,document.createTextNode(label));
      $("filters").append(row);
    }
    if (Object.keys(data.reference || {}).length) {
      const label = node("label",null,"check");
      const box = node("input");
      box.type="checkbox";
      box.onchange=() => {
        filters.set("reference",box.checked);
        if (box.checked && !top) setMode(true);
        else visible();
      };
      label.append(box,document.createTextNode("叠加原图线"));
      $("filters").append(label);
    }
    panel();
    engine = new THREE.WebGLRenderer({antialias:true,powerPreference:"high-performance"});
    engine.setPixelRatio(Math.min(2,window.devicePixelRatio || 1));
    engine.toneMapping = THREE.ACESFilmicToneMapping;
    engine.toneMappingExposure = 0.95;
    viewport.prepend(engine.domElement);
    controls(engine.domElement);
    new ResizeObserver(() => { engine.setSize(viewport.clientWidth,viewport.clientHeight,false); render(); }).observe(viewport);
    loadMeshes();
    fit();
    if (data.workbench) {
      const saved = data.workbench;
      floor = saved.floor;
      setMode(saved.mode === "plan", saved.mode === "envelope");
      view.centre.fromArray(saved.center);
      view.theta = saved.theta;
      view.pitch = saved.pitch;
      view.range = saved.range;
      if (saved.clipping) {
        clipToggle.checked = true;
        [clipNear.value,clipFar.value] = saved.clipping;
      }
      updateClip();
    }
  }
  init().catch(err => { $("state").textContent = "模型加载失败 · "+err.message; $("state").classList.add("error"); });
})();
