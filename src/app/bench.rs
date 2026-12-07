//! Headless frame benchmarks and UI tests.

use super::*;

/// Frame times while scrolling, headless. Run with
/// `RN_BENCH_VAULT=dir RN_BENCH_NOTE=rel cargo test --release app::bench -- --ignored --nocapture`.
#[test]
#[ignore]
fn scrolling_frame_times() {
    let (Ok(vault), Ok(note)) = (std::env::var("RN_BENCH_VAULT"), std::env::var("RN_BENCH_NOTE")) else { return };
    for (label, mode, at) in [
        ("read, over page", Mode::Read, pos2(900.0, 500.0)),
        ("edit, over page", Mode::Edit, pos2(900.0, 500.0)),
        ("read, over files", Mode::Read, pos2(150.0, 500.0)),
    ] {
        let ctx = egui::Context::default();
        let settings = Settings { vault: Some(vault.clone().into()), mode, ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);
        app.open_note(&note, true);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0));
        let mut times = vec![];
        for f in 0..300 {
            let mut events = vec![egui::Event::PointerMoved(at)];
            if f > 20 {
                events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0.0, if f < 160 { -6.0 } else { 6.0 }),
                    modifiers: Default::default(),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                });
            }
            let input =
                egui::RawInput { screen_rect: Some(screen), events, time: Some(f as f64 / 60.0), predicted_dt: 1.0 / 60.0, ..Default::default() };
            let t0 = Instant::now();
            let mut out = ctx.run_ui(input, |ui| app.frame(ui));
            out.textures_delta.clear();
            let _ = ctx.tessellate(out.shapes, 1.0);
            if f > 20 {
                times.push(t0.elapsed().as_secs_f64() * 1000.0);
                if mode == Mode::Read && at.x > 500.0 && f < 70 {
                    print!("{:.1}/{:.0} ", app.page_scroll.0, app.page_scroll.1);
                }
            }
        }
        times.sort_by(f64::total_cmp);
        let avg = times.iter().sum::<f64>() / times.len() as f64;
        println!("{label:18} avg {avg:6.2} ms  p95 {:6.2}  max {:6.2}", times[times.len() * 95 / 100], times[times.len() - 1]);
    }
}

/// Frame times across the app on a generated vault. Run with
/// `RN_BENCH_N=5000 cargo test --release perf_overview -- --ignored --nocapture`.
#[test]
#[ignore]
fn perf_overview() {
    let Ok(n) = std::env::var("RN_BENCH_N").map(|v| v.parse::<usize>().unwrap_or(2000)) else { return };
    let dir = std::env::temp_dir().join(format!("rn-perf-{n}"));
    if !dir.join("Big.md").exists() {
        let _ = std::fs::remove_dir_all(&dir);
        for i in 0..n {
            let folder = dir.join(format!("f{}", i % 40));
            std::fs::create_dir_all(&folder).unwrap();
            let mut s = format!("---\ntags: [t{}, t{}]\n---\n# Note {i}\n\n", i % 30, i % 7);
            for p in 0..12 {
                s += &format!(
                    "Paragraph {p} links [[Note {}]] and [[Note {}|alias]] with **bold** and `code` #tag{} lorem ipsum dolor sit amet consectetur.\n\n",
                    (i * 7 + p) % n,
                    (i * 13 + p) % n,
                    p % 5
                );
            }
            s += "- [ ] task one\n- [x] task two\n\n```rust\nfn main() { println!(\"hi\"); }\n```\n";
            std::fs::write(folder.join(format!("Note {i}.md")), s).unwrap();
        }
        let mut big = String::from("# Big\n\n");
        for i in 0..3000 {
            match i % 10 {
                0 => big += &format!("## Section {i}\n\n"),
                3 => big += "```rust\nlet x = vec![1, 2, 3];\nfor i in x { println!(\"{i}\"); }\n```\n\n",
                5 => big += "| a | b | c |\n|---|---|---|\n| 1 | 2 | 3 |\n\n",
                7 => big += "$$\\int_0^1 x^2\\,dx = \\frac{1}{3}$$\n\n",
                _ => {
                    big += &format!(
                        "Line {i} with [[Note {}]] and some *emphasis* and a footnote-free sentence that goes on for a while to wrap.\n\n",
                        i % n
                    )
                }
            }
        }
        std::fs::write(dir.join("Big.md"), big).unwrap();
    }
    let t0 = Instant::now();
    let ctx = egui::Context::default();
    let settings = Settings { vault: Some(dir.clone()), mode: Mode::Edit, ..Default::default() };
    let mut app = App::with_settings(&ctx, settings, None);
    println!("open vault ({n} notes)      {:8.1} ms", t0.elapsed().as_secs_f64() * 1000.0);
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0));
    let mut t = 0.0;
    let mut run = |app: &mut App, label: &str, frames: usize, ev: &dyn Fn(usize) -> Vec<egui::Event>| {
        let mut times = vec![];
        for f in 0..frames {
            t += 1.0 / 60.0;
            let mut events = vec![egui::Event::PointerMoved(pos2(900.0 + (f % 2) as f32, 500.0))];
            events.extend(ev(f));
            let input = egui::RawInput { screen_rect: Some(screen), events, time: Some(t), predicted_dt: 1.0 / 60.0, ..Default::default() };
            let t0 = Instant::now();
            let mut out = ctx.run_ui(input, |ui| app.frame(ui));
            out.textures_delta.clear();
            let _ = ctx.tessellate(out.shapes, 1.0);
            if f >= 3 {
                times.push(t0.elapsed().as_secs_f64() * 1000.0);
            }
        }
        times.sort_by(f64::total_cmp);
        let avg = times.iter().sum::<f64>() / times.len() as f64;
        println!(
            "{label:28} avg {avg:7.2} ms  p50 {:7.2}  p95 {:7.2}  max {:7.2}",
            times[times.len() / 2],
            times[times.len() * 95 / 100],
            times[times.len() - 1]
        );
    };
    let none = |_: usize| vec![];
    run(&mut app, "home", 40, &none);
    let t0 = Instant::now();
    app.open_note("f0/Note 0.md", true);
    println!("open small note             {:8.2} ms", t0.elapsed().as_secs_f64() * 1000.0);
    run(&mut app, "small note, edit, idle", 40, &none);
    app.open_note("Big.md", true);
    run(&mut app, "big note, edit, idle", 40, &none);
    // Click into the editor, then type.
    run(&mut app, "big note, click", 4, &|f| {
        if f == 1 {
            vec![
                egui::Event::PointerButton {
                    pos: pos2(900.0, 300.0),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
                egui::Event::PointerButton {
                    pos: pos2(900.0, 300.0),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                },
            ]
        } else {
            vec![]
        }
    });
    let typing_frames = std::env::var("RN_BENCH_SPIN").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
    run(&mut app, "big note, edit, typing", typing_frames, &|_| vec![egui::Event::Text("a".into())]);
    run(&mut app, "big note, edit, scrolling", 60, &|_| {
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, -40.0),
            modifiers: Default::default(),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        }]
    });
    let t0 = Instant::now();
    app.save_current();
    println!("save big note               {:8.2} ms", t0.elapsed().as_secs_f64() * 1000.0);
    app.settings.mode = Mode::Read;
    run(&mut app, "big note, read, first", 4, &none);
    run(&mut app, "big note, read, idle", 40, &none);
    run(&mut app, "big note, read, scrolling", 60, &|_| {
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, -40.0),
            modifiers: Default::default(),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        }]
    });
    app.open_note("f0/Note 0.md", true);
    run(&mut app, "small note, read, idle", 40, &none);
    let t0 = Instant::now();
    let hits = app.vault.search("lorem paragraph", 200).len();
    println!("search 2 terms ({hits} hits)   {:8.2} ms", t0.elapsed().as_secs_f64() * 1000.0);
    let t0 = Instant::now();
    let mut c = app.vault.notes["f0/Note 0.md"].content.clone();
    c.push_str("\n[[Note 5]]\n");
    app.vault.write("f0/Note 0.md", &c).unwrap();
    println!("save with link change       {:8.2} ms", t0.elapsed().as_secs_f64() * 1000.0);
    let t0 = Instant::now();
    app.vault.write("f0/New note.md", "hi").unwrap();
    println!("create note (full reindex)  {:8.2} ms", t0.elapsed().as_secs_f64() * 1000.0);
    app.view = View::Graph;
    run(&mut app, "graph", 120, &none);
    app.graph.heat = 0.0;
    run(&mut app, "graph, settled (paint only)", 40, &none);
    {
        let (mut ui_ms, mut tess_ms, mut verts) = (0.0, 0.0, 0);
        for f in 0..20 {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events: vec![egui::Event::PointerMoved(pos2(900.0 + (f % 2) as f32, 500.0))],
                time: Some(100.0 + f as f64 / 60.0),
                ..Default::default()
            };
            let t0 = Instant::now();
            let mut out = ctx.run_ui(input, |ui| app.frame(ui));
            out.textures_delta.clear();
            ui_ms += t0.elapsed().as_secs_f64() * 1000.0 / 20.0;
            let t0 = Instant::now();
            let prims = ctx.tessellate(out.shapes, 1.0);
            tess_ms += t0.elapsed().as_secs_f64() * 1000.0 / 20.0;
            verts = prims
                .iter()
                .map(|p| match &p.primitive {
                    egui::epaint::Primitive::Mesh(m) => m.vertices.len(),
                    _ => 0,
                })
                .sum::<usize>();
        }
        println!("  graph split: ui {ui_ms:.2} ms, tessellate {tess_ms:.2} ms, {verts} vertices, {} links", app.graph.edge_count());
    }
    app.graph.heat = 1.0;
    let t0 = Instant::now();
    for _ in 0..10 {
        app.graph.step_for_bench();
    }
    println!("  graph step                {:8.2} ms", t0.elapsed().as_secs_f64() * 100.0);
    let big = app.vault.notes["Big.md"].content.clone();
    println!("big note: {} KB, {} lines", big.len() / 1024, big.lines().count());
    let t0 = Instant::now();
    let job = crate::highlight::highlight(&big, &app.theme);
    println!("  highlight                 {:8.2} ms ({} sections)", t0.elapsed().as_secs_f64() * 1000.0, job.sections.len());
    let t0 = Instant::now();
    let d = markdown::parse(&big);
    println!("  markdown parse            {:8.2} ms ({} blocks)", t0.elapsed().as_secs_f64() * 1000.0, d.blocks.len());
    for (name, piece) in [("half", &big[..big.len() / 2]), ("full again", &big[..])] {
        let t0 = Instant::now();
        let _ = markdown::parse(piece);
        println!("  markdown parse {name:10} {:8.2} ms", t0.elapsed().as_secs_f64() * 1000.0);
    }
    let t0 = Instant::now();
    let n = pulldown_cmark::Parser::new_ext(&big, pulldown_cmark::Options::all()).count();
    println!("  pulldown-cmark alone      {:8.2} ms ({n} events)", t0.elapsed().as_secs_f64() * 1000.0);
    let t0 = Instant::now();
    let w = big.split_whitespace().count();
    println!("  word count                {:8.2} ms ({w})", t0.elapsed().as_secs_f64() * 1000.0);
}

