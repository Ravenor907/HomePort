// The PC's sound on this one: Opus decoding and PulseAudio playback.
// Debian: apt install libpulse-dev libopus-dev
fn main() {
    for lib in ["libpulse-simple", "opus"] {
        pkg_config::probe_library(lib)
            .unwrap_or_else(|e| panic!("{lib}'s development files are missing (Debian: libpulse-dev, libopus-dev): {e}"));
    }
}
