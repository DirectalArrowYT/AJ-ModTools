#!/usr/bin/env python3
"""Generate UE 5.4 stub modules for All's Justice from a UE4SS CXXHeaderDump of your own game.

  gen_stubs.py DUMP_DIR OUT_SOURCE_DIR [--modules SystemModule,CommonModule,...] [--deny deny.txt] [--report FILE]

DUMP_DIR is UE4SS's CXXHeaderDump folder (Dump CXX Headers in UE4SS, written next to the game exe). For each game
module it writes OUT/<Module>/ (Build.cs, module .cpp, Public/*.h) with every class, struct and enum the game has
and every property (no functions: stubs only need the data layout so that the editor can load, edit and save the
game's assets). The modules keep the game's names, so cooked packages point at /Script/BattleModule.Foo exactly
as the game expects.

What gets simplified (listed in the report):
  - pointers/classes from modules the editor project does not build (Mass, StateTree, ZoneGraph, CriWare ...)
    become UObject; classes deriving from them derive from UObject / AActor / UActorComponent instead
  - properties whose type can't be expressed (unknown structs, delegates, nested containers, unhashable keys)
    are left out; so are interfaces
Defaults are zero/empty: the dump has no default values. See the README for what that means for cooking.
--deny: lines "Type" or "Type.Property" to leave out (use it for whatever still fails to compile).
--engine: your UE 5.4 Engine folder. The game's engine is modified (it has types stock UE doesn't), so engine types
  are only used when a stock engine header declares them; the rest is simplified like the unknown modules above.
"""
import argparse
import shutil
import re
import sys
from collections import defaultdict
from pathlib import Path

GAME_MODULES = ['SystemModule', 'CommonModule', 'UIModule', 'OutgameModule', 'BattleModule']
# engine modules the stubs may point into -> (Build.cs dependency, umbrella includes)
ENGINE_MODULES = {
    'CoreUObject': ('CoreUObject', []),
    'Engine': ('Engine', ['Engine.h']),
    'UMG': ('UMG', ['Blueprint/UserWidget.h', 'Components/Widget.h', 'Components/Image.h', 'Components/CanvasPanel.h',
                    'Components/RichTextBlockImageDecorator.h', 'Blueprint/DragDropOperation.h',
                    'Components/WidgetComponent.h', 'Slate/WidgetTransform.h']),
    'SlateCore': ('SlateCore', ['Styling/SlateBrush.h', 'Styling/SlateColor.h', 'Fonts/SlateFontInfo.h']),
    'Slate': ('Slate', ['Widgets/Layout/Anchors.h']),
    'InputCore': ('InputCore', ['InputCoreTypes.h']),
    'GameplayTags': ('GameplayTags', ['GameplayTagContainer.h']),
    'Niagara': ('Niagara', ['NiagaraComponent.h', 'NiagaraSystem.h']),
    'AIModule': ('AIModule', ['AIController.h', 'BehaviorTree/BTDecorator.h', 'BehaviorTree/BTService.h',
                              'BehaviorTree/Services/BTService_BlackboardBase.h',
                              'BehaviorTree/Tasks/BTTask_BlackboardBase.h', 'BehaviorTree/BTTaskNode.h',
                              'BehaviorTree/BehaviorTreeTypes.h', 'EnvironmentQuery/EnvQueryContext.h',
                              'EnvironmentQuery/EnvQueryGenerator.h', 'EnvironmentQuery/EnvQueryTypes.h',
                              'Navigation/NavLinkProxy.h', 'DataProviders/AIDataProvider.h']),
    'LevelSequence': ('LevelSequence', ['LevelSequenceActor.h']),
    'MovieScene': ('MovieScene', []),
}
# engine structs allowed by value (others are left out: UHT has no reliable header for them here)
ENGINE_STRUCTS = {
    'FVector', 'FVector2D', 'FVector2f', 'FVector4', 'FRotator', 'FQuat', 'FTransform', 'FLinearColor', 'FColor',
    'FGuid', 'FDateTime', 'FSoftObjectPath', 'FSoftClassPath', 'FPrimaryAssetType', 'FPrimaryAssetId', 'FRandomStream',
    'FFloatRange', 'FDirectoryPath', 'FFilePath', 'FIntPoint', 'FIntVector', 'FBox', 'FTimerHandle', 'FHitResult',
    'FPostProcessSettings', 'FWeightedBlendable', 'FPoseSnapshot', 'FTableRowBase', 'FDataTableRowHandle',
    'FRuntimeFloatCurve', 'FFloatInterval', 'FSlateBrush', 'FSlateColor', 'FSlateFontInfo', 'FMargin', 'FAnchors',
    'FWidgetTransform', 'FKey', 'FGameplayTag', 'FGameplayTagContainer', 'FGameplayTagQuery', 'FBlackboardKeySelector',
    'FAIDataProviderFloatValue', 'FAIDataProviderBoolValue', 'FAIDataProviderIntValue', 'FAIDynamicParam',
    'FEQSParametrizedQueryExecutionRequest', 'FExponentialHeightFogData', 'FFrameNumber', 'FFrameRate',
    'FComponentReference', 'FCollisionProfileName', 'FAnimNotifyEvent', 'FPerPlatformFloat', 'FTimespan',
}
PRIMS = {'bool', 'float', 'double', 'int8', 'int16', 'int32', 'int64', 'uint8', 'uint16', 'uint32', 'uint64',
         'FString', 'FName', 'FText'}
