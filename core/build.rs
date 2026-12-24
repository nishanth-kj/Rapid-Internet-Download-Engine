fn main() {
    copy_ffmpeg();
    println!("cargo:rerun-if-changed=c/fast_ops.c");
    println!("cargo:rerun-if-changed=c/fast_ops.h");
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/icons/app.ico");

    // The version is the name of the repository's root file `.version_<version>`, e.g.
    // `.version_0.1.1`. MAJOR is the sprint number; the version code is
    // MAJOR*10000 + MINOR*100 + PATCH.
    let version = root_version();
    // Renaming the file removes this path, which makes Cargo run build.rs again.
    println!("cargo:rerun-if-changed=../.version_{}", version);
    let mut version_code = "1".to_string();
    let mut sprint = "0".to_string();

    let parts: Vec<&str> = version.split('.').collect();
    if !parts.is_empty() && sprint == "0" {
        sprint = parts[0].to_string();
    }

    let parse_part = |idx: usize| -> u32 {
        parts
            .get(idx)
            .and_then(|p| p.split('-').next())
            .and_then(|p| p.parse::<u32>().ok())
            .unwrap_or(0)
    };
    let (maj, min, pat) = (parse_part(0), parse_part(1), parse_part(2));

    // Derive version_code from VERSION if not explicitly provided
    if version_code == "1" && parts.len() >= 3 {
        version_code = (maj * 10000 + min * 100 + pat).to_string();
    }

    println!("cargo:rustc-env=APP_VERSION={}", version);
    println!("cargo:rustc-env=APP_VERSION_CODE={}", version_code);
    println!("cargo:rustc-env=APP_SPRINT={}", sprint);

    // Embed the app icon and version info into ride.exe (Explorer, taskbar, Alt-Tab).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
        let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
        let icon = manifest.join("assets").join("icons").join("app.ico").to_string_lossy().replace('\\', "/");
        let ver_comma = format!("{},{},{},0", maj, min, pat);
        let ver_esc = version.replace('\\', "\\\\").replace('"', "\\\"");
        let rc = format!(
            "IDI_ICON1 ICON \"{icon}\"\n\n\
             1 VERSIONINFO\n\
             FILEVERSION {ver_comma}\n\
             PRODUCTVERSION {ver_comma}\n\
             FILEOS 0x40004L\n\
             FILETYPE 0x1L\n\
             BEGIN\n  \
               BLOCK \"StringFileInfo\"\n  \
               BEGIN\n    \
                 BLOCK \"040904b0\"\n    \
                 BEGIN\n      \
                   VALUE \"CompanyName\", \"RIDE\"\n      \
                   VALUE \"FileDescription\", \"RIDE\"\n      \
                   VALUE \"FileVersion\", \"{ver_esc}\"\n      \
                   VALUE \"InternalName\", \"ride\"\n      \
                   VALUE \"OriginalFilename\", \"ride.exe\"\n      \
                   VALUE \"ProductName\", \"RIDE\"\n      \
                   VALUE \"ProductVersion\", \"{ver_esc}\"\n    \
                 END\n  \
               END\n  \
               BLOCK \"VarFileInfo\"\n  \
               BEGIN\n    \
                 VALUE \"Translation\", 0x409, 1200\n  \
               END\n\
             END\n"
        );
        let rc_path = out_dir.join("app.rc");
        std::fs::write(&rc_path, rc).expect("failed to write generated app.rc");
        embed_resource::compile(&rc_path, embed_resource::NONE)
            .manifest_optional()
            .expect("failed to compile generated app.rc");
    }

    // Compile fast C operations library
    cc::Build::new()
        .file("c/fast_ops.c")
        .include("c")
        .warnings(true)
        .extra_warnings(true)
        .compile("fast_ops");

    build_libtorrent_bridge();
}

/// `target/<profile>`, where ride.exe goes: the parent of the `build` folder OUT_DIR is in.
/// How deep OUT_DIR is inside `build` differs between Cargo versions.
fn profile_dir(out_dir: &std::path::Path) -> Option<&std::path::Path> {
    out_dir.ancestors().find(|d| d.file_name().is_some_and(|n| n == "build"))?.parent()
}

/// The version from the name of the root file `.version_<version>`. Exactly one such file
/// must exist, so a rename that left two behind can't build with the wrong one.
fn root_version() -> String {
    let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.parent().expect("core/ has a parent folder");
    let mut found: Vec<String> = std::fs::read_dir(root)
        .expect("can't list the repository root")
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_prefix(".version_").map(str::to_string))
        .collect();
    match found.len() {
        1 => found.pop().unwrap(),
        0 => panic!("no .version_<version> file in {} (e.g. .version_0.1.1)", root.display()),
        _ => panic!("more than one .version_ file in {}: {:?}; keep one", root.display(), found),
    }
}

