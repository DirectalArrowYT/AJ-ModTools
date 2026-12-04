# Shader boundary experiments I-K (2026-12-04), after F (masked Cascade sprite) and G (additive cube) drew nothing.
# I masked unlit CUBE (base pass, no particles), J masked unlit sprite with a very visible emitter
# (size 200, lifetime 5 s, burst 50 at t=0 + 20/s, looping), K the same emitter with an OPAQUE unlit sprite material.
import unreal
D = '/Game/ModTest/Shader'; L = []
AT = unreal.AssetToolsHelpers.get_asset_tools(); EAL = unreal.EditorAssetLibrary; MEL = unreal.MaterialEditingLibrary
NAMES = ['M_ShaderTest_%s' % k for k in ('I_MaskedCube', 'J_SpriteMaskedBig', 'K_SpriteOpaqueBig')] + \
        ['MI_ShaderTest_%s' % k for k in 'IJK'] + ['SM_ShaderTest_I', 'PS_ShaderTest_J', 'PS_ShaderTest_K']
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

# I masked unlit cube: emissive stripes*colour, opacity mask = stripes
m = new_m('M_ShaderTest_I_MaskedCube', unreal.MaterialShadingModel.MSM_UNLIT, unreal.BlendMode.BLEND_MASKED)
s = stripes(m); c = colour(m); MEL.connect_material_property(mul(m, s, c, 300, 0), '', unreal.MaterialProperty.MP_EMISSIVE_COLOR)
MEL.connect_material_property(s, '', unreal.MaterialProperty.MP_OPACITY_MASK)
L.append('I ' + cube('I', finish(m, 'I')).get_path_name())

def sprite(key, mname, blend, mask):
    m = new_m(mname, unreal.MaterialShadingModel.MSM_UNLIT, blend)
    m.set_editor_property('used_with_particle_sprites', True)
    pc = MEL.create_material_expression(m, unreal.MaterialExpressionParticleColor, 0, -300)
    s = stripes(m); c = colour(m); em = mul(m, mul(m, s, c, 300, 0), pc, 450, 0)
    MEL.connect_material_property(em, '', unreal.MaterialProperty.MP_EMISSIVE_COLOR)
    if mask: MEL.connect_material_property(s, '', unreal.MaterialProperty.MP_OPACITY_MASK)
    mi = finish(m, key)
    L.append(key + ' ' + unreal.UrFxBuilder.make_test_sprite_system(D + '/PS_ShaderTest_' + key, mi, 200.0, 5.0, 50, 20.0))
    EAL.save_asset(D + '/PS_ShaderTest_' + key)
sprite('J', 'M_ShaderTest_J_SpriteMaskedBig', unreal.BlendMode.BLEND_MASKED, True)
sprite('K', 'M_ShaderTest_K_SpriteOpaqueBig', unreal.BlendMode.BLEND_OPAQUE, False)
for n in NAMES: L.append('exists %s %s' % (n, EAL.does_asset_exist(D + '/' + n)))
open('D:/UEBake/logs/shader_exp_ik.txt', 'w').write('\n'.join(L) + '\n')
