//! UE 5.4 reflection without an SDK: GUObjectArray, FName to string, finding objects, ProcessEvent.
//!
//! Three engine addresses are needed. They are found by signature scan at startup (see [`locate`]):
//! - `GUObjectArray` (every live UObject),
//! - `FNamePool` (the string table behind every FName),
//! - `UObject::ProcessEvent` (calls any reflected UFUNCTION).
//!
//! Everything else is struct offsets. The UE 5.4 layouts below held in the AJ builds we checked. Check them
//! again after a game update.
//!
//! Most of this is only safe on the game thread (see `tick.rs`). The engine adds and frees objects there.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use crate::mem::{rd, readable};
use crate::scan;

// ---------------------------------------------------------------- signatures
//
// These are generic UE code shapes, not addresses. They matched the AJ build we tested. If one fails after an
// update, open the exe in a disassembler and make a new one (README: "Finding addresses").

/// `mov rax, [rip+X]; mov rcx, [rax+rcx*8]; lea rax, [rcx+rdx*8]`: indexing GUObjectArray's chunk table.
/// It appears hundreds of times; X is `GUObjectArray + 0x10` (the chunk pointer field).
const SIG_GUOBJECTARRAY: &str = "48 8B 05 ?? ?? ?? ?? 48 8B 0C C8 48 8D 04 D1";
/// `lea rax, [rip+X]; jmp ..; lea rcx, [rip+X]; call FNamePool::FNamePool; mov byte [initialized], 1`.
/// X is the static FNamePool.
const SIG_FNAMEPOOL: &str = "48 8D 05 ?? ?? ?? ?? EB ?? 48 8D 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? C6 05";
/// The prologue of `UObject::ProcessEvent(UFunction*, void*)`, up to its first object-flags check.
const SIG_PROCESS_EVENT: &str = "40 55 56 57 41 54 41 55 41 56 41 57 48 81 EC ?? ?? ?? ?? 48 8D 6C 24 ?? \
     48 89 9D ?? ?? ?? ?? 48 8B 05 ?? ?? ?? ?? 48 33 C5 48 89 85 ?? ?? ?? ?? 4D 8B E0 48 8B F2 4C 8B F9 \
     48 85 C9 0F 84 ?? ?? ?? ?? 8B 41 08 C1 E8 1E";

// ---------------------------------------------------------------- layouts (UE 5.4)

pub const OBJ_FLAGS: usize = 0x08; // EObjectFlags (u32)
pub const OBJ_INDEX: usize = 0x0C; // InternalIndex (i32)
pub const OBJ_CLASS: usize = 0x10; // ClassPrivate
pub const OBJ_NAME: usize = 0x18; // NamePrivate (FName, 8 bytes)
pub const OBJ_OUTER: usize = 0x20; // OuterPrivate
pub const STRUCT_SUPER: usize = 0x40; // UStruct::SuperStruct
pub const FUNC_PARMS_SIZE: usize = 0xB6; // UFunction::ParmsSize (u16)
pub const FUNC_RETURN_OFFSET: usize = 0xB8; // UFunction::ReturnValueOffset (u16)

const ARR_CHUNKS: usize = 0x10; // FUObjectArray: pointer to the chunk pointer table
const ARR_MAX: usize = 0x20; // MaxElements (i32)
const ARR_NUM: usize = 0x24; // NumElements (i32)
const ITEM_SIZE: usize = 0x18; // FUObjectItem: +0 object, +8 flags
const PER_CHUNK: usize = 65536;

const POOL_CURRENT_BLOCK: usize = 0x08; // FNameEntryAllocator::CurrentBlock (u32)
const POOL_BLOCKS: usize = 0x10; // FNameEntryAllocator::Blocks[]