/// libtorrent wasn't found. Local builds carry on without torrent support (with a
/// warning); with `IDR_REQUIRE_LIBTORRENT=1` (set by CI and release builds) the build
/// fails, so a build without torrents can't be shipped by mistake.
fn missing_libtorrent(reason: &str) {
    let required = std::env::var("IDR_REQUIRE_LIBTORRENT").is_ok_and(|v| !v.is_empty() && v != "0");
    if required {
        panic!("{} and IDR_REQUIRE_LIBTORRENT is set: refusing to build without torrent support", reason);
    }
    println!("cargo:warning={} - building without torrent support (set IDR_REQUIRE_LIBTORRENT=1 to make this an error)", reason);
}

/// Compiles the C++ libtorrent bridge (cpp/) and links libtorrent-rasterbar from the
/// vcpkg tree, when that tree exists. Without it the crate still builds and torrent
/// support reports itself as unavailable (cfg `idr_libtorrent` is not set), unless
/// `IDR_REQUIRE_LIBTORRENT` is set.
fn build_libtorrent_bridge() {
    println!("cargo::rustc-check-cfg=cfg(idr_libtorrent)");
    for f in ["cpp/torrent_manager.cpp", "cpp/torrent_c_api.cpp", "cpp/torrent_c_api.h", "cpp/manager.h"] {
        println!("cargo:rerun-if-changed={}", f);
    }
    println!("cargo:rerun-if-env-changed=IDR_VCPKG_INSTALLED");
    println!("cargo:rerun-if-env-changed=IDR_REQUIRE_LIBTORRENT");

    // macOS and Linux: libtorrent from the system package manager, found with pkg-config
    // (Homebrew `libtorrent-rasterbar`, apt `libtorrent-rasterbar-dev`). Its .pc file
    // carries the exact include paths, defines and link flags of that build.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        // The bridge uses libtorrent 2.1 APIs; older system packages build without torrents.
        match pkg_config::Config::new().atleast_version("2.1").probe("libtorrent-rasterbar") {
            Ok(lt) => {
                let mut build = cc::Build::new();
                build
                    .cpp(true)
                    .std("c++17")
                    .files(["cpp/torrent_manager.cpp", "cpp/torrent_c_api.cpp"])
                    .include("cpp")
                    .warnings(false);
                for inc in &lt.include_paths {
                    build.include(inc);
                }
                // libtorrent's headers include Boost, which has no pkg-config file.
                // Homebrew keeps it under its prefix (Apple silicon or Intel).
                let brew = std::env::var("HOMEBREW_PREFIX").ok();
                for dir in brew.iter().map(|p| format!("{}/include", p)).chain(["/opt/homebrew/include".into(), "/usr/local/include".into()]) {
                    if std::path::Path::new(&dir).join("boost").is_dir() {
                        build.include(dir);
                        break;
                    }
                }
                for (k, v) in &lt.defines {
                    build.define(k, v.as_deref());
                }
                build.compile("idr_torrent_bridge");
                // pkg-config already printed the link flags for libtorrent.
                println!("cargo:rustc-cfg=idr_libtorrent");
            }
            Err(e) => missing_libtorrent(&format!("libtorrent-rasterbar 2.1+ not found with pkg-config ({})", e)),
        }
        return;
    }

    let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let vcpkg = std::env::var("IDR_VCPKG_INSTALLED")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| manifest.join("vcpkg_installed").join("x64-windows"));
    let include = vcpkg.join("include");
    let lib = vcpkg.join("lib");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || !include.join("libtorrent").is_dir()
        || !lib.join("torrent-rasterbar.lib").is_file()
    {
        missing_libtorrent(&format!("libtorrent not found under {}", vcpkg.display()));
        return;
    }

    // Must match INTERFACE_COMPILE_DEFINITIONS of vcpkg's LibtorrentRasterbar target
    // (release build), or the ABI won't line up with torrent-rasterbar.dll.
    let defines = [
        ("TORRENT_LINKING_SHARED", None),
        ("BOOST_ASIO_ENABLE_CANCELIO", None),
        ("BOOST_ASIO_NO_DEPRECATED", None),
        ("BOOST_SYSTEM_USE_UTF8", None),
        ("_SILENCE_CXX17_ALLOCATOR_VOID_DEPRECATION_WARNING", None),
        ("WIN32_LEAN_AND_MEAN", None),
        ("BOOST_ALL_NO_LIB", None),
        ("_SCL_SECURE_NO_DEPRECATE", None),
        ("_CRT_SECURE_NO_DEPRECATE", None),
        ("TORRENT_ABI_VERSION", Some("100")),
        ("TORRENT_USE_RTC", Some("0")),
        ("TORRENT_USE_OPENSSL", None),
        ("TORRENT_USE_LIBCRYPTO", None),
        ("TORRENT_SSL_PEERS", None),
        ("OPENSSL_NO_SSL2", None),
        ("OPENSSL_NO_SSL3", None),
        ("OPENSSL_NO_TLS1", None),
        ("OPENSSL_NO_TLS1_1", None),
        ("OPENSSL_NO_DTLS1", None),
        ("_WIN32_WINNT", Some("0x0A00")),
    ];
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++17")
        .files(["cpp/torrent_manager.cpp", "cpp/torrent_c_api.cpp"])
        .include("cpp")
        .include(&include)
        .flag_if_supported("/EHsc")
        .flag_if_supported("/bigobj")
        .flag_if_supported("/utf-8")
        .warnings(false);
    for (k, v) in defines {
        build.define(k, v);
    }
    build.compile("idr_torrent_bridge");

    println!("cargo:rustc-link-search=native={}", lib.display());
    println!("cargo:rustc-link-lib=dylib=torrent-rasterbar");
    println!("cargo:rustc-cfg=idr_libtorrent");

    // Put the runtime DLLs next to ride.exe and the test binaries. torrent-rasterbar.dll
    // imports libssl, which imports libcrypto (checked with `dumpbin /dependents`).
    const RUNTIME_DLLS: [&str; 3] = ["torrent-rasterbar.dll", "libssl-3-x64.dll", "libcrypto-3-x64.dll"];
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    if let Some(profile_dir) = profile_dir(&out_dir) {
        let bin = vcpkg.join("bin");
        {
            for name in RUNTIME_DLLS {
                let p = bin.join(name);
                if !p.is_file() {
                    println!("cargo:warning=missing runtime DLL {}", p.display());
                    continue;
                }
                for dest_dir in [profile_dir.to_path_buf(), profile_dir.join("deps")] {
                    let dest = dest_dir.join(name);
                    let stale = std::fs::metadata(&dest)
                        .and_then(|m| m.modified())
                        .ok()
                        .zip(std::fs::metadata(&p).and_then(|m| m.modified()).ok())
                        .map_or(true, |(d, s)| d < s);
                    if stale {
                        let _ = std::fs::copy(&p, &dest);
                    }
                }
            }
        }
    }
}

