use super::*;

#[test]
fn the_scene_shows_while_connecting_and_opens_once_connected() {
    for was in [Stage::Idle, Stage::Connecting, Stage::Arriving, Stage::Fading] {
        assert_eq!(next_stage(was, true, false, 0.0, true), Stage::Connecting);
    }
    assert_eq!(next_stage(Stage::Connecting, false, true, 2000.0, true), Stage::Arriving);
}

#[test]
fn failures_and_instant_connects_only_fade() {
    assert_eq!(next_stage(Stage::Connecting, false, false, 9000.0, true), Stage::Fading);
    assert_eq!(next_stage(Stage::Connecting, false, true, 100.0, true), Stage::Fading);
}

#[test]
fn without_motion_the_scene_just_goes() {
    assert_eq!(next_stage(Stage::Connecting, false, true, 2000.0, false), Stage::Idle);
    assert_eq!(next_stage(Stage::Idle, false, true, 2000.0, true), Stage::Idle);
}

#[test]
fn only_leaving_stages_end_on_their_own() {
    assert_eq!(leaves_after(Stage::Connecting), None);
    assert_eq!(leaves_after(Stage::Idle), None);
    assert_eq!(leaves_after(Stage::Arriving), Some(ARRIVE_MS));
    assert_eq!(leaves_after(Stage::Fading), Some(FADE_MS));
}

#[test]
fn waiting_text_appears_after_a_moment_and_then_helps() {
    assert_eq!(waiting_text(3), "");
    assert_eq!(waiting_text(4), "Waiting for the cluster to answer · 4s");
    assert!(waiting_text(11).starts_with("Waiting"));
    assert!(waiting_text(12).starts_with("Taking longer than usual · 12s."));
}

#[test]
fn a_cluster_keeps_its_colours_and_only_production_is_ember() {
    assert_eq!(palette_for("acme-uat", false), palette_for("acme-uat", false));
    assert_eq!(palette_for("acme-uat", true), EMBER);
    let names: Vec<String> = (0..200).map(|i| format!("cluster-{i}")).collect();
    for p in PALETTES {
        assert!(names.iter().any(|n| palette_for(n, false) == p), "every palette is used");
    }
    assert!(names.iter().all(|n| palette_for(n, false) != EMBER));
}

#[test]
fn palettes_loop_and_blend() {
    let p = PALETTES[0];
    assert_eq!(p.at(0.0), p.lights[0]);
    assert_eq!(p.at(1.0), p.lights[0]);
    assert_eq!(p.at(-1.0), p.lights[0]);
    assert!(p.toward(EMBER, 1.0).near(&EMBER));
    assert!(!p.near(&EMBER));
    assert_eq!(css([255.0, 0.4, 127.6], 0.5), "rgba(255,0,128,0.500)");
}

#[test]
fn canvas_is_sharp_until_it_would_be_huge() {
    assert_eq!(canvas_scale(1000.0, 800.0, 2.0), 2.0);
    assert_eq!(canvas_scale(1000.0, 800.0, 3.0), 2.0);
    let s = canvas_scale(3000.0, 1600.0, 2.0);
    assert!(3000.0 * 1600.0 * s * s <= 4_500_001.0);
    assert!(canvas_scale(0.0, 0.0, 1.0).is_finite());
}

#[test]
fn the_iris_opens_past_the_corners_and_never_closes() {
    assert_eq!(iris(0.0, 1000.0), 0.0);
    assert!(iris(1.0, 1000.0) > 1000.0);
    let radii: Vec<f64> = (0..=50).map(|i| iris(f64::from(i) / 50.0, 1000.0)).collect();
    assert!(radii.windows(2).all(|w| w[0] <= w[1]));
}

#[test]
fn stars_fly_in_and_start_again() {
    let mut rng = Rng::new(7);
    let mut star = Star::new(&mut rng);
    for _ in 0..2000 {
        star.fly(0.013, &mut rng);
        assert!(star.z > NEAR && star.z <= 1.0);
        assert!(star.x.hypot(star.y) >= 0.119);
    }
}

#[test]
fn the_globe_is_round_and_joined_up() {
    let points = globe(48);
    let round = |p: &Point| (p.iter().map(|v| v * v).sum::<f64>() - 1.0).abs() < 1e-9;
    assert!(points.iter().all(round));
    assert!(points.iter().all(|p| round(&turn(*p, 1.3, 0.4))));
    let links = links(&points);
    assert!(links.iter().all(|(a, b)| a < b));
    assert!((0..48).all(|i| links.iter().filter(|(a, b)| *a == i || *b == i).count() >= 3));
}

#[test]
fn ghost_rows_fit_the_sidebar() {
    let rows = ghost_rows(230.0, 150.0, 860.0);
    assert_eq!(rows.len(), 12);
    assert!(rows[0] > 150.0);
    let short = ghost_rows(230.0, 150.0, 300.0);
    assert!(!short.is_empty() && short.iter().all(|y| *y < 300.0));
    assert!(ghost_rows(230.0, 400.0, 300.0).is_empty());
    assert!(ghost_rows(60.0, 150.0, 860.0).is_empty());
}

#[test]
fn a_curve_runs_from_end_to_end() {
    let p = [(0.0, 0.0), (10.0, 0.0), (20.0, 50.0), (30.0, 50.0)];
    assert_eq!(bezier(p, 0.0), (0.0, 0.0));
    assert_eq!(bezier(p, 1.0), (30.0, 50.0));
    assert_eq!(bezier(p, 0.5), (15.0, 25.0));
}
