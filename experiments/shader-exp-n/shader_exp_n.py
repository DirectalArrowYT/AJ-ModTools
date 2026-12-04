# Shader exp N (2026-12-04): L/M opaque sprites drew BLACK although geometry/depth were right. L's colour came only from
# material PARAMETERS (TestColor*Gain via MI), so a material uniform buffer that is not bound/misread on AJ's sprite path
# would give 0. N: same big emitter, opaque unlit sprite material with a HARD-CODED Constant3Vector magenta*4 emissive,
# no parameters, no MI (material used directly). N magenta => parameters/material UB are the broken part; N black => pixel
# output itself is lost on the sprite path.
import unreal
D = '/Game/ModTest/Shader'; L = []
AT = unreal.AssetToolsHelpers.get_asset_tools(); EAL = unreal.EditorAssetLibrary; MEL = unreal.MaterialEditingLibrary
for n in ('M_ShaderTest_N_SpriteLiteral', 'PS_ShaderTest_N'):
    if EAL.does_asset_exist(D + '/' + n): EAL.delete_asset(D + '/' + n)
m = AT.create_asset('M_ShaderTest_N_SpriteLiteral', D, unreal.Material, unreal.MaterialFactoryNew())
m.set_editor_property('shading_model', unreal.MaterialShadingModel.MSM_UNLIT); m.set_editor_property('blend_mode', unreal.BlendMode.BLEND_OPAQUE)
m.set_editor_property('used_with_particle_sprites', True)
c = MEL.create_material_expression(m, unreal.MaterialExpressionConstant3Vector, 0, 0)
c.set_editor_property('constant', unreal.LinearColor(4, 0, 4, 1))
MEL.connect_material_property(c, '', unreal.MaterialProperty.MP_EMISSIVE_COLOR)
MEL.recompile_material(m); EAL.save_loaded_asset(m)
L.append('N ' + unreal.UrFxBuilder.make_test_sprite_system(D + '/PS_ShaderTest_N', m, 200.0, 5.0, 50, 20.0))
EAL.save_asset(D + '/PS_ShaderTest_N')
open('D:/UEBake/logs/shader_exp_n.txt', 'w').write('\n'.join(L) + '\n')