/// Puts FFmpeg (ffmpeg, ffprobe and their DLLs) next to ride.exe and the test binaries, like
/// the libtorrent DLLs and from the same package: `vcpkg_installed/x64-windows/tools/ffmpeg`
/// (where vcpkg's own ffmpeg port puts it), unpacked from the release in
/// `core/deps-prebuilt.txt`. Missing files are fine: the app then looks in its tools folder
/// (Get FFmpeg), the WinGet install and PATH.
fn copy_ffmpeg() {
    let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let vcpkg = std::env::var("IDR_VCPKG_INSTALLED")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| manifest.join("vcpkg_installed").join("x64-windows"));
    let src = vcpkg.join("tools").join("ffmpeg");
    println!("cargo:rerun-if-changed={}", src.display());
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let Some(profile_dir) = profile_dir(&out_dir) else { return };
    let Ok(entries) = std::fs::read_dir(&src) else { return };
    for e in entries.flatten() {
        let p = e.path();
        let file = e.file_name().to_string_lossy().into_owned();
        let lower = file.to_ascii_lowercase();
        if !p.is_file() || !(lower.ends_with(".dll") || lower == "ffmpeg.exe" || lower == "ffprobe.exe" || lower == "ffmpeg" || lower == "ffprobe") {
            continue;
        }
        for dest_dir in [profile_dir.to_path_buf(), profile_dir.join("deps")] {
            let dest = dest_dir.join(&file);
            let stale = std::fs::metadata(&dest)
                .and_then(|m| m.modified())
                .ok()
                .zip(std::fs::metadata(&p).and_then(|m| m.modified()).ok())
                .map_or(true, |(d, s)| d < s);
            if stale {
                let _ = std::fs::copy(&p, &dest);
            }
        }
    }
}
