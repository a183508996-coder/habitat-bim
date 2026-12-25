# /// script
# requires-python = ">=3.11"
# dependencies = ["ezdxf==1.4.4"]
# ///
"""Recover bounded Tianzheng proxy geometry for a selected DXF block and region."""

import argparse
from collections import Counter, defaultdict
import json
import math
from pathlib import Path
import struct

import ezdxf
from ezdxf import bbox
from ezdxf.math import Matrix44
from prepare_t3 import layer, lines, metres, require_anchors, stairs, xy


def proxy(entity):
    fields = []
    class_id = None
    handles = []
    reading = False
    for code, value in entity.acdb_proxy_entity:
        if code == 91:
            class_id = int(value)
        if code in (92, 93, 160, 161):
            reading = code in (93, 161)
        if code == 310 and reading:
            fields.append(bytes(value))
        if code in (330, 340, 350, 360):
            handles.append(str(value))
    return class_id, b"".join(fields), handles


class Bits:
    def __init__(self, data):
        self.data = data
        self.end = len(data)*8
        self.word = int.from_bytes(data,"big")

    def get(self, pos, count):
        if pos<0 or pos+count>self.end:
            raise ValueError("payload overrun")
        return (self.word >> (self.end-pos-count)) & (2**count-1)

    def double(self, pos):
        flag=self.get(pos,2)
        if flag==0:
            raw=self.get(pos+2,64).to_bytes(8,"big")
            return struct.unpack("<d",raw)[0],pos+66
        if flag==1:
            return 1.0,pos+2
        if flag==2:
            return 0.0,pos+2
        raise ValueError("invalid bit double")

    def doubles(self,start,n):
        values=[]
        for _ in range(n):
            value,start=self.double(start)
            values.append(value)
        return values,start


def wall_points(payload, accepted):
    if len(payload)<34 or len(payload)>240:
        return
    bit=Bits(payload)
    # Modern proxy records in this drawing store six bit doubles at the
    # end, followed by the last partial byte of record flags/padding.
    candidates=list(range(max(20,bit.end-280),bit.end-256))
    candidates.extend(i for i in range(52,min(bit.end-134,630)) if i not in candidates)
    for start in candidates:
        try:
            xyz,end=bit.doubles(start,6)
        except ValueError:
            continue
        a,b=xyz[:3],xyz[3:]
        if not all(math.isfinite(v) and (v==0 or 0.001<=abs(v)<1e9) for v in xyz):
            continue
        if abs(a[2])>50000 or abs(a[2]-b[2])>0.01:
            continue
        if not 35<math.dist(a[:2],b[:2])<220000:
            continue
        if max(abs(v) for v in (*a[:2],*b[:2]))<1:
            continue
        if accepted(a,b):
            return a,b


def transforms(space,matrix=None,prefix="",seen=()):
    if matrix is None:
        matrix=Matrix44()
    for e in space:
        if e.dxftype()=="INSERT":
            if e.dxf.name in seen or len(seen)>=12:
                continue
            blk=e.block()
            if blk is not None:
                yield from transforms(blk,e.matrix44() @ matrix,prefix+e.dxf.handle+">",(*seen,e.dxf.name))
        else:
            yield e,matrix,prefix


def model_walls(doc, roots, survey_x):
    classes=list(doc.classes.classes.values())
    decoded=[]
    rejected=Counter()
    openings=[]
    for root in roots:
        block=doc.blocks.get(root)
        if block is None:
            raise ValueError(f"DXF block missing: {root}")
        for e,m,prefix in transforms(block,seen=(root,)):
            if e.dxftype()!="ACAD_PROXY_ENTITY":
                continue
            cid,payload,handles=proxy(e)
            if cid is None or not 500<=cid<500+len(classes):
                continue
            kind=classes[cid-500].dxf.name
            if kind=="TCH_OPENING":
                openings.append((root,prefix,e.dxf.handle,m,payload,handles))
                continue
            if kind!="TCH_WALL":
                continue
            def in_survey(a,b):
                return all(survey_x[0]-40000<=p.x<=survey_x[1]+40000 and -600000<=p.y<3100000
                           for p in (m.transform(a),m.transform(b)))
            result=wall_points(payload,in_survey)
            if not result:
                rejected[root]+=1
                continue
            a,b=(tuple(m.transform(p)) for p in result)
            decoded.append((root,prefix+e.dxf.handle,a,b))
    return decoded,openings,rejected