/// RF_ClassDefaultObject | RF_ArchetypeObject | RF_BeginDestroyed | RF_FinishDestroyed | RF_MirroredGarbage
const SKIP_OBJ_FLAGS: u32 = 0x10 | 0x20 | 0x8000 | 0x10000 | 0x4000_0000;
const RF_CDO_OR_ARCHETYPE: u32 = 0x10 | 0x20;
/// FUObjectItem flags: Garbage | Async | AsyncLoading | Unreachable | PendingConstruction
const SKIP_ITEM_FLAGS: u32 = (1 << 21) | (1 << 26) | (1 << 27) | (1 << 28) | (1 << 31);

/// An FName as stored in memory: comparison index (low 32 bits) + number (high 32 bits).
pub type FName = u64;

/// UE's `FString`: a `TArray<TCHAR>` (UTF-16, null-terminated; `num` counts the null).
#[repr(C)]
pub struct FString {
    pub data: *const u16,
    pub num: i32,
    pub max: i32,
}

impl FString {
    /// Read it into a Rust string. Returns an empty string for null or odd values.
    ///
    /// # Safety
    /// `self.data` must be null or point at `num` UTF-16 units.
    pub unsafe fn to_string_lossy(&self) -> String {
        if self.data.is_null() || self.num <= 1 || self.num > 1 << 20 {
            return String::new();
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(self.data, self.num as usize - 1))
    }
}

/// The three engine addresses, found once.
pub struct Ue {
    pub objects: usize,
    pub names: usize,
    pub process_event: usize,
}

static UE: OnceLock<Ue> = OnceLock::new();

/// The engine pointers, once [`init`] has succeeded.
pub fn get() -> Option<&'static Ue> {
    UE.get()
}

/// Find the three addresses by signature. Cheap enough for the init thread (a few hundred ms), too slow for
/// `DllMain`.
pub fn locate() -> Result<Ue, String> {
    let chunks = scan::resolve_voted(SIG_GUOBJECTARRAY, 3, 7, 0.5).map_err(|e| format!("GUObjectArray: {e}"))?;
    let names = scan::resolve_voted(SIG_FNAMEPOOL, 3, 7, 0.5).map_err(|e| format!("FNamePool: {e}"))?;
    let process_event = scan::find_unique(SIG_PROCESS_EVENT).map_err(|e| format!("ProcessEvent: {e}"))?;
    Ok(Ue { objects: chunks - ARR_CHUNKS, names, process_event })
}

/// Store the located addresses. Call [`Ue::ready`] later to know when the engine has filled them.
pub fn init(ue: Ue) {
    let _ = UE.set(ue);
}

static NAME_CACHE: Mutex<Option<HashMap<String, FName>>> = Mutex::new(None);

impl Ue {
    /// True once the object array and name pool look filled in. At `DllMain` time they are still empty.
    pub fn ready(&self) -> bool {
        unsafe {
            let (num, max): (i32, i32) = (rd(self.objects + ARR_NUM), rd(self.objects + ARR_MAX));
            let chunks: usize = rd(self.objects + ARR_CHUNKS);
            num > 1000 && num <= max && readable(chunks, 8) && self.name(0).as_deref() == Some("None")
        }
    }

    /// Number of slots in GUObjectArray (some may be empty).
    pub fn num_objects(&self) -> i32 {
        unsafe { rd(self.objects + ARR_NUM) }
    }

    /// Address of the FUObjectItem for slot `idx`.
    fn item(&self, idx: i32) -> Option<usize> {
        unsafe {
            let chunks: usize = rd(self.objects + ARR_CHUNKS);
            if idx < 0 || idx >= self.num_objects() || chunks == 0 {
                return None;
            }
            let i = idx as usize;
            let chunk: usize = rd(chunks + (i / PER_CHUNK) * 8);
            (chunk != 0).then(|| chunk + (i % PER_CHUNK) * ITEM_SIZE)
        }
    }

