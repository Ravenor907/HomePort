// Builds the PipeWire screen capture (src/capture.c) into the program.
// Needs PipeWire's development files: libpipewire-0.3-dev on Debian.
// Also links the sound libraries (see below).
fn main() {
    println!("cargo:rerun-if-changed=src/capture.c");
    println!("cargo:rerun-if-changed=src/mic.c");
    let pw = pkg_config::Config::new()
        .atleast_version("0.3.40")
        .probe("libpipewire-0.3")
        .expect("PipeWire's development files are missing (Debian: apt install libpipewire-0.3-dev)");
    let mut build = cc::Build::new();
    build
        .file("src/capture.c")
        .file("src/mic.c")
        .warnings(true)
        .flag_if_supported("-Wno-missing-field-initializers");
    for p in &pw.include_paths {
        build.include(p);
    }
    build.compile("homeport_capture");
    // The PC's sound (src/audio.rs): recording through PulseAudio, Opus compression.
    // Debian: apt install libpulse-dev libopus-dev
    for lib in ["libpulse-simple", "opus"] {
        pkg_config::probe_library(lib)
            .unwrap_or_else(|e| panic!("{lib}'s development files are missing (Debian: libpulse-dev, libopus-dev): {e}"));
    }
}
