use super::*;

fn routine(session: &str, cwd: &str, next: u64) -> RoutineView {
    RoutineView {
        id: RoutineId::from(format!("r-{next}")),
        session: SessionId::from(session.to_owned()),
        prompt: "check CI".to_owned(),
        schedule: "every 5h".to_owned(),
        next,
        created_at: 0,
        agent: "claude".to_owned(),
        cwd: cwd.to_owned(),
        subagent: false,
        model: None,
        harness: None,
    }
}

#[test]
fn keeps_the_projects_routines_soonest_first() {
    let pushed = BTreeMap::from([(
        "build".to_owned(),
        vec![
            routine("b", "/srv/project", 20),
            routine("c", "/srv/other", 5),
            routine("a", "/srv/project/sub", 10),
        ],
    )]);
    let projects = [ProjectSummary {
        id: "p".to_owned(),
        name: "acme/project".to_owned(),
        local_path: None,
        group: None,
        active_count: 0,
        needs_you_count: 0,
        pinned: false,
        color_index: 0,
        machine_count: 1,
        primary_machine_name: None,
        synced: false,
        last_activity_ms: 0,
        display_name: None,
        url: None,
        harnesses: None,
    }];
    let places = [(
        "p".to_owned(),
        "build".to_owned(),
        "/srv/project".to_owned(),
    )];
    let machines = [("build".to_owned(), "build-box".to_owned())];

    let rows = project_rows(Some("p"), &pushed, &[], &machines, &projects, &places);

    let shown: Vec<_> = rows
        .iter()
        .map(|row| (row.routine.next, row.machine_name.as_str()))
        .collect();
    assert_eq!(shown, [(10, "build-box"), (20, "build-box")]);
}
