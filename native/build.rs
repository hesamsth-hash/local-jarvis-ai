// Stamps the exe with the commit it was built from (JARVIS_BUILD, set by CI).
fn main() {
    println!("cargo:rerun-if-env-changed=JARVIS_BUILD");
    let build = std::env::var("JARVIS_BUILD").unwrap_or_else(|_| "dev".to_string());
    let build = build.trim().to_string();
    let build = if build.is_empty() { "dev".to_string() } else { build };
    println!("cargo:rustc-env=JARVIS_BUILD={build}");
}
