import sys
from pathlib import Path

import bpy


source, destination = map(Path, sys.argv[sys.argv.index("--") + 1 :])
bpy.ops.wm.read_factory_settings(use_empty=True)
if source.suffix.lower() == ".fbx":
    bpy.ops.import_scene.fbx(filepath=str(source), use_anim=False)
else:
    bpy.ops.import_scene.gltf(filepath=str(source))
depsgraph = bpy.context.evaluated_depsgraph_get()

# Evaluate the assembly in Blender world space so transforms on parent
# empties and nested meshes are reflected in the family geometry.
start = 1
with destination.open("w", encoding="utf-8", newline="\n") as obj:
    obj.write("# Imported mesh, Blender world axes, metre\n")
    for original in bpy.context.scene.objects:
        if original.type != "MESH":
            continue
        evaluated = original.evaluated_get(depsgraph)
        mesh = evaluated.to_mesh()
        try:
            matrix = evaluated.matrix_world
            mesh.calc_loop_triangles()
            if not mesh.loop_triangles:
                continue
            for vertex in mesh.vertices:
                x, y, z = matrix @ vertex.co
                obj.write(f"v {x:.9g} {y:.9g} {z:.9g}\n")
            flipped = matrix.to_3x3().determinant() < 0
            for face in mesh.loop_triangles:
                a, b, c = (i + start for i in face.vertices)
                if flipped:
                    b, c = c, b
                obj.write(f"f {a} {b} {c}\n")
            start += len(mesh.vertices)
        finally:
            evaluated.to_mesh_clear()
if start == 1:
    raise ValueError("Imported file has no surface mesh geometry")
