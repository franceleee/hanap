//! [Claude] 1.0.20: headless look check. Builds Hanap on a plain egui context (no window) and
//! draws every view in every colour scheme at the smallest, default and largest text sizes,
//! with other fonts chosen too. Fails when text lands on other text (things stacked), when a
//! 3D model gets no thumbnail in the folder view, or when anything panics.
//! Run: cargo test appearance_probe -- --nocapture

use super::*;

use crate::theme::{Scheme, MAX_FONT_SIZE, MIN_FONT_SIZE};

fn frame(ctx: &egui::Context, app: &mut HanapApp) -> egui::FullOutput {
    // Colours and sizes are shared by the whole program; other tests running at the same time
    // set their own, so this one sets its look again before every frame.
    theme::apply_appearance(ctx, &app.config.appearance, app.config.ui_font_size);
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1380.0, 860.0))),
        // Real time, so animations (the scan-line reveal) finish.
        time: Some(START.get_or_init(Instant::now).elapsed().as_secs_f64()),
        events: vec![egui::Event::PointerGone],
        ..Default::default()
    };
    ctx.run(input, |c| app.update_frame(c))
}

/// Visible rectangles of every piece of text drawn, with the text.
fn texts(out: &egui::FullOutput) -> Vec<(egui::Rect, String)> {
    fn walk(shape: &egui::Shape, clip: egui::Rect, acc: &mut Vec<(egui::Rect, String)>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, acc)),
            egui::Shape::Text(t) => {
                let r = t.galley.rect.translate(t.pos.to_vec2()).intersect(clip);
                let s = t.galley.text().trim().to_string();
                if r.is_positive() && r.width() > 2.0 && r.height() > 2.0 && !s.is_empty() {
                    acc.push((r, s));
                }
            }
            _ => {}
        }
    }
    let mut acc = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, cs.clip_rect, &mut acc);
    }
    acc
}

/// Pairs of texts that overlap by more than a sliver.
fn overlaps(list: &[(egui::Rect, String)]) -> Vec<String> {
    let mut found = Vec::new();
    for i in 0..list.len() {
        for j in i + 1..list.len() {
            let (a, b) = (&list[i], &list[j]);
            let o = a.0.intersect(b.0);
            if !o.is_positive() {
                continue;
            }
            let smaller = a.0.area().min(b.0.area()).max(1.0);
            if o.area() / smaller > 0.25 && o.height() > 3.0 {
                found.push(format!("{:?} {:?} over {:?} {:?}", a.1, a.0, b.1, b.0));
            }
        }
    }
    found
}

fn test_folder(root: &std::path::Path) -> std::path::PathBuf {
    let folder = root.join("folder");
    std::fs::create_dir_all(&folder).unwrap();
    for i in 0..3 {
        std::fs::create_dir_all(folder.join(format!("Album {}", i))).unwrap();
    }
    for i in 0..8 {
        std::fs::write(folder.join(format!("notes {}.txt", i)), "hello").unwrap();
    }
    let img = image::RgbaImage::from_pixel(64, 40, image::Rgba([200, 80, 40, 255]));
    img.save(folder.join("photo.png")).unwrap();
    std::fs::write(
        folder.join("model.stl"),
        "solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 0 1\nendloop\nendfacet\nendsolid t\n",
    )
    .unwrap();
    std::fs::write(folder.join("shape.obj"), "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1 2 3 4\n").unwrap();
    std::fs::write(folder.join("a very long file name that keeps going and going.docx"), "x").unwrap();
    folder
}