    /// The object in slot `idx`, if it is live. `cdos` also returns class default objects and archetypes.
    pub fn object_at(&self, idx: i32, cdos: bool) -> Option<usize> {
        let it = self.item(idx)?;
        unsafe {
            let o: usize = rd(it);
            let skip = if cdos { SKIP_OBJ_FLAGS & !RF_CDO_OR_ARCHETYPE } else { SKIP_OBJ_FLAGS };
            (o != 0 && rd::<u32>(it + 8) & SKIP_ITEM_FLAGS == 0 && rd::<u32>(o + OBJ_FLAGS) & skip == 0).then_some(o)
        }
    }

    /// Call `f(object, index)` for every live object.
    pub fn for_each(&self, cdos: bool, mut f: impl FnMut(usize, i32)) {
        for i in 0..self.num_objects().max(0) {
            if let Some(o) = self.object_at(i, cdos) {
                f(o, i);
            }
        }
    }

    /// Is `o` still the live object in slot `idx`? Store `(pointer, index)` for objects you keep across frames
    /// and check this before every use.
    pub fn alive(&self, o: usize, idx: i32) -> bool {
        o != 0 && self.object_at(idx, true) == Some(o)
    }

    /// FName to string, read straight from the name pool (no engine call).
    ///
    /// UE 5.4 entry layout: a u16 header (bit 0 = wide, bits 6.. = length), then the characters. Entries are
    /// 2-byte aligned; the comparison index is `block << 16 | offset / 2`.
    pub fn name(&self, n: FName) -> Option<String> {
        let (index, number) = (n as u32, (n >> 32) as u32);
        let (block, offset) = ((index >> 16) as usize, (index & 0xFFFF) as usize * 2);
        unsafe {
            if block > rd::<u32>(self.names + POOL_CURRENT_BLOCK) as usize {
                return None;
            }
            let entry: usize = rd::<usize>(self.names + POOL_BLOCKS + block * 8);
            if entry == 0 {
                return None;
            }
            let entry = entry + offset;
            let header: u16 = rd(entry);
            let (wide, len) = (header & 1 != 0, (header >> 6) as usize);
            if len == 0 || len > 1024 {
                return None;
            }
            let mut s = if wide {
                String::from_utf16_lossy(std::slice::from_raw_parts((entry + 2) as *const u16, len))
            } else {
                std::slice::from_raw_parts((entry + 2) as *const u8, len).iter().map(|&b| b as char).collect()
            };
            if number > 0 {
                s.push_str(&format!("_{}", number - 1));
            }
            Some(s)
        }
    }

    /// The object's own name, for example `Default__KismetSystemLibrary`.
    pub fn obj_name(&self, o: usize) -> String {
        self.name(unsafe { rd(o + OBJ_NAME) }).unwrap_or_default()
    }

    /// `ClassName Outer.Outer.Name`, like UE's `GetFullName`. For logs.
    pub fn full_name(&self, o: usize) -> String {
        let class: usize = unsafe { rd(o + OBJ_CLASS) };
        let mut path = self.obj_name(o);
        let mut outer: usize = unsafe { rd(o + OBJ_OUTER) };
        for _ in 0..16 {
            if outer == 0 {
                break;
            }
            path = format!("{}.{path}", self.obj_name(outer));
            outer = unsafe { rd(outer + OBJ_OUTER) };
        }
        format!("{} {path}", if class == 0 { "?".into() } else { self.obj_name(class) })
    }

    /// The FName for `s`, found by looking for an object with that name (cached). This replaces a call to
    /// `FName::FName(const TCHAR*)`: every class and function you look up is itself an object with that name.
    pub fn find_name(&self, s: &str) -> Option<FName> {
        if let Some(n) = NAME_CACHE.lock().ok()?.as_ref().and_then(|m| m.get(s).copied()) {
            return Some(n);
        }
        let mut found = None;
        for i in 0..self.num_objects().max(0) {
            if let Some(o) = self.object_at(i, true) {
                let n: FName = unsafe { rd(o + OBJ_NAME) };
                if self.name(n).as_deref() == Some(s) {
                    found = Some(n);
                    break;
                }
            }
        }
        let n = found?;
        NAME_CACHE.lock().ok()?.get_or_insert_with(HashMap::new).insert(s.to_string(), n);
        Some(n)
    }

