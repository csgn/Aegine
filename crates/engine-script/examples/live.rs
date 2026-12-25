//! Runs `live.script` and picks up every edit without a restart.
//!
//! `cargo run -p engine-script --example live`

use std::thread::sleep;
use std::time::Duration;

use engine_core::{Schedule, World};
use engine_script::ScriptFile;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/live.script");
    let (mut world, mut schedule) = (World::new(), Schedule::default());
    let mut script = ScriptFile::new(path);
    script.poll(&mut world, &mut schedule)?;

    let player = world.spawn();
    for name in ["Position", "Speed"] {
        let component = world.registry.id(name).ok_or("missing component")?;
        world.add(player, component)?;
    }
    println!("Edit {path}");
    let mut frame = 0;
    loop {
        match script.poll(&mut world, &mut schedule) {
            Ok(true) => println!("reloaded"),
            Ok(false) => {}
            Err(e) => println!("{e}"),
        }
        schedule.step(&mut world, 1.0 / 60.0);
        if frame % 60 == 0 {
            println!("{}", world.dump());
        }
        frame += 1;
        sleep(Duration::from_millis(16));
    }
}
