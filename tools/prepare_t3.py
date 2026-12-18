# /// script
# requires-python = ">=3.11"
# dependencies = ["ezdxf==1.4.4"]
# ///
"""Extract BIM inputs and a reference overlay from dimensioned T3 floor plans."""

import argparse
from collections import Counter, defaultdict
from itertools import pairwise
import json
import math
from pathlib import Path
import re
from statistics import median

import ezdxf


def xy(v):
    return v[0],v[1]


def metres(v):
    return [round(x / 1000, 8) for x in v]


def layer(e):
    return e.dxf.layer.rsplit("$0$", 1)[-1].upper()


def lines(e):
    kind = e.dxftype()
    if kind == "LINE":
        return [(xy(e.dxf.start), xy(e.dxf.end))]
    if kind in ("ARC", "CIRCLE"):
        return list(pairwise(map(xy, e.flattening(8))))
    if kind in ("LWPOLYLINE", "POLYLINE"):
        return [seg for child in e.virtual_entities() for seg in lines(child)]
    return []


def projection(a, b, u):
    offset = -a[0] * u[1] + a[1] * u[0]
    lo, hi = sorted((a[0] * u[0] + a[1] * u[1], b[0] * u[0] + b[1] * u[1]))
    return offset, lo, hi


def point(u, t, n):
    return [u[0] * t - u[1] * n, u[1] * t + u[0] * n]


def angle(a, b):
    value = math.atan2(b[1] - a[1], b[0] - a[0]) % math.pi
    return round(value / 0.0001) if min(value, math.pi - value) > 0.0001 else 0


def unit(k):
    if k == 0:
        return 1.0,0.0
    if k == 15708:
        return 0.0,1.0
    return math.cos(k*0.0001),math.sin(k*0.0001)


def union(items, gap=1.0):
    out = []
    for lo, hi in sorted(items):
        if out and lo <= out[-1][1] + gap:
            out[-1] = (out[-1][0], max(hi, out[-1][1]))
        else:
            out.append((lo, hi))
    return out


def residual(lo, hi, used):
    cursor = lo
    for start, end in used:
        if start >= hi:
            break
        if end <= cursor:
            continue
        if start > cursor:
            yield cursor, start
        cursor = max(cursor, end)
    if cursor < hi:
        yield cursor, hi


THICKNESSES = (75, 90, 100, 110, 120, 125, 140, 150, 180, 190, 200, 220, 240,
               250, 260, 280, 300, 350, 370, 400, 450, 500, 550, 600)


def wall_ribbons(edges):
    directions = defaultdict(lambda: defaultdict(list))
    for a, b in edges:
        if math.dist(a, b) < 70:
            continue
        k = angle(a, b)
        u = unit(k)
        n, lo, hi = projection(a, b, u)
        if k not in (0, 15708):
            # For diagonal lines use their actual direction as the projection.
            d = math.dist(a, b)
            ux, uy = (b[0]-a[0])/d, (b[1]-a[1])/d
            if ux*u[0]+uy*u[1] < 0:
                ux,uy = -ux,-uy
            u = round(ux,7),round(uy,7)
            n,lo,hi = projection(a,b,u)
        directions[u][round(n, 2)].append((lo, hi))
    ribbons = defaultdict(list)
    accepted = 0.0
    source = 0.0
    for u, entries in directions.items():
        faces = [(n, lo, hi) for n in sorted(entries) for lo, hi in union(entries[n])]
        source += sum(hi-lo for _,lo,hi in faces)
        candidates = []
        for i, (n, a, b) in enumerate(faces):
            for j in range(i + 1, len(faces)):
                m, c, d = faces[j]
                thickness = m - n
                if thickness > 610:
                    break
                if thickness < 74:
                    continue
                lo, hi = max(a, c), min(b, d)
                shorter = min(b-a,d-c)
                if hi-lo < max(70,shorter*0.24):
                    continue
                deviation = min(abs(thickness - standard) for standard in THICKNESSES)
                end = min(abs(a-c), 650) + min(abs(b-d), 650)
                score = deviation*0.018 + end*0.00013 + (1-(hi-lo)/shorter)*0.6 + thickness*0.00017
                candidates.append((score, i, j, lo, hi))
        occupied = defaultdict(list)
        for _, i, j, lo, hi in sorted(candidates):
            n, m = faces[i][0], faces[j][0]
            n0 = round((n+m)/2, 2)
            width = round(m-n, 2)
            uncovered = union(occupied[i]+occupied[j], gap=0)
            for start, end in residual(lo,hi,uncovered):
                if end-start < 62:
                    continue
                occupied[i] = union(occupied[i]+[(start,end)],gap=0)
                occupied[j] = union(occupied[j]+[(start,end)],gap=0)
                ribbons[u,n0,width].append((start,end))
                accepted += 2*(end-start)
    return {key: union(spans, gap=5) for key,spans in ribbons.items()}, accepted/max(source,1)