def symbols(doc,openings,walls):
    by_handle={(root,handle):(a,b) for root,handle,a,b in walls}
    styles={}
    output=defaultdict(list)
    for root,prefix,name,m,payload,handles in openings:
        if len(handles)<3 or len(payload)<18 or len(payload)>80:
            continue
        # DXF proxies preserve the 2D symbol, 3D symbol and hosting wall handles.
        symbol2d,symbol3d,host=handles[:3]
        if (root,prefix+host) not in by_handle:
            continue
        key=symbol2d,symbol3d
        if key not in styles:
            entity2d=doc.entitydb.get(symbol2d)
            entity3d=doc.entitydb.get(symbol3d)
            styles[key]=None
            if (entity2d is not None and entity3d is not None and
                entity2d.dxftype()==entity3d.dxftype()=="BLOCK_RECORD"):
                name2d=entity2d.dxf.name.upper()
                block2d=doc.blocks.get(entity2d.dxf.name)
                block3d=doc.blocks.get(entity3d.dxf.name)
                measured=bbox.extents(block3d)
                width,height=measured.size.x,measured.size.z
                if 300<width<7000 and 400<height<5000:
                    typ="door" if "DORLIB" in name2d or "DOOR" in name2d else "window"
                    hinges={xy(e.dxf.center) for e in block2d.query("ARC")}
                    leaves=len(hinges) if typ=="door" and len(hinges) in (1,2) else None
                    styles[key]=(width,height,typ,leaves)
        style=styles[key]
        if style is None:
            continue
        a,b=by_handle[root,prefix+host]
        dx,dy=b[0]-a[0],b[1]-a[1]
        span=math.hypot(dx,dy)
        if span<50:
            continue
        ux,uy=dx/span,dy/span
        bit=Bits(payload)
        width,height,typ,leaves=style
        options=[]
        for pos in range(30,min(270,bit.end-132)):
            try:
                (x,y),_=bit.doubles(pos,2)
            except ValueError:
                continue
            if not all(math.isfinite(n) and (n==0 or 0.001<=abs(n)<1e8) for n in (x,y)):
                continue
            world=m.transform((x,y,0))
            u,v=world.x-a[0],world.y-a[1]
            t,dist=ux*u+uy*v,abs(ux*v-uy*u)
            if dist<12 and width/2-12<=t<=span-width/2+12:
                options.append((dist,pos,(a[0]+ux*t,a[1]+uy*t)))
        if options:
            _,_,xy0=min(options)
            output[root,prefix+host].append({"id":"O-"+prefix+name,"at":metres(xy0),"wall":prefix+host,
                "width":width/1000,"height":height/1000,"sill":0 if typ=="door" else 0.9,"kind":typ,"leaves":leaves,
                "direction":[ux,uy],"tag":f"{name} · 族标称尺寸"})
    return output


