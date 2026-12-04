# Shader boundary experiments B-E (2026-12-03), same pattern as A: M default GREEN, MI overrides MAGENTA.
# B translucent unlit cube, C textured unlit cube (Texture2D + shared wrap sampler), D default-lit opaque cube,
# E Cascade sprite ParticleSystem with a translucent unlit particle material (ParticleColor x stripes).
import unreal
D = '/Game/ModTest/Shader'; L = []
AT = unreal.AssetToolsHelpers.get_asset_tools(); EAL = unreal.EditorAssetLibrary; MEL = unreal.MaterialEditingLibrary
NAMES = ['M_ShaderTest_%s' % k for k in ('B_TransUnlit', 'C_TexUnlit', 'D_Lit', 'E_Sprite')] + \
        ['MI_ShaderTest_%s' % k for k in 'BCDE'] + ['SM_ShaderTest_%s' % k for k in 'BCD'] + ['PS_ShaderTest_E', 'T_ShaderTest_Checker']
for n in NAMES:
    if EAL.does_asset_exist(D + '/' + n): EAL.delete_asset(D + '/' + n)
t = unreal.AssetImportTask(); t.filename = 'D:/ClaudeScratch/uebake/shr/T_ShaderTest_Checker.png'; t.destination_path = D
t.automated = True; t.save = True; AT.import_asset_tasks([t]); tex = unreal.load_asset(D + '/T_ShaderTest_Checker')

def stripes(m, x0=-900):
    E = lambda cls, x, y: MEL.create_material_expression(m, cls, x, y)
    uv = E(unreal.MaterialExpressionTextureCoordinate, x0, 0)
    pan = E(unreal.MaterialExpressionPanner, x0 + 150, 0); pan.set_editor_property('speed_x', 0.5)
    MEL.connect_material_expressions(uv, '', pan, 'Coordinate')
    msk = E(unreal.MaterialExpressionComponentMask, x0 + 300, 0); msk.set_editor_property('r', True); msk.set_editor_property('g', False)
    MEL.connect_material_expressions(pan, '', msk, '')
    k = E(unreal.MaterialExpressionConstant, x0 + 300, 150); k.set_editor_property('r', 25.0)
    mul = E(unreal.MaterialExpressionMultiply, x0 + 450, 0); MEL.connect_material_expressions(msk, '', mul, 'A'); MEL.connect_material_expressions(k, '', mul, 'B')
    sn = E(unreal.MaterialExpressionSine, x0 + 600, 0); MEL.connect_material_expressions(mul, '', sn, '')
    h = E(unreal.MaterialExpressionConstant, x0 + 600, 150); h.set_editor_property('r', 0.5)
    mh = E(unreal.MaterialExpressionMultiply, x0 + 750, 0); MEL.connect_material_expressions(sn, '', mh, 'A'); MEL.connect_material_expressions(h, '', mh, 'B')
    ad = E(unreal.MaterialExpressionAdd, x0 + 900, 0); MEL.connect_material_expressions(mh, '', ad, 'A'); MEL.connect_material_expressions(h, '', ad, 'B')
    return ad

def colour(m, gain=4.0):
    E = lambda cls, x, y: MEL.create_material_expression(m, cls, x, y)
    col = E(unreal.MaterialExpressionVectorParameter, 0, 300); col.set_editor_property('parameter_name', 'TestColor')
    col.set_editor_property('default_value', unreal.LinearColor(0, 1, 0, 1))
    g = E(unreal.MaterialExpressionScalarParameter, 0, 450); g.set_editor_property('parameter_name', 'Gain'); g.set_editor_property('default_value', gain)
    cg = E(unreal.MaterialExpressionMultiply, 150, 300); MEL.connect_material_expressions(col, '', cg, 'A'); MEL.connect_material_expressions(g, '', cg, 'B')
    return cg

def mul(m, a, b, x, y):
    n = MEL.create_material_expression(m, unreal.MaterialExpressionMultiply, x, y)
    MEL.connect_material_expressions(a, '', n, 'A'); MEL.connect_material_expressions(b, '', n, 'B'); return n

def new_m(name, shading, blend):
    m = AT.create_asset(name, D, unreal.Material, unreal.MaterialFactoryNew())
    m.set_editor_property('shading_model', shading); m.set_editor_property('blend_mode', blend); return m