CPP_RESERVED = {'float', 'bool', 'int32', 'int', 'double', 'int8', 'int16', 'int64', 'uint8', 'uint16', 'uint32',
                'uint64', 'char', 'class', 'struct', 'enum', 'default', 'delete', 'new', 'this', 'true', 'false', 'auto',
                'register', 'template', 'typename', 'union', 'switch', 'case', 'const', 'static', 'virtual'}
HASHABLE_PRIMS = PRIMS - {'bool', 'float', 'double', 'FText'}
INIT = {
    'bool': 'false', 'float': '0.f', 'double': '0.0', 'FVector': 'FVector::ZeroVector', 'FVector2D': 'FVector2D::ZeroVector',
    'FVector2f': 'FVector2f::ZeroVector', 'FVector4': 'FVector4(0, 0, 0, 0)', 'FRotator': 'FRotator::ZeroRotator',
    'FQuat': 'FQuat::Identity', 'FLinearColor': 'FLinearColor(0, 0, 0, 0)', 'FColor': 'FColor(0, 0, 0, 0)',
    'FIntPoint': 'FIntPoint::ZeroValue', 'FIntVector': 'FIntVector::ZeroValue', 'FBox': 'FBox(ForceInit)',
}
for _t in ('int8', 'int16', 'int32', 'int64', 'uint8', 'uint16', 'uint32', 'uint64'):
    INIT[_t] = '0'

BITFIELD_BOOLS = {'Attached'}   # uint8 in the dump, bool in the game's data (seen in exported JSON)
RX_HEAD = re.compile(r'^(class|struct) ([A-Za-z_][A-Za-z0-9_]*)(?: : public ([A-Za-z_][A-Za-z0-9_]*))?\s*$')
RX_PROP = re.compile(r'^    (.+?) ([A-Za-z_][A-Za-z0-9_]*);\s+// 0x([0-9A-Fa-f]+) \(size: 0x([0-9A-Fa-f]+)\)')
RX_ENUM = re.compile(r'^enum (class )?([A-Za-z_][A-Za-z0-9_]*)\s*\{')
RX_NSENUM = re.compile(r'^namespace ([A-Za-z_][A-Za-z0-9_]*)\s*\{')   # namespace EFoo { enum Type { ... }; }
RX_VAL = re.compile(r'^\s+([A-Za-z_][A-Za-z0-9_]*) = (-?\d+),')


