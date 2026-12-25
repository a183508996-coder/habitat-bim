# /// script
# requires-python = ">=3.11"
# dependencies = ["ezdxf==1.4.4", "shapely==2.1.2"]
# ///
"""Add reviewable plates and exterior components to a previously aligned CAD model."""

import argparse
from collections import defaultdict
from dataclasses import dataclass
import json
import math
from pathlib import Path

import ezdxf
from ezdxf.path import make_path
from shapely import affinity, make_valid
from shapely.geometry import LineString, Point, Polygon
from shapely.ops import unary_union

from prepare_proxy import proxy, transforms, wall_points
from prepare_t3 import layer, lines, xy


def geometries(value, kind):
    if value.is_empty:
        return
    if value.geom_type == kind:
        yield value
    elif hasattr(value, "geoms"):
        for child in value.geoms:
            yield from geometries(child, kind)


def contour(doc, handle):
    entity = doc.entitydb.get(handle)
    if entity is None or entity.dxftype() != "LWPOLYLINE" or not entity.closed:
        raise ValueError(f"楼板轮廓 {handle} 不是闭合多段线")
    polygon = Polygon([(p.x/1000,p.y/1000) for p in make_path(entity).flattening(8)])
    if not polygon.is_valid or polygon.area < 1:
        raise ValueError(f"楼板轮廓 {handle} 无效")
    return polygon


@dataclass
class ArcRail:
    line: LineString
    center: tuple[float, float]
    sweep: float
    source: str


def circular_rail(entity, matrix, source):
    center = entity.ocs().to_wcs(entity.dxf.center)
    points = list(entity.flattening(2))
    if matrix is not None:
        center = matrix.transform(center)
        points = list(matrix.transform_vertices(points))
    vectors = [(p.x - center.x, p.y - center.y) for p in points]
    radii = [math.hypot(x, y) for x, y in vectors]
    if (min(radii, default=0) < 70 or max(radii) - min(radii) > .1
            or any(abs(p.z - center.z) > .1 for p in points)):
        return None
    sweep = sum(math.atan2(x * v - y * u, x * u + y * v)
                for (x, y), (u, v) in zip(vectors, vectors[1:]))
    if not 0 < abs(sweep) < math.tau:
        return None
    return ArcRail(LineString([(p.x / 1000, p.y / 1000) for p in points]),
                   (center.x / 1000, center.y / 1000), sweep, source)


def read_boundaries(doc, root, rules):
    cad_layers = {"CURTWALL","A-CURTWALL","幕墙立撑"}
    results = defaultdict(list)
    guides = defaultdict(list)
    arcs = defaultdict(list)
    classes = list(doc.classes.classes.values())
    scopes = transforms(doc.blocks.get(root),seen=(root,)) if root else (
        (entity,None,"") for entity in doc.modelspace()
    )
    def append(target,a,b,suffix):
        if math.dist(a,b)<300:
            return
        for key,(x0,y0,x1,y1) in rules.items():
            if all(x0<=p[0]<=x1 and y0<=p[1]<=y1 for p in (a,b)):
                target[key].append((LineString([(p[0]/1000,p[1]/1000) for p in (a,b)]),suffix))
    for e,matrix,prefix in scopes:
        lyr=layer(e)
        if lyr not in cad_layers:
            continue
        if e.dxftype()=="ACAD_PROXY_ENTITY":
            cid,raw,_=proxy(e)
            if cid is None or not 500<=cid<500+len(classes) or "CURT" not in classes[cid-500].dxf.name:
                continue
            def inside(a,b):
                p,q=(matrix.transform(v) if matrix else v for v in (a,b))
                return any(all(x0<=v[0]<=x1 and y0<=v[1]<=y1 for v in (p,q))
                           for x0,y0,x1,y1 in rules.values())
            coords=wall_points(raw,inside)
            if coords is not None:
                a,b=(matrix.transform(p) if matrix else p for p in coords)
                append(results,a,b,"天正幕墙代理 · "+prefix+e.dxf.handle)
            continue
        source = lyr + " · " + prefix + e.dxf.handle
        entities = e.virtual_entities() if e.dxftype() in {"LWPOLYLINE", "POLYLINE"} else (e,)
        for entity in entities:
            if entity.dxftype() == "ARC":
                arc = circular_rail(entity, matrix, source)
                if arc is not None:
                    ax0, ay0, ax1, ay1 = arc.line.bounds
                    for key, (x0, y0, x1, y1) in rules.items():
                        if x0 <= ax0 * 1000 <= ax1 * 1000 <= x1 and y0 <= ay0 * 1000 <= ay1 * 1000 <= y1:
                            arcs[key].append(arc)
                    continue
            for a,b in lines(entity):
                if matrix:
                    a,b=xy(matrix.transform(a)),xy(matrix.transform(b))
                append(results,a,b,source)
    if root:
        for block in doc.blocks:
            if block.name.startswith(root+"$0$") and block.name.endswith(("1F轮廓","2F轮廓","3F轮廓")):
                for e,mat,_ in transforms(block,seen=(block.name,)):
                    if layer(e) not in {"DOTE","SURFACE","CURTWALL"}:
                        continue
                    for a,b in lines(e):
                        append(guides,xy(mat.transform(a)),xy(mat.transform(b)),block.name.rsplit("$0$",1)[-1])
    return results,guides,arcs


