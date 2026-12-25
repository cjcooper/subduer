//! The scene while a window connects: a warp tunnel into a neon helm inside a
//! turning globe of nodes, in the cluster's own colours. It runs behind the
//! sidebar too, which turns to glass while light streams from the helm into the
//! rows its sections will fill. Once connected it opens like an iris onto the page, which is already live behind it.
//! Drawn on one 2D canvas; it stands still with reduced motion or when the
//! window isn't in front. Geometry and wording are in
//! [`crate::logic::connect_scene`].

use std::cell::{Cell, RefCell};
use std::f64::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;
use std::time::Duration;

use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d as Ctx, HtmlCanvasElement};

use crate::app::Store;
pub(crate) use crate::logic::connect_scene::Stage;
use crate::logic::connect_scene::{self as logic, NEAR, Palette, Point, Rng, Star, css};
use crate::power::Activity;

/// Kubernetes' helm has seven spokes, so the tunnel has seven sides.
const SIDES: usize = 7;
const RINGS: usize = 15;
const STARS: usize = 380;
const NODES: usize = 48;
const PACKETS: usize = 14;
/// Colours precomputed around the palette's loop, so drawing doesn't build a
/// string per stroke.
const RAMP: usize = 72;
/// The helm's centre, as a share of the pane's height; the text is below it.
const CENTRE_Y: f64 = 0.41;
/// The moment shown when nothing moves.
const STILL_AT: f64 = 7.3;

fn reduced_motion() -> bool {
    window().match_media("(prefers-reduced-motion: reduce)").ok().flatten().is_some_and(|m| m.matches())
}

fn in_front() -> bool {
    untrack(crate::power::activity) == Activity::Active
}

/// What the window knows about its scene.
#[derive(Clone, Copy)]
pub(crate) struct Following {
    pub(crate) stage: RwSignal<Stage>,
    /// When the current connect began (ms).
    started: RwSignal<f64>,
    /// The sidebar's sections are dropping into place.
    pub(crate) landing: RwSignal<bool>,
    palette: Memo<Palette>,
}

impl Following {
    /// The cluster's colours, for the stylesheet.
    pub(crate) fn colours(self) -> String {
        let [a, b, c] = self.palette.get().lights.map(|l| css(l, 1.0));
        format!("--glow-a:{a};--glow-b:{b};--glow-c:{c}")
    }
}

/// Follows the store's connects.
pub(crate) fn follow(store: Store) -> Following {
    let stage = RwSignal::new(Stage::Idle);
    let started = RwSignal::new(js_sys::Date::now());
    let landing = RwSignal::new(false);
    let palette = Memo::new(move |_| {
        let prod = store.current_context().is_some_and(|c| c.prod_like);
        store.context.with(|c| logic::palette_for(c.as_deref().unwrap_or_default(), prod))
    });
    Effect::new(move |_| {
        let connecting = store.connecting.get();
        // Tracked: another context picked while connecting starts over.
        let generation = store.generation.get();
        let now = js_sys::Date::now();
        if connecting {
            started.set(now);
        }
        let connected = store.cluster.with_untracked(Option::is_some);
        let was = stage.get_untracked();
        let next = logic::next_stage(was, connecting, connected, now - started.get_untracked(), in_front() && !reduced_motion());
        if next != was {
            stage.set(next);
        }
        if landing.get_untracked() != (next == Stage::Arriving) {
            landing.set(next == Stage::Arriving);
        }
        if next == Stage::Arriving {
            set_timeout(
                move || {
                    if store.generation.get_untracked() == generation {
                        landing.set(false);
                    }
                },
                Duration::from_millis(logic::LANDING_MS as u64),
            );
        }
        if let Some(ms) = logic::leaves_after(next) {
            set_timeout(
                move || {
                    if store.generation.get_untracked() == generation && !store.connecting.get_untracked() {
                        stage.set(Stage::Idle);
                    }
                },
                Duration::from_millis(ms as u64),
            );
        }
    });
    Following { stage, started, landing, palette }
}