/// Adding a property from the reader's properties panel writes it into the frontmatter, and
/// the field lets go of the keyboard on Enter and Escape.
#[test]
#[ignore]
fn add_property_headless() {
    let dir = std::env::temp_dir().join(format!("rn-addprop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("A.md"), "---\ntags: [x]\n---\n# A\nbody\n").unwrap();
    let ctx = egui::Context::default();
    let settings = Settings { vault: Some(dir.clone()), mode: Mode::Read, ..Default::default() };
    let mut app = App::with_settings(&ctx, settings, None);
    app.open_note("A.md", true);
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0));
    let mut t = 0.0;
    let mut frame = |app: &mut App, events: Vec<egui::Event>| {
        t += 1.0 / 60.0;
        let input = egui::RawInput { screen_rect: Some(screen), time: Some(t), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| app.frame(ui));
        out.textures_delta.clear();
        out
    };
    let find = |out: &egui::FullOutput, needle: &str| {
        out.shapes.iter().find_map(|cs| match &cs.shape {
            egui::Shape::Text(ts) if ts.galley.text().contains(needle) => Some(ts.galley.rect.translate(ts.pos.to_vec2())),
            _ => None,
        })
    };
    let mut out = frame(&mut app, vec![]);
    for _ in 0..3 {
        out = frame(&mut app, vec![]);
    }
    let add = find(&out, "Add property").expect("Add property shown");
    let click = |p: egui::Pos2| {
        vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
            egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() },
        ]
    };
    frame(&mut app, click(add.center()));
    for _ in 0..2 {
        frame(&mut app, vec![]);
    }
    frame(&mut app, vec![egui::Event::Text("test: true".into())]);
    frame(&mut app, vec![]);
    let key = |k| egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
    frame(&mut app, vec![key(egui::Key::Enter)]);
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    let buf = app.open.as_ref().unwrap().buffer.clone();
    assert!(buf.starts_with("---\ntags: [x]\ntest: true\n---\n"), "{buf}");
    // Escape closes the field without adding anything, and gives the keyboard back.
    let mut out = frame(&mut app, vec![]);
    let add = find(&out, "Add property").expect("field closed after Enter");
    frame(&mut app, click(add.center()));
    frame(&mut app, vec![]);
    frame(&mut app, vec![egui::Event::Text("other".into())]);
    frame(&mut app, vec![key(egui::Key::Escape)]);
    for _ in 0..3 {
        out = frame(&mut app, vec![]);
    }
    assert!(find(&out, "Add property").is_some(), "field closed after Escape");
    assert!(ctx.memory(|m| m.focused().is_none()), "focus released");
    assert_eq!(app.open.as_ref().unwrap().buffer, buf);

    // Clicking the checkbox of a true/false property flips it, each time.
    for want in ["test: false", "test: true"] {
        let out = frame(&mut app, vec![]);
        // The checkbox is the first thing right of the name column, on the row of "test".
        let name = out
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Text(ts) if ts.galley.text() == "test" => Some(ts.galley.rect.translate(ts.pos.to_vec2())),
                _ => None,
            })
            .expect("property row drawn");
        let tags = find(&out, "tags").expect("tags row");
        // Name column: icon + label start at the same x on every row; the box sits after it.
        let x = tags.left() - 20.0 + 130.0 + 8.0 + 10.0;
        frame(&mut app, click(pos2(x, name.center().y)));
        frame(&mut app, vec![]);
        let b = app.open.as_ref().unwrap().buffer.clone();
        assert!(b.contains(want), "after clicking the checkbox, want {want:?}:\n{b}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A touchpad flick over the reader with frames scheduled the way eframe does: only on input
/// or when egui asks. Prints each frame's time and scroll position.
#[test]
#[ignore]
fn flick_frames() {
    let (Ok(vault), Ok(note)) = (std::env::var("RN_BENCH_VAULT"), std::env::var("RN_BENCH_NOTE")) else { return };
    let ctx = egui::Context::default();
    let settings = Settings { vault: Some(vault.into()), mode: Mode::Read, ..Default::default() };
    let mut app = App::with_settings(&ctx, settings, None);
    app.open_note(&note, true);
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0));
    let at = pos2(900.0, 500.0);
    let mut t = 0.0;
    let mut last = 0.0;
    let mut frames = 0;
    while t < 3.0 && frames < 2000 {
        frames += 1;
        let mut events = vec![egui::Event::PointerMoved(at)];
        // Fingers move for 0.2 s, starting at 0.5 s, at 60 events a second.
        let touching = (0.5..0.7).contains(&t);
        if touching {
            events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -25.0),
                modifiers: Default::default(),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            });
        }
        let mut input = egui::RawInput { screen_rect: Some(screen), events, time: Some(t), predicted_dt: 1.0 / 60.0, ..Default::default() };
        app.scroll_accel.apply(&mut input, t);
        let mut out = ctx.run_ui(input, |ui| app.frame(ui));
        out.textures_delta.clear();
        let y = app.page_scroll.0;
        if t > 0.45 {
            println!("t={t:.3} y={y:7.1} dy={:6.1}", y - last);
        }
        last = y;
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map_or(f64::INFINITY, |v| v.repaint_delay.as_secs_f64());
        let next_input = if t < 0.5 {
            0.5
        } else if t < 0.7 {
            t + 1.0 / 60.0
        } else {
            f64::INFINITY
        };
        let next = next_input.min(t + delay.max(1.0 / 60.0));
        if !next.is_finite() {
            println!("idle at t={t:.3}");
            break;
        }
        t = next;
    }
}