def symbol_info(e):
    if e.dxftype() != "INSERT":
        return None
    block = e.block()
    if block is None:
        return None
    tag = next((a.dxf.text for a in e.attribs if a.dxf.text.strip()), "")
    name = e.dxf.name.upper()
    children = list(block)
    hinges = {(round(c.dxf.center.x, 4), round(c.dxf.center.y, 4))
              for c in children if c.dxftype()=="ARC"}
    is_door = layer(e).startswith("DOOR") or bool(re.match(r"^[A-Z]*M\d",tag))
    is_door |= "DORLIB" in name and 0 < len(hinges) <= 2
    is_window = "WINLIB" in name or "WIN2D" in name or bool(re.match(r"^[A-Z]*C\d",tag))
    if not (is_door or is_window or "DORLIB" in name):
        return None
    width = abs(e.dxf.xscale)
    if not 350 <= width <= 6500:
        return None
    axis = math.radians(e.dxf.rotation)
    kind = "door" if is_door else "window"
    code = re.fullmatch(r"[A-Z]*[MC](\d\d)(\d\d)[A-Z]?",tag.strip().upper())
    height = 2.1 if is_door else 1.35
    if code and abs(int(code[1])*100-width)<=175 and 6<=int(code[2])<=60:
        height=int(code[2])/10
    leaves = len(hinges) if is_door and len(hinges) in (1,2) else None
    return (xy(e.dxf.insert),(math.cos(axis),math.sin(axis)),width,kind,height,leaves,tag,e.dxf.handle)


def attach_symbols(ribbons,symbols):
    jobs=defaultdict(list)
    seen=set()
    unmatched=0
    for p,d,width,kind,height,leaves,tag,handle in sorted(symbols,key=lambda o: not bool(o[6])):
        identity=round(p[0]/30),round(p[1]/30),round(width/30),kind
        if identity in seen:
            continue
        seen.add(identity)
        options=[]
        for key,spans in ribbons.items():
            u,n,thick=key
            if abs(u[0]*d[0]+u[1]*d[1])<0.995:
                continue
            lateral=abs(-u[1]*p[0]+u[0]*p[1]-n)
            if lateral>thick/2+45:
                continue
            t=p[0]*u[0]+p[1]*u[1]
            a,b=t-width/2,t+width/2
            if any(lo-55<=a and b<=hi+55 for lo,hi in spans):
                options.append((lateral,key,a,b))
                continue
            left=min((abs(hi-a) for lo,hi in spans if lo<a),default=1e9)
            right=min((abs(lo-b) for lo,hi in spans if hi>b),default=1e9)
            if left<=165 and right<=165:
                options.append((lateral+(left+right)*0.22+6,key,a,b))
        options.sort()
        if not options or (len(options)>1 and options[1][0]-options[0][0]<3):
            unmatched+=1
            continue
        _,key,a,b=options[0]
        jobs[key].append((a,b,p,d,width,kind,height,leaves,tag,handle))
    walls=[]
    openings=[]
    for (u,n,t),spans in ribbons.items():
        additions=jobs[u,n,t]
        hosts=union(spans+[(a,b) for a,b,*_ in additions],gap=172 if additions else 5)
        for a,b in hosts:
            name=f"W-{len(walls)+1:04}"
            walls.append({"id":name,"a":metres(point(u,a,n)),"b":metres(point(u,b,n)),"thickness":t/1000})
            for l,r,p,d,width,kind,h,leaves,tag,handle in additions:
                if l < a-0.1 or r>b+0.1:
                    continue
                openings.append({"id":f"O-{handle}","kind":kind,"at":metres(p),"direction":d,
                                 "width":width/1000,"height":h,"sill":0 if kind=="door" else 0.9,
                                 "wall":name,"leaves":leaves,"tag":tag or None})
    return walls,openings,unmatched


