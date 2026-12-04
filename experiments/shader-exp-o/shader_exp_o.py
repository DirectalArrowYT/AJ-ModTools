# Shader exp O (2026-12-04): N (literal magenta opaque SPRITE) drew black with correct depth, so colour is lost on AJ's
# Cascade sprite path. O = the same big emitter switched to a Cascade MESH emitter (TypeDataMesh, own cube copy, override
# material) with a literal magenta unlit opaque material flagged for mesh particles. O magenta => sprite VF specific;
# O black => all Cascade particle VFs (or the particle pass) lose colour.
import unreal
D = '/Game/ModTest/Shader'; L = []
AT = unreal.AssetToolsHelpers.get_asset_tools(); EAL = unreal.EditorAssetLibrary; MEL = unreal.MaterialEditingLibrary
for n in ('M_ShaderTest_O_MeshPartLiteral', 'SM_ShaderTest_O', 'PS_ShaderTest_O'):
    if EAL.does_asset_exist(D + '/' + n): EAL.delete_asset(D + '/' + n)
m = AT.create_asset('M_ShaderTest_O_MeshPartLiteral', D, unreal.Material, unreal.MaterialFactoryNew())
m.set_editor_property('shading_model', unreal.MaterialShadingModel.MSM_UNLIT); m.set_editor_property('blend_mode', unreal.BlendMode.BLEND_OPAQUE)
m.set_editor_property('used_with_mesh_particles', True)
c = MEL.create_material_expression(m, unreal.MaterialExpressionConstant3Vector, 0, 0)
c.set_editor_property('constant', unreal.LinearColor(4, 0, 4, 1))
MEL.connect_material_property(c, '', unreal.MaterialProperty.MP_EMISSIVE_COLOR)
MEL.recompile_material(m); EAL.save_loaded_asset(m)
EAL.duplicate_asset('/Engine/BasicShapes/Cube', D + '/SM_ShaderTest_O')
sm = unreal.load_asset(D + '/SM_ShaderTest_O'); sm.set_material(0, m); EAL.save_loaded_asset(sm)
L.append('O ' + unreal.UrFxBuilder.make_test_sprite_system(D + '/PS_ShaderTest_O', m, 1.5, 5.0, 50, 20.0))
L.append('O ' + unreal.UrFxBuilder.set_test_emitter_mesh(D + '/PS_ShaderTest_O.PS_ShaderTest_O', sm))
EAL.save_asset(D + '/PS_ShaderTest_O')
open('D:/UEBake/logs/shader_exp_o.txt', 'w').write('\n'.join(L) + '\n')