/// Renders a note in reading mode at narrow window widths and reports anything drawn past
/// the page's right edge.
#[test]
#[ignore]
fn narrow_reading() {
    let (Ok(vault), Ok(note)) = (std::env::var("RN_BENCH_VAULT"), std::env::var("RN_BENCH_NOTE")) else { return };
    for width in [420.0, 600.0, 800.0] {
        let ctx = egui::Context::default();
        let mode = if std::env::var_os("RN_SPLIT").is_some() { Mode::Split } else { Mode::Read };
        let settings = Settings { vault: Some(vault.clone().into()), mode, left_open: true, right_open: true, ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);
        app.open_note(&note, true);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 3000.0));
        let mut worst = f32::MIN;
        for f in 0..40 {
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(f as f64 / 60.0), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.frame(ui));
            out.textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(5));
            if f == 39 {
                for cs in &out.shapes {
                    let r = cs.shape.visual_bounding_rect().intersect(cs.clip_rect);
                    if r.is_positive() && r.top() > 120.0 {
                        let over = cs.shape.visual_bounding_rect().right() - cs.clip_rect.right();
                        worst = worst.max(over);
                        if over > 2.0 {
                            let what = match &cs.shape {
                                egui::Shape::Text(t) => format!("text {:?}", t.galley.text().chars().take(40).collect::<String>()),
                                other => format!("{:?}", std::mem::discriminant(other)),
                            };
                            println!("  over {over:6.1} clip {:?} {what}", cs.clip_rect.x_range());
                        }
                    }
                }
            }
        }
        println!("window {width}: furthest a shape reaches past its clip: {worst:.1}");
    }
}

/// Find, bookmarks, properties and file pastes, driven headlessly. Ignored as it is slow: CI
/// runs it in release.
#[test]
#[ignore]
fn new_features_headless() {
    let dir = std::env::temp_dir().join(format!("rn-features-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("A.md"), "---\ntags: [x]\n---\nfoo bar FOO [[B]] and foo[^1]\n\n[^1]: a foo note\n").unwrap();
    std::fs::write(dir.join("B.md"), "# B\nfoo\n").unwrap();
    std::fs::write(dir.join("pic.png"), b"x").unwrap();
    let ctx = egui::Context::default();
    let settings = Settings { vault: Some(dir.clone()), mode: Mode::Read, ..Default::default() };
    let mut app = App::with_settings(&ctx, settings, None);
    assert!(!app.themes.is_empty(), "starter themes were written and read");
    app.open_note("A.md", true);
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0));
    let mut t = 0.0;
    let mut frame = |app: &mut App, events: Vec<egui::Event>| {
        t += 1.0 / 60.0;
        let mut input = egui::RawInput { screen_rect: Some(screen), time: Some(t), events, ..Default::default() };
        eframe::App::raw_input_hook(app, &ctx, &mut input);
        let mut out = ctx.run_ui(input, |ui| app.frame(ui));
        out.textures_delta.clear();
        out
    };
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    // Resting the pointer on [[B]] opens a preview of B after a short delay.
    let out = frame(&mut app, vec![]);
    let para = out
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(ts) if ts.galley.text().starts_with("foo bar FOO") => Some(ts.galley.rect.translate(ts.pos.to_vec2())),
            _ => None,
        })
        .expect("paragraph drawn");
    let y = para.top() + 8.0;
    let mut x = para.left();
    while app.preview.is_none() && x < para.right() {
        frame(&mut app, vec![egui::Event::PointerMoved(pos2(x, y))]);
        x += 3.0;
    }
    assert_eq!(app.preview.as_ref().map(|p| p.target.as_str()), Some("B"));
    for _ in 0..40 {
        frame(&mut app, vec![]);
    }
    assert!(app.preview.as_ref().is_some_and(|p| p.shown && p.rect.is_some()), "preview shown after the delay");
    // Moving away closes it after a moment.
    frame(&mut app, vec![egui::Event::PointerMoved(pos2(5.0, 880.0))]);
    for _ in 0..40 {
        frame(&mut app, vec![]);
    }
    assert!(app.preview.is_none());

    // Find while reading counts rendered matches: body (3, any case) and the footnote (1).
    app.open_find(&ctx, false);
    app.find.as_mut().unwrap().query = "foo".into();
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    assert_eq!(app.find.as_ref().unwrap().read_count, 4);
    // Case-sensitive in the editor: source matches.
    app.settings.mode = Mode::Edit;
    app.find.as_mut().unwrap().case = true;
    let re = find_regex("foo", true).unwrap();
    assert_eq!(char_ranges(&app.open.as_ref().unwrap().buffer, &re).len(), 3);
    app.find = None;

    // Bookmarks follow a rename and go away with the note.
    app.toggle_bookmark("B.md");
    assert!(app.is_bookmarked("B.md"));
    app.rename("B.md", false, "C");
    assert!(app.is_bookmarked("C.md") && !app.is_bookmarked("B.md"));
    app.delete("C.md", false, false);
    assert!(app.bookmarks().is_empty());

    // Property edits rewrite the frontmatter.
    app.open_note("A.md", true);
    app.edit_props(|src| crate::props::set(src, "status", &crate::props::Value::Text("draft".into())));
    assert!(app.open.as_ref().unwrap().buffer.starts_with("---\ntags: [x]\nstatus: draft\n---\n"));

    // A file pasted from a file manager is attached instead of pasted as text.
    app.settings.mode = Mode::Read;
    let uri = format!("file://{}", dir.join("pic.png").display()).replace(' ', "%20");
    frame(&mut app, vec![egui::Event::Paste(uri)]);
    assert!(app.open.as_ref().unwrap().buffer.trim_end().ends_with("![[pic.png]]"), "{}", app.open.as_ref().unwrap().buffer);
    let _ = std::fs::remove_dir_all(&dir);
}

