//! Niagara systems as AJ ships them (cooked, UE 5.4), read from fmcli's JSON of the system package.
//!
//! What a cooked system holds, and what this keeps:
//! - per emitter: sim target (CPU/GPU), local space, the particle spawn/update scripts, renderers;
//! - per script: the compiled VectorVM bytecode (`CachedScriptVM.ByteCode`), temp register count, literals,
//!   the particle attributes (= the particle data set layout), the parameter store layout and default bytes,
//!   and the external functions it calls with the data interface each one belongs to;
//! - data interfaces: curve / colour curve / vector curves carry only their cooked `ShaderLUT` (the curve keys
//!   are stripped at cook), which is exactly what the game samples on the CPU.
//! - the system scripts (system spawn/update) and the system data set layout, which decide when each emitter
//!   runs and how many particles it spawns.

use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// how a Niagara type lays out in a data set: float and int32 components
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Comps {
    pub f: usize,
    pub i: usize,
}

/// components of a type by its class/struct name. None for types the VM never stores in a data set (DIs, objects).
pub fn type_comps(class: &str) -> Option<Comps> {
    let c = |f, i| Some(Comps { f, i });
    match class {
        "NiagaraFloat" | "NiagaraHalf" => c(1, 0),
        "Vector2f" | "Vector2D" | "NiagaraHalfVector2" => c(2, 0),
        "Vector3f" | "Vector" | "NiagaraPosition" | "NiagaraHalfVector3" => c(3, 0),
        "Vector4f" | "Vector4" | "LinearColor" | "Quat4f" | "Quat" | "NiagaraHalfVector4" => c(4, 0),
        "Matrix44f" | "Matrix" => c(16, 0),
        "NiagaraInt32" | "NiagaraBool" | "NiagaraNumeric" => c(0, 1),
        "NiagaraID" => c(0, 2),
        // int32 Count; float InterpStartDt; float IntervalDt; int32 SpawnGroup
        "NiagaraSpawnInfo" => c(2, 2),
        "NiagaraEmitterParameters" | "NiagaraParameterMap" => None,
        s if s.starts_with('E') => c(0, 1), // enums (ENiagaraExecutionState, ...) are int32
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct Var {
    pub name: String,
    pub class: String,
}

impl Var {
    pub fn comps(&self) -> Option<Comps> {
        type_comps(&self.class)
    }
}

fn class_of(td: &Value) -> String {
    let n = td.pointer("/ClassStructOrEnum/ObjectName").and_then(|v| v.as_str()).unwrap_or("");
    // "Class'NiagaraFloat'" -> NiagaraFloat
    n.split('\'').nth(1).unwrap_or(n).to_string()
}

fn var_of(v: &Value) -> Var {
    Var {
        name: v.get("Name").and_then(|n| n.as_str()).unwrap_or("").to_string(),
        class: class_of(v.get("TypeDef").or_else(|| v.get("Type")).unwrap_or(&Value::Null)),
    }
}

/// a data set layout: per variable, where its float and int components start
#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub vars: Vec<(Var, Comps, Comps)>, // var, starts, counts
    pub floats: usize,
    pub ints: usize,
}

impl Layout {
    pub fn build(vars: &[Var]) -> Layout {
        let mut l = Layout::default();
        for v in vars {
            let n = v.comps().unwrap_or(Comps { f: 0, i: 0 });
            l.vars.push((v.clone(), Comps { f: l.floats, i: l.ints }, n));
            l.floats += n.f;
            l.ints += n.i;
        }
        l
    }
    pub fn find(&self, name: &str) -> Option<&(Var, Comps, Comps)> {
        self.vars.iter().find(|(v, _, _)| v.name == name)
    }
}

/// a cooked data interface the VM can call into
#[derive(Clone, Debug)]
pub enum Di {
    /// curve, vector2D/vector/vector4 and colour curves: a LUT of `elems` floats per sample
    Curve { class: String, elems: usize, lut: Vec<f32>, num_minus_one: f32, min_time: f32, inv_time_range: f32 },
    Other { class: String },
}

impl Di {
    pub fn class(&self) -> &str {
        match self {
            Di::Curve { class, .. } | Di::Other { class } => class,
        }
    }
    /// the LUT sample at x, as UNiagaraDataInterfaceCurve*::SampleCurveInternal<UseLUT=true>
    pub fn sample(&self, x: f32, out: &mut [f32]) {
        if let Di::Curve { elems, lut, num_minus_one, min_time, inv_time_range, .. } = self {
            let n = *num_minus_one;
            let rx = ((x - min_time) * inv_time_range * n).clamp(0.0, n.max(0.0));
            let prev = rx.trunc();
            let next = if prev < n { prev + 1.0 } else { prev };
            let t = rx - prev;
            let (a, b) = (prev as usize * elems, next as usize * elems);
            for (k, o) in out.iter_mut().enumerate().take(*elems) {
                let va = lut.get(a + k).copied().unwrap_or(0.0);
                let vb = lut.get(b + k).copied().unwrap_or(0.0);
                *o = va + (vb - va) * t;
            }
        }
    }
}

fn curve_elems(class: &str) -> Option<usize> {
    Some(match class {
        "NiagaraDataInterfaceCurve" => 1,
        "NiagaraDataInterfaceVector2DCurve" => 2,
        "NiagaraDataInterfaceVectorCurve" => 3,
        "NiagaraDataInterfaceVector4Curve" | "NiagaraDataInterfaceColorCurve" => 4,
        _ => return None,
    })
}

#[derive(Clone, Debug)]
pub struct ExtFunc {
    pub name: String,
    pub owner: String,
    pub n_in: usize,
    pub n_out: usize,
    /// export index of the data interface object
    pub di: Option<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct Script {
    /// export index in the package
    pub export: usize,
    pub name: String,
    pub usage: String,
    pub bytecode: Vec<u8>,
    pub num_temp: usize,
    pub literals: Vec<u8>,
    pub attributes: Vec<Var>,
    /// external parameter store: size of one copy (interpolated scripts hold a PREV_ copy after it)
    pub param_size: usize,
    pub param_data: Vec<u8>,
    /// name -> byte offset (data interfaces: index into `param_dis`)
    pub params: Vec<(Var, usize)>,
    pub ext: Vec<ExtFunc>,
}

impl Script {
    pub fn interpolated(&self) -> bool {
        self.usage.ends_with("Interpolated")
    }
    pub fn param(&self, name: &str) -> Option<(usize, &str)> {
        self.params.iter().find(|(v, _)| v.name == name).map(|(v, o)| (*o, v.class.as_str()))
    }
}

#[derive(Clone, Debug)]
pub struct MeshEntry {
    pub mesh: String,
    pub scale: [f32; 3],
    /// pitch, yaw, roll (degrees)
    pub rotation: [f32; 3],
    pub pivot: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct Renderer {
    /// export index of the renderer properties object
    pub export: usize,
    pub kind: String,
    pub enabled: bool,
    pub meshes: Vec<MeshEntry>,
    /// material paths (/Game/... object paths); for sprites/ribbons the single material
    pub materials: Vec<String>,
    pub props: Value,
}

#[derive(Clone, Debug)]
pub struct Emitter {
    pub export: usize,
    pub name: String,
    pub unique: String,
    pub enabled: bool,
    pub cpu: bool,
    pub local_space: bool,
    pub determinism: bool,
    pub random_seed: i32,
    pub spawn: Option<Script>,
    pub update: Option<Script>,
    pub renderers: Vec<Renderer>,
}

#[derive(Clone, Debug, Default)]
pub struct System {
    /// /Game/... package path
    pub path: String,
    pub emitters: Vec<Emitter>,
    pub sys_spawn: Option<Script>,
    pub sys_update: Option<Script>,
    /// system data set (per-instance system and emitter state)
    pub sys_layout: Layout,
    pub spawn_params_layout: Layout,
    pub update_params_layout: Layout,
    pub raw: Value,
    /// data interfaces by export index
    pub dis: BTreeMap<usize, Di>,
}

/// "/Game/A/B.123" -> 123
fn export_index(r: &Value) -> Option<usize> {
    r.get("ObjectPath")?.as_str()?.rsplit('.').next()?.parse().ok()
}

fn objpath(r: &Value) -> Option<String> {
    let p = r.get("ObjectPath")?.as_str()?;
    Some(p.rsplit_once('.').map(|(a, _)| a).unwrap_or(p).to_string())
}

fn f32s(v: &Value) -> Vec<f32> {
    v.as_array().map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect()).unwrap_or_default()
}

fn bytes(v: &Value) -> Vec<u8> {
    v.as_array().map(|a| a.iter().map(|x| x.as_u64().unwrap_or(0) as u8).collect()).unwrap_or_default()
}

fn vec3(v: &Value, keys: [&str; 3], dflt: f32) -> [f32; 3] {
    keys.map(|k| v.get(k).and_then(|x| x.as_f64()).map(|x| x as f32).unwrap_or(dflt))
}

fn parse_script(ex: &[Value], i: usize) -> Result<Script> {
    let o = &ex[i];
    let p = &o["Properties"];
    let vm = &p["CachedScriptVM"];
    let ps = &p["ScriptExecutionParamStore"];
    let mut s = Script {
        export: i,
        name: o["Name"].as_str().unwrap_or("").into(),
        usage: p["Usage"].as_str().unwrap_or("").trim_start_matches("ENiagaraScriptUsage::").into(),
        bytecode: bytes(&vm["ByteCode"]["Data"]),
        num_temp: vm["NumTempRegisters"].as_u64().unwrap_or(0) as usize,
        literals: bytes(&vm["ScriptLiterals"]),
        attributes: vm["Attributes"].as_array().into_iter().flatten().map(var_of).collect(),
        param_size: ps["ParameterSize"].as_u64().unwrap_or(0) as usize,
        param_data: bytes(&ps["ParameterData"]),
        params: ps["SortedParameterOffsets"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|x| (var_of(x), x["Offset"].as_u64().unwrap_or(0) as usize))
            .collect(),
        ext: Vec::new(),
    };
    // external functions -> owning DI object, through ResolvedDataInterfaces (CompileName -> object)
    let mut by_compile: BTreeMap<String, usize> = BTreeMap::new();
    for r in p["ResolvedDataInterfaces"].as_array().into_iter().flatten() {
        if let (Some(n), Some(e)) = (r["CompileName"].as_str(), export_index(&r["ResolvedDataInterface"])) {
            by_compile.insert(n.to_string(), e);
        }
    }
    for f in vm["CalledVMExternalFunctions"].as_array().into_iter().flatten() {
        let owner = f["OwnerName"].as_str().unwrap_or("").to_string();
        s.ext.push(ExtFunc {
            name: f["Name"].as_str().unwrap_or("").into(),
            n_in: f["InputParamLocations"].as_array().map(|a| a.len()).unwrap_or(0),
            n_out: f["NumOutputs"].as_u64().unwrap_or(0) as usize,
            di: by_compile.get(&owner).copied(),
            owner,
        });
    }
    if s.bytecode.is_empty() {
        anyhow::bail!("script {} ({}) has no bytecode", s.name, s.usage);
    }
    Ok(s)
}

fn parse_di(o: &Value) -> Di {
    let class = o["Type"].as_str().unwrap_or("").to_string();
    let p = &o["Properties"];
    match curve_elems(&class) {
        Some(elems) => Di::Curve {
            elems,
            lut: f32s(&p["ShaderLUT"]),
            num_minus_one: p["LUTNumSamplesMinusOne"].as_f64().unwrap_or(0.0) as f32,
            min_time: p["LUTMinTime"].as_f64().unwrap_or(0.0) as f32,
            inv_time_range: p["LUTInvTimeRange"].as_f64().unwrap_or(1.0) as f32,
            class,
        },
        None => Di::Other { class },
    }
}

fn parse_renderer(ex: &[Value], i: usize) -> Renderer {
    let o = &ex[i];
    let p = &o["Properties"];
    let kind = o["Type"].as_str().unwrap_or("").trim_start_matches("Niagara").trim_end_matches("RendererProperties").to_string();
    let mut materials = Vec::new();
    for m in p["OverrideMaterials"].as_array().into_iter().flatten() {
        if let Some(x) = objpath(&m["ExplicitMat"]) {
            materials.push(x);
        }
    }
    if let Some(x) = objpath(&p["Material"]) {
        materials.push(x);
    }
    let meshes = p["Meshes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| MeshEntry {
            mesh: objpath(&m["Mesh"]).unwrap_or_default(),
            scale: vec3(&m["Scale"], ["X", "Y", "Z"], 1.0),
            rotation: vec3(&m["Rotation"], ["Pitch", "Yaw", "Roll"], 0.0),
            pivot: vec3(&m["PivotOffset"], ["X", "Y", "Z"], 0.0),
        })
        .collect();
    Renderer { export: i, kind, enabled: p["bIsEnabled"].as_bool().unwrap_or(true), meshes, materials, props: p.clone() }
}

fn layout_of(v: &Value) -> Layout {
    let vars: Vec<Var> = v["Variables"].as_array().into_iter().flatten().map(var_of).collect();
    let mut l = Layout::build(&vars);
    // trust the cooked layouts where they are given
    if let Some(ls) = v["VariableLayouts"].as_array() {
        for (k, x) in ls.iter().enumerate() {
            if let Some(e) = l.vars.get_mut(k) {
                e.1 = Comps {
                    f: x["FloatComponentStart"].as_u64().unwrap_or(0) as usize,
                    i: x["Int32ComponentStart"].as_u64().unwrap_or(0) as usize,
                };
                e.2 = Comps {
                    f: x["LayoutInfo"]["NumFloatComponents"].as_u64().unwrap_or(0) as usize,
                    i: x["LayoutInfo"]["NumInt32Components"].as_u64().unwrap_or(0) as usize,
                };
            }
        }
        l.floats = v["TotalFloatComponents"].as_u64().unwrap_or(l.floats as u64) as usize;
        l.ints = v["TotalInt32Components"].as_u64().unwrap_or(l.ints as u64) as usize;
    }
    l
}

pub fn load_system(json: &Path, game_path: &str) -> Result<System> {
    let ex = crate::data::exports(json)?;
    parse_system(ex, game_path)
}

pub fn parse_system(ex: Vec<Value>, game_path: &str) -> Result<System> {
    let si = ex.iter().position(|o| o["Type"] == "NiagaraSystem").context("no NiagaraSystem export")?;
    let sp = &ex[si]["Properties"];
    let mut sys = System { path: game_path.to_string(), ..Default::default() };
    for (i, o) in ex.iter().enumerate() {
        let t = o["Type"].as_str().unwrap_or("");
        if t.starts_with("NiagaraDataInterface") {
            sys.dis.insert(i, parse_di(o));
        }
    }
    let script_at = |r: &Value| -> Option<Result<Script>> { export_index(r).map(|i| parse_script(&ex, i)) };
    sys.sys_spawn = script_at(&sp["SystemSpawnScript"]).transpose()?;
    sys.sys_update = script_at(&sp["SystemUpdateScript"]).transpose()?;
    let cd = &sp["SystemCompiledData"];
    sys.sys_layout = layout_of(&cd["DataSetCompiledData"]);
    sys.spawn_params_layout = layout_of(&cd["SpawnInstanceParamsDataSetCompiledData"]);
    sys.update_params_layout = layout_of(&cd["UpdateInstanceParamsDataSetCompiledData"]);
    for h in sp["EmitterHandles"].as_array().into_iter().flatten() {
        let Some(ei) = export_index(&h["VersionedInstance"]["Emitter"]) else { continue };
        let eo = &ex[ei];
        let vd = &eo["Properties"]["VersionData"][0];
        let mut em = Emitter {
            export: ei,
            name: h["Name"].as_str().unwrap_or("").into(),
            unique: eo["Properties"]["UniqueEmitterName"].as_str().unwrap_or("").into(),
            enabled: h["bIsEnabled"].as_bool().unwrap_or(true),
            cpu: vd["SimTarget"].as_str().map(|s| s.ends_with("CPUSim")).unwrap_or(true),
            local_space: vd["bLocalSpace"].as_bool().unwrap_or(false),
            determinism: vd["bDeterminism"].as_bool().unwrap_or(false),
            random_seed: vd["RandomSeed"].as_i64().unwrap_or(0) as i32,
            spawn: None,
            update: None,
            renderers: Vec::new(),
        };
        if em.cpu {
            em.spawn = script_at(&vd["SpawnScriptProps"]["Script"]).transpose()?;
            em.update = script_at(&vd["UpdateScriptProps"]["Script"]).transpose()?;
        }
        for r in vd["RendererProperties"].as_array().into_iter().flatten() {
            if let Some(ri) = export_index(r) {
                em.renderers.push(parse_renderer(&ex, ri));
            }
        }
        sys.emitters.push(em);
    }
    sys.raw = Value::Array(ex);
    Ok(sys)
}

impl System {
    /// one line per emitter, renderer, script and data interface
    pub fn summary(&self) -> String {
        let mut s = format!("{}: {} emitters\n", self.path, self.emitters.len());
        for sc in [&self.sys_spawn, &self.sys_update].into_iter().flatten() {
            s += &format!("  system {}: {} bytes of bytecode, {} temp regs\n", sc.usage, sc.bytecode.len(), sc.num_temp);
        }
        for e in &self.emitters {
            s += &format!(
                "  emitter {} [{}{}{}]\n",
                e.name,
                if e.cpu { "CPU" } else { "GPU" },
                if e.local_space { ", local" } else { ", world" },
                if e.enabled { "" } else { ", disabled" }
            );
            for r in &e.renderers {
                s += &format!("    renderer {}{}", r.kind, if r.enabled { "" } else { " (off)" });
                for m in &r.meshes {
                    s += &format!(" mesh {} scale {:?}", m.mesh.rsplit('/').next().unwrap_or(""), m.scale);
                }
                for m in &r.materials {
                    s += &format!(" mat {}", m.rsplit('/').next().unwrap_or(""));
                }
                s += "\n";
            }
            for sc in [&e.spawn, &e.update].into_iter().flatten() {
                s += &format!("    {}: {} bytes, {} attrs, {} temp regs", sc.usage, sc.bytecode.len(), sc.attributes.len(), sc.num_temp);
                for f in &sc.ext {
                    let di = f.di.and_then(|i| self.dis.get(&i)).map(|d| d.class().trim_start_matches("NiagaraDataInterface")).unwrap_or("?");
                    s += &format!(" {}({})", f.name, di);
                }
                s += "\n";
            }
        }
        s
    }
}