#[component]
pub(crate) fn ConnectScene(store: Store, scene: Following) -> impl IntoView {
    let Following { stage, started, palette, .. } = scene;
    let canvas = NodeRef::<html::Canvas>::new();
    let secs = RwSignal::new(0_u64);
    let tick = move || secs.set(((js_sys::Date::now() - started.get_untracked()).max(0.0) / 1000.0) as u64);
    Effect::new(move |_| {
        started.track();
        tick();
    });
    if let Ok(clock) = set_interval_with_handle(tick, Duration::from_secs(1)) {
        on_cleanup(move || clock.clear());
    }

    // Pointer position from the centre, -1..1 each way; the scene leans with it.
    let lean = Rc::new(Cell::new((0.0, 0.0)));
    let taps: Rc<RefCell<Vec<(f64, f64)>>> = Rc::default();
    let place = move |ev: &web_sys::PointerEvent| {
        let rect = canvas.get_untracked()?.get_bounding_client_rect();
        Some((f64::from(ev.client_x()) - rect.left(), f64::from(ev.client_y()) - rect.top(), rect.width().max(1.0), rect.height().max(1.0)))
    };
    let on_move = {
        let lean = lean.clone();
        move |ev: web_sys::PointerEvent| {
            if let Some((x, y, w, h)) = place(&ev) {
                lean.set((x / w * 2.0 - 1.0, y / h * 2.0 - 1.0));
            }
        }
    };
    let on_down = {
        let taps = taps.clone();
        move |ev: web_sys::PointerEvent| {
            if let Some((x, y, ..)) = place(&ev) {
                taps.borrow_mut().push((x, y));
            }
        }
    };

    // A scene standing still has to be told to redraw at the new size.
    let resized = RwSignal::new(());
    let resize = window_event_listener_untyped("resize", move |_| resized.set(()));
    on_cleanup(move || resize.remove());

    let running = Rc::new(Cell::new(true));
    let frame: Rc<Cell<Option<AnimationFrameRequestHandle>>> = Rc::default();
    let cleanup = send_wrapper((running.clone(), frame.clone()));
    on_cleanup(move || {
        let (running, frame) = &*cleanup;
        running.set(false);
        if let Some(f) = frame.take() {
            f.cancel();
        }
    });
    Effect::new(move |scene: Option<Option<Rc<Player>>>| {
        // Coming to the front starts it moving again.
        let moving = crate::power::activity() == Activity::Active && !reduced_motion();
        palette.track();
        resized.track();
        let player = scene.flatten().or_else(|| {
            let canvas: HtmlCanvasElement = canvas.get()?;
            let scene = Scene::new(canvas, palette.get_untracked())?;
            Some(Rc::new(Player {
                scene: RefCell::new(scene),
                last: Cell::new(None),
                moving: Cell::new(false),
                running: running.clone(),
                frame: frame.clone(),
                lean: lean.clone(),
                taps: taps.clone(),
                palette,
                stage,
            }))
        })?;
        player.moving.set(moving);
        player.last.set(None);
        player.clone().next_frame();
        Some(player)
    });

    view! {
        <div
            class="connect-scene"
            class:arriving=move || stage.get() == Stage::Arriving
            class:fading=move || stage.get() == Stage::Fading
            on:pointermove=on_move
            on:pointerdown=on_down
        >
            <canvas node_ref=canvas aria-hidden="true"></canvas>
            <div class="connect-text">
                <div role="status">
                    <div class="connect-label">"Connecting to"</div>
                    <div class="connect-name">{move || store.context.get()}</div>
                </div>
                <div class="connect-wait">{move || logic::waiting_text(secs.get())}</div>
            </div>
        </div>
    }
}

/// `on_cleanup` wants `Send`; the UI has one thread.
fn send_wrapper<T>(value: T) -> leptos::__reexports::send_wrapper::SendWrapper<T> {
    leptos::__reexports::send_wrapper::SendWrapper::new(value)
}

/// Runs a [`Scene`] frame by frame.
struct Player {
    scene: RefCell<Scene>,
    last: Cell<Option<f64>>,
    moving: Cell<bool>,
    running: Rc<Cell<bool>>,
    frame: Rc<Cell<Option<AnimationFrameRequestHandle>>>,
    lean: Rc<Cell<(f64, f64)>>,
    taps: Rc<RefCell<Vec<(f64, f64)>>>,
    palette: Memo<Palette>,
    stage: RwSignal<Stage>,
}

impl Player {
    fn next_frame(self: Rc<Self>) {
        // One request at a time, however often this is called.
        if let Some(pending) = self.frame.take() {
            pending.cancel();
        }
        let player = self.clone();
        self.frame.set(request_animation_frame_with_handle(move || player.draw()).ok());
    }