/// In the reader, a link keeps the hand cursor while pressed and as the next note opens (egui's
/// text selection would show the text cursor), while plain text and drags still get it.
#[test]
fn link_cursor_stays_a_hand() {
    use egui::CursorIcon::{Default as Arrow, PointingHand, Text};
    let dir = std::env::temp_dir().join(format!("rn-cursor-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("A.md"), "Go to [[B]] now, with more words after it.\n\nSecond paragraph of plain text here.\n").unwrap();
    std::fs::write(dir.join("B.md"), "# B\n\nThe first line of B is plain text that runs along.\n\nMore text.\n").unwrap();
    let ctx = egui::Context::default();
    let settings = Settings { vault: Some(dir.clone()), mode: Mode::Read, ..Default::default() };
    let mut app = App::with_settings(&ctx, settings, None);
    app.open_note("A.md", true);
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0));
    let mut t = 0.0;
    let mut frame = |app: &mut App, events: Vec<egui::Event>| {
        t += 1.0 / 60.0;
        let mut input = egui::RawInput { screen_rect: Some(screen), time: Some(t), events, ..Default::default() };
        eframe::App::raw_input_hook(app, &ctx, &mut input);
        let mut out = ctx.run_ui(input, |ui| app.frame(ui));
        out.textures_delta.clear();
        out
    };
    for _ in 0..30 {
        frame(&mut app, vec![]);
    }
    let out = frame(&mut app, vec![]);
    let para = |out: &egui::FullOutput, start: &str| {
        out.shapes.iter().find_map(|cs| match &cs.shape {
            egui::Shape::Text(ts) if ts.galley.text().starts_with(start) => Some(ts.galley.rect.translate(ts.pos.to_vec2())),
            _ => None,
        })
    };
    let first = para(&out, "Go to").expect("paragraph");
    let plain = para(&out, "Second").expect("second paragraph");
    let hover = |frame: &mut dyn FnMut(&mut App, Vec<egui::Event>) -> egui::FullOutput, app: &mut App, p| {
        frame(app, vec![egui::Event::PointerMoved(p)]);
        frame(app, vec![]).platform_output.cursor_icon
    };
    assert_eq!(hover(&mut frame, &mut app, plain.left_center() + vec2(20.0, 0.0)), Text, "plain text");
    // Find the link by its hand cursor.
    let y = first.top() + 8.0;
    let at = (0..200)
        .map(|i| pos2(first.left() + i as f32 * 4.0, y))
        .take_while(|p| p.x < first.right())
        .find(|&p| hover(&mut frame, &mut app, p) == PointingHand)
        .expect("link found");
    let press = |p, down| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: down, modifiers: Default::default() };
    assert_eq!(frame(&mut app, vec![press(at, true)]).platform_output.cursor_icon, PointingHand, "pressed");
    assert_eq!(frame(&mut app, vec![press(at, false)]).platform_output.cursor_icon, PointingHand, "released");
    assert_eq!(app.open.as_ref().unwrap().rel, "B.md");
    for i in 0..10 {
        assert_eq!(frame(&mut app, vec![]).platform_output.cursor_icon, Arrow, "frame {i} of B");
    }
    // Pressing on a link and dragging selects text, with the text cursor.
    app.open_note("A.md", true);
    for _ in 0..30 {
        frame(&mut app, vec![]);
    }
    assert_eq!(hover(&mut frame, &mut app, at), PointingHand);
    frame(&mut app, vec![press(at, true)]);
    let mut cursor = Arrow;
    for k in 1..=10 {
        cursor = frame(&mut app, vec![egui::Event::PointerMoved(at + vec2(k as f32 * 8.0, 0.0))]).platform_output.cursor_icon;
    }
    assert_eq!(cursor, Text, "dragging from a link selects");
    frame(&mut app, vec![press(at + vec2(80.0, 0.0), false)]);
    assert_eq!(app.open.as_ref().unwrap().rel, "A.md", "a drag doesn't open the link");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Typing a link in vim's insert mode: the link list follows the text, a `]` closes it, and Esc