def write_levels(doc, walls, openings, config, output):
    plans=[]
    stair_edges=defaultdict(list)
    for root in config["roots"]:
        for entity,matrix,_ in transforms(doc.blocks.get(root),seen=(root,)):
            if layer(entity) not in {"STAIR","S_STAIR","S_E_STAIR"}:
                continue
            stair_edges[root].extend((xy(matrix.transform(a)),xy(matrix.transform(b)))
                                     for a,b in lines(entity))
    for level in config["levels"]:
        x0,y0,x1,y1=level["bounds"]
        inside=lambda p:x0<=p[0]<=x1 and y0<=p[1]<=y1
        selected=[]
        reference=[]
        inserted=[]
        seen=set()
        for block,handle,a,b in walls:
            if block!=level["block"] or not (inside(a) and inside(b)):
                continue
            key=tuple(sorted((tuple(round(n,1) for n in a[:2]),tuple(round(n,1) for n in b[:2]))))
            if key in seen:
                continue
            seen.add(key)
            a,b=metres(a[:2]),metres(b[:2])
            selected.append({"id":handle,"a":a,"b":b,"thickness":level.get("wall_thickness",0.24)})
            reference.append({"a":a,"b":b,"layer":"WALL"})
            inserted.extend(openings[block,handle])
        stair_trace=[(a,b) for a,b in stair_edges[level["block"]] if inside(a) and inside(b)]
        reference.extend({"a":metres(a),"b":metres(b),"layer":"STAIR"} for a,b in stair_trace)
        stepped=stairs(stair_trace)
        grid_name=level.get("grid_block")
        if grid_name:
            offset=level["grid_origin"]
            gt=Matrix44.translate(*offset,0)
            grids=[{"name":"","a":metres(xy(gt.transform(a))),"b":metres(xy(gt.transform(b)))}
                   for e in doc.blocks.get(grid_name) for a,b in lines(e)]
        else:
            grids=[]
        plans.append({"id":level["id"],"label":level["label"],"source":config["source"],"alignment":"grid",
                      "elevation":level.get("elevation"),"height":level.get("height"),"walls":selected,"openings":inserted,
                      "grids":grids,"reference":reference,"stairs":stepped,
                      "anchors":level.get("anchors",{}),
                      "warnings":["已从天正代理记录恢复墙线端点，墙厚按本层暂定值生成。墙端接合及曲墙弧度待复核。",
                                  f"已在可核实的墙上放置 {len(inserted)} 个门窗。平面中心来自图纸，洞口大小暂用引用族标称尺寸。",
                                  f"已建模直线表达的 {len(stepped)} 组踏步。其余楼梯、平台和楼板待补，已保留可提取的楼梯原图线。"]})
        print(level["id"],len(selected),"wall axes",len(inserted),"hosted symbols",len(stepped),"stair runs",flush=True)
    output.write_text(json.dumps({"name":config["name"],"default_storey_height":3.3,"levels":plans},
                                 ensure_ascii=False,separators=(",",":")),encoding="utf-8")


def main():
    args=argparse.ArgumentParser()
    args.add_argument("source",type=Path)
    args.add_argument("config",type=Path)
    args.add_argument("output",type=Path,nargs="?")
    args=args.parse_args()
    cfg=json.loads(args.config.read_text(encoding="utf-8-sig"))
    if args.output and len(cfg["levels"])>1:
        require_anchors(cfg["levels"])
    doc=ezdxf.readfile(args.source)
    walls,opening_candidates,reject=model_walls(doc,cfg["roots"],cfg.get("survey_x",[-1e8,1e8]))
    buckets=defaultdict(list)
    for key,handle,a,b in walls:
        x,y=(a[0]+b[0])/2,(a[1]+b[1])/2
        if cfg.get("survey_x") and not cfg["survey_x"][0] <= x <= cfg["survey_x"][1]:
            continue
        cell=key,round(x/300000),round((y-100000)/300000)
        buckets[cell].append((x,y))
    for (root,x,y),pts in sorted(buckets.items()):
        if len(pts)<4:
            continue
        print(root,x,y,len(pts),tuple(round(f(p[i] for p in pts)) for f in (min,max) for i in (0,1)),flush=True)
    print("Unclassified",dict(reject),flush=True)
    if args.output:
        write_levels(doc,walls,symbols(doc,opening_candidates,walls),cfg,args.output)


if __name__=="__main__":
    main()