# ---------------------------------------------------------------- parse
class T:   # a parsed type
    def __init__(self, name, args=(), ptr=False):
        self.name, self.args, self.ptr = name, list(args), ptr

    def __repr__(self):
        return self.name + ('<%s>' % ', '.join(map(repr, self.args)) if self.args else '') + ('*' if self.ptr else '')


def parse_type(s):
    s = s.strip()
    toks = re.findall(r'[A-Za-z_][A-Za-z0-9_:]*|[<>,*]', s)
    pos = [0]

    def one():
        name = toks[pos[0]]
        pos[0] += 1
        if name in ('class', 'struct', 'enum', 'const'):
            name = toks[pos[0]]
            pos[0] += 1
        args = []
        if pos[0] < len(toks) and toks[pos[0]] == '<':
            pos[0] += 1
            while True:
                args.append(one())
                t = toks[pos[0]]
                pos[0] += 1
                if t == '>':
                    break
        ptr = False
        while pos[0] < len(toks) and toks[pos[0]] == '*':
            ptr = True
            pos[0] += 1
        return T(name, args, ptr)

    t = one()
    if pos[0] != len(toks):
        raise ValueError(s)
    return t


def parse_dump(d):
    types = {}   # name -> dict(kind, module, parent, props | values, enum_class)
    for f in sorted(Path(d).glob('*.hpp')):
        mod = f.stem[:-6] if f.stem.endswith('_enums') else f.stem
        cur = None
        for line in f.read_text(errors='replace').splitlines():
            if cur is None:
                m = RX_HEAD.match(line)
                if m:
                    cur = {'kind': m.group(1), 'module': mod, 'parent': m.group(3), 'props': []}
                    types.setdefault(m.group(2), cur)
                    continue
                m = RX_ENUM.match(line)
                if m:
                    cur = {'kind': 'enum', 'module': mod, 'enum_class': bool(m.group(1)), 'values': []}
                    types.setdefault(m.group(2), cur)
                m = RX_NSENUM.match(line)
                if m:
                    cur = {'kind': 'enum', 'module': mod, 'enum_class': False, 'ns': True, 'values': []}
                    types.setdefault(m.group(1), cur)
                continue
            if line.startswith('}'):
                cur = None
                continue
            if cur['kind'] == 'enum':
                m = RX_VAL.match(line)
                if m:
                    cur['values'].append((m.group(1), int(m.group(2))))
            else:
                m = RX_PROP.match(line)
                if m and '(' not in m.group(1):
                    cur['props'].append((m.group(1), m.group(2), int(m.group(4), 16)))
    return types


RX_REFL = re.compile(r'U(?:CLASS|STRUCT|ENUM|INTERFACE)\s*\((?:[^()]|\([^()]*\))*\)\s*'
                     r'(class|struct|enum(?:\s+class)?|namespace)\s+(?:\w+_API\s+)?(\w+)')
STOCK_NAMESPACED = set()


def stock_types(engine):
    """names of reflected types declared in the stock engine headers (cached next to this script's output)"""
    eng = Path(engine)
    roots = [eng / 'Source' / 'Runtime', eng / 'Plugins' / 'FX' / 'Niagara' / 'Source']
    names = {}
    for r in roots:
        for f in r.rglob('*.h'):
            parts = f.parts
            cut = max((i for i, x in enumerate(parts) if x in ('Public', 'Classes')), default=None)
            if cut is None or 'Private' in parts:
                continue
            try:
                txt = f.read_text(errors='replace')
            except OSError:
                continue
            for kw, n in RX_REFL.findall(txt):
                names.setdefault(n, '/'.join(parts[cut + 1:]))
                if kw == 'namespace':
                    STOCK_NAMESPACED.add(n)
    return names


