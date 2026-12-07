//! Names the version the binary reports and finds the built board to embed.
//!
//! Only the release pipeline sets `HARNESS_KANBAN_RELEASE=1`, so every other build reports `<version>-dev`. A release
//! build needs `web/dist`; any other build without it embeds a placeholder page instead.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=HARNESS_KANBAN_RELEASE");
    println!("cargo:rerun-if-changed=../../web/dist");

    let release = std::env::var("HARNESS_KANBAN_RELEASE").is_ok_and(|value| value == "1");
    let version = env!("CARGO_PKG_VERSION");
    let reported = if release {
        version.to_owned()
    } else {
        format!("{version}-dev")
    };
    println!("cargo:rustc-env=HARNESS_KANBAN_VERSION={reported}");

    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let dist = manifest.join("../../web/dist");

    let web_dir = if dist.join("index.html").is_file() {
        dist.canonicalize().expect("web/dist resolves")
    } else if release {
        panic!("web/dist missing: run `bun run build` before a release build");
    } else {
        let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("web-placeholder");
        std::fs::create_dir_all(&out).expect("create the placeholder directory");
        std::fs::write(
            out.join("index.html"),
            "Board not built: run `bun run build`, then rebuild the daemon.\n",
        )
        .expect("write the placeholder page");
        out
    };

    println!("cargo:rustc-env=HARNESS_KANBAN_WEB_DIR={}", web_dir.display());
}
