use super::*;

pub(super) fn launch(workspace: Option<&str>) -> Launch {
    Launch {
        exe: PathBuf::from("/opt/beep node/beep-node"),
        dir: PathBuf::from("/srv/node"),
        workspace: workspace.map(PathBuf::from),
        search: "/usr/bin:/home/user/50%/bin".to_owned(),
    }
}
