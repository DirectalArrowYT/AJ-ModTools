"""stage.flatten / sublevels on made-up level JSON (the shapes CUE4Parse writes; no game data)."""
import math
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / 'devloop'))
import stage  # noqa: E402


def ref(kind, pkg, inner):
    return {'ObjectName': "%s'%s:%s'" % (kind, pkg.rsplit('/', 1)[-1], inner), 'ObjectPath': pkg + '.0'}


LVL = 'HeroGame/Content/Stage/St900/St900'
BP = '/Game/Stage/St900/BP_box'


def level():
    return [
        {'Type': 'BP_box_C', 'Name': 'BP_box_2', 'Outer': ref('Level', LVL, 'PersistentLevel'), 'Properties': {}},
        {'Type': 'SceneComponent', 'Name': 'Root', 'Outer': ref('BP_box_C', LVL, 'PersistentLevel.BP_box_2'),
         'Properties': {'RelativeLocation': {'X': 100, 'Y': 0, 'Z': 0},
                        'RelativeRotation': {'Pitch': 0, 'Yaw': 90, 'Roll': 0}}},
        # mesh + scale come from the blueprint template; the location is the level's own
        {'Type': 'StaticMeshComponent', 'Name': 'Box', 'Outer': ref('BP_box_C', LVL, 'PersistentLevel.BP_box_2'),
         'Template': {'ObjectName': "StaticMeshComponent'BP_box_C:Box_GEN_VARIABLE'", 'ObjectPath': BP + '.1'},
         'Properties': {'RelativeLocation': {'X': 10, 'Y': 0, 'Z': 0},
                        'AttachParent': ref('SceneComponent', LVL, 'PersistentLevel.BP_box_2.Root')}},
        {'Type': 'InstancedStaticMeshComponent', 'Name': 'Rocks', 'Outer': ref('Level', LVL, 'PersistentLevel'),
         'Properties': {'StaticMesh': {'ObjectPath': 'HeroGame/Content/Stage/St900/SM_rock.0'},
                        'OverrideMaterials': [{'ObjectPath': '/Game/Stage/St900/MI_rock.MI_rock'}, None]},
         'PerInstanceSMData': [
             {'TransformData': {'Translation': {'X': 1, 'Y': 2, 'Z': 3}, 'Rotation': {'X': 0, 'Y': 0, 'Z': 0, 'W': 1},
                                'Scale3D': {'X': 2, 'Y': 2, 'Z': 2}}},
             {'TransformData': {'Translation': {'X': 5, 'Y': 0, 'Z': 0}, 'Rotation': {'X': 0, 'Y': 0, 'Z': 0, 'W': 1},
                                'Scale3D': {'X': 1, 'Y': 1, 'Z': 1}}}]},
        {'Type': 'StaticMeshComponent', 'Name': 'Col', 'Outer': ref('Level', LVL, 'PersistentLevel'),
         'Properties': {'StaticMesh': {'ObjectPath': 'HeroGame/Content/Stage/St900/SM_col.0'}, 'bHiddenInGame': True}},
        {'Type': 'StaticMeshComponent', 'Name': 'Empty', 'Outer': ref('Level', LVL, 'PersistentLevel'), 'Properties': {}},
        {'Type': 'PointLightComponent', 'Name': 'Lamp', 'Outer': ref('Level', LVL, 'PersistentLevel'),
         'Properties': {'RelativeLocation': {'X': 0, 'Y': 0, 'Z': 300}, 'Intensity': 5000}},
        {'Type': 'LevelStreamingDynamic', 'Name': 'Sub', 'Properties': {
            'WorldAsset': {'AssetPathName': '/Game/Stage/St900/SubLevels/St900_A.St900_A', 'SubPathString': ''}}},
    ]


BP_PKG = [{'Type': 'StaticMeshComponent', 'Name': 'Box_GEN_VARIABLE',
           'Properties': {'StaticMesh': {'ObjectPath': '/Game/Stage/St900/SM_box.SM_box'},
                          'RelativeScale3D': {'X': 3, 'Y': 3, 'Z': 3}}}]


def near(a, b):
    return all(abs(x - y) < 1e-6 for x, y in zip(a, b))


class StageTest(unittest.TestCase):
    def setUp(self):
        self.asked = []

        def load(p):
            self.asked.append(p)
            return BP_PKG if p == BP else None
        self.r = stage.flatten(level(), load)
        self.by = {m['name']: m for m in self.r['meshes']}

    def test_template_and_attach(self):
        b = self.by['Box']
        self.assertEqual(b['mesh'], '/Game/Stage/St900/SM_box')
        self.assertEqual(b['owner'], 'BP_box_2')
        self.assertEqual(b['owner_class'], 'BP_box_C')
        # Box is 10 along X in Root's space; Root is at X=100 turned 90 degrees, so Box lands at (100, 10, 0)
        self.assertTrue(near(b['loc'], (100, 10, 0)), b['loc'])
        self.assertTrue(near(b['scale'], (3, 3, 3)))
        self.assertEqual(self.asked.count(BP), 1)   # the template package is read once

    def test_instances(self):
        r0, r1 = self.by['Rocks_0'], self.by['Rocks_1']
        self.assertEqual(r0['mesh'], '/Game/Stage/St900/SM_rock')
        self.assertTrue(near(r0['loc'], (1, 2, 3)) and near(r0['scale'], (2, 2, 2)))
        self.assertTrue(near(r1['loc'], (5, 0, 0)))
        self.assertEqual(r0['materials'], ['/Game/Stage/St900/MI_rock', None])

    def test_hidden_skipped_lights(self):
        self.assertTrue(self.by['Col']['hidden'])
        self.assertFalse(self.by['Box']['hidden'])
        self.assertEqual(self.r['skipped'], {'no mesh': 1})
        self.assertEqual(len(self.r['lights']), 1)
        self.assertTrue(near(self.r['lights'][0]['loc'], (0, 0, 300)))

    def test_sublevels(self):
        self.assertEqual(stage.sublevels(level()), ['/Game/Stage/St900/SubLevels/St900_A'])

    def test_rotation(self):
        q = stage.q_from_rot({'Yaw': 90})
        self.assertTrue(near(stage.qrot(q, (1, 0, 0)), (0, 1, 0)))
        q = stage.q_from_rot({'Pitch': 90})
        self.assertTrue(near(stage.qrot(q, (1, 0, 0)), (0, 0, 1)))
        q = stage.q_from_rot({'Roll': 90})
        self.assertTrue(near(stage.qrot(q, (0, 1, 0)), (0, 0, -1)))   # as UE's FRotationMatrix: roll tips Y down
        self.assertAlmostEqual(sum(c * c for c in stage.q_from_rot({'Pitch': 20, 'Yaw': 30, 'Roll': 40})), 1.0)
        self.assertTrue(math.isclose(stage.q_from_rot({})[3], 1.0))


if __name__ == '__main__':
    unittest.main()
