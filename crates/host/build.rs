// Builds the PipeWire screen capture (src/capture.c) into the program.
// Needs PipeWire's development files: libpipewire-0.3-dev on Debian.
fn main() {
    println!("cargo:rerun-if-changed=src/capture.c");
    let pw = pkg_config::Config::new()
        .atleast_version("0.3.40")
        .probe("libpipewire-0.3")
        .expect("PipeWire's development files are missing (Debian: apt install libpipewire-0.3-dev)");
    let mut build = cc::Build::new();
    build.file("src/capture.c").warnings(true).flag_if_supported("-Wno-missing-field-initializers");
    for p in &pw.include_paths {
        build.include(p);
    }
    build.compile("homeport_capture");
}
