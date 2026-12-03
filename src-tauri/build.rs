// Stops the build when the licence public key hasn't been set, so an app that can't be
// unlocked is never shipped. See owner-tools/Product_key_builder.html.
fn main() {
    println!("cargo:rerun-if-changed=license-config.json");
    let text = std::fs::read_to_string("license-config.json").expect("src-tauri/license-config.json is missing");
    let v: serde_json::Value = serde_json::from_str(&text).expect("src-tauri/license-config.json is not valid JSON");
    let key = v.get("publicKey").and_then(|k| k.as_str()).unwrap_or("").trim().to_string();
    let ok = key.len() == 44 && key.ends_with('=') && key[..43].chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/');
    if !ok {
        panic!(
            "\n\nLICENCE SET-UP NEEDED: src-tauri/license-config.json has no valid publicKey.\n\
             Open owner-tools/Product_key_builder.html, select Create signing keys, and paste the\n\
             public key it shows into \"publicKey\". Keep the private key file it saves somewhere safe.\n\n"
        );
    }
    tauri_build::build()
}