# ---------------------------------------------------------------- resolve
class Gen:
    def __init__(self, types, modules, deny, stock=None):
        self.ty, self.mods, self.deny, self.stock = types, modules, deny, stock
        self.report = defaultdict(list)
        self.uses = defaultdict(set)   # module -> engine modules used
        self.hdrs = defaultdict(set)   # module -> engine headers needed (parents, structs by value)
        self.namespaced = {n for n, t in types.items() if t.get('ns')}   # enums declared as namespace EFoo { enum Type }

    def avail(self, name, mod):
        """Can module `mod` refer to type `name`?"""
        t = self.ty.get(name)
        if not t or name in self.deny:
            return False
        if t['module'] in self.mods:
            return self.mods.index(t['module']) <= self.mods.index(mod)
        if t['module'] not in ENGINE_MODULES:
            return False
        if self.stock is not None and name not in self.stock and name not in PRIMS and name not in ENGINE_STRUCTS:
            self.report['engine type not in stock UE'].append(name) if name not in self._seen else None
            self._seen.add(name)
            return False
        return True

    _seen = set()

    def is_class(self, name):
        t = self.ty.get(name)
        return bool(t and t['kind'] == 'class')

    def obj(self, name, mod):
        if name in ('UObject', 'UClass', 'UScriptStruct', 'UEnum', 'UInterface'):
            return name
        if self.is_class(name) and not name.startswith('I') and self.avail(name, mod):
            self.need(name, mod)
            return name
        return 'UObject'

    def need(self, name, mod, full=False):
        t = self.ty.get(name)
        if t and t['module'] in ENGINE_MODULES:
            self.uses[mod].add(t['module'])
            if full and self.stock and self.stock.get(name):
                self.hdrs[mod].add(self.stock[name])

    def cpp(self, t, mod, top=True, key=False):
        """-> C++ type string, or None if it can't be a UPROPERTY here"""
        n = t.name
        if t.ptr:
            if t.args:
                return None
            return 'TObjectPtr<%s>' % self.obj(n, mod)
        if n in PRIMS:
            return None if key and n not in HASHABLE_PRIMS else n
        if n in ('TSubclassOf', 'TSoftObjectPtr', 'TSoftClassPtr', 'TWeakObjectPtr', 'TLazyObjectPtr'):
            if len(t.args) != 1 or t.args[0].args:
                return None
            if key and n in ('TSubclassOf', 'TWeakObjectPtr', 'TLazyObjectPtr'):
                pass
            return '%s<%s>' % (n, self.obj(t.args[0].name, mod))
        if n == 'TEnumAsByte':
            e = t.args[0].name if t.args else ''
            if e.endswith('::Type'):
                e = e[:-6]   # UE4SS prints namespaced enums as EFoo::Type
            et = self.ty.get(e)
            if et and et['kind'] == 'enum' and self.avail(e, mod) and not et['enum_class']:
                self.need(e, mod, full=True)   # enums can't be forward-declared: include the header
                return 'TEnumAsByte<%s>' % self.ename(e)
            return None
        if n in ('TArray', 'TSet', 'TMap'):
            if not top:
                return None
            if n == 'TMap':
                if len(t.args) != 2:
                    return None
                k = self.cpp(t.args[0], mod, top=False, key=True)
                v = self.cpp(t.args[1], mod, top=False)
                return 'TMap<%s, %s>' % (k, v) if k and v else None
            if len(t.args) != 1:
                return None
            e = self.cpp(t.args[0], mod, top=False, key=(n == 'TSet'))
            return '%s<%s>' % (n, e) if e else None
        tt = self.ty.get(n)
        if tt and self.avail(n, mod):
            if tt['kind'] == 'enum':
                self.need(n, mod, full=True)
                if key and False:
                    return None
                return n if tt['enum_class'] else 'TEnumAsByte<%s>' % self.ename(n)
            if tt['kind'] == 'struct':
                if tt['module'] in ENGINE_MODULES and n not in ENGINE_STRUCTS:
                    return None
                if key:
                    return None   # structs need GetTypeHash to be a key
                self.need(n, mod, full=True)
                return n
        return None

    # -------------------------------------------------------- emit
    def emit_module(self, mod, out):
        own = {n: t for n, t in self.ty.items() if t['module'] == mod and n not in self.deny}
        enums = sorted(n for n, t in own.items() if t['kind'] == 'enum')
        structs = sorted(n for n, t in own.items() if t['kind'] == 'struct')
        classes = sorted(n for n, t in own.items() if t['kind'] == 'class' and not n.startswith('I'))
        self.report['interfaces skipped'] += [mod + ':' + n for n, t in own.items()
                                              if t['kind'] == 'class' and n.startswith('I')]
        # also skip the U-side of interfaces (UFoo where IFoo exists)
        classes = [c for c in classes if not ('I' + c[1:] in own and own['I' + c[1:]]['kind'] == 'class')]
        api = mod.upper() + '_API'
        pub = out / mod / 'Public'
        pub.mkdir(parents=True, exist_ok=True)
        (out / mod / 'Private').mkdir(parents=True, exist_ok=True)
        deps = [m for m in self.mods[:self.mods.index(mod)]]

        # enums
        L = ['#pragma once', '#include "CoreMinimal.h"', '#include "%sEnums.generated.h"' % mod, '']
        for n in enums:
            t = own[n]
            vals = list(t['values'])
            if len(vals) > 1 and vals[-1][0].endswith('_MAX') and vals[-1][1] == max(v for _, v in vals[:-1]) + 1:
                vals = vals[:-1]   # UHT adds its own _MAX
            lo, hi = (min(v for _, v in vals), max(v for _, v in vals)) if vals else (0, 0)
            if t['enum_class']:
                small = lo >= 0 and hi <= 255
                L.append('UENUM(%s)' % ('BlueprintType' if small else ''))
                L.append('enum class %s : %s' % (n, 'uint8' if small else 'int32'))
            elif self.plain_prefixed(vals) and not t.get('ns'):
                L.append('UENUM()')
                L.append('enum %s : int' % n)
            else:
                # value names without a shared prefix (None, Max, Normal ...): the game must declare these as
                # namespace enums (UE names them EFoo::None); a plain C++ enum would clash
                self.namespaced.add(n)
                L.append('UENUM()')
                L.append('namespace %s' % n)
                L.append('{')
                L.append('enum Type : int')
            L.append('{')
            L += ['\t%s = %d,' % (k, v) for k, v in vals]
            if vals and 0 not in [v for _, v in vals]:
                L.append('\t%s_StubZero = 0 UMETA(Hidden),   // not in the game: UHT wants a 0 entry' % n)
            L.append('};')
            if n in self.namespaced:
                L.append('}')
            L.append('')
        (pub / (mod + 'Enums.h')).write_text('\n'.join(L) + '\n')

        # structs: topological by by-value use and parent
        def sdeps(n):
            t = own[n]
            ds = set()
            if t['parent'] in own:
                ds.add(t['parent'])
            for ty, _, _ in t['props']:
                for w in re.findall(r'[A-Za-z_][A-Za-z0-9_]*', ty):
                    if w in own and own[w]['kind'] == 'struct' and w != n:
                        ds.add(w)
            return ds
        order = self.topo(structs, sdeps)
        body = []
        for n in order:
            body += self.emit_type(n, own[n], mod, '', 'USTRUCT(BlueprintType)', 'struct')
        incs = self.includes(mod, deps, extra=['%sEnums.h' % mod])
        L = ['#pragma once', '#include "CoreMinimal.h"'] + incs + ['#include "%sStructs.generated.h"' % mod, '']
        (pub / (mod + 'Structs.h')).write_text('\n'.join(L + self.fwd(mod) + body) + '\n')

        # classes, by parent order, in chunks
        corder = self.topo(classes, lambda n: {own[n]['parent']} & set(classes))
        chunk = 250
        names = []
        for i in range(0, len(corder), chunk):
            part = corder[i:i + chunk]
            hn = '%sClasses%d' % (mod, i // chunk)
            names.append(hn)
            body = []
            for n in part:
                body += self.emit_type(n, own[n], mod, api, 'UCLASS(Blueprintable, BlueprintType)', 'class')
            incs = self.includes(mod, deps, extra=['%sStructs.h' % mod] + ['%s.h' % x for x in names[:-1]])
            L = ['#pragma once', '#include "CoreMinimal.h"'] + incs + ['#include "%s.generated.h"' % hn, '']
            (pub / (hn + '.h')).write_text('\n'.join(L + self.fwd(mod) + body) + '\n')
        (pub / (mod + '.h')).write_text('#pragma once\n' + ''.join('#include "%s.h"\n' % x for x in
                                        [mod + 'Enums', mod + 'Structs'] + names))
        (out / mod / 'Private' / (mod + 'Module.cpp')).write_text(
            '#include "Modules/ModuleManager.h"\n#include "%s.h"\nIMPLEMENT_MODULE(FDefaultModuleImpl, %s)\n' % (mod, mod))
        if self.extras and (self.extras / mod).is_dir():
            for f in sorted((self.extras / mod).glob('*.cpp')):
                shutil.copy2(f, out / mod / 'Private' / f.name)
        for d in deps:   # inherited classes need their engine modules at link time too
            self.uses[mod] |= self.uses[d]
        edeps = sorted({ENGINE_MODULES[m][0] for m in self.uses[mod]} | {'Core', 'CoreUObject', 'Engine'})
        (out / mod / (mod + '.Build.cs')).write_text(
            'using UnrealBuildTool;\n\npublic class %s : ModuleRules\n{\n\tpublic %s(ReadOnlyTargetRules Target) : base(Target)\n'
            '\t{\n\t\tPCHUsage = PCHUsageMode.UseExplicitOrSharedPCHs;\n\t\tbUseUnity = true;\n'
            '\t\tPublicDependencyModuleNames.AddRange(new string[] { %s });\n\t}\n}\n'
            % (mod, mod, ', '.join('"%s"' % x for x in edeps + deps)))
        return len(enums), len(structs), len(classes)

    @staticmethod
    def plain_prefixed(vals):
        names = [k for k, _ in vals]
        if not names:
            return True
        pre = names[0]
        for k in names[1:]:
            while not k.startswith(pre):
                pre = pre[:-1]
        return '_' in pre and len(pre) >= 3

    def ename(self, e):
        return e + '::Type' if e in self.namespaced or e in STOCK_NAMESPACED else e

    def includes(self, mod, deps, extra):
        inc = []
        for m in sorted(self.uses[mod]):
            inc += ENGINE_MODULES[m][1]
        inc += sorted(self.hdrs[mod])
        inc += ['%s.h' % d for d in deps] + extra
        return ['#include "%s"' % x for x in dict.fromkeys(inc)]

    def fwd(self, mod):
        names = sorted(n for n, t in self.ty.items() if t['kind'] == 'class' and not n.startswith('I')
                       and self.avail(n, mod) and n[0] in 'UA')
        return ['class %s;' % n for n in names] + ['']

    def topo(self, items, deps):
        seen, out, st = set(), [], set(items)

        def visit(n, stack=()):
            if n in seen or n not in st:
                return
            if n in stack:
                return
            for d in sorted(deps(n)):
                visit(d, stack + (n,))
            seen.add(n)
            out.append(n)
        for n in items:
            visit(n)
        return out

    def parent_of(self, n, t, mod):
        p = t['parent']
        if t['kind'] == 'struct':
            if p and self.avail(p, mod) and (self.ty[p]['module'] in self.mods or p in ENGINE_STRUCTS):
                self.need(p, mod, full=True)
                return p
            if p:
                self.report['struct parent dropped'].append('%s : %s' % (n, p))
            return None
        if p and self.avail(p, mod) and not p.startswith('I'):
            self.need(p, mod, full=True)
            return p
        # walk up to the nearest available ancestor
        q = p
        while q and q in self.ty and not (self.avail(q, mod) and not q.startswith('I')):
            q = self.ty[q]['parent']
        if q and self.avail(q, mod):
            self.need(q, mod, full=True)
            self.report['class reparented'].append('%s : %s -> %s' % (n, p, q))
            return q
        fb = 'AActor' if n.startswith('A') else ('UActorComponent' if n.endswith('Component') else 'UObject')
        self.report['class reparented'].append('%s : %s -> %s' % (n, p, fb))
        return fb

    def emit_type(self, n, t, mod, api, macro, kw):
        p = self.parent_of(n, t, mod)
        L = [macro, '%s %s%s%s' % (kw, api + ' ' if api else '', n, ' : public ' + p if p else ''), '{',
             '\tGENERATED_BODY()', 'public:']
        names = set()
        for ty, pn, size in t['props']:
            if n + '.' + pn in self.deny or pn in names:
                continue
            if pn in CPP_RESERVED:
                self.report['property left out'].append('%s.%s (C++ keyword as a name)' % (n, pn))
                continue
            if ty == 'uint8' and (re.match(r'b[A-Z0-9_]', pn) or pn in BITFIELD_BOOLS
                                  or pn.startswith('CameraTerminate_')):
                ty = 'bool'   # UE4SS prints bitfield bools (uint8 bFoo : 1) as uint8
            try:
                pt = parse_type(ty)
            except Exception:
                pt = None
            c = self.cpp(pt, mod) if pt else None
            if not c:
                self.report['property left out'].append('%s.%s (%s)' % (n, pn, ty))
                continue
            names.add(pn)
            init = INIT.get(c)
            if init is None and c.startswith('TEnumAsByte<'):
                init = 'static_cast<%s>(0)' % c[12:-1]
            elif init is None and c in self.ty and self.ty[c]['kind'] == 'enum':
                init = 'static_cast<%s>(0)' % c
            L.append('\tUPROPERTY(EditAnywhere) %s %s%s;' % (c, pn, ' = ' + init if init else ''))
        ex = self.extras / mod / (n + '.h') if self.extras else None
        if ex and ex.exists():
            L += ex.read_text().rstrip('\n').splitlines()
            self.report['extras added'].append('%s:%s' % (mod, n))
        L += ['};', '']
        return L


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('dump')
    ap.add_argument('out')
    ap.add_argument('--modules', default=','.join(GAME_MODULES), help='game modules, dependencies first')
    ap.add_argument('--deny')
    ap.add_argument('--report')
    ap.add_argument('--extras', default=str(Path(__file__).resolve().parent / 'stub_extras'),
                    help='extra code per class (default: stub_extras next to this script; "" for none)')
    ap.add_argument('--engine', help='UE 5.4 Engine folder (checks engine types against stock headers)')
    a = ap.parse_args()
    deny = set()
    if a.deny:
        deny = {l.split('#')[0].strip() for l in Path(a.deny).read_text().splitlines()} - {''}
    types = parse_dump(a.dump)
    mods = a.modules.split(',')
    missing = [m for m in mods if not any(t['module'] == m for t in types.values())]
    if missing:
        sys.exit('not in the dump: ' + ', '.join(missing))
    stock = None
    if a.engine:
        stock = stock_types(a.engine)
        print('stock engine: %d reflected types' % len(stock))
    g = Gen(types, mods, deny, stock)
    g.extras = Path(a.extras) if a.extras else None
    out = Path(a.out)
    for m in mods:
        e, s, c = g.emit_module(m, out)
        print('%-14s %4d enums %4d structs %4d classes' % (m, e, s, c))
    rep = []
    for k, v in g.report.items():
        print('%-22s %d' % (k, len(v)))
        rep += ['## %s (%d)' % (k, len(v))] + sorted(v) + ['']
    if a.report:
        Path(a.report).write_text('\n'.join(rep) + '\n')


if __name__ == '__main__':
    main()