def stairs(lineset):
    groups=defaultdict(list)
    for a,b in lineset:
        dist=math.dist(a,b)
        if not 850<=dist<=3000:
            continue
        k=angle(a,b)
        u=unit(k)
        n,lo,hi=projection(a,b,u)
        groups[k,round(lo/22),round(hi/22)].append((n,lo,hi))
    found=[]
    centres=[]
    for (k,_,_),rows in groups.items():
        rows=sorted(set((round(n,1),lo,hi) for n,lo,hi in rows))
        sequences=[]
        for row in rows:
            if sequences and row[0]-sequences[-1][-1][0]<72:
                continue
            if sequences and 155<=row[0]-sequences[-1][-1][0]<=385:
                sequences[-1].append(row)
            else:
                sequences.append([row])
        for flight in sequences:
            if not 5<=len(flight)<=28:
                continue
            spacing=[b[0]-a[0] for a,b in pairwise(flight)]
            step=median(spacing)
            if max(abs(s-step) for s in spacing)>42:
                continue
            u=unit(k)
            t=median((a+b)/2 for _,a,b in flight)
            a=point(u,t,flight[0][0])
            b=point(u,t,flight[-1][0])
            centre=[(x+y)/2 for x,y in zip(a,b)]
            if any(math.dist(centre,c)<350 for c in centres):
                continue
            centres.append(centre)
            found.append({"id":f"STAIR-{len(found)+1:03}","runs":[{"a":metres(a),"b":metres(b),
                          "width":median(hi-lo for _,lo,hi in flight)/1000,"risers":len(flight)}]})
    return found


def axes(axis_lines,bubbles):
    out=[]
    for a,b in axis_lines:
        span=math.dist(a,b)
        if span<4000:
            continue
        u=tuple((b[i]-a[i])/span for i in range(2))
        n, lo, hi = projection(a,b,u)
        hits=[]
        for p,tag in bubbles:
            q=abs(-u[1]*p[0]+u[0]*p[1]-n)
            t=u[0]*p[0]+u[1]*p[1]
            if q<=120 and lo-3500<=t<=hi+3500:
                hits.append((min(abs(t-lo),abs(t-hi)),tag))
        name=min(hits)[1] if hits else ""
        out.append({"name":name,"a":metres(a),"b":metres(b)})
    return out


def grid_signature(grids):
    by=defaultdict(list)
    for g in grids:
        a,b=g["a"],g["b"]
        if not g["name"]:
            continue
        x=abs(a[0]-b[0])
        y=abs(a[1]-b[1])
        if min(x,y)<0.025:
            dim=int(x>y)
            by[(dim,g["name"])].append((a[dim]+b[dim])/2)
    return {k:median(v) for k,v in by.items() if max(v)-min(v)<0.03}


def grid_offset(main, other, dim):
    differences=[main[key]-other[key] for key in main.keys() & other.keys() if key[0]==dim]
    bins=Counter(round(v,2) for v in differences)
    if not bins:
        raise ValueError(f"缺少方向 {dim} 的共名轴线")
    best,n=bins.most_common(1)[0]
    agreed=[v for v in differences if abs(v-best)<0.012]
    if n<2:
        raise ValueError(f"轴线偏移无法复核，方向 {dim}，测得 {differences}")
    return median(agreed),len(agreed)


