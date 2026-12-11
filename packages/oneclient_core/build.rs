//! Embeds the Hippo in-game mod. CI points `HIPPO_MOD_JAR` at the built jar; without it the
//! launcher leaves the upstream PolyPlus mod in place.
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=HIPPO_MOD_JAR");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("hippo-mod.jar");
    match std::env::var_os("HIPPO_MOD_JAR").filter(|path| !path.is_empty()) {
        Some(jar) => {
            println!("cargo:rerun-if-changed={}", PathBuf::from(&jar).display());
            std::fs::copy(&jar, &out).expect("HIPPO_MOD_JAR should be a readable jar");
        }
        None => std::fs::write(&out, []).expect("write placeholder"),
    }
}