    fn draw(self: Rc<Self>) {
        if !self.running.get() {
            return;
        }
        let palette = self.palette.get_untracked();
        let mut scene = self.scene.borrow_mut();
        if !self.moving.get() {
            // Standing still: this one frame, in the right colours.
            if scene.t == 0.0 {
                scene.t = STILL_AT;
            }
            scene.recolour(palette, 1.0);
            scene.paint();
            return;
        }
        let now = window().performance().map_or_else(js_sys::Date::now, |p| p.now());
        let since = self.last.get().map_or(16.0, |last| now - last);
        // On battery, 30 frames a second are plenty.
        if untrack(crate::power::power).saving() && since < 30.0 && self.last.get().is_some() {
            drop(scene);
            self.next_frame();
            return;
        }
        self.last.set(Some(now));
        for (x, y) in self.taps.borrow_mut().drain(..) {
            scene.waves.push(Wave { x, y, age: 0.0 });
        }
        scene.step((since / 1000.0).clamp(0.0, 0.05), self.lean.get(), palette, self.stage.get_untracked());
        scene.paint();
        drop(scene);
        self.next_frame();
    }
}

/// A ring spreading over the pane, from the helm's pulse or a click.
struct Wave {
    x: f64,
    y: f64,
    age: f64,
}

/// A light running along one of the globe's links.
struct Packet {
    link: usize,
    at: f64,
    speed: f64,
    back: bool,
}

struct Scene {
    canvas: HtmlCanvasElement,
    ctx: Ctx,
    /// The nebula, painted tiny and stretched: blur for free.
    mist: HtmlCanvasElement,
    mist_ctx: Ctx,
    w: f64,
    h: f64,
    /// The sidebar's width, and where its fixed entries end.
    side: f64,
    rows_from: f64,
    t: f64,
    speed: f64,
    /// How far down the tunnel, and how far the helm has turned.
    travelled: f64,
    helm: f64,
    lean: (f64, f64),
    /// Seconds since the iris began to open.
    arriving: Option<f64>,
    pulse_in: f64,
    palette: Palette,
    ramp: Vec<String>,
    rng: Rng,
    stars: Vec<Star>,
    nodes: Vec<Point>,
    links: Vec<(usize, usize)>,
    packets: Vec<Packet>,
    waves: Vec<Wave>,
}

fn context_2d(canvas: &HtmlCanvasElement) -> Option<Ctx> {
    canvas.get_context("2d").ok().flatten()?.dyn_into().ok()
}

fn ramp_of(p: &Palette) -> Vec<String> {
    (0..RAMP).map(|i| css(p.at(i as f64 / RAMP as f64), 1.0)).collect()
}

impl Scene {
    fn new(canvas: HtmlCanvasElement, palette: Palette) -> Option<Self> {
        let ctx = context_2d(&canvas)?;
        let mist: HtmlCanvasElement = document().create_element("canvas").ok()?.dyn_into().ok()?;
        mist.set_width(96);
        mist.set_height(60);
        let mist_ctx = context_2d(&mist)?;
        let mut rng = Rng::new(js_sys::Date::now() as u64 as u32);
        let nodes = logic::globe(NODES);
        let links = logic::links(&nodes);
        let packets = (0..PACKETS)
            .map(|_| Packet { link: (rng.next() * links.len() as f64) as usize, at: rng.next(), speed: 0.7 + rng.next(), back: rng.next() < 0.5 })
            .collect();
        let stars = (0..STARS).map(|_| Star::new(&mut rng)).collect();
        Some(Scene {
            canvas,
            ctx,
            mist,
            mist_ctx,
            w: 0.0,
            h: 0.0,
            side: 0.0,
            rows_from: 0.0,
            t: 0.0,
            speed: 0.1,
            travelled: 0.0,
            helm: 0.0,
            lean: (0.0, 0.0),
            arriving: None,
            pulse_in: 0.6,
            ramp: ramp_of(&palette),
            palette,
            rng,
            stars,
            nodes,
            links,
            packets,
            waves: vec![],
        })
    }

    /// Moves the colours toward `to`, so switching context mid-connect glides.
    fn recolour(&mut self, to: Palette, by: f64) {
        if self.palette == to {
            return;
        }
        self.palette = self.palette.toward(to, by);
        if self.palette.near(&to) {
            self.palette = to;
        }
        self.ramp = ramp_of(&self.palette);
    }