def perimeter(wall_mass, support, gap):
    skeleton=unary_union([wall_mass,*[line.buffer(.075,cap_style="flat") for line,_ in support]])
    if skeleton.is_empty:
        return []
    joined=skeleton.buffer(gap,join_style="mitre").buffer(-gap,join_style="mitre").simplify(.035,preserve_topology=True)
    regions=[]
    for g in geometries(make_valid(joined),"Polygon"):
        # Preserve only enclosed building-sized regions. An isolated wall
        # fragment or perimeter gap does not establish a slab.
        face = Polygon(g.exterior)
        infill = face.area-g.area
        if face.area>22 and infill>max(8,face.area*.16):
            regions.append(face)
    return regions


def xy_points(ring):
    return [[round(x,6),round(y,6)] for x,y in list(ring.coords)[:-1]]


def from_adjacent(polygon, old, new, tolerance):
    original = old.get("anchors", {})
    destination = new.get("anchors", {})
    names = sorted(original.keys() & destination.keys())
    if len(names) < 2:
        raise ValueError(f'{old["id"]} 和 {new["id"]} 缺少用于传递楼板的共名轴网交点')
    points = [original[k] for k in names]
    targets = [destination[k] for k in names]
    ax, ay = (sum(row[i] for row in points) / len(points) for i in range(2))
    bx, by = (sum(row[i] for row in targets) / len(targets) for i in range(2))
    dot = cross = 0.0
    for (x, y), (u, v) in zip(points, targets):
        dot += (x-ax)*(u-bx) + (y-ay)*(v-by)
        cross += (x-ax)*(v-by) - (y-ay)*(u-bx)
    norm = math.hypot(dot, cross)
    if norm < 1e-6:
        raise ValueError("共名轴网交点重合")
    c, s = dot / norm, cross / norm
    tx, ty = bx-c*ax+s*ay, by-s*ax-c*ay
    if any(math.hypot(c*x-s*y+tx-u, s*x+c*y+ty-v) > 2*tolerance
           for (x, y), (u, v) in zip(points, targets)):
        raise ValueError("相邻楼层轴网超差，无法传递楼板轮廓")
    return affinity.affine_transform(polygon, [c,-s,s,c,tx,ty])


def matching_wall_fragments(arc, wall_axes):
    end_band = arc.line.buffer(.23)
    radius = math.dist(arc.center, arc.line.coords[0])
    duplicates = []
    for wall, axis in wall_axes:
        if not .12 <= wall["thickness"] <= .24 or axis.length > .9 or not end_band.covers(axis):
            continue
        outer = [math.dist(arc.center, p) + wall["thickness"] / 2 for p in axis.coords]
        if all(abs(r - radius) < .025 for r in outer):
            duplicates.append((wall["id"], axis.length))
    if len(duplicates) >= 3 and sum(length for _, length in duplicates) >= arc.line.length * .55:
        return {id for id, _ in duplicates}
    return set()