    /// Is class `c` named `want`, or a subclass of it? (Walks `SuperStruct`.)
    pub fn class_is(&self, mut c: usize, want: FName) -> bool {
        for _ in 0..64 {
            if c == 0 {
                return false;
            }
            if unsafe { rd::<FName>(c + OBJ_NAME) } == want {
                return true;
            }
            c = unsafe { rd(c + STRUCT_SUPER) };
        }
        false
    }

    /// Is object `o` an instance of class `want` (or a subclass)?
    pub fn is_a(&self, o: usize, want: FName) -> bool {
        self.class_is(unsafe { rd(o + OBJ_CLASS) }, want)
    }

    /// Every live instance of class `class` or its subclasses, as `(object, index)`. Walks all objects: call
    /// it once in a while, not every frame, and keep the result.
    pub fn instances_of(&self, class: &str) -> Vec<(usize, i32)> {
        let Some(want) = self.find_name(class) else { return Vec::new() };
        let mut v = Vec::new();
        self.for_each(false, |o, i| {
            if self.is_a(o, want) {
                v.push((o, i));
            }
        });
        v
    }

    /// The first object named `name` whose outer is named `outer` (any object if `outer` is `None`).
    /// Class default objects are included, so `find_object("Default__GameplayStatics", None)` works.
    pub fn find_object(&self, name: &str, outer: Option<&str>) -> Option<usize> {
        let n = self.find_name(name)?;
        let on = match outer {
            Some(s) => Some(self.find_name(s)?),
            None => None,
        };
        let mut found = None;
        for i in 0..self.num_objects().max(0) {
            let Some(o) = self.object_at(i, true) else { continue };
            if unsafe { rd::<FName>(o + OBJ_NAME) } != n {
                continue;
            }
            let ok = on.is_none_or(|on| {
                let outer: usize = unsafe { rd(o + OBJ_OUTER) };
                outer != 0 && unsafe { rd::<FName>(outer + OBJ_NAME) } == on
            });
            if ok {
                found = Some(o);
                break;
            }
        }
        found
    }

    /// The UFunction `func` of class `class`, for example `("KismetSystemLibrary", "GetEngineVersion")`.
    pub fn find_function(&self, class: &str, func: &str) -> Option<usize> {
        self.find_object(func, Some(class))
    }

    /// Call `UObject::ProcessEvent(obj, func, params)`. The buffer is padded to the function's ParmsSize.
    /// Returns the whole buffer after the call, so you can read out-params and the return value
    /// (at [`FUNC_RETURN_OFFSET`]).
    ///
    /// Get parameter offsets from a reflection dump of the game (for example UE4SS's).
    ///
    /// # Safety
    /// Game thread only. `params` must match the function's parameter layout.
    pub unsafe fn call(&self, obj: usize, func: usize, params: &[u8]) -> Vec<u8> {
        let size = (rd::<u16>(func + FUNC_PARMS_SIZE) as usize).max(params.len());
        // u64 storage keeps the buffer 8-byte aligned, as UE expects.
        let mut buf = vec![0u64; size.div_ceil(8).max(1)];
        std::ptr::copy_nonoverlapping(params.as_ptr(), buf.as_mut_ptr() as *mut u8, params.len());
        type ProcessEvent = unsafe extern "system" fn(usize, usize, *mut c_void);
        let pe: ProcessEvent = std::mem::transmute(self.process_event);
        pe(obj, func, buf.as_mut_ptr() as *mut c_void);
        std::slice::from_raw_parts(buf.as_ptr() as *const u8, size).to_vec()
    }
}