    fn step(&mut self, dt: f64, lean: (f64, f64), palette: Palette, stage: Stage) {
        self.t += dt;
        self.recolour(palette, (dt * 3.5).min(1.0));
        self.arriving = (stage == Stage::Arriving).then(|| self.arriving.unwrap_or(0.0) + dt);
        // Gathers speed as it goes; arriving is the jump.
        let cruise = if self.arriving.is_some() { 3.2 } else { 0.2 + 0.32 * logic::ease(self.t / 5.0) };
        self.speed += (cruise - self.speed) * (dt * 4.0).min(1.0);
        self.travelled += self.speed * dt;
        self.helm += dt * (0.25 + self.speed * 0.9);
        let follow = (dt * 3.0).min(1.0);
        self.lean.0 += (lean.0 - self.lean.0) * follow;
        self.lean.1 += (lean.1 - self.lean.1) * follow;
        for star in &mut self.stars {
            star.fly(self.speed * dt * 0.9, &mut self.rng);
        }
        for p in &mut self.packets {
            p.at += dt * p.speed;
            if p.at >= 1.0 {
                // Carry on from the node it reached.
                let (a, b) = self.links[p.link];
                let node = if p.back { a } else { b };
                let next: Vec<usize> = (0..self.links.len()).filter(|&i| i != p.link && (self.links[i].0 == node || self.links[i].1 == node)).collect();
                if let Some(&link) = next.get((self.rng.next() * next.len() as f64) as usize) {
                    p.link = link;
                    p.back = self.links[link].1 == node;
                }
                p.at = 0.0;
            }
        }
        self.pulse_in -= dt;
        if self.pulse_in <= 0.0 && self.arriving.is_none() {
            self.pulse_in = 2.4;
            let (x, y) = self.centre();
            self.waves.push(Wave { x, y, age: 0.0 });
        }
        for wave in &mut self.waves {
            wave.age += dt;
        }
        self.waves.retain(|w| w.age < 2.6);
    }

    fn centre(&self) -> (f64, f64) {
        ((self.side + self.w) / 2.0 + self.lean.0 * 14.0, self.h * CENTRE_Y + self.lean.1 * 10.0)
    }

    fn colour(&self, turn: f64) -> &str {
        &self.ramp[(turn.rem_euclid(1.0) * RAMP as f64) as usize % RAMP]
    }

    /// Strokes the current path as a neon tube: halos fading outward from a core.
    fn neon(&self, colour: &str, width: f64, alpha: f64) {
        let ctx = &self.ctx;
        ctx.set_stroke_style_str(colour);
        for (w, a) in [(7.5, 0.03), (5.2, 0.045), (3.4, 0.07), (2.0, 0.14), (1.0, 0.95)] {
            ctx.set_line_width(width * w);
            ctx.set_global_alpha((alpha * a).clamp(0.0, 1.0));
            ctx.stroke();
        }
    }

    fn line(&self, x0: f64, y0: f64, x1: f64, y1: f64) {
        self.ctx.begin_path();
        self.ctx.move_to(x0, y0);
        self.ctx.line_to(x1, y1);
    }

    fn arc(&self, x: f64, y: f64, r: f64, from: f64, to: f64) {
        self.ctx.begin_path();
        let _ = self.ctx.arc(x, y, r.max(0.0), from, to);
    }

    /// A soft ball of light.
    fn glow(&self, x: f64, y: f64, r: f64, colour: logic::Rgb, alpha: f64) {
        let Ok(g) = self.ctx.create_radial_gradient(x, y, 0.0, x, y, r.max(0.1)) else { return };
        let _ = g.add_color_stop(0.0, &css(colour, alpha));
        let _ = g.add_color_stop(0.35, &css(colour, alpha * 0.4));
        let _ = g.add_color_stop(1.0, &css(colour, 0.0));
        self.ctx.set_global_alpha(1.0);
        self.ctx.set_fill_style_canvas_gradient(&g);
        self.ctx.fill_rect(x - r, y - r, r * 2.0, r * 2.0);
    }

