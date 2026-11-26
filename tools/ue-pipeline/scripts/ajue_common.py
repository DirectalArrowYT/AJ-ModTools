"""Shared helpers for the AJ editor scripts in this folder (UE 5.4 editor Python, headless).

Imported by ue_build_costume.py and ue_build_accessory.py. It needs the `unreal` module, so it only runs
inside the editor (UnrealEditor-Cmd ... -run=pythonscript).

What it does:
- import files (PNG, .uemodel) with no dialogs;
- make stand-in assets at the paths where AJ keeps its real ones (parents, physics assets, anim BPs);
- build a MaterialInstanceConstant from an exported material JSON (FModel / CUE4Parse property JSON).

Stand-ins are never packed. The cooked asset only stores their path, and AJ loads its own asset at that path.
"""
import json
import os

import unreal

at = unreal.AssetToolsHelpers.get_asset_tools()
mel = unreal.MaterialEditingLibrary
eal = unreal.EditorAssetLibrary

# Stub master materials. Only the stand-in parents use them, so they are never packed.
# The paths are inside our own folder name, so they can't collide with a real AJ asset.
STUB_DIR = '/Game/ModStubs/Mat'
STUB_OPAQUE = STUB_DIR + '/M_ModStub_Masked'
STUB_TRANSLUCENT = STUB_DIR + '/M_ModStub_Translucent'

# Parameter names the stub masters declare. These are the toon parameters we saw on AJ's character parents.
# Add your own with env AJ_STUB_SCALARS / AJ_STUB_VECTORS / AJ_STUB_TEXTURES (comma lists).
# A stub master is made once. Delete /Game/ModStubs to rebuild it after you change the lists.
STUB_TEXTURES = ['ColorTexture']
STUB_SCALARS = ['CascadeShadowFactor', 'RimThreshould', 'RimColorScale', 'RimThreshouldY', 'RefractionDepthBias',
                'CellShadingLutV', 'ToonLightArea', 'Transparency']
STUB_VECTORS = ['AmeComiShadowFrequency', 'ToonRimLightColor', 'ShadowColor']


def _env_list(name):
    return [x for x in os.environ.get(name, '').split(',') if x]


class Log:
    """Line log to a file. The editor's own log is huge, so each script writes a short one."""

    def __init__(self, path):
        os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
        self.f = open(path, 'w')

    def __call__(self, *a):
        self.f.write(' '.join(str(x) for x in a) + '\n')
        self.f.flush()


def import_file(src, dest_dir, name=None):
    """Import one file with no dialog. Returns the imported object paths (empty on failure)."""
    t = unreal.AssetImportTask()
    t.filename = src
    t.destination_path = dest_dir
    if name:
        t.destination_name = name
    t.automated = True
    t.save = True
    t.replace_existing = True
    at.import_asset_tasks([t])
    return list(t.imported_object_paths)


def fresh(path, cls, factory):
    """Create an asset at path, deleting what was there."""
    if eal.does_asset_exist(path):
        eal.delete_asset(path)
    d, n = path.rsplit('/', 1)
    return at.create_asset(n, d, cls, factory)


def standin(path, cls, factory=None):
    """Load the asset at path, or create an empty one there. For assets AJ already ships (never pack these)."""
    if not eal.does_asset_exist(path):
        d, n = path.rsplit('/', 1)
        at.create_asset(n, d, cls, factory)
    return unreal.load_asset(path)


def standin_anim_bp(path, skeleton):
    """Stand-in AnimBlueprint (e.g. the post-process anim BP). Returns its generated class."""
    f = unreal.AnimBlueprintFactory()
    f.set_editor_property('target_skeleton', skeleton)
    f.set_editor_property('parent_class', unreal.AnimInstance)
    return standin(path, unreal.AnimBlueprint, f).generated_class()


def gpath(object_path):
    """Exported object path -> /Game path: 'HeroGame/Content/X/T_a.0' -> '/Game/X/T_a'."""
    p = object_path.rsplit('.', 1)[0]
    if 'Content/' not in p:
        raise ValueError('not a content path: ' + object_path)
    return '/Game/' + p.split('Content/', 1)[1]


def _stub_master(path, translucent):
    if eal.does_asset_exist(path):
        return unreal.load_asset(path)
    m = fresh(path, unreal.Material, unreal.MaterialFactoryNew())
    m.set_editor_property('blend_mode', unreal.BlendMode.BLEND_TRANSLUCENT if translucent else unreal.BlendMode.BLEND_MASKED)
    white = unreal.load_asset('/Engine/EngineResources/WhiteSquareTexture')
    y = 0
    for i, name in enumerate(STUB_TEXTURES + _env_list('AJ_STUB_TEXTURES')):
        e = mel.create_material_expression(m, unreal.MaterialExpressionTextureSampleParameter2D, -600, y)
        e.set_editor_property('parameter_name', name)
        e.set_editor_property('texture', white)
        if i == 0:
            mel.connect_material_property(e, 'RGB', unreal.MaterialProperty.MP_BASE_COLOR)
        y += 300
    for name in STUB_VECTORS + _env_list('AJ_STUB_VECTORS'):
        e = mel.create_material_expression(m, unreal.MaterialExpressionVectorParameter, -900, y)
        e.set_editor_property('parameter_name', name)
        y += 200
    for name in STUB_SCALARS + _env_list('AJ_STUB_SCALARS'):
        e = mel.create_material_expression(m, unreal.MaterialExpressionScalarParameter, -900, y)
        e.set_editor_property('parameter_name', name)
        y += 120
    mel.recompile_material(m)
    eal.save_loaded_asset(m)
    return m


