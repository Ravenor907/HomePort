// The PC's picture and sound on this one: decoding with ffmpeg's libraries
// (src/decode.c), Opus decoding and PulseAudio playback.
// Debian: apt install libavcodec-dev libavutil-dev libswscale-dev libpulse-dev libopus-dev
fn main() {
    println!("cargo:rerun-if-changed=src/decode.c");
    let ffmpeg = ["libavcodec", "libavutil", "libswscale"];
    let probe = |lib: &str, link: bool| {
        pkg_config::Config::new()
            .cargo_metadata(link)
            .probe(lib)
            .unwrap_or_else(|e| panic!("{lib}'s development files are missing (Debian: {lib}-dev): {e}"))
    };
    let mut c = cc::Build::new();
    c.file("src/decode.c");
    for lib in ffmpeg {
        c.includes(probe(lib, false).include_paths);
    }
    c.compile("hp_decode");
    // Linked after the C that calls them.
    for lib in ffmpeg {
        probe(lib, true);
    }
    for lib in ["libpulse-simple", "opus"] {
        pkg_config::probe_library(lib)
            .unwrap_or_else(|e| panic!("{lib}'s development files are missing (Debian: libpulse-dev, libopus-dev): {e}"));
    }
}
