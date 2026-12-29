fn main() {
    #[cfg(target_os = "macos")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        compile_macos_swift_bridge();
    }
    tauri_build::build()
}

#[cfg(target_os = "macos")]
fn compile_macos_swift_bridge() {
    use std::path::PathBuf;
    use std::process::Command;

    let swift_src = PathBuf::from("swift/touch_id_launch.swift");
    println!("cargo:rerun-if-changed={}", swift_src.display());

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let lib_path = out_dir.join("libwobble_touch_id_launch.a");
    let module_cache = out_dir.join("swift-module-cache");

    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => "x86_64",
        _ => "arm64",
    };
    let target = format!("{arch}-apple-macosx13.0");

    let status = Command::new("swiftc")
        .args([
            "-emit-library",
            "-static",
            "-parse-as-library",
            "-O",
            "-target",
            &target,
            "-module-cache-path",
        ])
        .arg(&module_cache)
        .arg("-o")
        .arg(&lib_path)
        .arg(&swift_src)
        .status()
        .expect("failed to invoke swiftc for touch_id_launch.swift");
    assert!(
        status.success(),
        "swiftc failed compiling {}",
        swift_src.display()
    );

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=wobble_touch_id_launch");
    println!("cargo:rustc-link-search=native=/usr/lib/swift");
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");

    // Add toolchain Swift runtime library search paths (for libswiftCompatibility* if needed).
    if let Ok(output) = Command::new("swiftc").arg("-print-target-info").output() {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            let mut in_paths = false;
            for line in text.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with("\"runtimeLibraryPaths\"") {
                    in_paths = true;
                    continue;
                }
                if in_paths {
                    if trimmed.starts_with(']') {
                        break;
                    }
                    let path = trimmed.trim_end_matches(',').trim_matches('"');
                    if !path.is_empty() {
                        println!("cargo:rustc-link-search=native={path}");
                    }
                }
            }
        }
    }

    for framework in [
        "Security",
        "LocalAuthentication",
        "CryptoTokenKit",
        "Foundation",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