    fn fit(&mut self) {
        let (w, h) = (f64::from(self.canvas.client_width()), f64::from(self.canvas.client_height()));
        let scale = logic::canvas_scale(w, h, window().device_pixel_ratio());
        let (pw, ph) = ((w * scale) as u32, (h * scale) as u32);
        if self.canvas.width() != pw || self.canvas.height() != ph {
            self.canvas.set_width(pw);
            self.canvas.set_height(ph);
        }
        (self.w, self.h) = (w, h);
        let top = self.canvas.get_bounding_client_rect().top();
        let find = |what| document().query_selector(what).ok().flatten().map(|e| e.get_bounding_client_rect());
        let side = find(".sidebar").map_or(0.0, |r| r.width());
        self.rows_from = find(".sidebar .top-level-kinds").map_or(0.0, |r| r.bottom() - top);
        if side != self.side {
            self.side = side;
            // The text centres on what's right of the sidebar, as the helm does.
            if let Some(scene) = self.canvas.parent_element().and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok()) {
                let _ = web_sys::HtmlElement::style(&scene).set_property("--side", &format!("{side}px"));
            }
        }
        let _ = self.ctx.set_transform(scale, 0.0, 0.0, scale, 0.0, 0.0);
    }

    fn paint(&mut self) {
        self.fit();
        if self.w < 1.0 || self.h < 1.0 {
            return;
        }
        let (cx, cy) = self.centre();
        let p = self.arriving.map_or(0.0, |s| (s * 1000.0 / logic::ARRIVE_MS).min(1.0));
        let radius = (self.w - self.side).min(self.h) * 0.135;
        let _ = self.ctx.set_global_composite_operation("source-over");
        self.ctx.set_global_alpha(1.0);
        self.ctx.clear_rect(0.0, 0.0, self.w, self.h);
        self.paint_mist();
        let _ = self.ctx.set_global_composite_operation("lighter");
        self.ctx.set_line_cap("round");
        self.ctx.set_line_join("round");
        self.paint_stars(cx, cy);
        self.paint_tunnel(cx, cy);
        self.paint_waves(radius);
        // Arriving flies through the globe and the helm.
        let r = radius * (1.0 + 5.0 * p * p) * (1.0 + 0.015 * (self.t * 2.6).sin());
        let seen = (1.0 - p * 1.6).max(0.0);
        if seen > 0.0 {
            self.glow(cx, cy, r * 3.4, self.palette.at(self.t * 0.05), 0.34 * seen);
            self.paint_globe(cx, cy, r * 1.95, seen, false);
            self.paint_helm(cx, cy, r, seen);
            self.paint_globe(cx, cy, r * 1.95, seen, true);
            self.paint_streams(cx, cy, radius * 1.95, seen);
        }
        if p > 0.0 {
            self.paint_iris(cx, cy, p);
        }
        self.ctx.set_global_alpha(1.0);
    }

    fn paint_mist(&self) {
        let (ctx, t) = (&self.mist_ctx, self.t);
        let (w, h) = (f64::from(self.mist.width()), f64::from(self.mist.height()));
        let _ = ctx.set_global_composite_operation("source-over");
        ctx.set_fill_style_str(&css(self.palette.deep, 1.0));
        ctx.fill_rect(0.0, 0.0, w, h);
        let _ = ctx.set_global_composite_operation("lighter");
        for i in 0..7 {
            let k = f64::from(i);
            let x = w * (0.5 + 0.52 * (t * (0.11 + k * 0.017) + k * 2.4).sin());
            let y = h * (0.5 + 0.55 * (t * (0.13 + k * 0.013) + k * 1.7).cos());
            let r = w * (0.30 + 0.09 * (t * 0.21 + k).sin());
            let Ok(g) = ctx.create_radial_gradient(x, y, 0.0, x, y, r) else { continue };
            let colour = self.palette.at(k / 7.0 + t * 0.015);
            let _ = g.add_color_stop(0.0, &css(colour, 0.36));
            let _ = g.add_color_stop(0.5, &css(colour, 0.12));
            let _ = g.add_color_stop(1.0, &css(colour, 0.0));
            ctx.set_fill_style_canvas_gradient(&g);
            ctx.fill_rect(0.0, 0.0, w, h);
        }
        let _ = self.ctx.draw_image_with_html_canvas_element_and_dw_and_dh(&self.mist, 0.0, 0.0, self.w, self.h);
    }

    fn paint_stars(&self, cx: f64, cy: f64) {
        let reach = self.w.hypot(self.h) * 0.24;
        for s in &self.stars {
            let tail = (s.z + 0.012 + self.speed * 0.085).min(1.3);
            let (x, y) = (cx + s.x / s.z * reach, cy + s.y / s.z * reach);
            if x < -200.0 || y < -200.0 || x > self.w + 200.0 || y > self.h + 200.0 {
                continue;
            }
            let near = 1.0 - s.z;
            self.line(cx + s.x / tail * reach, cy + s.y / tail * reach, x, y);
            self.ctx.set_stroke_style_str(if s.hue < 0.25 { "#fff" } else { self.colour(s.hue) });
            self.ctx.set_line_width(0.6 + 2.2 * near * near);
            self.ctx.set_global_alpha((near * 1.25).min(0.95));
            self.ctx.stroke();
        }
    }

    /// Seven-sided rings flying past, joined at their corners.
    fn paint_tunnel(&self, cx: f64, cy: f64) {
        let size = self.w.hypot(self.h) * 0.085;
        let corners = |i: usize| -> (f64, [(f64, f64); SIDES]) {
            let z = NEAR + (1.0 - NEAR) * (1.0 - ((i as f64 / RINGS as f64) + self.travelled * 0.55).fract());
            // The far end sways, so the tunnel bends.
            let (sx, sy) = ((self.t * 0.5 + z * 2.0).sin() * 26.0 * z, (self.t * 0.37 + z * 2.6).cos() * 18.0 * z);
            let spin = z * 1.9 + self.t * 0.11 - FRAC_PI_2;
            let r = size / z;
            (z, std::array::from_fn(|k| {
                let a = spin + TAU * k as f64 / SIDES as f64;
                (cx + sx + a.cos() * r, cy + sy + a.sin() * r)
            }))
        };
        let mut rings: Vec<_> = (0..RINGS).map(corners).collect();
        rings.sort_by(|a, b| b.0.total_cmp(&a.0));
        let light = |z: f64| (1.0 - z).powf(1.4) * 0.6;
        for (z, points) in &rings {
            self.ctx.begin_path();
            for (k, &(x, y)) in points.iter().enumerate() {
                if k == 0 { self.ctx.move_to(x, y) } else { self.ctx.line_to(x, y) }
            }
            self.ctx.close_path();
            self.neon(self.colour(z * 0.8 + self.t * 0.06), 0.7 + 1.6 * (1.0 - z), light(*z));
        }
        for pair in rings.windows(2) {
            let ((z0, far), (z1, near)) = (&pair[0], &pair[1]);
            self.ctx.set_stroke_style_str(self.colour(z1 * 0.8 + self.t * 0.06 + 0.12));
            self.ctx.set_line_width(1.0);
            self.ctx.set_global_alpha(light((z0 + z1) / 2.0) * 0.55);
            self.ctx.begin_path();
            for k in 0..SIDES {
                self.ctx.move_to(far[k].0, far[k].1);
                self.ctx.line_to(near[k].0, near[k].1);
            }
            self.ctx.stroke();
        }
    }

    fn paint_waves(&self, radius: f64) {
        for w in &self.waves {
            let k = w.age / 2.6;
            self.arc(w.x, w.y, radius * 0.6 + self.w.max(self.h) * 0.55 * (1.0 - (1.0 - k).powi(2)), 0.0, TAU);
            self.neon(self.colour(0.3 + k * 0.6), 1.0 + 2.0 * (1.0 - k), (1.0 - k).powi(2) * 0.6);
        }
    }

    /// The half of the globe behind the helm, or the half in front.
    fn paint_globe(&self, cx: f64, cy: f64, r: f64, seen: f64, front: bool) {
        let at: Vec<Point> = self
            .nodes
            .iter()
            .map(|&n| {
                let [x, y, z] = logic::turn(n, self.t * 0.32 + self.lean.0 * 0.5, 0.42 + self.lean.1 * 0.3);
                let k = r * (1.0 + 0.16 * z);
                [cx + x * k, cy + y * k, z]
            })
            .collect();
        let depth = |z: f64| 0.2 + 0.8 * (z + 1.0) / 2.0;
        for &(a, b) in &self.links {
            let z = (at[a][2] + at[b][2]) / 2.0;
            if (z > 0.0) != front {
                continue;
            }
            self.line(at[a][0], at[a][1], at[b][0], at[b][1]);
            self.ctx.set_stroke_style_str(self.colour(at[a][1] / self.h + self.t * 0.04));
            self.ctx.set_line_width(1.0);
            self.ctx.set_global_alpha(depth(z) * 0.42 * seen);
            self.ctx.stroke();
        }
        for (i, &[x, y, z]) in at.iter().enumerate() {
            if (z > 0.0) != front {
                continue;
            }
            let beat = 0.5 + 0.5 * (self.t * 2.2 + i as f64 * 1.9).sin();
            self.ctx.set_fill_style_str(self.colour(i as f64 / NODES as f64));
            for (size, alpha) in [(3.4, 0.14), (1.0, 0.95)] {
                self.arc(x, y, (1.6 + 1.4 * depth(z) + beat) * size, 0.0, TAU);
                self.ctx.set_global_alpha(depth(z) * alpha * seen);
                self.ctx.fill();
            }
        }
        for p in &self.packets {
            let (a, b) = self.links[p.link];
            let (from, to) = if p.back { (at[b], at[a]) } else { (at[a], at[b]) };
            let along = |k: f64| -> Point { std::array::from_fn(|i| from[i] + (to[i] - from[i]) * k.clamp(0.0, 1.0)) };
            let (head, tail) = (along(p.at), along(p.at - 0.4));
            if (head[2] > 0.0) != front {
                continue;
            }
            self.line(tail[0], tail[1], head[0], head[1]);
            self.neon("#fff", 1.7, depth(head[2]) * seen);
        }
    }

    fn paint_helm(&self, cx: f64, cy: f64, r: f64, seen: f64) {
        let width = r * 0.05;
        // The rim, with a highlight running round it.
        // Flat ends: round ones would overlap and add up to beads.
        const PARTS: usize = 42;
        self.ctx.set_line_cap("butt");
        for i in 0..PARTS {
            let k = i as f64 / PARTS as f64;
            let from = k * TAU + self.helm;
            let shine = (1.0 - (k + self.t * 0.45).fract()).powi(3);
            self.arc(cx, cy, r * 0.76, from, from + TAU / PARTS as f64);
            self.neon(self.colour(k), width * (0.9 + 0.5 * shine), seen * (0.62 + 0.38 * shine));
        }
        self.ctx.set_line_cap("round");
        for i in 0..SIDES {
            let a = self.helm + TAU * i as f64 / SIDES as f64;
            let (sin, cos) = a.sin_cos();
            let on = |k: f64| (cx + cos * r * k, cy + sin * r * k);
            let ((x0, y0), (x1, y1)) = (on(0.25), on(1.08));
            self.line(x0, y0, x1, y1);
            // One golden spoke, as on the app's icon.
            self.neon(if i == 0 { "#ffb21e" } else { self.colour(i as f64 / SIDES as f64) }, width, seen);
            // Light runs out along the spokes.
            let k = (self.t * 0.8 + i as f64 * 0.37).fract();
            let ((x0, y0), (x1, y1)) = (on(0.25 + 0.7 * k), on(0.38 + 0.7 * k));
            self.line(x0, y0, x1, y1);
            self.neon("#fff", width * 0.55, seen * (1.0 - k));
        }
        self.arc(cx, cy, r * 0.25, 0.0, TAU);
        self.neon(self.colour(self.t * 0.08), width, seen);
        self.glow(cx, cy, r * 0.42, [255.0; 3], seen * (0.5 + 0.25 * (self.t * 2.6).sin()));
        // Comets on their own orbits.
        self.ctx.set_line_cap("butt");
        for (i, (orbit, pace)) in [(1.3, 1.1), (1.42, -0.8), (1.54, 0.6)].into_iter().enumerate() {
            const TAIL: usize = 22;
            let head = self.t * pace + i as f64 * 2.1;
            for j in 0..TAIL {
                let k = j as f64 / TAIL as f64;
                let a = head - pace.signum() * k * 1.7;
                let half = 0.85 / TAIL as f64;
                self.arc(cx, cy, r * orbit, a - half, a + half);
                self.ctx.set_stroke_style_str(self.colour(i as f64 / 3.0 + k * 0.3));
                self.ctx.set_line_width(width * 0.75 * (1.0 - k) + 0.4);
                self.ctx.set_global_alpha(seen * (1.0 - k).powi(2) * 0.95);
                self.ctx.stroke();
            }
        }
        self.ctx.set_line_cap("round");
    }

    /// Light curving from the globe into the sidebar, lighting up the rows its
    /// sections will fill.
    fn paint_streams(&self, cx: f64, cy: f64, r: f64, seen: f64) {
        for (i, y) in logic::ghost_rows(self.side, self.rows_from, self.h).into_iter().enumerate() {
            let k = i as f64;
            let colour = self.colour(k * 0.11 + self.t * 0.03);
            let trip = (self.t * 0.5 + k * 0.382).fract();
            // Flares as light arrives, then settles.
            let flare = (1.0 - trip).powi(4);
            // Where a section's icon and name go.
            let (icon, name, end) = (43.0, 60.0, self.side - 16.0);
            let from = (cx - r * 0.96, cy + (y - cy) * 0.22);
            let bend = (from.0 - end) * 0.55;
            let curve = [from, (from.0 - bend, from.1), (end + bend, y), (end, y)];
            self.ctx.begin_path();
            self.ctx.move_to(from.0, from.1);
            self.ctx.bezier_curve_to(curve[1].0, curve[1].1, curve[2].0, curve[2].1, end, y);
            self.ctx.set_stroke_style_str(colour);
            self.ctx.set_line_width(1.0);
            self.ctx.set_global_alpha(seen * (0.16 + 0.3 * flare));
            self.ctx.stroke();
            // A comet along it, fading toward its tail.
            const PARTS: usize = 9;
            for j in 0..PARTS {
                // Only the head is round: round joints would add up to beads.
                self.ctx.set_line_cap(if j == 0 { "round" } else { "butt" });
                let at = |j: usize| logic::bezier(curve, (trip * 1.12 - j as f64 * 0.013).clamp(0.0, 1.0));
                let ((x0, y0), (x1, y1)) = (at(j + 1), at(j));
                if x0 == x1 {
                    continue;
                }
                self.line(x0, y0, x1, y1);
                let fade = 1.0 - j as f64 / PARTS as f64;
                self.neon(if j == 0 { "#fff" } else { colour }, 0.8 + 1.8 * fade, seen * fade);
            }
            self.ctx.set_line_cap("round");
            // The row: a small heptagon where the icon goes, and a bar for the name.
            self.ctx.begin_path();
            for s in 0..SIDES {
                let a = self.t * 0.6 + k + TAU * s as f64 / SIDES as f64;
                let (px, py) = (icon + a.cos() * 7.0, y + a.sin() * 7.0);
                if s == 0 { self.ctx.move_to(px, py) } else { self.ctx.line_to(px, py) }
            }
            self.ctx.close_path();
            self.neon(colour, 1.3, seen * (0.45 + 0.55 * flare));
            let length = (end - name) * (0.45 + 0.4 * (k * 2.3).sin().abs());
            self.line(name, y, name + length, y);
            self.neon(colour, 3.0, seen * (0.22 + 0.6 * flare));
        }
        if self.side > 0.0 {
            // The sidebar's edge, with a light running down it.
            let x = self.side - 0.5;
            self.line(x, 0.0, x, self.h);
            self.neon(self.colour(self.t * 0.05), 1.0, seen * 0.55);
            let y = (self.t * 0.33).fract() * (self.h + 160.0);
            self.line(x, y - 160.0, x, y);
            self.neon("#fff", 1.4, seen * 0.8);
        }
    }

    /// Cuts a widening hole, so the page behind shows, inside a shock wave.
    fn paint_iris(&self, cx: f64, cy: f64, p: f64) {
        let ctx = &self.ctx;
        // The farthest corner, which is behind the sidebar.
        let reach = cx.max(self.w - cx).hypot(cy.max(self.h - cy));
        let flash = (1.0 - (p - 0.16).abs() / 0.16).max(0.0);
        if flash > 0.0 {
            self.glow(cx, cy, reach * (0.35 + p * 2.0), [255.0; 3], flash * 0.85);
        }
        let r = logic::iris(p, reach);
        if r < 1.0 {
            return;
        }
        let _ = ctx.set_global_composite_operation("destination-out");
        ctx.set_global_alpha(1.0);
        if let Ok(g) = ctx.create_radial_gradient(cx, cy, r * 0.82, cx, cy, r) {
            let _ = g.add_color_stop(0.0, "rgba(0,0,0,1)");
            let _ = g.add_color_stop(1.0, "rgba(0,0,0,0)");
            ctx.set_fill_style_canvas_gradient(&g);
            ctx.fill_rect(0.0, 0.0, self.w, self.h);
        }
        let _ = ctx.set_global_composite_operation("source-over");
        for (i, k) in [1.0, 0.95, 0.89].into_iter().enumerate() {
            self.arc(cx, cy, r * k, 0.0, TAU);
            self.neon(self.colour(i as f64 / 3.0), 7.0 - 2.0 * i as f64, (1.0 - p * 0.55) * (1.0 - 0.25 * i as f64));
        }
    }
}
