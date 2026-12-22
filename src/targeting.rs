//! Cosmetic world-space aim marker using the supplied target emitter.
use crate::{assets::Assets, combat, environment::Atmosphere, particles::Attached};
use anyhow::{ensure, Context, Result};
use macroquad::prelude::*;

#[derive(Clone, Copy)]
struct Rule {
    kind: u8,
    range: f32,
}
impl Rule {
    fn read(text: &str) -> Result<Self> {
        let mut rule = Self {
            kind: 1,
            range: 1000.,
        };
        for line in crate::materials::lines(text) {
            match line[0].as_str() {
                "reticle" => rule.kind = line.get(1).context("Missing reticle kind")?.parse()?,
                "maxrange" => rule.range = line.get(1).context("Missing aim range")?.parse()?,
                _ => {}
            }
        }
        ensure!(
            rule.kind <= 4 && rule.range.is_finite() && (1. ..=30000.).contains(&rule.range),
            "Invalid aim marker rule"
        );
        Ok(rule)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MarkerMode {
    Hidden,
    Orbit,
    Endpoint,
}

fn marker_mode(rule: Rule) -> MarkerMode {
    match rule.kind {
        0 => MarkerMode::Hidden,
        2 | 3 => MarkerMode::Orbit,
        _ => MarkerMode::Endpoint,
    }
}

fn marker_color(kind: u8) -> &'static str {
    if kind == 4 {
        "red"
    } else {
        "blue"
    }
}

fn endpoint(ctx: &combat::Context<'_>, eye: Vec3, direction: Vec3, rule: Rule) -> Option<Vec3> {
    if rule.kind == 0 || !eye.is_finite() {
        return None;
    }
    let direction = direction.try_normalize()?;
    let end = eye + direction * rule.range;
    // Start at the player's sight origin so a nearby wall cannot be skipped by
    // an authored minimum range. The view camera may be behind or beside Alice.
    let wall = ctx.world.sweep(eye, end, Vec3::ZERO);
    if wall.start_solid || wall.all_solid {
        return None;
    }
    let fraction = combat::contact(ctx, eye, end, 0.).map_or(wall.fraction, |(_, f)| f);
    // Native endpoint markers float in front of the contact rather than z-fight
    // with its surface. A ray without contact still has a bounded marker.
    Some(eye.lerp(end, fraction * 0.9))
}

pub struct Sight {
    pub eye: Vec3,
    pub direction: Vec3,
    /// None suppresses the marker for menus, performances and unavailable weapons.
    pub weapon: Option<usize>,
}
/// Draw scale for the pointer's original sprites. 0.2 plus 0.1 opacity made the dot nearly
/// invisible at mobile resolutions; half scale with full authored opacity keeps a crisp solid
/// point without spreading into a wide additive flare.
const POINTER_SCALE: f32 = 0.5;

pub struct Pointer {
    effect: Attached,
    /// fgame Player reticle types 2 and 3: two emitters orbit the tracked enemy.
    orbit: [Attached; 2],
    clock: f32,
    rules: Vec<Rule>,
    age: f32,
    previous: Option<(usize, Vec3)>,
}
impl Pointer {
    pub fn load(assets: &mut Assets) -> Result<Self> {
        let mut rules = Vec::new();
        for (name, _) in crate::inventory::WEAPONS {
            rules.push(Rule::read(&String::from_utf8_lossy(
                &assets.read(&format!("models/w_{name}.tik"))?,
            ))?);
        }
        let materials = crate::texture::read_materials(assets)?;
        // Keep the original fx_emitter_target sprite opacity; attenuating it (and squaring
        // alpha again in the alpha-additive blend) is what made the mobile dot translucent.
        let effect = Attached::load(assets, "fx_emitter_target", &materials)?
            .context("Missing aim marker emitters")?;
        let orbit = [effect.fork(), effect.fork()];
        Ok(Self {
            effect,
            orbit,
            clock: 0.,
            rules,
            age: 0.,
            previous: None,
        })
    }
    pub fn draw(
        &mut self,
        ctx: &combat::Context<'_>,
        sight: Sight,
        dt: f32,
        camera: Vec3,
        atmosphere: &Atmosphere,
    ) {
        let point = sight.weapon.and_then(|weapon| {
            let rule = *self.rules.get(weapon)?;
            Some((weapon, rule))
        });
        let Some((weapon, rule)) = point else {
            self.previous = None;
            self.age = 0.;
            self.clock = 0.;
            return;
        };
        if marker_mode(rule) == MarkerMode::Orbit {
            // Types 2 (cards, jacks) and 3 (mallet) mark only the tracked enemy:
            // two blue target emitters orbit it on opposite sides.
            self.previous = None;
            self.age = 0.;
            let target = crate::weapons::acquire_target(ctx, sight.eye, sight.direction)
                .and_then(|id| ctx.targets.iter().find(|t| t.id == id));
            let Some(target) = target else {
                self.clock = 0.;
                return;
            };
            self.clock += dt.clamp(0., 0.1);
            let radius = target.half.length() * 0.5;
            let center = target.center;
            for (i, orbit) in self.orbit.iter_mut().enumerate() {
                let sign = if i == 0 { 1. } else { -1. };
                orbit.draw(
                    self.clock,
                    POINTER_SCALE,
                    |t, _| {
                        let (sin, cos) = (t * 8.).sin_cos();
                        crate::skeletal::Transform {
                            translation: center + vec3(cos, sin, 0.) * radius * sign,
                            rotation: Quat::IDENTITY,
                        }
                    },
                    |name, _, _| name == "blue",
                    camera,
                    atmosphere,
                );
            }
            return;
        }
        self.clock = 0.;
        if marker_mode(rule) != MarkerMode::Endpoint {
            self.previous = None;
            self.age = 0.;
            return;
        }
        let position = endpoint(ctx, sight.eye, sight.direction, rule);
        let Some(position) = position else {
            self.previous = None;
            self.age = 0.;
            return;
        };
        // Do not leave a trail at the previous map, after a teleport, or when
        // swapping to another marker type. Ordinary small aim motion keeps it.
        if self
            .previous
            .is_none_or(|(w, p)| w != weapon || p.distance(position) > 256.)
        {
            self.effect = self.effect.fork();
            self.age = 0.;
        }
        self.previous = Some((weapon, position));
        self.age += dt.clamp(0., 0.1);
        let color = marker_color(rule.kind);
        self.effect.draw(
            self.age,
            POINTER_SCALE,
            |_, _| crate::skeletal::Transform {
                translation: position,
                rotation: Quat::IDENTITY,
            },
            |name, _, _| name == color,
            camera,
            atmosphere,
        );
    }
}

pub async fn render_check(assets: &mut Assets) -> Result<()> {
    use crate::{collision::World, environment::Atmosphere};
    std::fs::create_dir_all("private/aim-pointer-captures")?;
    let world = World::fixture(&[(vec3(300., -300., -100.), vec3(310., 300., 300.))]);
    let ctx = combat::Context {
        world: &world,
        targets: &[],
    };
    let camera = Camera3D {
        position: vec3(-120., -100., 80.),
        target: vec3(270., 0., 48.),
        up: Vec3::Z,
        fovy: 60_f32.to_radians(),
        z_near: 1.,
        z_far: 10000.,
        ..Default::default()
    };
    let atmosphere = Atmosphere::default();
    let mut pointer = Pointer::load(assets)?;
    for (name, weapon, blocked, visible) in [
        ("blue", Some(0), false, true),
        ("red", Some(8), false, true),
        ("disabled-weapon", Some(6), false, false),
        ("hidden-context", None, false, false),
        ("occluded", Some(0), true, false),
    ] {
        let mut images = Vec::new();
        for draw_pointer in [false, true] {
            gl_use_default_material();
            clear_background(BLACK);
            crate::render::clear_view_depth();
            set_camera(&camera);
            crate::render_fx::begin_view(&camera, 1., &atmosphere, false);
            draw_cube(vec3(305., 0., 100.), vec3(10., 600., 400.), None, GRAY);
            if blocked {
                draw_cube(vec3(210., 0., 80.), vec3(10., 500., 400.), None, GRAY);
            }
            if draw_pointer {
                pointer.draw(
                    &ctx,
                    Sight {
                        eye: vec3(0., 0., 48.),
                        direction: Vec3::X,
                        weapon,
                    },
                    0.1,
                    camera.position,
                    &atmosphere,
                );
            }
            crate::render_fx::finish();
            images.push(crate::character::visibility_image());
            if draw_pointer {
                crate::viewer::save_capture(std::path::Path::new(&format!(
                    "private/aim-pointer-captures/{name}.png"
                )))?;
            }
            set_default_camera();
            next_frame().await;
        }
        let pixels = crate::character::visible_pixels(&images[0], &images[1]);
        ensure!(
            if visible { pixels > 20 } else { pixels == 0 },
            "Aim marker {name}: unexpected {pixels} pixels"
        );
        println!("PASS aim marker {name}: {pixels} pixels");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::World;
    #[test]
    fn marker_stops_at_the_first_world_or_actor_contact() {
        let world = World::fixture(&[(vec3(100., -100., -100.), vec3(110., 100., 100.))]);
        let mut ctx = combat::Context {
            world: &world,
            targets: &[],
        };
        let rule = Rule {
            kind: 1,
            range: 1000.,
        };
        let wall = endpoint(&ctx, Vec3::ZERO, Vec3::X, rule).unwrap();
        assert!((wall.x - 90.).abs() < 0.1);
        let actors = [combat::Target {
            id: 1,
            center: vec3(60., 0., 0.),
            half: Vec3::splat(10.),
        }];
        ctx.targets = &actors;
        assert!((endpoint(&ctx, Vec3::ZERO, Vec3::X, rule).unwrap().x - 45.).abs() < 0.1);
        let hidden = [combat::Target {
            center: vec3(200., 0., 0.),
            ..actors[0]
        }];
        ctx.targets = &hidden;
        assert_eq!(endpoint(&ctx, Vec3::ZERO, Vec3::X, rule), Some(wall));
        assert!(endpoint(&ctx, vec3(105., 0., 0.), Vec3::X, rule).is_none());
        assert!(endpoint(&ctx, Vec3::ZERO, Vec3::ZERO, rule).is_none());
        assert!(endpoint(&ctx, Vec3::ZERO, Vec3::X, Rule { kind: 0, ..rule }).is_none());
        assert_eq!(
            endpoint(&ctx, Vec3::ZERO, Vec3::Y, rule),
            Some(Vec3::Y * 900.)
        );
    }
    #[test]
    fn reads_primary_weapon_rules_without_using_alternate_or_comments() {
        let rule = Rule::read(
            "// reticle 0\nreticle 2\nalternate reticle 3\nmaxrange 3000\nalternate maxrange 6000",
        )
        .unwrap();
        assert_eq!(rule.kind, 2);
        assert_eq!(rule.range, 3000.);
        assert_eq!(Rule::read("").unwrap().kind, 1);
        assert!(Rule::read("maxrange NaN").is_err());
    }

    #[test]
    fn marker_rules_and_visible_scale_match_reticle_types() {
        assert_eq!(
            marker_mode(Rule {
                kind: 0,
                range: 1000.
            }),
            MarkerMode::Hidden
        );
        assert_eq!(
            marker_mode(Rule {
                kind: 2,
                range: 1000.
            }),
            MarkerMode::Orbit
        );
        assert_eq!(
            marker_mode(Rule {
                kind: 3,
                range: 1000.
            }),
            MarkerMode::Orbit
        );
        assert_eq!(
            marker_mode(Rule {
                kind: 1,
                range: 1000.
            }),
            MarkerMode::Endpoint
        );
        assert_eq!(
            marker_mode(Rule {
                kind: 4,
                range: 1000.
            }),
            MarkerMode::Endpoint
        );
        assert_eq!(marker_color(4), "red");
        for k in [1u8, 2, 3] {
            assert_eq!(marker_color(k), "blue");
        }
        assert!(POINTER_SCALE > 0.2 && POINTER_SCALE <= 0.75);
    }
}
