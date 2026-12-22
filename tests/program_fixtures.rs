//! The interpreter against samples from Rynkbench's reference VM, which
//! compiles RGB Studio effects. That VM rounds to f32 but runs JavaScript's
//! f64 maths, so colours may differ slightly; whether a key is lit may not.

#[rustfmt::skip]
#[path = "fixtures/programs.rs"]
mod fixtures;

use rmk_palettefx::program::Program;

/// Largest channel difference allowed from the reference VM's exact maths.
const TOLERANCE: i32 = 6;

#[test]
fn programs_render_what_the_reference_vm_renders() {
    let mut failures = 0;
    for fixture in fixtures::FIXTURES {
        let program =
            Program::load(fixture.program).unwrap_or_else(|e| panic!("{}: {e:?}", fixture.name));
        for sample in fixture.samples.iter().filter(|sample| !sample.fragile) {
            let got = program
                .eval(sample.nx, sample.ny, sample.t)
                .map_or([0, 0, 0], |c| {
                    [
                        (c.r * c.a).round() as u8,
                        (c.g * c.a).round() as u8,
                        (c.b * c.a).round() as u8,
                    ]
                });
            let off = (0..3)
                .map(|i| (got[i] as i32 - sample.rgb[i] as i32).abs())
                .max()
                .unwrap();
            if off > TOLERANCE {
                failures += 1;
                println!(
                    "{} at ({}, {}, {}): got {got:?}, want {:?}",
                    fixture.name, sample.nx, sample.ny, sample.t, sample.rgb
                );
            }
        }
    }
    assert_eq!(failures, 0);
}