def column_offset(base, subject):
    centres=lambda l:{tuple(round(sum(p[i] for p in col["outline"])/len(col["outline"]),2)
                            for i in (0,1)) for col in l["columns"]}
    a,b=centres(base),centres(subject)
    votes=Counter((round(x0-x1,2),round(y0-y1,2))
                  for x0,y0 in a for x1,y1 in b if abs(x0-x1)<30)
    ranked=votes.most_common(8)
    if not ranked or ranked[0][1]<5:
        raise ValueError("匹配的柱定位点少于五个，无法推定平面偏移")
    def samples(level,axis,shift=(0.0,0.0)):
        pts=set()
        for w in level["walls"]:
            a,b=w["a"],w["b"]
            if abs(b[axis]-a[axis])<0.6 or abs(b[1-axis]-a[1-axis])>0.025:
                continue
            n=round((a[1-axis]+b[1-axis])*10+20*shift[1-axis])
            lo,hi=sorted([a[axis]+shift[axis],b[axis]+shift[axis]])
            pts.update((n,s) for s in range(math.ceil(lo*4),math.floor(hi*4)+1))
        return pts
    reference=[samples(base,axis) for axis in (0,1)]
    scores=[]
    for shift,n in ranked:
        overlap=sum(len(samples(subject,axis,shift)&reference[axis]) for axis in (0,1))
        scores.append((n*20+overlap,n,shift,overlap))
    scores.sort(reverse=True)
    _,n,(dx,dy),overlap=scores[0]
    return dx,dy,n,overlap


def anonymous_offset(base,subject,dim):
    def lines_in_direction(level):
        return {round(a[dim],4) for g in level["grids"] for a,b in [(g["a"],g["b"])]
                if abs(a[dim]-b[dim])<0.025}
    main=lines_in_direction(base)
    other=lines_in_direction(subject)
    votes=Counter(round(a-b,2) for a in main for b in other)
    ranked=votes.most_common(2)
    if not ranked or ranked[0][1]<4 or (len(ranked)>1 and ranked[0][1]<ranked[1][1]+2):
        raise ValueError(f"无轴号的轴线间距无法唯一对齐，方向 {dim}：{ranked}")
    return ranked[0]


def floor(space, config):
    x0,y0,x1,y1=config["bounds"]
    in_region=lambda p:x0<=p[0]<=x1 and y0<=p[1]<=y1
    buckets=defaultdict(list)
    reference=[]
    symbols=[]
    bubbles=[]
    cols=[]
    detail={"WALL","WALL-MOVE","COLUMN","WINDOW","A-WINDOW","DOOR","DOOR_FIRE","STAIR","S_STAIR","S_E_STAIR","AXIS","A-CURTWALL","CURTWALL"}
    for e in space:
        lyr=layer(e)
        if lyr not in detail:
            continue
        typ=e.dxftype()
        if typ=="INSERT":
            p=xy(e.dxf.insert)
            if not in_region(p):
                continue
            if lyr in {"WINDOW","A-WINDOW","DOOR","DOOR_FIRE"} and (symbol:=symbol_info(e)):
                symbols.append(symbol)
            if lyr=="AXIS":
                bubbles.extend((p,a.dxf.text.strip()) for a in e.attribs if a.dxf.text.strip())
            if lyr=="COLUMN":
                vertices=[p for child in e.virtual_entities() for a,b in lines(child) for p in (a,b)]
                if vertices:
                    lo=tuple(min(p[i] for p in vertices) for i in range(2))
                    hi=tuple(max(p[i] for p in vertices) for i in range(2))
                    if all(75<hi[i]-lo[i]<3500 for i in range(2)):
                        cols.append({"id":"COL-"+e.dxf.handle,"outline":[metres(c) for c in (lo,(hi[0],lo[1]),hi,(lo[0],hi[1]))]})
            if lyr in {"COLUMN","WINDOW","A-WINDOW","DOOR","DOOR_FIRE","WALL"}:
                reference.extend({"a":metres(a),"b":metres(b),"layer":lyr}
                                 for child in e.virtual_entities() for a,b in lines(child) if in_region(a) and in_region(b))
            continue
        for a,b in lines(e):
            if in_region(a) and in_region(b):
                buckets[lyr].append((a,b))
                reference.append({"a":metres(a),"b":metres(b),"layer":lyr})
    ribbons,supported=wall_ribbons(buckets["WALL"])
    walls,openings,unmatched=attach_symbols(ribbons,symbols)
    flight=stairs(buckets["STAIR"])
    warnings=[f"墙边线按双线配对生成，有效线长覆盖 {supported:.1%}。青色原图线可用于复核。",
              f"{unmatched} 个门窗图块需确认宿主；已生成门窗的高度依据编号或默认值。",
              f"已定位 {len(flight)} 个踏步组，梯段上下方向和楼板开洞待按楼梯详图确认。",
              "柱按 CAD 符号外包矩形生成。幕墙、非承重改造线和楼板范围已保留可读的原图线。"]
    return {"id":config["id"],"label":config["label"],"source":config.get("source"),"height":config.get("height"),
            "elevation":config.get("elevation"),"alignment":"grid","walls":walls,"openings":openings,
            "stairs":flight,"columns":cols,"grids":axes(buckets["AXIS"],bubbles),"reference":reference,"warnings":warnings}


