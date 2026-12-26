//! Medieval RPG patch: what the graphics driver has made of the shaders.
//!
//! `MRPG_SHADER_INFO=<folder>` asks an AMD driver (`VK_AMD_shader_info`) about every pipeline: how many
//! registers each of its shaders takes and what its machine code is. The number of registers decides
//! how many waves of a shader the GPU keeps in flight, and that decides whether it has something to do
//! while the textures are read. Only the driver of the player's computer knows it.
//!
//! In the folder, `index.txt` has a line for every shader; the code itself is in `code.bin` and, if the
//! driver can write it out as text, in `code.txt`, both one after another (the line says where).

use alloc::{boxed::Box, format, vec::Vec};
use core::ffi::{c_char, c_void, CStr};
use std::{
    fs::File,
    io::Write,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

const EXTENSION: &CStr = c"VK_AMD_shader_info";

/// `VkShaderInfoTypeAMD`.
const STATISTICS: i32 = 0;
const BINARY: i32 = 1;
const DISASSEMBLY: i32 = 2;

/// `VkShaderStageFlagBits`.
pub(crate) const VERTEX: (u32, &str) = (0x1, "vertex");
pub(crate) const FRAGMENT: (u32, &str) = (0x10, "fragment");
pub(crate) const COMPUTE: (u32, &str) = (0x20, "compute");

/// `VkShaderStatisticsInfoAMD`.
#[repr(C)]
#[derive(Default)]
struct Statistics {
    stages: u32,
    used_vgprs: u32,
    used_sgprs: u32,
    lds_per_group: u32,
    lds: usize,
    scratch: usize,
    physical_vgprs: u32,
    physical_sgprs: u32,
    available_vgprs: u32,
    available_sgprs: u32,
    workgroup: [u32; 3],
}

/// `vkGetShaderInfoAMD`. A device is a pointer, a pipeline is 64 bits everywhere.
type GetShaderInfo =
    unsafe extern "system" fn(*const c_void, u64, u32, i32, *mut usize, *mut c_void) -> i32;

struct Files {
    index: File,
    binary: (File, u64),
    text: (File, u64),
    pipelines: u32,
}

fn folder() -> Option<&'static PathBuf> {
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER
        .get_or_init(|| {
            let folder = PathBuf::from(std::env::var_os("MRPG_SHADER_INFO")?);
            std::fs::create_dir_all(&folder).ok()?;
            Some(folder)
        })
        .as_ref()
}

fn files() -> Option<&'static Mutex<Files>> {
    static FILES: OnceLock<Option<Mutex<Files>>> = OnceLock::new();
    FILES
        .get_or_init(|| {
            let create = |name: &str| File::create(folder()?.join(name)).ok();
            Some(Mutex::new(Files {
                index: create("index.txt")?,
                binary: (create("code.bin")?, 0),
                text: (create("code.txt")?, 0),
                pipelines: 0,
            }))
        })
        .as_ref()
}

/// Opens a Vulkan device with the extension, if the statistics are wanted and the driver has it.
pub(crate) fn open(
    adapter: &dyn hal::DynAdapter,
    features: wgt::Features,
    limits: &wgt::Limits,
    memory_hints: &wgt::MemoryHints,
) -> Option<hal::DynOpenDevice> {
    folder()?;
    let adapter = adapter.as_any().downcast_ref::<hal::vulkan::Adapter>()?;
    // SAFETY: an extension is added, nothing else is changed. If the driver doesn't have it, there is
    // no device, and the caller opens one without it.
    let opened = unsafe {
        adapter.open_with_callback(
            features,
            limits,
            memory_hints,
            Some(Box::new(|args| args.extensions.push(EXTENSION))),
        )
    };
    match opened {
        Ok(device) => Some(device.into()),
        Err(e) => {
            log::warn!("MRPG_SHADER_INFO: the driver has no VK_AMD_shader_info ({e})");
            None
        }
    }
}

/// Writes down everything the driver tells about the shaders of a pipeline that has just been created.
pub(crate) fn report(
    device: &dyn hal::DynDevice,
    pipeline: &dyn core::fmt::Debug,
    label: Option<&str>,
    stages: &[(u32, &str)],
) {
    if folder().is_none() {
        return;
    }
    let Some(device) = device.as_any().downcast_ref::<hal::vulkan::Device>() else {
        return;
    };
    if !device.enabled_device_extensions().contains(&EXTENSION) {
        return;
    }
    // The handle is private, but `Debug` prints it.
    let printed = format!("{pipeline:?}");
    let Some(handle) = printed.split("raw: 0x").nth(1).and_then(|rest| {
        let digits = rest.split(|c: char| !c.is_ascii_hexdigit()).next()?;
        u64::from_str_radix(digits, 16).ok()
    }) else {
        return;
    };
    let instance = device.shared_instance().raw_instance();
    // SAFETY: the extension is enabled, so the function has this very signature. `vk::Device` is a
    // transparent wrapper of a pointer.
    let (get, device) = unsafe {
        let name: *const c_char = c"vkGetShaderInfoAMD".as_ptr();
        let raw = device.raw_device().handle();
        let Some(get) = instance.get_device_proc_addr(raw, name) else {
            return;
        };
        (
            core::mem::transmute::<unsafe extern "system" fn(), GetShaderInfo>(get),
            core::mem::transmute_copy::<_, *const c_void>(&raw),
        )
    };
    let read = |stage: u32, what: i32| -> Option<Vec<u8>> {
        let mut size = 0;
        // SAFETY: the first call returns the size, the second fills as many bytes.
        unsafe {
            if get(device, handle, stage, what, &mut size, core::ptr::null_mut()) != 0 {
                return None;
            }
            let mut bytes = alloc::vec![0u8; size];
            (get(device, handle, stage, what, &mut size, bytes.as_mut_ptr().cast()) >= 0)
                .then(|| {
                    bytes.truncate(size);
                    bytes
                })
        }
    };
    let Some(files) = files() else { return };
    let mut files = files.lock().unwrap_or_else(|e| e.into_inner());
    files.pipelines += 1;
    let number = files.pipelines;
    for &(stage, name) in stages {
        let mut line = format!("{number}\t{name}\t{}", label.unwrap_or("-"));
        let mut statistics = Statistics::default();
        let mut size = size_of::<Statistics>();
        // SAFETY: the structure is laid out as in the specification.
        let known = unsafe {
            get(device, handle, stage, STATISTICS, &mut size, (&raw mut statistics).cast()) == 0
        };
        if known {
            let s = &statistics;
            line += &format!(
                "\tvgprs {} of {}\tsgprs {} of {}\tscratch {}\tlds {}",
                s.used_vgprs,
                s.available_vgprs,
                s.used_sgprs,
                s.available_sgprs,
                s.scratch,
                s.lds
            );
        }
        for (kind, what) in [("bin", BINARY), ("text", DISASSEMBLY)] {
            let Some(bytes) = read(stage, what) else { continue };
            let (file, written) = if what == BINARY { &mut files.binary } else { &mut files.text };
            if file.write_all(&bytes).is_ok() {
                line += &format!("\t{kind} {} at {written}", bytes.len());
                *written += bytes.len() as u64;
            }
        }
        line.push('\n');
        let _ = files.index.write_all(line.as_bytes());
    }
}

/// The stages of a render pipeline.
pub(crate) fn render_stages(fragment: bool) -> &'static [(u32, &'static str)] {
    if fragment {
        &[VERTEX, FRAGMENT]
    } else {
        &[VERTEX]
    }
}
