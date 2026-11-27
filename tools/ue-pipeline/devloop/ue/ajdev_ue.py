"""Shared helpers for the AJDev editor scripts (UE 5.4 editor Python): import, placeholder tags, preview material.

Every asset these scripts make from the game's files is tagged AJDevPlaceholder; `ajdev.py ship` refuses to pack them.
"""
import unreal

tools = unreal.AssetToolsHelpers.get_asset_tools()
EAL = unreal.EditorAssetLibrary


def exists(path):
    return EAL.does_asset_exist(path)


def import_file(f, dest, name):
    t = unreal.AssetImportTask()
    t.filename = f
    t.destination_path = dest
    t.destination_name = name
    t.automated = True
    t.save = True
    t.replace_existing = True
    tools.import_asset_tasks([t])
    return unreal.load_asset('%s/%s.%s' % (dest, name, name))


TAG = 'AJDevPlaceholder'


def mark(a):
    # tag stand-ins so a later import (or a copied project) still knows they are not real game assets
    EAL.set_metadata_tag(a, TAG, '1')
    EAL.save_loaded_asset(a, only_if_is_dirty=False)


def is_marked(path):
    a = unreal.load_asset(path)
    return bool(a) and EAL.get_metadata_tag(a, TAG) == '1'


PREVIEW_MAT = '/Game/AJDev/Preview/M_AJDevPreview'


def preview_material():
    """a plain lit material with a ColorTexture parameter and a ShadowColor tint (made once, never shipped)"""
    if exists(PREVIEW_MAT):
        return unreal.load_asset(PREVIEW_MAT)
    d, n = PREVIEW_MAT.rsplit('/', 1)
    mat = tools.create_asset(n, d, unreal.Material, unreal.MaterialFactoryNew())
    MEL = unreal.MaterialEditingLibrary
    tx = MEL.create_material_expression(mat, unreal.MaterialExpressionTextureSampleParameter2D, -400, 0)
    tx.set_editor_property('parameter_name', 'ColorTexture')
    MEL.connect_material_property(tx, 'RGB', unreal.MaterialProperty.MP_BASE_COLOR)
    rough = MEL.create_material_expression(mat, unreal.MaterialExpressionConstant, -200, 200)
    rough.set_editor_property('r', 1.0)
    MEL.connect_material_property(rough, '', unreal.MaterialProperty.MP_ROUGHNESS)
    spec = MEL.create_material_expression(mat, unreal.MaterialExpressionConstant, -200, 300)
    spec.set_editor_property('r', 0.1)
    MEL.connect_material_property(spec, '', unreal.MaterialProperty.MP_SPECULAR)
    sh = MEL.create_material_expression(mat, unreal.MaterialExpressionVectorParameter, -400, 400)
    sh.set_editor_property('parameter_name', 'ShadowColor')   # kept for reference; the preview is plain lit
    MEL.recompile_material(mat)
    mark(mat)
    return mat


def preview_mics(look):
    """look = {"materials": [{path, color_texture, shadow}], "textures": [{file, dest, name}]} (from ajdev.py):
    imports the textures and makes one preview material instance per game material, at the game's paths, tagged.
    Real (untagged) assets already at those paths are used as they are. Returns (result lines, {path: material})."""
    res = []
    parent = preview_material()
    res.append('placeholder %s' % PREVIEW_MAT)
    tex = {}
    for t in look.get('textures', []):
        p = '%s/%s' % (t['dest'], t['name'])
        if exists(p) and not is_marked(p):
            tex[p] = unreal.load_asset(p)   # a real texture of yours: use it, don't touch it
            continue
        a = unreal.load_asset(p) if exists(p) else import_file(t['file'], t['dest'], t['name'])
        if a:
            mark(a)
            tex[p] = a
            res.append('placeholder %s' % p)
    mics = {}
    MEL = unreal.MaterialEditingLibrary
    for mt in look.get('materials', []):
        p = mt['path']
        if exists(p) and not is_marked(p):
            mics[p] = unreal.load_asset(p)
            continue
        d, n = p.rsplit('/', 1)
        mi = unreal.load_asset(p) if exists(p) else tools.create_asset(n, d, unreal.MaterialInstanceConstant,
                                                                         unreal.MaterialInstanceConstantFactoryNew())
        if not mi:
            continue
        MEL.set_material_instance_parent(mi, parent)
        if mt.get('color_texture') in tex:
            MEL.set_material_instance_texture_parameter_value(mi, 'ColorTexture', tex[mt['color_texture']])
        if mt.get('shadow'):
            MEL.set_material_instance_vector_parameter_value(mi, 'ShadowColor', unreal.LinearColor(*mt['shadow'], 1.0))
        MEL.update_material_instance(mi)
        mark(mi)
        mics[p] = mi
        res.append('placeholder %s' % p)
    return res, mics
