//! The command: what it exits with and what it says.

use std::process::Command;

fn fixture(name: &str) -> String {
    format!("{}/tests/scenes/{}", env!("CARGO_MANIFEST_DIR"), name)
}

/// Run astar with these arguments; a plan path is added when `plan` is true. (exit code, stderr, the plan)
fn astar(args: &[&str], plan: bool) -> (i32, String, String) {
    let out = std::env::temp_dir().join(format!("astar-cli-{}-{:?}.json", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_file(&out);
    let mut c = Command::new(env!("CARGO_BIN_EXE_astar"));
    let mut args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    if plan {
        // the plan goes right after the scene
        let at = args.iter().position(|a| a.ends_with(".json") || a.starts_with('/')).map_or(args.len(), |i| i + 1);
        args.insert(at, out.to_string_lossy().into_owned());
    }
    let o = c.args(&args).output().expect("astar runs");
    let text = std::fs::read_to_string(&out).unwrap_or_default();
    let _ = std::fs::remove_file(&out);
    (o.status.code().expect("astar exits, it is not killed"), String::from_utf8_lossy(&o.stderr).into_owned(), text)
}

#[test]
fn exit_0_whole_1_open_2_bad_input_3_a_stub_under_strict() {
    // whole
    let (code, err, plan) = astar(&["route", &fixture("tiny11.json")], true);
    assert_eq!(code, 0, "{}", err);
    assert!(err.contains("1 of 1 nets joined") && plan.contains("\"left_out\": []"));
    // nets open (the drops left out: the ground net's pads never reach its plane)
    let (code, err, plan) = astar(&["route", &fixture("every_field.json"), "--skip", "drops"], true);
    assert_eq!(code, 1, "{}", err);
    assert!(err.contains("passes left out: drops") && plan.contains("\"kind\": \"open\", \"net\": \"GND\""), "{}", err);
    // the old form says the same and exits 0 for it, as it always did
    let (code, err, plan) = astar(&[&fixture("every_field.json"), "--skip", "drops"], true);
    assert_eq!(code, 0, "{}", err);
    assert!(plan.contains("\"kind\": \"open\", \"net\": \"GND\""));
    // a stub narrower than its net asks, at a fine-pitch pin: 0 unless --strict, then 3
    let (code, err, plan) = astar(&["route", &fixture("every_field.json")], true);
    assert_eq!(code, 0, "{}", err);
    assert!(err.contains("narrower than asked at a pad, in a stub") && plan.contains("\"kind\": \"stub\", \"net\": \"VCC\""), "{}", err);
    let (code, _, _) = astar(&["route", &fixture("every_field.json"), "--strict"], true);
    assert_eq!(code, 3);
}

#[test]
fn a_pinch_is_exit_1_and_is_said_in_words_and_in_the_plan() {
    // a net that cannot pass at its width is open, never narrowed: the run says where and by how much
    let (code, err, plan) = astar(&["route", &fixture("gap_pinch.json")], true);
    assert_eq!(code, 1, "{}", err);
    assert!(err.contains("astar: pinch: SIG: its 0.3 mm track does not pass at (") && err.contains("on F.Cu, between pad W.1 and pad W.2, on the way to B.1: 0.2 mm fits there, 0.1 mm of room is missing"), "{}", err);
    let j = astar::json::parse(&plan).unwrap();
    let p = j.get("pinches").arr();
    assert_eq!(p.len(), 1, "{}", plan);
    assert_eq!((p[0].get("net").s(), p[0].get("pad").s(), p[0].get("layer").s()), (Some("SIG"), Some("B.1"), Some("F.Cu")));
    assert_eq!((p[0].get("asks").f(), p[0].get("fits").f(), p[0].get("missing").f()), (Some(0.3), Some(0.2), Some(0.1)));
    assert_eq!(j.get("stub").f(), Some(2.5));
    assert!(plan.contains("\"kind\": \"pinch\", \"net\": \"SIG\""), "{}", plan);
    // --strict changes nothing: the net is open either way
    let (code, _, _) = astar(&["route", &fixture("gap_pinch.json"), "--strict"], true);
    assert_eq!(code, 1);
}

#[test]
fn bad_input_is_exit_2_with_the_reason_and_no_plan() {
    for (args, says) in [
        (vec!["route".to_string(), "/no/such/scene.json".to_string()], "cannot read"),
        (vec!["route".to_string(), fixture("../same.sh")], "at byte"),
        (vec!["route".to_string(), fixture("every_field.json"), "--pitch".to_string(), "0.001".to_string()], "the pitch is 0.001 mm"),
        (vec!["route".to_string(), fixture("every_field.json"), "--pitch".to_string(), "0.01".to_string(), "--via".to_string(), "1e9".to_string()], "--via is 1000000000"),
        (vec!["route".to_string(), fixture("every_field.json"), "--skip".to_string(), "nope".to_string()], "--skip takes the name of a pass"),
        (vec!["route".to_string(), fixture("every_field.json"), "--frobnicate".to_string()], "usage:"),
    ] {
        let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        let (code, err, plan) = astar(&a, true);
        assert_eq!(code, 2, "{:?}: {}", args, err);
        assert!(err.contains(says), "{:?}: {}", args, err);
        assert!(plan.is_empty(), "{:?} wrote a plan", args);
    }
}

#[test]
fn the_passes_are_listed_in_order() {
    let o = Command::new(env!("CARGO_BIN_EXE_astar")).arg("--passes").output().unwrap();
    let names: Vec<String> = String::from_utf8_lossy(&o.stdout).lines().map(|l| l.split_whitespace().next().unwrap_or("").to_string()).collect();
    assert_eq!(names, ["ties", "fences", "exits", "cross", "drops", "pairs", "route", "last", "tight", "arcs"]);
}

#[test]
fn a_pass_that_runs_only_where_asked_is_asked_for_by_name_and_said() {
    // asked for: taken, and said on stderr and in the plan
    let (code, err, plan) = astar(&["route", &fixture("exit_end.json"), "--with", "exits"], true);
    assert_eq!(code, 0, "{}", err);
    assert!(err.contains("astar: passes asked for: exits") && plan.contains("\"asked\": [\"exits\"]"), "{}", err);
    // not asked for: neither
    let (code, err, plan) = astar(&["route", &fixture("exit_end.json")], true);
    assert_eq!(code, 0, "{}", err);
    assert!(!err.contains("asked for") && plan.contains("\"asked\": []"), "{}", err);
    // asked for and left out: left out, and said as left out; asked for twice: said once
    let (code, err, plan) = astar(&["route", &fixture("exit_end.json"), "--with", "exits", "--skip", "exits"], true);
    assert_eq!(code, 0, "{}", err);
    assert!(!err.contains("asked for") && plan.contains("\"asked\": []") && plan.contains("\"skipped\": [\"exits\"]"), "{}", err);
    let (code, err, plan) = astar(&["route", &fixture("exit_end.json"), "--with", "exits", "--with", "exits"], true);
    assert_eq!(code, 0, "{}", err);
    assert!(err.contains("astar: passes asked for: exits\n") && plan.contains("\"asked\": [\"exits\"]"), "{}", err);
    // a pass that runs anyway cannot be asked for, nor can a name that is no pass
    for name in ["fences", "nope"] {
        let (code, err, plan) = astar(&["route", &fixture("exit_end.json"), "--with", name], true);
        assert_eq!(code, 2, "{}: {}", name, err);
        assert!(err.contains("--with takes the name of a pass that runs only where it is asked for: exits") && plan.is_empty(), "{}: {}", name, err);
    }
    // the egress plan takes the same word and refuses the same
    let egress = |with: &str| {
        let o = Command::new(env!("CARGO_BIN_EXE_astar")).args(["egress", &fixture("exit_end.json"), "--with", with]).output().unwrap();
        (o.status.code(), String::from_utf8_lossy(&o.stderr).into_owned())
    };
    assert!(matches!(egress("exits").0, Some(0) | Some(1)), "{:?}", egress("exits"));
    let (code, err) = egress("fences");
    assert!(code == Some(2) && err.starts_with("usage: astar egress"), "{:?}: {}", code, err);
    // the list of passes marks it, and it alone
    let o = Command::new(env!("CARGO_BIN_EXE_astar")).arg("--passes").output().unwrap();
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    let marked: Vec<&str> = text.lines().filter(|l| l.contains("with --with")).map(|l| l.split_whitespace().next().unwrap_or("")).collect();
    assert_eq!(marked, ["exits"], "{}", text);
    assert!(text.lines().any(|l| l.starts_with("exits") && l.contains(" with --with exits: a long pad")), "{}", text);
}