def curtain_runs(candidates, arcs, boundary, level, source_padding):
    found=[]
    coverage=Polygon()
    if boundary is None or boundary.is_empty:
        return found, set()
    on_boundary=boundary.buffer(source_padding)
    hosted = {opening.get("wall") for opening in level.get("openings", [])}
    wall_axes = [(w, LineString([w["a"], w["b"]])) for w in level["walls"]
                 if math.dist(w["a"], w["b"]) > .2]
    wall_bands = [(w["id"], axis.buffer(w["thickness"] / 2, cap_style="flat"))
                  for w, axis in wall_axes]
    opaque = unary_union([band for _, band in wall_bands]).buffer(.06)
    straight_union = unary_union([line for line, _ in candidates if line.length >= .65])
    duplicate_walls = set()
    tangents = []
    for arc in sorted(arcs, key=lambda rail: rail.line.length, reverse=True):
        line = arc.line
        if line.length < .55 or line.intersection(coverage).length >= line.length * .65:
            continue
        a, b = line.coords[0], line.coords[-1]
        boundary_fraction = line.intersection(on_boundary).length / line.length
        if boundary_fraction < .6 and (boundary_fraction < .4 or
                not all(straight_union.distance(Point(p)) <= .32 for p in (a, b))):
            continue
        arc_duplicates = set()
        if line.intersection(opaque).length >= line.length * .75:
            arc_duplicates = matching_wall_fragments(arc, [(w, axis) for w, axis in wall_axes
                                                           if w["id"] not in hosted])
            if not arc_duplicates:
                continue
            remaining = unary_union([band for id, band in wall_bands if id not in arc_duplicates]).buffer(.06)
            if line.intersection(remaining).length >= line.length * .25:
                continue
        duplicate_walls.update(arc_duplicates)
        found.append({"id":f"CURTAIN-{len(found)+1:03}","a":list(a),"b":list(b),"sill":.25,
                      "source":arc.source,"arc":{"center":list(arc.center),"sweep":arc.sweep}})
        for p, sign in ((a, -1), (b, 1)):
            x, y = p[0] - arc.center[0], p[1] - arc.center[1]
            outward = math.copysign(1, arc.sweep) * sign / math.hypot(x, y)
            tangents.append((p, (-y * outward, x * outward)))
        # Multiple drafting rails can describe the same glazed curve.
        coverage = coverage.union(line.buffer(.24, cap_style="flat"))

    def joins_arc(line):
        a, b = line.coords[0], line.coords[-1]
        for start, end in ((a, b), (b, a)):
            for p, (x, y) in tangents:
                if math.dist(p, start) < .015 and ((end[0] - start[0]) * x +
                        (end[1] - start[1]) * y) >= line.length * .999:
                    return True
        return False

    if duplicate_walls:
        opaque = unary_union([band for id, band in wall_bands if id not in duplicate_walls]).buffer(.06)
    ordered = sorted(((joins_arc(line), line, src) for line, src in candidates),
                     key=lambda item: (item[0], item[1].length), reverse=True)
    for joins, line, src in ordered:
        if line.length<.65:
            continue
        # A CAD rail with an exact tangent connection can extend beyond an inferred slab outline.
        visible_extent = line if joins else line.intersection(on_boundary)
        exact=visible_extent.difference(opaque).difference(coverage)
        for visible in geometries(exact,"LineString"):
            if visible.length<.55:
                continue
            a,b=visible.coords[0],visible.coords[-1]
            found.append({"id":f"CURTAIN-{len(found)+1:03}","a":list(a),"b":list(b),"sill":.25,"source":src})
            coverage=coverage.union(visible.buffer(.24,cap_style="flat"))
    return found, duplicate_walls


def update_curtains(level, rule, rails, arcs, boundary):
    level["curtain_walls"], duplicates = curtain_runs(rails, arcs, boundary, level,
                                                     rule.get("curtain_tolerance", 1.4))
    if duplicates:
        level["walls"] = [w for w in level["walls"] if w["id"] not in duplicates]


