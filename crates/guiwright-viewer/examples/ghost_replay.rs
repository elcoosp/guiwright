//! The §12 "input replay overlay (ghost cursor/keys)" consumer demo: one
//! synthetic session — a pointer path onto a button, a click, one
//! keyboard beat — recorded into a `gwtrace/v1` archive with structured
//! pointer/key facts, then rendered through the viewer's HTML emitter.
//!
//! Run: `cargo run -p guiwright-viewer --example ghost_replay`

use guiwright_trace::schema::{AdapterRecord, KeyFact, PointerFact, TreeNode, TreeSnapshot};
use guiwright_trace::{TraceOptions, TraceRecorder};
use guiwright_viewer::{Timeline, TraceArchive};

fn main() {
    let dir = std::env::temp_dir().join("guiwright-ghost-replay-demo");
    std::fs::create_dir_all(&dir).expect("artifact dir");
    let path = dir.join("guiwright-trace-ghost.zip");

    let options = TraceOptions::new(
        path.clone(),
        "ghost_replay_demo",
        AdapterRecord {
            name: "demo".into(),
            framework: "fixture".into(),
            framework_version: "0.1.0".into(),
        },
    );
    let mut recorder = TraceRecorder::start(options);

    // The UI tree the overlay canvas draws against.
    recorder.tree_snapshot(TreeSnapshot {
        frame_seq: 1,
        nodes: vec![
            TreeNode {
                id: 1,
                parent: None,
                role: "Window".into(),
                label: Some("App".into()),
                value: None,
                bounds: Some([0.0, 0.0, 400.0, 300.0]),
            },
            TreeNode {
                id: 2,
                parent: Some(1),
                role: "Button".into(),
                label: Some("Save".into()),
                value: None,
                bounds: Some([40.0, 40.0, 160.0, 88.0]),
            },
        ],
        focus: Some(2),
    });

    // The pointer path: approach, press, release — then the keyboard
    // beat. The facts are the ghost's data half; the prose rides beside
    // them for the events panel.
    let path_points = [(10.0, 10.0), (30.0, 22.0), (55.0, 36.0), (76.0, 48.0)];
    for (frame, (x, y)) in path_points.iter().enumerate() {
        recorder.input_event(
            u64::try_from(frame).unwrap_or(0) + 1,
            "input",
            format!("pointer move ({x}, {y})"),
            Some(PointerFact {
                x: *x,
                y: *y,
                pressed: false,
            }),
            None,
        );
    }
    recorder.input_event(
        5,
        "input",
        "pointer down (76, 48)",
        Some(PointerFact {
            x: 76.0,
            y: 48.0,
            pressed: true,
        }),
        None,
    );
    recorder.input_event(
        6,
        "input",
        "pointer up (76, 48)",
        Some(PointerFact {
            x: 76.0,
            y: 48.0,
            pressed: false,
        }),
        None,
    );
    recorder.input_event(
        7,
        "input",
        "key Enter",
        None,
        Some(KeyFact {
            key: "Enter".into(),
        }),
    );
    for frame in 1..=7u64 {
        recorder.frame(frame, 0xC000 + frame, vec![frame as u8; 16]);
    }

    let file = recorder.stop().expect("archive finalizes");
    let archive = TraceArchive::open(&file.path).expect("archive opens");
    let html = guiwright_viewer::render_html(&archive, &Timeline::from_archive(&archive));

    let out = dir.join("ghost_replay.html");
    std::fs::write(&out, &html).expect("html writes");
    println!("archive: {}", file.path.display());
    println!("viewer:  {} ({} bytes)", out.display(), html.len());
    println!("pointer facts recorded, the ghost cursor/trail/keycap render client-side");
}
