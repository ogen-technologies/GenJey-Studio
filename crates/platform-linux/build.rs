fn main() {
    if std::env::var_os("CARGO_FEATURE_MIDI_INPUT").is_none() {
        return;
    }
    println!("cargo:rerun-if-env-changed=STUDIO_ALSA_INCLUDE");
    println!("cargo:rerun-if-changed=native/midi_alsa.c");
    println!("cargo:rerun-if-changed=native/midi_alsa.h");
    let mut build = cc::Build::new();
    build
        .file("native/midi_alsa.c")
        .flag("-std=c11")
        .warnings(true);
    if let Some(include) = std::env::var_os("STUDIO_ALSA_INCLUDE") {
        build.include(include);
    }
    build.compile("studio_midi_alsa");
    println!("cargo:rustc-link-lib=dl");
}
