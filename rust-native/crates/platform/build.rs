//! Build-time link shim for GPUI's X11 backend.
//!
//! GPUI's Linux platform crate links `-lxcb`, `-lxkbcommon` and
//! `-lxkbcommon-x11`, which normally come from the `-dev` packages. On a
//! machine that only has the runtime libraries (`libxcb.so.1`,
//! `libxkbcommon.so.0`, `libxkbcommon-x11.so.0`), the linker cannot find the
//! unversioned names. Rather than requiring root to install `-dev` packages,
//! this script creates symlinks with the unversioned names inside `OUT_DIR`
//! and adds that directory to the native link search path. The real libraries
//! still load at runtime through their SONAMEs (`libxcb.so.1`, etc.), which are
//! already on the system loader path.
//!
//! If the unversioned library is present in a standard directory (normal
//! `-dev` install) nothing is shimmed.

use std::path::{Path, PathBuf};

const LIBS: [(&str, &str); 3] = [
    ("xcb", "libxcb.so"),
    ("xkbcommon", "libxkbcommon.so"),
    ("xkbcommon-x11", "libxkbcommon-x11.so"),
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR is set by cargo"));
    let shim_dir = out_dir.join("link-shims");
    let search_dirs = [
        "/usr/lib/x86_64-linux-gnu",
        "/lib/x86_64-linux-gnu",
        "/usr/lib/aarch64-linux-gnu",
        "/lib/aarch64-linux-gnu",
        "/usr/lib64",
        "/usr/lib",
        "/lib",
        "/usr/local/lib",
    ];

    let mut need_shim = false;
    for (_, link_file) in LIBS {
        if search_dirs
            .iter()
            .any(|dir| Path::new(dir).join(link_file).exists())
        {
            continue;
        }
        let prefix = format!("{link_file}.");
        if let Some(versioned) = find_versioned(&search_dirs, &prefix) {
            if std::fs::create_dir_all(&shim_dir).is_ok() {
                need_shim = true;
                let link_path = shim_dir.join(link_file);
                if !link_path.exists() {
                    #[cfg(unix)]
                    let _ = std::os::unix::fs::symlink(&versioned, &link_path);
                }
            }
        }
    }
    if need_shim {
        println!("cargo:rustc-link-search=native={}", shim_dir.display());
    }
}

fn find_versioned(dirs: &[&str], prefix: &str) -> Option<PathBuf> {
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut candidates: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(prefix))
            })
            .collect();
        candidates.sort();
        if let Some(path) = candidates.into_iter().next() {
            return Some(path);
        }
    }
    None
}
