# Shader exp Q (2026-12-04): sprites from OUR stock cook draw black in AJ (N/L/M/P) while AJ's Primitive UB, View reads and
# shader-type sets match. Q uses AJ's OWN opaque unlit sprite material /Game/Stage/FluidNinjaLive/Core/Materials/M_SolidColor
# (vector param 'Color'). A local STUB with the same path/param stands in so the editor can reference it; the stub is NOT packed,
# so in game the PS/MI bind AJ's cooked material and AJ-compiled sprite shaders.
# Q1 = big sprite emitter with M_SolidColor directly; Q2 = same emitter with MI_ShaderTest_Q2 (parent M_SolidColor, Color magenta*4).
import unreal
D = '/Game/ModTest/Shader'; SD = '/Game/Stage/FluidNinjaLive/Core/Materials'; L = []
AT = unreal.AssetToolsHelpers.get_asset_tools(); EAL = unreal.EditorAssetLibrary; MEL = unreal.MaterialEditingLibrary
for n in (D + '/MI_ShaderTest_Q2', D + '/PS_ShaderTest_Q1', D + '/PS_ShaderTest_Q2', SD + '/M_SolidColor'):
    if EAL.does_asset_exist(n): EAL.delete_asset(n)
m = AT.create_asset('M_SolidColor', SD, unreal.Material, unreal.MaterialFactoryNew())
m.set_editor_property('shading_model', unreal.MaterialShadingModel.MSM_UNLIT); m.set_editor_property('blend_mode', unreal.BlendMode.BLEND_OPAQUE)
m.set_editor_property('used_with_particle_sprites', True)
c = MEL.create_material_expression(m, unreal.MaterialExpressionVectorParameter, 0, 0)
c.set_editor_property('parameter_name', 'Color'); c.set_editor_property('default_value', unreal.LinearColor(0, 1, 0, 1))
MEL.connect_material_property(c, '', unreal.MaterialProperty.MP_EMISSIVE_COLOR)
MEL.recompile_material(m); EAL.save_loaded_asset(m)
mi = AT.create_asset('MI_ShaderTest_Q2', D, unreal.MaterialInstanceConstant, unreal.MaterialInstanceConstantFactoryNew())
mi.set_editor_property('parent', m)
MEL.set_material_instance_vector_parameter_value(mi, 'Color', unreal.LinearColor(4, 0, 4, 1))
MEL.update_material_instance(mi); EAL.save_loaded_asset(mi)
for key, mat in (('Q1', m), ('Q2', mi)):
    L.append(key + ' ' + unreal.UrFxBuilder.make_test_sprite_system(D + '/PS_ShaderTest_' + key, mat, 200.0, 5.0, 50, 20.0))
    EAL.save_asset(D + '/PS_ShaderTest_' + key)
open('D:/UEBake/logs/shader_exp_q.txt', 'w').write('\n'.join(L) + '\n')
