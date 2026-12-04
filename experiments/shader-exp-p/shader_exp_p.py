# Shader exp P (2026-12-04): AJ sprite shader maps carry TBasePassPSFNoLightMapPolicySkylight, ours (unlit) do not; stock only compiles it for LIT materials.
# material PARAMETERS (TestColor*Gain via MI), so a material uniform buffer that is not bound/misread on AJ's sprite path
# would give 0. N: same big emitter, opaque unlit sprite material with a HARD-CODED Constant3Vector magenta*4 emissive,
# no parameters, no MI (material used directly). N magenta => parameters/material UB are the broken part; N black => pixel
# output itself is lost on the sprite path.
import unreal
D = '/Game/ModTest/Shader'; L = []
AT = unreal.AssetToolsHelpers.get_asset_tools(); EAL = unreal.EditorAssetLibrary; MEL = unreal.MaterialEditingLibrary
for n in ('M_ShaderTest_P_SpriteLitEmissive', 'PS_ShaderTest_P'):
    if EAL.does_asset_exist(D + '/' + n): EAL.delete_asset(D + '/' + n)
m = AT.create_asset('M_ShaderTest_P_SpriteLitEmissive', D, unreal.Material, unreal.MaterialFactoryNew())
m.set_editor_property('shading_model', unreal.MaterialShadingModel.MSM_DEFAULT_LIT); m.set_editor_property('blend_mode', unreal.BlendMode.BLEND_OPAQUE)
m.set_editor_property('used_with_particle_sprites', True)
c = MEL.create_material_expression(m, unreal.MaterialExpressionConstant3Vector, 0, 0)
c.set_editor_property('constant', unreal.LinearColor(4, 0, 4, 1))
MEL.connect_material_property(c, '', unreal.MaterialProperty.MP_EMISSIVE_COLOR)
bc = MEL.create_material_expression(m, unreal.MaterialExpressionConstant3Vector, 0, 200)
bc.set_editor_property('constant', unreal.LinearColor(0, 0, 0, 1))
MEL.connect_material_property(bc, '', unreal.MaterialProperty.MP_BASE_COLOR)
MEL.recompile_material(m); EAL.save_loaded_asset(m)
L.append('P ' + unreal.UrFxBuilder.make_test_sprite_system(D + '/PS_ShaderTest_P', m, 200.0, 5.0, 50, 20.0))
EAL.save_asset(D + '/PS_ShaderTest_P')
open('D:/UEBake/logs/shader_exp_p.txt', 'w').write('\n'.join(L) + '\n')
