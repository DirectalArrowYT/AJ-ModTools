# Shader boundary experiments F-H (2026-12-03), after B (translucent cube) and E (translucent Cascade sprite) crashed.
# F Cascade sprite with a MASKED unlit particle material, G additive unlit cube,
# H1 translucent cube in MTP_BEFORE_DOF, H2 translucent cube in MTP_AFTER_MOTION_BLUR. Helpers copied from shader_exp_be.py.
import unreal
D = '/Game/ModTest/Shader'; L = []
AT = unreal.AssetToolsHelpers.get_asset_tools(); EAL = unreal.EditorAssetLibrary; MEL = unreal.MaterialEditingLibrary
NAMES = ['M_ShaderTest_%s' % k for k in ('F_SpriteMasked', 'G_Additive', 'H1_TransBeforeDOF', 'H2_TransAfterMB')] + \
        ['MI_ShaderTest_%s' % k for k in ('F', 'G', 'H1', 'H2')] + ['SM_ShaderTest_%s' % k for k in ('G', 'H1', 'H2')] + ['PS_ShaderTest_F']
for n in NAMES:
    if EAL.does_asset_exist(D + '/' + n): EAL.delete_asset(D + '/' + n)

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

def trans_cube(key, mname, blend, tpass=None, opacity=0.6):
    m = new_m(mname, unreal.MaterialShadingModel.MSM_UNLIT, blend)
    if tpass is not None: m.set_editor_property('translucency_pass', tpass)
    s = stripes(m); c = colour(m); MEL.connect_material_property(mul(m, s, c, 300, 0), '', unreal.MaterialProperty.MP_EMISSIVE_COLOR)
    if blend == unreal.BlendMode.BLEND_TRANSLUCENT:
        op = MEL.create_material_expression(m, unreal.MaterialExpressionConstant, 300, 200); op.set_editor_property('r', opacity)
        MEL.connect_material_property(op, '', unreal.MaterialProperty.MP_OPACITY)
    L.append(key + ' ' + cube(key, finish(m, key)).get_path_name())

# F Cascade sprite, MASKED unlit particle material
m = new_m('M_ShaderTest_F_SpriteMasked', unreal.MaterialShadingModel.MSM_UNLIT, unreal.BlendMode.BLEND_MASKED)
m.set_editor_property('used_with_particle_sprites', True)
pc = MEL.create_material_expression(m, unreal.MaterialExpressionParticleColor, 0, -300)
s = stripes(m); c = colour(m); sc = mul(m, s, c, 300, 0); em = mul(m, sc, pc, 450, 0)
MEL.connect_material_property(em, '', unreal.MaterialProperty.MP_EMISSIVE_COLOR)
MEL.connect_material_property(s, '', unreal.MaterialProperty.MP_OPACITY_MASK)
mi = finish(m, 'F')
L.append('F ' + unreal.UrFxBuilder.make_test_sprite_system(D + '/PS_ShaderTest_F', mi, 60.0))
EAL.save_asset(D + '/PS_ShaderTest_F')
trans_cube('G', 'M_ShaderTest_G_Additive', unreal.BlendMode.BLEND_ADDITIVE)
trans_cube('H1', 'M_ShaderTest_H1_TransBeforeDOF', unreal.BlendMode.BLEND_TRANSLUCENT, unreal.MaterialTranslucencyPass.MTP_BEFORE_DOF)
trans_cube('H2', 'M_ShaderTest_H2_TransAfterMB', unreal.BlendMode.BLEND_TRANSLUCENT, unreal.MaterialTranslucencyPass.MTP_AFTER_MOTION_BLUR)
for n in NAMES: L.append('exists %s %s' % (n, EAL.does_asset_exist(D + '/' + n)))
open('D:/UEBake/logs/shader_exp_fh.txt', 'w').write('\n'.join(L) + '\n')
