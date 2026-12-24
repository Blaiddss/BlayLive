//! Comprime o cloudflared para embutir no BlayLive.exe e grava ícone/manifesto.
use std::{env, fs, path::PathBuf};

const TAG: &str = "2026.12.2";

fn main() {
    println!("cargo:rerun-if-changed=assets/cloudflared.exe");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-env=CLOUDFLARED_TAG={TAG}");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let raw = fs::read("assets/cloudflared.exe")
        .expect("assets/cloudflared.exe não encontrado (veja o README)");
    fs::write(out.join("cloudflared.len"), raw.len().to_string()).unwrap();
    let packed = miniz_oxide::deflate::compress_to_vec(&raw, 7);
    fs::write(out.join("cloudflared.z"), packed).unwrap();
}