/// with the list open also goes back to normal mode.
#[test]
fn vim_link_completion() {
    let dir = std::env::temp_dir().join(format!("rn-vimlink-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("A.md"), "start\n").unwrap();
    std::fs::write(dir.join("Beta.md"), "b\n").unwrap();
    std::fs::write(dir.join("Bravo.md"), "b\n").unwrap();
    let ctx = egui::Context::default();
    let settings = Settings { vault: Some(dir.clone()), mode: Mode::Edit, vim: true, ..Default::default() };
    let mut app = App::with_settings(&ctx, settings, None);
    app.open_note("A.md", true);
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0));
    let mut t = 0.0;
    let mut frame = |app: &mut App, events: Vec<egui::Event>| {
        t += 1.0 / 60.0;
        let mut input = egui::RawInput { screen_rect: Some(screen), time: Some(t), events, ..Default::default() };
        eframe::App::raw_input_hook(app, &ctx, &mut input);
        ctx.run_ui(input, |ui| app.frame(ui)).drop_without_applying_deltas();
    };
    for _ in 0..10 {
        frame(&mut app, vec![]);
    }
    ctx.memory_mut(|m| m.request_focus(Id::unique(EDITOR_ID)));
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    let mut type_key = |app: &mut App, c: char| {
        let (k, text) = match c {
            '[' => (Key::OpenBracket, Some("[")),
            ']' => (Key::CloseBracket, Some("]")),
            '\x1b' => (Key::Escape, None),
            c => (Key::from_name(&c.to_ascii_uppercase().to_string()).unwrap(), None),
        };
        let text = text.map(String::from).or_else(|| (c != '\x1b').then(|| c.to_string()));
        let mut v = vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
        v.extend(text.map(egui::Event::Text));
        v.push(egui::Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: Default::default() });
        frame(app, v);
        frame(app, vec![]);
    };
    let query = |app: &App| app.complete.as_ref().map(|c| c.query.clone());
    for c in "i[[Be".chars() {
        type_key(&mut app, c);
    }
    assert_eq!(query(&app).as_deref(), Some("Be"));
    assert_eq!(app.complete.as_ref().unwrap().matches, vec!["Beta.md".to_string()]);
    type_key(&mut app, ']');
    assert_eq!(query(&app), None, "a ] closes the list");
    type_key(&mut app, ']');
    type_key(&mut app, '\x1b');
    assert_eq!(app.vim.mode, vim::Mode::Normal);
    for c in "A[[B".chars() {
        type_key(&mut app, c);
    }
    assert_eq!(query(&app).as_deref(), Some("B"));
    type_key(&mut app, '\x1b');
    assert_eq!(query(&app), None);
    assert_eq!(app.vim.mode, vim::Mode::Normal, "one Esc closes the list and leaves insert mode");
    assert_eq!(app.open.as_ref().unwrap().buffer, "[[Be]]start[[B\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// With vim on, every popup takes the keys typed into it (none reach the note), closes on Esc,
/// and gives the keyboard back to the editor, so vim's keys work again without a click.
#[test]
fn vim_popups_give_the_keyboard_back() {
    let dir = std::env::temp_dir().join(format!("rn-vimpop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Templates")).unwrap();
    std::fs::write(dir.join("A.md"), "abcdefghijklmnop\nsecond line\n").unwrap();
    std::fs::write(dir.join("Templates/T.md"), "tpl\n").unwrap();
    let ctx = egui::Context::default();
    let settings = Settings { vault: Some(dir.clone()), mode: Mode::Edit, vim: true, ..Default::default() };
    let mut app = App::with_settings(&ctx, settings, None);
    app.open_note("A.md", true);
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0));
    let mut t = 0.0;
    let mut frame = |app: &mut App, events: Vec<egui::Event>| {
        t += 1.0 / 60.0;
        let mut input = egui::RawInput { screen_rect: Some(screen), time: Some(t), events, ..Default::default() };
        eframe::App::raw_input_hook(app, &ctx, &mut input);
        ctx.run_ui(input, |ui| app.frame(ui)).drop_without_applying_deltas();
    };
    let key = |c: char| {
        let (k, text) = match c {
            '\x1b' => (Key::Escape, None),
            c => (Key::from_name(&c.to_ascii_uppercase().to_string()).unwrap(), Some(c.to_string())),
        };
        let mut v = vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
        v.extend(text.map(egui::Event::Text));
        v.push(egui::Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: Default::default() });
        v
    };
    let names = ["palette", "switcher", "find", "replace", "template", "attach", "rename"];
    for name in names {
        for _ in 0..5 {
            frame(&mut app, vec![]);
        }
        ctx.memory_mut(|m| m.request_focus(Id::unique(EDITOR_ID)));
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        let before = app.open.as_ref().unwrap().buffer.clone();
        match name {
            "palette" => app.open_palette(),
            "switcher" => app.run(&ctx, Cmd::Switcher),
            "find" => app.run(&ctx, Cmd::Find),
            "replace" => app.run(&ctx, Cmd::Replace),
            "template" => app.run(&ctx, Cmd::InsertTemplate),
            "attach" => app.run(&ctx, Cmd::AttachFile),
            "rename" => app.dialog = Some(Dialog::Rename { from: "A.md".into(), folder: false, input: "A".into() }),
            _ => unreachable!(),
        }
        let open_now = |a: &App| a.palette.is_some() || a.switcher.is_some() || a.find.is_some() || a.template_picker.is_some() || a.dialog.is_some();
        frame(&mut app, vec![]);
        let opened = open_now(&app);
        for c in "jx".chars() {
            frame(&mut app, key(c));
        }
        frame(&mut app, vec![]);
        let after_typing = app.open.as_ref().unwrap().buffer.clone();
        let q = app
            .palette
            .as_ref()
            .map(|p| p.query.clone())
            .or(app.switcher.as_ref().map(|p| p.query.clone()))
            .or(app.find.as_ref().map(|f| f.query.clone()))
            .or(app.template_picker.as_ref().map(|p| p.query.clone()))
            .or(app.dialog.as_ref().map(|d| match d {
                Dialog::Rename { input, .. } | Dialog::Attach { input } | Dialog::NewFolder { input, .. } | Dialog::OpenVault { input } => {
                    input.clone()
                }
                _ => String::new(),
            }));
        frame(&mut app, key('\x1b'));
        frame(&mut app, vec![]);
        let closed = !open_now(&app);
        let mode = app.vim.mode;
        let focused = ctx.memory(|m| m.has_focus(Id::unique(EDITOR_ID)));
        frame(&mut app, key('x'));
        frame(&mut app, vec![]);
        let after_x = app.open.as_ref().unwrap().buffer.clone();
        let _ = focused;
        assert!(opened, "{name} opens");
        assert_eq!(after_typing, before, "{name}: typing reached the note");
        assert!(q.is_some_and(|q| q.ends_with("jx") || q.contains("jx")), "{name} gets the text");
        assert!(closed, "{name} closes on Esc");
        assert_eq!(mode, vim::Mode::Normal, "{name}");
        assert_ne!(after_x, after_typing, "{name}: vim's x works after closing");
        // Reset.
        app.palette = None;
        app.switcher = None;
        app.find = None;
        app.template_picker = None;
        app.dialog = None;
        app.vim.mode = vim::Mode::Normal;
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The editor takes the keyboard when vim is turned on from the palette and when a note opens
/// from the tree or the switcher, with the caret at the top; a new note's title keeps it.
#[test]
fn vim_keys_work_after_opening() {
    let dir = std::env::temp_dir().join(format!("rn-vimfocus-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("A.md"), "abcdefghijklmnop\n").unwrap();
    std::fs::write(dir.join("Bnote.md"), "qrstuvwxyz\n").unwrap();
    let ctx = egui::Context::default();
    let settings = Settings { vault: Some(dir.clone()), mode: Mode::Edit, vim: false, ..Default::default() };
    let mut app = App::with_settings(&ctx, settings, None);
    app.open_note("A.md", true);
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0));
    let mut t = 0.0;
    let mut frame = |app: &mut App, events: Vec<egui::Event>| {
        t += 1.0 / 60.0;
        let mut input = egui::RawInput { screen_rect: Some(screen), time: Some(t), events, ..Default::default() };
        eframe::App::raw_input_hook(app, &ctx, &mut input);
        let mut out = ctx.run_ui(input, |ui| app.frame(ui));
        out.textures_delta.clear();
        out
    };
    let key = |k: Key, text: Option<&str>| {
        let mut v = vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
        v.extend(text.map(|s| egui::Event::Text(s.into())));
        v.push(egui::Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: Default::default() });
        v
    };
    let buf = |a: &App| a.open.as_ref().unwrap().buffer.clone();
    for _ in 0..10 {
        frame(&mut app, vec![]);
    }
    // 1. Palette: toggle vim on, Enter.
    app.open_palette();
    frame(&mut app, vec![]);
    for c in "vim key".chars() {
        frame(&mut app, vec![egui::Event::Text(c.to_string())]);
    }
    let first = app.palette.as_ref().unwrap().results.first().copied();
    frame(&mut app, key(Key::Enter, None));
    for _ in 0..4 {
        frame(&mut app, vec![]);
    }
    let b0 = buf(&app);
    frame(&mut app, key(Key::L, Some("l")));
    frame(&mut app, key(Key::X, Some("x")));
    frame(&mut app, vec![]);
    assert_eq!(first, Some(Cmd::ToggleVim));
    assert!(app.settings.vim);
    assert_ne!(b0, buf(&app));
    assert_eq!(buf(&app), "acdefghijklmnop\n", "l then x, from the top");
    // 2. Click the other note in the tree.
    ctx.memory_mut(|m| m.surrender_focus(Id::unique(EDITOR_ID)));
    let out = frame(&mut app, vec![]);
    let row = out
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(ts) if ts.galley.text() == "Bnote" && ts.pos.x < 400.0 => Some(ts.galley.rect.translate(ts.pos.to_vec2()).center()),
            _ => None,
        })
        .expect("tree row");
    frame(&mut app, vec![egui::Event::PointerMoved(row)]);
    frame(
        &mut app,
        vec![egui::Event::PointerButton { pos: row, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }],
    );
    frame(
        &mut app,
        vec![egui::Event::PointerButton { pos: row, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }],
    );
    for _ in 0..4 {
        frame(&mut app, vec![]);
    }
    let b0 = buf(&app);
    frame(&mut app, key(Key::X, Some("x")));
    frame(&mut app, vec![]);
    assert_eq!(app.open.as_ref().unwrap().rel, "Bnote.md");
    assert_eq!(buf(&app), "rstuvwxyz\n", "x at the top of the note opened from the tree");
    let _ = b0;
    // 3. Switcher to A.
    app.run(&ctx, Cmd::Switcher);
    frame(&mut app, vec![]);
    frame(&mut app, vec![egui::Event::Text("A".into())]);
    frame(&mut app, key(Key::Enter, None));
    for _ in 0..4 {
        frame(&mut app, vec![]);
    }
    let b0 = buf(&app);
    frame(&mut app, key(Key::X, Some("x")));
    frame(&mut app, vec![]);
    assert_eq!(app.open.as_ref().unwrap().rel, "A.md");
    assert_ne!(buf(&app), b0, "x works in the note opened from the switcher");
    // 4. New note: the title keeps the focus.
    app.run(&ctx, Cmd::NewNote);
    for _ in 0..5 {
        frame(&mut app, vec![]);
    }
    let f = ctx.memory(|m| m.focused());
    assert!(
        f != Some(Id::unique(EDITOR_ID)) && f.is_some_and(|f| egui::TextEdit::load_state(&ctx, f).is_some()),
        "the new note's title keeps the keyboard"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Screenshot of the settings page with the color scheme dropdown open. Writes PNGs to
/// `SHOT_DIR` when it's set.
#[test]
fn shot_scheme_dropdown() {
    let Some(dir) = std::env::var_os("SHOT_DIR") else { return };
    let dir = std::path::PathBuf::from(dir);
    for dark in [true, false] {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(2.0);
        let mut app = App::with_settings(&ctx, Settings { dark, ..Default::default() }, None);
        app.settings_open = true;
        app.settings_tab = SettingsTab::Appearance;
        let size = vec2(1200.0, 800.0);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, size);
        let mut tex = super::shot::Textures::default();
        let mut t = 0.0;
        let mut frame = |app: &mut App, events: Vec<egui::Event>, tex: &mut super::shot::Textures| {
            t += 1.0 / 60.0;
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(t), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.frame(ui));
            tex.update(&out.textures_delta);
            out.textures_delta.clear();
            out
        };
        let mut out = frame(&mut app, vec![], &mut tex);
        for _ in 0..30 {
            out = frame(&mut app, vec![], &mut tex);
        }
        let label = out
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Text(ts) if ts.galley.text() == "Default" => Some(ts.galley.rect.translate(ts.pos.to_vec2()).center()),
                _ => None,
            })
            .expect("dropdown label");
        let press =
            |down| egui::Event::PointerButton { pos: label, button: egui::PointerButton::Primary, pressed: down, modifiers: Default::default() };
        frame(&mut app, vec![egui::Event::PointerMoved(label)], &mut tex);
        frame(&mut app, vec![press(true)], &mut tex);
        frame(&mut app, vec![press(false)], &mut tex);
        // Move away so nothing shows hover, then let animations settle.
        frame(&mut app, vec![egui::Event::PointerMoved(label + vec2(0.0, 400.0))], &mut tex);
        for _ in 0..30 {
            out = frame(&mut app, vec![], &mut tex);
        }
        let mut tex2 = std::mem::take(&mut tex);
        // `render` applies the deltas again: give it this frame's output with an empty delta.
        out.textures_delta.clear();
        let img = super::shot::render(&ctx, out, &mut tex2, size, 2.0);
        let name = if dark { "dropdown-dark.png" } else { "dropdown-light.png" };
        img.save(dir.join(name)).unwrap();
        let (cx, cy) = ((label.x * 2.0) as u32, (label.y * 2.0) as u32);
        let crop = image::imageops::crop_imm(&img, cx.saturating_sub(520), cy.saturating_sub(120), 900, 520).to_image();
        crop.save(dir.join(format!("crop-{name}"))).unwrap();
    }
}

