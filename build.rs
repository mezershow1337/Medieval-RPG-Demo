//! Кодировщик текстур intel_tex_2 содержит объект на C++: в Linux к нему нужна libstdc++
//! (в Windows MSVC подключает свою библиотеку сам).
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-lib=stdc++");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
