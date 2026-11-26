"""Tests for devloop/gen_stubs.py and ajdev.py helpers on a tiny synthetic UE4SS dump (no game files, no editor).

  python3 -m unittest discover -s tests
"""
import importlib.util
import os
import sys
import tempfile
import unittest
from pathlib import Path

DEV = Path(__file__).resolve().parent.parent / 'devloop'
sys.path.insert(0, str(DEV))
import gen_stubs as G  # noqa: E402


def load_ajdev():
    s = importlib.util.spec_from_file_location('ajdev', DEV / 'ajdev.py')
    m = importlib.util.module_from_spec(s)
    s.loader.exec_module(m)
    return m


DUMP = {
    'CoreUObject.hpp': '''
class UObject
{
};
struct FVector
{
    double X;   // 0x0000 (size: 0x8)
};
''',
    'Engine.hpp': '''
class UAnimNotify : public UObject
{
};
class UFXSystemAsset : public UObject
{
};
class UParticleSystem : public UFXSystemAsset
{
};
''',
    'CommonModule.hpp': '''
class UAN_CharacterBase : public UAnimNotify
{
};
class UAN_PlayEffectBase : public UAN_CharacterBase
{
    class UParticleSystem* PSTemplate;   // 0x0038 (size: 0x8)
    FVector RelativeScale3D;   // 0x0040 (size: 0x18)
    uint8 Attached;   // 0x0058 (size: 0x1)
    FName SocketName;   // 0x005C (size: 0x8)
    float float;   // 0x0064 (size: 0x4)
    void SomeFunction(int32 X);
};
class UMadeUp : public UNotInStockEngine
{
    int32 Value;   // 0x0028 (size: 0x4)
};
''',
    'CommonModule_enums.hpp': '''
enum class ECommonThing {
    A = 1,
    B = 2,
    ECommonThing_MAX = 3,
};
enum EPlain {
    None = 0,
    Max = 1,
};
''',
}


class GenStubs(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        d = Path(cls.tmp.name) / 'dump'
        d.mkdir()
        for k, v in DUMP.items():
            (d / k).write_text(v)
        types = G.parse_dump(d)
        g = G.Gen(types, ['CommonModule'], set())
        g.extras = DEV / 'stub_extras'
        cls.out = Path(cls.tmp.name) / 'out'
        g.emit_module('CommonModule', cls.out)
        cls.classes = (cls.out / 'CommonModule/Public/CommonModuleClasses0.h').read_text()
        cls.enums = (cls.out / 'CommonModule/Public/CommonModuleEnums.h').read_text()

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def test_properties(self):
        c = self.classes
        self.assertIn('class COMMONMODULE_API UAN_PlayEffectBase : public UAN_CharacterBase', c)
        self.assertIn('TObjectPtr<UParticleSystem> PSTemplate;', c)
        self.assertIn('FVector RelativeScale3D = FVector::ZeroVector;', c)
        self.assertIn('bool Attached = false;', c)          # bitfield bool printed as uint8
        self.assertNotIn('SomeFunction', c)                 # functions are not properties
        self.assertNotRegex(c, r'\bfloat float\b')          # C++ keyword as a name is dropped

    def test_reparent_unknown_parent(self):
        self.assertIn('class COMMONMODULE_API UMadeUp : public UObject', self.classes)

    def test_enums(self):
        e = self.enums
        self.assertNotIn('ECommonThing_MAX', e)             # UHT adds its own
        self.assertIn('ECommonThing_StubZero = 0', e)       # UHT wants a 0 entry
        self.assertIn('namespace EPlain', e)                # None/Max without a shared prefix

    def test_extras(self):
        self.assertIn('virtual void Notify(USkeletalMeshComponent* MeshComp', self.classes)
        self.assertTrue((self.out / 'CommonModule/Private/AJDevPreviewFX.cpp').exists())
        self.assertIn('IMPLEMENT_MODULE(FDefaultModuleImpl, CommonModule)',
                      (self.out / 'CommonModule/Private/CommonModuleModule.cpp').read_text())


class AjdevHelpers(unittest.TestCase):
    def test_guid_raw(self):
        os.environ.pop('AJDEV_CONFIG', None)
        A = load_ajdev()
        self.assertEqual(A.guid_raw('11223344-55667788-99AABBCC-DDEEFF00'), '4433221188776655ccbbaa9900ffeedd')
        self.assertEqual(A.guid_raw('nonsense'), '')
        self.assertEqual(A.game_path('/Game/A/B.B'), 'HeroGame/Content/A/B')


if __name__ == '__main__':
    unittest.main()