/// Picking a color scheme from the settings dropdown applies it and closes the menu.
#[test]
fn scheme_dropdown_picks() {
    let ctx = egui::Context::default();
    let mut app = App::with_settings(&ctx, Settings::default(), None);
    app.settings_open = true;
    app.settings_tab = SettingsTab::Appearance;
    assert!(app.themes.iter().any(|f| f.name == "Dusk"), "starter themes");
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 800.0));
    let mut t = 0.0;
    let mut frame = |app: &mut App, events: Vec<egui::Event>| {
        t += 1.0 / 60.0;
        let input = egui::RawInput { screen_rect: Some(screen), time: Some(t), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| app.frame(ui));
        out.textures_delta.clear();
        out
    };
    let find = |out: &egui::FullOutput, text: &str| {
        out.shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Text(ts) if ts.galley.text() == text => Some(ts.galley.rect.translate(ts.pos.to_vec2()).center()),
                _ => None,
            })
            .next_back()
    };
    let click = |p| {
        vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
            egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() },
        ]
    };
    let mut out = frame(&mut app, vec![]);
    for _ in 0..5 {
        out = frame(&mut app, vec![]);
    }
    assert!(find(&out, "Dusk").is_none(), "menu starts closed");
    let trigger = find(&out, "Default").expect("dropdown");
    frame(&mut app, vec![egui::Event::PointerMoved(trigger)]);
    frame(&mut app, click(trigger));
    for _ in 0..3 {
        out = frame(&mut app, vec![]);
    }
    let dusk = find(&out, "Dusk").expect("menu open");
    frame(&mut app, vec![egui::Event::PointerMoved(dusk)]);
    frame(&mut app, click(dusk));
    for _ in 0..3 {
        out = frame(&mut app, vec![]);
    }
    assert_eq!(app.settings.theme_name, "Dusk");
    assert!(find(&out, "Frost").is_none(), "menu closed after the pick");
}