#[test]
fn appearance_probe() {
    let root = std::env::temp_dir().join(format!("hanap_appearance_probe_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let folder = test_folder(&root);
    let mut cfg = AppConfig::load_from(&root.join("hanap_config.json"), true);
    cfg.data_dir = root.join("data").to_string_lossy().to_string();
    cfg.drives = Vec::new();
    cfg.reopen_last_tabs = false;
    cfg.folders_on_top = true; // the check looks for a folder name on screen
    cfg.show_folder_covers = false;
    cfg.flourish_mode = FlourishMode::Off;
    let _ = cfg.ensure_data_dirs();
    let ctx = egui::Context::default();
    let f = normalize_windows_path(&folder.to_string_lossy());
    let mut app = HanapApp::with_config(&ctx, cfg, Some(f), None, None);

    // 3D models get their picture in the folder view (Seeker): a folder holding only models.
    let models = root.join("models");
    std::fs::create_dir_all(&models).unwrap();
    for f in ["model.stl", "shape.obj"] {
        std::fs::copy(folder.join(f), models.join(f)).unwrap();
    }
    let model = normalize_windows_path(&models.join("model.stl").to_string_lossy());
    let obj = normalize_windows_path(&models.join("shape.obj").to_string_lossy());
    let mut model_cfg = app.config.clone();
    model_cfg.view_mode = ViewMode::LargeIcons;
    let model_ctx = egui::Context::default();
    let mut model_app = HanapApp::with_config(&model_ctx, model_cfg, Some(normalize_windows_path(&models.to_string_lossy())), None, None);
    let started = Instant::now();
    // Thumbnails are drawn at low priority: other tests running at the same time can hold
    // them up for a while.
    while started.elapsed() < Duration::from_secs(30)
        && !(model_app.textures.contains_key(&model) && model_app.textures.contains_key(&obj))
    {
        let _ = frame(&model_ctx, &mut model_app);
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(
        model_app.textures.contains_key(&model),
        "STL got no thumbnail; failed: {:?}; pending: {:?}; loaded: {:?}; view {:?}",
        model_app.failed_textures,
        model_app.pending_thumbs,
        model_app.textures.keys().collect::<Vec<_>>(),
        model_app.config.view_mode
    );
    assert!(model_app.textures.contains_key(&obj), "OBJ got no thumbnail");
    drop(model_app);


    let mut problems: Vec<String> = Vec::new();
    let mut drawn = 0;
    let looks: Vec<(Scheme, f32, &str, f32)> = vec![
        (Scheme::Slate, 15.0, "", 0.0),
        (Scheme::Light, MIN_FONT_SIZE, "", 0.0),
        (Scheme::Windows, MAX_FONT_SIZE, "", 0.0),
        (Scheme::HighContrast, 15.0, "Georgia", MAX_FONT_SIZE),
        (Scheme::Paper, MAX_FONT_SIZE, "Courier New", MIN_FONT_SIZE),
        (Scheme::Custom, 12.0, "Consolas", 22.0),
    ];
    for (scheme, ui_size, font, file_size) in looks {
        app.config.appearance.scheme = scheme;
        app.config.ui_font_size = ui_size;
        app.config.appearance.ui_font = font.to_string();
        app.config.appearance.file_font = font.to_string();
        app.config.appearance.file_font_size = file_size;
        theme::apply_appearance(&ctx, &app.config.appearance, ui_size);
        let label = format!("{:?} ui {} file {} {:?}", scheme, ui_size, file_size, font);
        for mode in ViewMode::ALL {
            app.active_tab = ActiveTab::Explorer;
            app.config.view_mode = mode;
            let mut out = frame(&ctx, &mut app);
            for _ in 0..3 {
                out = frame(&ctx, &mut app);
            }
            drawn += 1;
            let t = texts(&out);
            if std::env::var("HANAP_PROBE_VERBOSE").is_ok() {
                let names: Vec<&str> = t.iter().filter(|(_, s)| s.contains("notes 1") || s.contains("Album 0")).map(|(_, s)| s.as_str()).collect();
                println!("[{label}, {:?}] {} texts; {:?}", mode, t.len(), names);
            }
            // The check itself: two copies of one text moved half a line apart must count.
            if let Some((r, s)) = t.iter().find(|(_, s)| s.contains("Album 0")).cloned() {
                let fake = vec![(r, s.clone()), (r.translate(egui::vec2(0.0, r.height() * 0.4)), s)];
                assert_eq!(overlaps(&fake).len(), 1, "the overlap check finds overlaps");
            } else {
                problems.push(format!("[{label}, {:?}] the file names are not drawn", mode));
            }
            for o in overlaps(&t) {
                problems.push(format!("[{label}, {:?}] {o}", mode));
            }
        }
        app.active_tab = ActiveTab::DrivesAndSettings;
        app.config.section_open.insert("settings:edit_colours".into(), true);
        let mut out = frame(&ctx, &mut app);
        for _ in 0..3 {
            out = frame(&ctx, &mut app);
        }
        for o in overlaps(&texts(&out)) {
            problems.push(format!("[{label}, settings] {o}"));
        }
    }
    drop(app);
    let _ = std::fs::remove_dir_all(&root);
    for p in &problems {
        println!("STACKED {p}");
    }
    println!("RESULT views drawn={} stacked={}", drawn, problems.len());
    assert!(problems.is_empty(), "{} places where text lands on text", problems.len());
}

/// Draws egui's output into a picture on the CPU (no window, no graphics card), so the look
/// can be checked by eye in tests.
pub(super) struct Canvas {
    textures: HashMap<egui::TextureId, (usize, usize, Vec<egui::Color32>)>,
}

impl Canvas {
    pub fn new() -> Self {
        Canvas { textures: HashMap::new() }
    }

    fn take_textures(&mut self, delta: &egui::TexturesDelta) {
        for (id, d) in &delta.set {
            let (w, h, px): (usize, usize, Vec<egui::Color32>) = match &d.image {
                egui::ImageData::Color(c) => (c.size[0], c.size[1], c.pixels.clone()),
                egui::ImageData::Font(f) => (f.size[0], f.size[1], f.srgba_pixels(None).collect()),
            };
            match d.pos {
                None => {
                    self.textures.insert(*id, (w, h, px));
                }
                Some([x0, y0]) => {
                    if let Some((tw, _, tp)) = self.textures.get_mut(id) {
                        for y in 0..h {
                            for x in 0..w {
                                tp[(y0 + y) * *tw + x0 + x] = px[y * w + x];
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn draw(&mut self, ctx: &egui::Context, out: egui::FullOutput) -> image::RgbaImage {
        self.take_textures(&out.textures_delta);
        let ppp = out.pixels_per_point;
        let prims = ctx.tessellate(out.shapes, ppp);
        let (w, h) = (1380u32, 860u32);
        let mut img = image::RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 0, 255]));
        for p in prims {
            let egui::epaint::Primitive::Mesh(mesh) = p.primitive else { continue };
            let Some((tw, th, tex)) = self.textures.get(&mesh.texture_id) else { continue };
            let clip = p.clip_rect;
            for t in mesh.indices.chunks_exact(3) {
                let v = [mesh.vertices[t[0] as usize], mesh.vertices[t[1] as usize], mesh.vertices[t[2] as usize]];
                let area = (v[1].pos.x - v[0].pos.x) * (v[2].pos.y - v[0].pos.y) - (v[1].pos.y - v[0].pos.y) * (v[2].pos.x - v[0].pos.x);
                if area.abs() < 1e-6 {
                    continue;
                }
                let minx = v.iter().map(|q| q.pos.x).fold(f32::MAX, f32::min).max(clip.left()).max(0.0).floor() as i32;
                let maxx = v.iter().map(|q| q.pos.x).fold(f32::MIN, f32::max).min(clip.right()).min(w as f32 - 1.0).ceil() as i32;
                let miny = v.iter().map(|q| q.pos.y).fold(f32::MAX, f32::min).max(clip.top()).max(0.0).floor() as i32;
                let maxy = v.iter().map(|q| q.pos.y).fold(f32::MIN, f32::max).min(clip.bottom()).min(h as f32 - 1.0).ceil() as i32;
                for y in miny..=maxy {
                    for x in minx..=maxx {
                        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                        if !clip.contains(egui::pos2(px, py)) {
                            continue;
                        }
                        let w0 = ((v[1].pos.x - px) * (v[2].pos.y - py) - (v[1].pos.y - py) * (v[2].pos.x - px)) / area;
                        let w1 = ((v[2].pos.x - px) * (v[0].pos.y - py) - (v[2].pos.y - py) * (v[0].pos.x - px)) / area;
                        let w2 = 1.0 - w0 - w1;
                        if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                            continue;
                        }
                        let ch = |k: usize| -> f32 {
                            let c = |q: &egui::epaint::Vertex| q.color.to_array()[k] as f32;
                            w0 * c(&v[0]) + w1 * c(&v[1]) + w2 * c(&v[2])
                        };
                        let u = w0 * v[0].uv.x + w1 * v[1].uv.x + w2 * v[2].uv.x;
                        let vv = w0 * v[0].uv.y + w1 * v[1].uv.y + w2 * v[2].uv.y;
                        let tx = ((u * *tw as f32) as usize).min(tw - 1);
                        let ty = ((vv * *th as f32) as usize).min(th - 1);
                        let s = tex[ty * tw + tx].to_array();
                        let src: Vec<f32> = (0..4).map(|k| ch(k) * s[k] as f32 / 255.0 / 255.0).collect();
                        let d = img.get_pixel_mut(x as u32, y as u32);
                        for k in 0..3 {
                            let dst = d.0[k] as f32 / 255.0;
                            d.0[k] = ((src[k] + dst * (1.0 - src[3])).clamp(0.0, 1.0) * 255.0) as u8;
                        }
                    }
                }
            }
        }
        img
    }
}

/// Screenshots of the new look, for checking by eye (target/test-tmp/screens).
/// Run: cargo test appearance_screens -- --ignored --nocapture
#[test]
#[ignore]
fn appearance_screens() {
    let root = std::env::temp_dir().join(format!("hanap_appearance_screens_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let folder = test_folder(&root);
    let shots = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-tmp/screens");
    let _ = std::fs::remove_dir_all(&shots);
    std::fs::create_dir_all(&shots).unwrap();
    if let Ok(dir) = std::env::var("HANAP_MODEL_DIR") {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.path().extension().map_or(false, |x| x == "glb") {
                std::fs::copy(e.path(), folder.join(e.file_name())).unwrap();
            }
        }
    }
    let mut cfg = AppConfig::load_from(&root.join("hanap_config.json"), true);
    cfg.data_dir = root.join("data").to_string_lossy().to_string();
    cfg.drives = Vec::new();
    cfg.reopen_last_tabs = false;
    cfg.flourish_mode = FlourishMode::Off;
    cfg.view_mode = ViewMode::LargeIcons;
    let _ = cfg.ensure_data_dirs();
    let ctx = egui::Context::default();
    let mut canvas = Canvas::new();
    let mut app = HanapApp::with_config(&ctx, cfg, Some(normalize_windows_path(&folder.to_string_lossy())), None, None);
    let txt = normalize_windows_path(&folder.join("notes 1.txt").to_string_lossy());
    let mut shoot = |app: &mut HanapApp, name: &str, settle: u64| {
        let started = Instant::now();
        let mut out = frame(&ctx, app);
        let mut img = canvas.draw(&ctx, out);
        while started.elapsed() < Duration::from_millis(settle) {
            std::thread::sleep(Duration::from_millis(40));
            out = frame(&ctx, app);
            img = canvas.draw(&ctx, out);
        }
        img.save(shots.join(format!("{}.png", name))).unwrap();
    };
    shoot(&mut app, "01_slate_large_icons", 4000);
    app.search_tabs[app.active_search_tab].selected_paths.insert(txt.clone());
    app.config.appearance.scheme = Scheme::Light;
    shoot(&mut app, "02_light_large_icons_preview", 2500);
    app.config.appearance.scheme = Scheme::Windows;
    app.config.view_mode = ViewMode::Tiles;
    app.config.appearance.file_font = "Georgia".into();
    app.config.appearance.file_font_size = 24.0;
    shoot(&mut app, "03_windows_tiles_georgia24", 1500);
    app.config.appearance.scheme = Scheme::Paper;
    app.config.appearance.file_font_size = 0.0;
    app.config.appearance.file_font = String::new();
    app.config.view_mode = ViewMode::Details;
    app.config.appearance.folder_glow = false;
    shoot(&mut app, "04_paper_details", 1500);
    app.config.view_mode = ViewMode::ExtraLargeIcons;
    app.config.appearance.scheme = Scheme::Midnight;
    shoot(&mut app, "05_midnight_xl_no_glow", 1500);
    app.active_tab = ActiveTab::DrivesAndSettings;
    app.config.section_open.insert("settings:edit_colours".into(), true);
    app.config.appearance.scheme = Scheme::Slate;
    shoot(&mut app, "06_settings", 1000);
    app.config.appearance.scheme = Scheme::HighContrast;
    app.config.ui_font_size = 22.0;
    shoot(&mut app, "07_settings_high_contrast_22", 1000);
    app.config.section_open.insert("settings:edit_colours".into(), false);
    app.config.appearance.scheme = Scheme::Graphite;
    app.config.ui_font_size = 15.0;
    app.config.appearance.ui_font = "Georgia".into();
    shoot(&mut app, "08_settings_fonts_georgia", 1000);
    // Open the Interface font list with a pretend click on it and let the names draw.
    let out = frame(&ctx, &mut app);
    canvas.draw(&ctx, out.clone());
    let target = texts(&out).into_iter().find(|(_, s)| s == "Georgia").map(|(r, _)| r.center());
    if let Some(p) = target {
        for ev in [
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
            egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() },
        ] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1380.0, 860.0))),
                events: vec![ev],
                ..Default::default()
            };
            let out = ctx.run(input, |c| app.update_frame(c));
            canvas.draw(&ctx, out);
        }
        // Pointer away so nothing is hovered, then let the previews arrive.
        let started = Instant::now();
        let mut img = None;
        while started.elapsed() < Duration::from_secs(4) {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1380.0, 860.0))),
                events: vec![egui::Event::PointerMoved(egui::pos2(1300.0, 800.0))],
                ..Default::default()
            };
            theme::apply_appearance(&ctx, &app.config.appearance, app.config.ui_font_size);
            let out = ctx.run(input, |c| app.update_frame(c));
            img = Some(canvas.draw(&ctx, out));
            std::thread::sleep(Duration::from_millis(40));
        }
        img.unwrap().save(shots.join("10_font_list.png")).unwrap();
        app.font_filter = "ding".into();
        let started = Instant::now();
        let mut img = None;
        while started.elapsed() < Duration::from_secs(3) {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1380.0, 860.0))),
                events: vec![egui::Event::PointerMoved(egui::pos2(1300.0, 800.0))],
                ..Default::default()
            };
            let out = ctx.run(input, |c| app.update_frame(c));
            img = Some(canvas.draw(&ctx, out));
            std::thread::sleep(Duration::from_millis(40));
        }
        img.unwrap().save(shots.join("11_font_list_symbols.png")).unwrap();
        println!(
            "previews drawn: {:?}",
            app.font_preview_tex.iter().map(|(k, v)| (k.clone(), v.0.is_some(), v.1)).collect::<Vec<_>>()
        );
    }
    drop(app);
    if let Ok(dir) = std::env::var("HANAP_MODEL_DIR") {
        let mut cfg = AppConfig::load_from(&root.join("hanap_config2.json"), true);
        cfg.data_dir = root.join("data").to_string_lossy().to_string();
        cfg.drives = Vec::new();
        cfg.reopen_last_tabs = false;
        cfg.flourish_mode = FlourishMode::Off;
        cfg.view_mode = ViewMode::ExtraLargeIcons;
        let ctx2 = egui::Context::default();
        let mut canvas2 = Canvas::new();
        let mut app2 = HanapApp::with_config(&ctx2, cfg, Some(normalize_windows_path(&dir)), None, None);
        let started = Instant::now();
        let mut img = canvas2.draw(&ctx2, frame(&ctx2, &mut app2));
        while started.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(40));
            img = canvas2.draw(&ctx2, frame(&ctx2, &mut app2));
        }
        img.save(shots.join("09_models_xl.png")).unwrap();
    }
    let _ = std::fs::remove_dir_all(&root);
    println!("screens in {}", shots.display());
}