_parents = {}


def parent(path):
    """The parent MI at an AJ path. If the project doesn't have it, make a stand-in MI there on a stub master.
    Parents with 'Translucent' in the name get the translucent stub."""
    if path not in _parents:
        if not eal.does_asset_exist(path):
            translucent = 'Translucent' in path
            mi = fresh(path, unreal.MaterialInstanceConstant, unreal.MaterialInstanceConstantFactoryNew())
            mel.set_material_instance_parent(mi, _stub_master(STUB_TRANSLUCENT if translucent else STUB_OPAQUE, translucent))
            eal.save_loaded_asset(mi)
        _parents[path] = unreal.load_asset(path)
    return _parents[path]


def linear_color(c):
    return unreal.LinearColor(c.get('R', 1), c.get('G', 1), c.get('B', 1), c.get('A', 1))


def texture(object_path, content_root, remap=None, log=None, lod_group=None):
    """Texture for a material parameter.
    - Engine textures ('Engine/Content/...') are referenced as they are (the game ships them).
    - Game textures: if the /Game path (after remap) is already in the project, use it. Else import
      <content_root>/<path>.png to that path.
    remap: {source /Game path: /Game path to use}, for a texture the game already ships in another folder."""
    if object_path.startswith('Engine/Content/'):
        return unreal.load_asset('/Engine/' + object_path.rsplit('.', 1)[0][len('Engine/Content/'):])
    src_gp = gpath(object_path)
    gp = (remap or {}).get(src_gp, src_gp)
    if not eal.does_asset_exist(gp):
        png = content_root + src_gp[len('/Game'):] + '.png'
        if not os.path.exists(png):
            if log:
                log('  missing png', png)
            return None
        d, n = gp.rsplit('/', 1)
        import_file(png, d, n)
        t = unreal.load_asset(gp)
        if t and lod_group is not None:
            t.set_editor_property('lod_group', lod_group)
            eal.save_loaded_asset(t)
    return unreal.load_asset(gp)


def read_material_json(jf, default_parent):
    """Read an exported material JSON. Returns (properties, own /Game path or None).
    Two formats:
    - property JSON (a list; [0]['Properties'] has Parent, TextureParameterValues, ...). Its own path is [0]['Package'].
    - FModel's material-data JSON (a dict with Textures / Scalars / Colors). It has no parent, so default_parent
      (an exported object path like 'HeroGame/Content/.../MI_x.0') is used."""
    raw = json.load(open(jf))
    if isinstance(raw, dict):
        p = {'Parent': {'ObjectPath': default_parent},
             'TextureParameterValues': [{'ParameterInfo': {'Name': k}, 'ParameterValue': v}
                                        for k, v in raw.get('Textures', {}).items() if not k.startswith('T_')],
             'ScalarParameterValues': [{'ParameterInfo': {'Name': k}, 'ParameterValue': v} for k, v in raw.get('Scalars', {}).items()],
             'VectorParameterValues': [{'ParameterInfo': {'Name': k}, 'ParameterValue': v} for k, v in raw.get('Colors', {}).items()]}
        return p, None
    own = raw[0].get('Package') or ''
    return raw[0]['Properties'], (gpath(own + '.0') if 'Content/' in own else None)


def build_mic(props, dest, content_root, remap=None, log=None, lod_group=None):
    """MaterialInstanceConstant at dest from material properties (see read_material_json)."""
    mi = fresh(dest, unreal.MaterialInstanceConstant, unreal.MaterialInstanceConstantFactoryNew())
    mel.set_material_instance_parent(mi, parent(gpath(props['Parent']['ObjectPath'])))
    for t in props.get('TextureParameterValues', []):
        tx = texture(t['ParameterValue']['ObjectPath'], content_root, remap, log, lod_group)
        if tx:
            mel.set_material_instance_texture_parameter_value(mi, t['ParameterInfo']['Name'], tx)
    for s in props.get('ScalarParameterValues', []):
        mel.set_material_instance_scalar_parameter_value(mi, s['ParameterInfo']['Name'], s['ParameterValue'])
    for v in props.get('VectorParameterValues', []):
        mel.set_material_instance_vector_parameter_value(mi, v['ParameterInfo']['Name'], linear_color(v['ParameterValue']))
    eal.save_loaded_asset(mi)
    return mi