def main():
    p=argparse.ArgumentParser()
    p.add_argument("source",type=Path)
    p.add_argument("config",type=Path)
    p.add_argument("output",type=Path)
    args=p.parse_args()
    config=json.loads(args.config.read_text(encoding="utf-8-sig"))
    doc=ezdxf.readfile(args.source)
    levels=[]
    for entry in config["levels"]:
        space=doc.blocks.get(entry["block"]) if entry.get("block") else doc.modelspace()
        level=floor(space,entry)
        print(level["label"],*(f"{k}={len(level[k])}" for k in ("walls","openings","stairs","grids","reference")),flush=True)
        levels.append(level)
    base=next((l for l in levels if l["id"]==config.get("datum")),levels[0])
    main_grid=grid_signature(base["grids"])
    shifts=[]
    for i,(level,entry) in enumerate(zip(levels,config["levels"])):
        if "shift" in entry:
            dx,dy=entry["shift"]
        elif level is base:
            dx,dy=0,0
        elif level["grids"]:
            signature=grid_signature(level["grids"])
            offsets=[]
            for dim in (0,1):
                try:
                    offsets.append(grid_offset(main_grid,signature,dim))
                except ValueError:
                    offsets.append(anonymous_offset(base,level,dim))
            (dx,nx),(dy,ny)=offsets
            print(level["id"],"axis shift",dx,dy,"matching axes",nx,ny,flush=True)
        else:
            dx,dy,n,overlap=column_offset(base,level)
            level["warnings"].append(f"本层由 {n} 个同位柱中心和重复墙线定位，原底图未给出可识别的独立轴线。")
            print(level["id"],"column shift",dx,dy,"coincident centres",n,"wall overlap samples",overlap,flush=True)
        shifts.append((dx,dy))
    dx0,dy0=shifts[0]
    for level,(dx,dy) in zip(levels,shifts):
        x,y=dx0-dx,dy0-dy
        level["anchors"]={"grid-0":[x,y],"grid-1":[40+x,y],"grid-2":[x,30+y]}
        # Keep the independently selected survey anchors authoritative.
        level["grids"]=[dict(g,name="") for g in level["grids"]]
    levels[0]["elevation"]=config.get("base_elevation",0)
    out={"name":config["name"],"default_storey_height":config.get("default_storey_height",3.3),"levels":levels}
    args.output.parent.mkdir(parents=True,exist_ok=True)
    args.output.write_text(json.dumps(out,ensure_ascii=False,separators=(",",":")),encoding="utf-8")


if __name__ == "__main__":
    main()
