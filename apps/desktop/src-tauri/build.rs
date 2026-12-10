fn main() {
    apple_ai::build();
    tauri_build::build()
}

/// The Apple Intelligence helper (`apple-ai/main.swift`, see
/// `posta_core::ai_apple`): on macOS only, compiled with plain `swiftc` into
/// `binaries/posta-apple-ai-<target>`, which `tauri.macos.conf.json` bundles
/// next to the app's executable (`externalBin`). Without `swiftc`, or with
/// an SDK that lacks the Foundation Models framework, a stand-in script is
/// written that answers "not in this build", with a build warning.
mod apple_ai {
    use std::path::PathBuf;
    use std::process::Command;

    pub fn build() {
        println!("cargo:rerun-if-changed=apple-ai/main.swift");
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
            return;
        }
        let target = std::env::var("TARGET").unwrap_or_default();
        let arch = if target.starts_with("x86_64") {
            "x86_64"
        } else {
            "arm64"
        };
        let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("binaries");
        let _ = std::fs::create_dir_all(&dir);
        let out = dir.join(format!("posta-apple-ai-{target}"));
        let built = Command::new("xcrun")
            .args(["swiftc", "-O", "-swift-version", "5", "-target"])
            .arg(format!("{arch}-apple-macos12.0"))
            .args([
                "-Xlinker",
                "-weak_framework",
                "-Xlinker",
                "FoundationModels",
                "apple-ai/main.swift",
                "-o",
            ])
            .arg(&out)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !built {
            println!(
                "cargo:warning=posta-apple-ai was not built (no swiftc, or the macOS SDK lacks the Foundation Models framework); Apple Intelligence will show as not in this build"
            );
            let stub = "#!/bin/sh\nread -r line\ncase \"$line\" in *status*) echo '{\"available\":false,\"reason\":\"notInBuild\"}';; *) echo '{\"error\":\"unavailable\",\"reason\":\"notInBuild\"}';; esac\n";
            let _ = std::fs::write(&out, stub);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o755));
            }
        }
    }
}