/// The README screenshots: the starter vault, rendered headlessly. Writes PNGs to `SHOT_DIR`.
#[test]
fn shot_readme() {
    let Some(out_dir) = std::env::var_os("SHOT_DIR") else { return };
    let out_dir = std::path::PathBuf::from(out_dir);
    let parent = std::env::temp_dir().join(format!("rn-shot-{}", std::process::id()));
    let vault = parent.join("Notes");
    let _ = std::fs::remove_dir_all(&parent);
    std::fs::create_dir_all(&vault).unwrap();
    for (name, dark, mode) in [("read-dark", true, Mode::Read), ("split-dark", true, Mode::Split), ("read-light", false, Mode::Read)] {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(2.0);
        let settings = Settings { vault: Some(vault.clone()), dark, mode, ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);
        let welcome = app.vault.notes.keys().find(|k| k.starts_with("Welcome")).cloned().expect("starter notes");
        app.open_note(&welcome, true);
        // The note fades in over real time, and these frames take none: start it finished.
        app.note_switched = Instant::now() - Duration::from_secs(2);
        let size = vec2(1440.0, 900.0);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, size);
        let mut tex = super::shot::Textures::default();
        let mut out = None;
        for k in 0..90 {
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(k as f64 / 60.0), ..Default::default() };
            let mut o = ctx.run_ui(input, |ui| app.frame(ui));
            tex.update(&o.textures_delta);
            o.textures_delta.clear();
            out = Some(o);
        }
        let mut out = out.unwrap();
        out.textures_delta.clear();
        let img = super::shot::render(&ctx, out, &mut tex, size, 2.0);
        img.save(out_dir.join(format!("{name}.png"))).unwrap();
    }
    let _ = std::fs::remove_dir_all(&parent);
}

/// Renders the Vault settings page to `$SHOT_DIR/settings-vault-{dark,light}.png`.
#[test]
fn shot_settings_vault() {
    let Some(out_dir) = std::env::var_os("SHOT_DIR") else { return };
    let out_dir = std::path::PathBuf::from(out_dir);
    let parent = std::env::temp_dir().join(format!("rn-shot-vault-{}", std::process::id()));
    let vault = parent.join("Notes");
    let _ = std::fs::remove_dir_all(&parent);
    std::fs::create_dir_all(&vault).unwrap();
    for (name, dark, broken) in [("dark", true, false), ("light", false, false), ("broken", true, true)] {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(2.0);
        std::fs::create_dir_all(parent.join("Work")).unwrap();
        let mut settings = Settings { vault: Some(vault.clone()), dark, ..Default::default() };
        settings.vaults = vec![crate::vault::canonical(&vault).unwrap(), crate::vault::canonical(&parent.join("Work")).unwrap(), parent.join("Old vault")];
        if broken {
            settings.templates_folder = "Tempaltes".into();
            settings.daily_template = "Daily plan".into();
            settings.attachment_folder = String::new();
        }
        let mut app = App::with_settings(&ctx, settings, None);
        app.settings_open = true;
        app.settings_tab = SettingsTab::Vault;
        let size = vec2(1200.0, 940.0);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, size);
        let mut tex = super::shot::Textures::default();
        let mut out = None;
        for k in 0..60 {
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(k as f64 / 60.0), ..Default::default() };
            let mut o = ctx.run_ui(input, |ui| app.frame(ui));
            tex.update(&o.textures_delta);
            o.textures_delta.clear();
            out = Some(o);
        }
        let mut out = out.unwrap();
        out.textures_delta.clear();
        let img = super::shot::render(&ctx, out, &mut tex, size, 2.0);
        img.save(out_dir.join(format!("settings-vault-{name}.png"))).unwrap();
    }
    let _ = std::fs::remove_dir_all(&parent);
}

/// The folder fields on the Vault settings page take a click and typing.
#[test]
fn vault_settings_fields_edit() {
    let parent = std::env::temp_dir().join(format!("rn-vault-fields-{}", std::process::id()));
    let vault = parent.join("Notes");
    let _ = std::fs::remove_dir_all(&parent);
    std::fs::create_dir_all(&vault).unwrap();
    let ctx = egui::Context::default();
    let mut app = App::with_settings(&ctx, Settings { vault: Some(vault.clone()), vim: true, ..Default::default() }, None);
    app.settings_open = true;
    app.settings_tab = SettingsTab::Vault;
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0));
    let mut t = 0.0;
    let mut frame = |app: &mut App, events: Vec<egui::Event>| {
        t += 1.0 / 60.0;
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), time: Some(t), events, ..Default::default() }, |ui| app.frame(ui));
        out.textures_delta.clear();
        out
    };
    let mut out = frame(&mut app, vec![]);
    for _ in 0..20 {
        out = frame(&mut app, vec![]);
    }
    // The field's text, not the file tree's folder of the same name.
    let field = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::Shape::Text(ts) if ts.galley.text() == "Templates" => Some(ts.galley.rect.translate(ts.pos.to_vec2())),
            _ => None,
        })
        .max_by(|a, b| a.left().total_cmp(&b.left()))
        .expect("templates field");
    let at = pos2(field.right() + 60.0, field.center().y);
    let press = |down| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: down, modifiers: Default::default() };
    frame(&mut app, vec![egui::Event::PointerMoved(at)]);
    frame(&mut app, vec![press(true)]);
    frame(&mut app, vec![press(false)]);
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    frame(&mut app, vec![egui::Event::Text("/Sub".into())]);
    frame(&mut app, vec![]);
    assert_eq!(app.settings.templates_folder, "Templates/Sub");
    let _ = std::fs::remove_dir_all(&parent);
}

