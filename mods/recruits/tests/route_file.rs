// Import the actual converter so the standard cargo test --tests gate exercises it.
include!("../examples/route_file.rs");

#[test]
fn command_list_round_trips_across_segments() {
    let name = "West \"Pass\" \\ Camp";
    let route = parse_segments(name.into(), "-4,65,2,7;0,64,0,0;5,70,2,2\n8,72,3,1").unwrap();
    let command_list = commands(&route).unwrap().join("\n");
    assert_eq!(parse_segments(name.into(), &command_list).unwrap(), route);
    let import_only: String = command_list.lines().skip(1).collect::<Vec<_>>().join("\n");
    assert_eq!(parse_segments(name.into(), &import_only).unwrap(), route);
    let empty = parse_segments(name.into(), "").unwrap();
    assert_eq!(
        parse_segments(name.into(), &commands(&empty).unwrap()[0]).unwrap(),
        empty
    );
}

#[test]
fn create_does_not_reset_route_or_accept_different_names() {
    let create = "/recruits route create \"North\"";
    assert!(parse_segments("South".into(), create).is_err());
    for text in [
        format!("{create}\n{create}"),
        format!("1,2,3,4\n{create}"),
        format!("{create}\n/recruits route import \"North\" 2 \"4,5,6,0\""),
    ] {
        assert!(parse_segments("North".into(), &text).is_err());
    }
}