def finish(m, key, magenta_gain=None):
    MEL.recompile_material(m); EAL.save_loaded_asset(m)
    mi = AT.create_asset('MI_ShaderTest_' + key, D, unreal.MaterialInstanceConstant, unreal.MaterialInstanceConstantFactoryNew())
    mi.set_editor_property('parent', m)
    MEL.set_material_instance_vector_parameter_value(mi, 'TestColor', unreal.LinearColor(1, 0, 1, 1))
    MEL.update_material_instance(mi); EAL.save_loaded_asset(mi); return mi

def cube(key, mi):
    EAL.duplicate_asset('/Engine/BasicShapes/Cube', D + '/SM_ShaderTest_' + key)
    sm = unreal.load_asset(D + '/SM_ShaderTest_' + key); sm.set_material(0, mi); EAL.save_loaded_asset(sm); return sm

# B translucent unlit
m = new_m('M_ShaderTest_B_TransUnlit', unreal.MaterialShadingModel.MSM_UNLIT, unreal.BlendMode.BLEND_TRANSLUCENT)
s = stripes(m); c = colour(m); MEL.connect_material_property(mul(m, s, c, 300, 0), '', unreal.MaterialProperty.MP_EMISSIVE_COLOR)
op = MEL.create_material_expression(m, unreal.MaterialExpressionConstant, 300, 200); op.set_editor_property('r', 0.6)
MEL.connect_material_property(op, '', unreal.MaterialProperty.MP_OPACITY)
L.append('B ' + cube('B', finish(m, 'B')).get_path_name())
# C textured unlit (Texture2D, shared wrap sampler)
m = new_m('M_ShaderTest_C_TexUnlit', unreal.MaterialShadingModel.MSM_UNLIT, unreal.BlendMode.BLEND_OPAQUE)
s = stripes(m)
ts = MEL.create_material_expression(m, unreal.MaterialExpressionTextureSampleParameter2D, 0, -300)
ts.set_editor_property('parameter_name', 'TestTex'); ts.set_editor_property('texture', tex)
ts.set_editor_property('sampler_source', unreal.SamplerSourceMode.SSM_WRAP_WORLD_GROUP_SETTINGS)
pan2 = MEL.create_material_expression(m, unreal.MaterialExpressionPanner, -200, -300); pan2.set_editor_property('speed_y', 0.25)
uv2 = MEL.create_material_expression(m, unreal.MaterialExpressionTextureCoordinate, -350, -300)
MEL.connect_material_expressions(uv2, '', pan2, 'Coordinate'); MEL.connect_material_expressions(pan2, '', ts, 'UVs')
c = colour(m); tc = mul(m, ts, c, 300, -200)
MEL.connect_material_property(tc, '', unreal.MaterialProperty.MP_EMISSIVE_COLOR)
L.append('C ' + cube('C', finish(m, 'C')).get_path_name())
# D default lit opaque
m = new_m('M_ShaderTest_D_Lit', unreal.MaterialShadingModel.MSM_DEFAULT_LIT, unreal.BlendMode.BLEND_OPAQUE)
s = stripes(m); c = colour(m, 1.0); MEL.connect_material_property(mul(m, s, c, 300, 0), '', unreal.MaterialProperty.MP_BASE_COLOR)
r = MEL.create_material_expression(m, unreal.MaterialExpressionConstant, 300, 200); r.set_editor_property('r', 0.4)
MEL.connect_material_property(r, '', unreal.MaterialProperty.MP_ROUGHNESS)
L.append('D ' + cube('D', finish(m, 'D')).get_path_name())
# E Cascade sprite, translucent unlit particle material
m = new_m('M_ShaderTest_E_Sprite', unreal.MaterialShadingModel.MSM_UNLIT, unreal.BlendMode.BLEND_TRANSLUCENT)
m.set_editor_property('used_with_particle_sprites', True)
pc = MEL.create_material_expression(m, unreal.MaterialExpressionParticleColor, 0, -300)
s = stripes(m); c = colour(m); sc = mul(m, s, c, 300, 0); em = mul(m, sc, pc, 450, 0)
MEL.connect_material_property(em, '', unreal.MaterialProperty.MP_EMISSIVE_COLOR)
MEL.connect_material_property(pc, 'A', unreal.MaterialProperty.MP_OPACITY)
mi = finish(m, 'E')
L.append('E ' + unreal.UrFxBuilder.make_test_sprite_system(D + '/PS_ShaderTest_E', mi, 60.0))
EAL.save_asset(D + '/PS_ShaderTest_E')
open('D:/UEBake/logs/shader_exp_be.txt', 'w').write('\n'.join(L) + '\n')