/// Switching between vaults keeps a list of them, and each one's tabs come back when it's reopened.
#[test]
fn vaults_switch_and_keep_their_tabs() {
    let parent = std::env::temp_dir().join(format!("rn-vaults-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&parent);
    let (a, b) = (parent.join("Work"), parent.join("Home notes"));
    for (dir, notes) in [(&a, ["Plan", "Meeting"]), (&b, ["Garden", "Recipes"])] {
        std::fs::create_dir_all(dir).unwrap();
        for n in notes {
            std::fs::write(dir.join(format!("{n}.md")), format!("# {n}\n")).unwrap();
        }
    }
    let ctx = egui::Context::default();
    let mut app = App::with_settings(&ctx, Settings { vault: Some(a.clone()), ..Default::default() }, None);
    let (a, b) = (crate::vault::canonical(&a).unwrap(), crate::vault::canonical(&b).unwrap());
    assert_eq!(app.settings.vaults, vec![a.clone()], "the open vault is listed");
    app.open_note("Plan.md", true);
    app.new_tab(Some("Meeting.md"));
    let left_in_a = app.session();
    assert_eq!(left_in_a.tabs, vec!["Plan.md".to_string(), "Meeting.md".to_string()]);

    app.rebuild_tree();
    app.load_vault(&ctx, b.clone());
    assert_eq!(app.vault.root, b);
    app.rebuild_tree();
    assert_eq!(app.tree[""].1, vec!["Garden.md".to_string(), "Recipes.md".to_string()], "the file tree shows the new vault");
    assert_eq!(app.settings.vaults, vec![a.clone(), b.clone()]);
    assert!(app.vault.notes.contains_key("Garden.md"));
    assert!(app.tabs.iter().all(|t| t.rel.as_deref() != Some("Plan.md")), "Work's tabs stay with Work");
    app.open_note("Recipes.md", true);

    app.load_vault(&ctx, a.clone());
    assert_eq!(app.session().tabs, left_in_a.tabs, "Work's tabs are back");
    assert_eq!(app.session().active_tab, left_in_a.active_tab);
    app.load_vault(&ctx, b.clone());
    assert_eq!(app.settings.last_note.as_deref(), Some("Recipes.md"), "and Home notes' last note");
    assert!(app.settings.sessions.contains_key(&*a.to_string_lossy()));
    assert!(!app.settings.sessions.contains_key(&*b.to_string_lossy()), "the open vault's tabs live in `tabs`");

    // Reopening the open vault does nothing, and doesn't add it twice.
    app.load_vault(&ctx, b.clone());
    assert_eq!(app.settings.vaults.len(), 2);
    let _ = std::fs::remove_dir_all(&parent);
}

/// The window icon decodes to the 256 px picture.
#[test]
fn window_icon_decodes() {
    let icon = crate::app_icon();
    assert_eq!((icon.width, icon.height), (256, 256));
}

/// Ctrl+= and Ctrl+- change the text size and Ctrl+0 puts it back, without egui's own
/// whole-UI zoom also reacting to the keys.
#[test]
fn ctrl_zero_resets_font_size() {
    let dir = std::env::temp_dir().join(format!("rn-zoom-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ctx = egui::Context::default();
    let mut app = App::with_settings(&ctx, Settings { vault: Some(dir.clone()), ..Default::default() }, None);
    let press = |app: &mut App, key: egui::Key| {
        let modifiers = egui::Modifiers::COMMAND;
        let ev = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        let input = egui::RawInput { events: vec![egui::Event::ModifiersChanged(modifiers), ev(true), ev(false)], ..Default::default() };
        ctx.run_ui(input, |ui| app.frame(ui)).drop_without_applying_deltas();
    };
    let default = Settings::default().font_size;
    press(&mut app, egui::Key::Equals);
    press(&mut app, egui::Key::Equals);
    assert_eq!(app.settings.font_size, default + 2.0);
    press(&mut app, egui::Key::Num0);
    assert_eq!(app.settings.font_size, default);
    press(&mut app, egui::Key::Minus);
    press(&mut app, egui::Key::Num0);
    assert_eq!(app.settings.font_size, default);
    assert_eq!(ctx.zoom_factor(), 1.0, "egui's zoom stays out of it");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Renders focused text fields (the find bar, then the rename dialog) to
/// `$SHOT_DIR/focus-{find,rename}-{dark,light}.png`.
#[test]
fn shot_focused_fields() {
    let Some(out_dir) = std::env::var_os("SHOT_DIR") else { return };
    let out_dir = std::path::PathBuf::from(out_dir);
    let dir = std::env::temp_dir().join(format!("rn-shot-focus-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("A.md"), "# A\n\nSome text to find in.\n").unwrap();
    for (what, dark) in [("find", true), ("find", false), ("rename", true), ("rename", false)] {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(2.0);
        let mut app = App::with_settings(&ctx, Settings { vault: Some(dir.clone()), dark, ..Default::default() }, None);
        app.open_note("A.md", true);
        if what == "find" {
            app.run(&ctx, Cmd::Find);
        } else {
            app.dialog = Some(Dialog::Rename { from: "A.md".into(), folder: false, input: "A".into() });
        }
        let size = vec2(1000.0, 600.0);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, size);
        let mut tex = super::shot::Textures::default();
        let mut out = None;
        for k in 0..60 {
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(k as f64 / 60.0), ..Default::default() };
            let mut o = ctx.run_ui(input, |ui| app.frame(ui));
            tex.update(&o.textures_delta);
            o.textures_delta.clear();
            out = Some(o);
        }
        let mut out = out.unwrap();
        out.textures_delta.clear();
        let img = super::shot::render(&ctx, out, &mut tex, size, 2.0);
        img.save(out_dir.join(format!("focus-{what}-{}.png", if dark { "dark" } else { "light" }))).unwrap();
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Ctrl+F and Ctrl+H on Home (with the last note loaded behind it, as after a restart) stay
/// on Home instead of bringing the note up with the find bar.
#[test]
fn find_on_home_stays_home() {
    let dir = std::env::temp_dir().join(format!("rn-find-home-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Last.md"), "# Last\n").unwrap();
    let ctx = egui::Context::default();
    let settings = Settings { vault: Some(dir.clone()), last_note: Some("Last.md".into()), ..Default::default() };
    let mut app = App::with_settings(&ctx, settings, None);
    assert_eq!((app.view, app.open.as_ref().map(|o| o.rel.as_str())), (View::Home, Some("Last.md")));
    for key in [egui::Key::F, egui::Key::H] {
        let modifiers = egui::Modifiers::COMMAND;
        let ev = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        let input = egui::RawInput { events: vec![egui::Event::ModifiersChanged(modifiers), ev(true), ev(false)], ..Default::default() };
        ctx.run_ui(input, |ui| app.frame(ui)).drop_without_applying_deltas();
        assert_eq!(app.view, View::Home, "{key:?}");
        assert!(app.find.is_none(), "{key:?}");
    }
    // On a note, Ctrl+F still opens the find bar.
    app.open_note("Last.md", true);
    app.run(&ctx, Cmd::Find);
    assert!(app.find.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}