def apply_envelope(doc,project,cfg,curtains_only=False):
    tolerance=project.get("grid_tolerance",.035)
    levels={l["id"]:l for l in project["levels"]}
    rules=cfg["levels"]
    bound={k:tuple(rule["bounds"]) for k,rule in rules.items()}
    rails,guides,arcs=read_boundaries(doc,cfg.get("root"),bound)
    raw_holes={} if curtains_only else {k:[contour(doc,h) for h in spec.get("holes",[])] for k,spec in rules.items()}
    for key,rule in rules.items():
        level=levels[key]
        if curtains_only:
            old = len(level.get("curtain_walls", []))
            footprint = unary_union([Polygon(p["outline"], p.get("holes", [])) for p in level.get("slabs", [])])
            update_curtains(level, rule, rails[key], arcs[key], footprint.boundary)
            total = len(level["curtain_walls"])
            curved = sum("arc" in c for c in level["curtain_walls"])
            level["warnings"] = [warning.replace(f"及 {old} 段幕墙", f"及 {total} 段幕墙")
                                 if warning.startswith("新增 ") else warning for warning in level["warnings"]]
            print(key, "curtains", total, "arcs", curved, "CAD arcs", len(arcs[key]), flush=True)
            continue
        if "label" in rule:
            level["label"]=rule["label"]
        walls=[LineString([w["a"],w["b"]]).buffer(w["thickness"]/2,cap_style="flat")
               for w in level["walls"] if math.dist(w["a"],w["b"])>.2]
        mass=unary_union(walls)
        individual=[(contour(doc,h),"CAD 闭合轮廓 "+h) for h in rule.get("plates",[])]
        if rule.get("projected_plate"):
            parent,handle=rule["projected_plate"]
            projected=from_adjacent(contour(doc,handle),levels[parent],level,tolerance)
            supported=projected.boundary.intersection(mass.buffer(1.4)).length/projected.length
            if supported>=.35:
                individual.append((projected,"依据同轴闭合轮廓 "+handle+f" 和本层墙线推定，边线吻合 {supported:.0%}"))
        if not individual or rule.get("supplement"):
            seeded=unary_union([p for p,_ in individual])
            derived=perimeter(mass,rails[key]+guides[key]+[(arc.line,arc.source) for arc in arcs[key]],rule.get("gap",2.0))
            for p in derived:
                remaining=p.difference(seeded.buffer(.025))
                for part in geometries(remaining,"Polygon"):
                    if part.area>65:
                        individual.append((part,"原图墙线和外轮廓推定"))
        holes=list(raw_holes[key])
        for parent in rule.get("holes_from",[]):
            holes.extend(from_adjacent(p,levels[parent],level,tolerance) for p in raw_holes[parent])
        prior=unary_union([Polygon(s["outline"],s.get("holes",[])) for s in level.get("slabs",[])])
        new=[]
        for polygon,source in individual:
            selected=[h for h in holes if polygon.covers(h) and polygon.boundary.distance(h)>.001]
            form=make_valid(polygon.difference(unary_union(selected)).difference(prior))
            for panel in geometries(form,"Polygon"):
                if panel.area<10:
                    continue
                ids={s["id"] for s in level.get("slabs",[])}
                id=f"ENVELOPE-SLAB-{len(new)+1:02}"
                if id in ids:
                    raise ValueError(f"{key} 已生成楼板，请从原始工程重新运行")
                new.append({"id":id,"outline":xy_points(panel.exterior),
                            "holes":[xy_points(h) for h in panel.interiors],
                            "source":source,"thickness":rule.get("thickness",.20)})
                prior=prior.union(panel)
        level.setdefault("slabs",[]).extend(new)
        footprint=unary_union([Polygon(p["outline"],p.get("holes",[])) for p in level["slabs"]])
        exterior_offset=rule.get("wall_tolerance",.95)
        envelope = footprint.boundary if not footprint.is_empty else LineString()
        exterior_band=envelope.buffer(exterior_offset)
        for wall in level["walls"]:
            axis=LineString([wall["a"],wall["b"]])
            wall["exterior"]=axis.length>0 and exterior_band.intersection(axis).length>=axis.length*.48
        update_curtains(level, rule, rails[key], arcs[key], envelope)
        exterior_count=sum(w["exterior"] for w in level["walls"])
        level["warnings"].append(f"新增 {len(new)} 块楼板、{sum(len(p['holes']) for p in new)} 处板洞及 {len(level['curtain_walls'])} 段幕墙。无板厚标注处暂用 200 mm，幕墙高度及分格为示意。")
        if any("推定" in p["source"] for p in new):
            level["warnings"].append("部分板边由平面轮廓推定，待按结构板图复核。")
        if not new:
            level["warnings"].append("本层轮廓未闭合，未增加推定楼板。")
        print(key,"slabs",len(new),"area",round(footprint.area,1),"holes",
              sum(len(p["holes"]) for p in new),"exterior walls",exterior_count,
              "curtains",len(level["curtain_walls"]),"CAD candidates",len(rails[key]),flush=True)
    return project


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("drawing",type=Path)
    parser.add_argument("project",type=Path)
    parser.add_argument("rules",type=Path)
    parser.add_argument("output",type=Path)
    parser.add_argument("--curtains-only",action="store_true",help="更新已有楼板项目的幕墙")
    args=parser.parse_args()
    if args.output.resolve()==args.project.resolve():
        raise ValueError("请将补建模型保存为新项目")
    doc=ezdxf.readfile(args.drawing)
    project=json.loads(args.project.read_text(encoding="utf-8-sig"))
    rules=json.loads(args.rules.read_text(encoding="utf-8-sig"))
    project=apply_envelope(doc,project,rules,args.curtains_only)
    args.output.parent.mkdir(parents=True,exist_ok=True)
    args.output.write_text(json.dumps(project,ensure_ascii=False,separators=(",",":")),encoding="utf-8")


if __name__=="__main__":
    main()
