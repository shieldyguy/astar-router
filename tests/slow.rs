//! The nets named to give way (`--slow`, `--yield`), by the command: the names are taken as `--nets`
//! takes them, the run says which nets they are, and a name no net has or a factor outside 1 to 100
//! is input not taken. (What giving way does to the copper: `route::net`'s tests on the lane.)
//!
//! The scene is tests/scenes/old_copper.json: the nets A, B and G. Only B is routed here, but where
//! the test says every net.

use astar::json::J;

fn run(args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_astar")).args(args).output().unwrap()
}

/// What the run says of the nets named, if it says anything.
fn gives_way(plan: &J) -> Option<String> {
    plan.get("notes").arr().iter().find(|n| n.get("kind").s() == Some("gives way")).map(|n| n.get("detail").s().unwrap().to_string())
}

#[test]
fn the_command_takes_the_names_and_the_factor_and_the_run_says_which_nets() {
    let scene = format!("{}/tests/scenes/old_copper.json", env!("CARGO_MANIFEST_DIR"));
    let dir = std::env::temp_dir().join(format!("astar-slow-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("plan.json");
    let go = |more: &[&str]| {
        let mut args = vec!["route", scene.as_str(), out.to_str().unwrap(), "--nets", "B"];
        args.extend_from_slice(more);
        run(&args)
    };
    let plan = || astar::json::parse(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let said = |o: &std::process::Output| String::from_utf8_lossy(&o.stderr).to_string();

    // none named: the run says nothing of it
    let plain = go(&[]);
    assert_eq!(plain.status.code(), Some(0), "{}", said(&plain));
    assert_eq!(gives_way(&plan()), None);

    // one named, and every net by a star with a factor of its own: the run says which
    let named = go(&["--slow", "B"]);
    assert_eq!(named.status.code(), Some(0), "{}", said(&named));
    let detail = gives_way(&plan()).expect("the run names the net that gives way");
    assert_eq!(detail, "named to give way, of the nets asked for: B; 1 in all. --yield is 4");
    // (of the nets named the run names those it routes: with B alone asked for, B; and the factor
    // is the one given)
    let starred = go(&["--slow", "*", "--yield", "8"]);
    assert_eq!(starred.status.code(), Some(0), "{}", said(&starred));
    let detail = gives_way(&plan()).expect("the run names the nets that give way");
    assert_eq!(detail, "named to give way, of the nets asked for: B; 1 in all. --yield is 8");
    let every = run(&["route", scene.as_str(), out.to_str().unwrap(), "--slow", "*", "--yield", "1"]);
    assert_eq!(every.status.code(), Some(0), "{}", said(&every));
    let detail = gives_way(&plan()).expect("the run names the nets that give way");
    assert_eq!(detail, "named to give way, of the nets asked for: A, B, G; 3 in all. --yield is 1");

    // a name no net has, and a number that is no factor: input not taken, said
    let no_net = go(&["--slow", "NOPE"]);
    assert_eq!(no_net.status.code(), Some(2), "{}", said(&no_net));
    assert!(said(&no_net).contains("--slow NOPE: the board has no net of that name"), "{}", said(&no_net));
    let no_factor = go(&["--slow", "B", "--yield", "0.5"]);
    assert_eq!(no_factor.status.code(), Some(2), "{}", said(&no_factor));
    assert!(said(&no_factor).contains("--yield is 0.5: it must be 1 to 100"), "{}", said(&no_factor));
    std::fs::remove_dir_all(&dir).ok();
}
