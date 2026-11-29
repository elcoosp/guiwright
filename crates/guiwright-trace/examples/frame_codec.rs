//! The §10 frame-codec consumer demo: one synthetic session recorded
//! twice — the default png archive and the webp-lossless archive — with
//! the meta tags, member names and byte sizes printed beside each other.
//!
//! Run: `cargo run -p guiwright-trace --example frame_codec`

use guiwright_shot::codec::FrameCodec;
use guiwright_trace::schema::AdapterRecord;
use guiwright_trace::{TraceOptions, TraceRecorder};

fn options(path: std::path::PathBuf, codec: FrameCodec) -> TraceOptions {
    TraceOptions::new(
        path,
        "frame_codec_demo",
        AdapterRecord {
            name: "demo".into(),
            framework: "fixture".into(),
            framework_version: "0.1.0".into(),
        },
    )
    .with_frame_codec(codec)
}

/// One presented frame's pixels: a solid tone the dedup digest (hash)
/// separates — seq 2 dedups, seq 3 changes.
fn frame_bytes(codec: FrameCodec, seed: u8) -> Vec<u8> {
    let rgba = vec![seed; 64 * 48 * 4];
    let image = guiwright_shot::Image {
        width: 64,
        height: 48,
        rgba,
    };
    codec.encode(&image).expect("frame encode")
}

fn record(dir: &std::path::Path, name: &str, codec: FrameCodec) -> guiwright_trace::TraceFile {
    let mut recorder = TraceRecorder::start(options(dir.join(name), codec));
    recorder.frame(1, 0xA000, frame_bytes(codec, 10));
    recorder.frame(2, 0xA000, frame_bytes(codec, 10)); // same hash → deduped
    recorder.frame(3, 0xA001, frame_bytes(codec, 200));
    recorder.stop().expect("archive finalizes")
}

fn main() {
    let dir = std::env::temp_dir().join("guiwright-frame-codec-demo");
    std::fs::create_dir_all(&dir).expect("artifact dir");

    for codec in [FrameCodec::Png, FrameCodec::Webp] {
        let name = format!("guiwright-trace-{}.zip", codec.tag());
        let file = record(&dir, &name, codec);
        println!(
            "{} archive: {} bytes, {} frame(s) stored ({} deduped)",
            codec.tag(),
            file.stats.archive_bytes,
            file.stats.frames,
            file.stats.frames_deduped,
        );
        let zip = std::fs::File::open(&file.path).expect("archive exists");
        let mut zip = zip::ZipArchive::new(zip).expect("zip opens");
        for i in 0..zip.len() {
            let mut member = zip.by_index(i).expect("member");
            let name = member.name().expect("member name").into_owned();
            if name.starts_with("frames/") {
                println!("  {name}: {} bytes", member.size());
            } else if name == "meta.json" {
                let meta: serde_json::Value = serde_json::from_reader(&mut member).expect("meta");
                println!("  meta.frame_codec: {}", meta["frame_codec"]);
            }
        }
    }
}
