use super::super::tests::launch;
use super::*;

/// The scripts' quoting survives the shell: `eval` of the two values
/// gives back the binary and the arguments.
#[test]
fn the_shell_reads_back_the_command_line() {
    let mut odd = launch(Some("/home/user/my \"$work\" it's"));
    odd.dir = PathBuf::from("/srv/a\\b `c`");
    let script = script(&odd, Init::SysV);
    let mut values: String = script
        .lines()
        .filter(|line| line.starts_with("command"))
        .map(|line| format!("{line}\n"))
        .collect();
    values.push_str("eval \"set -- $command $command_args\"\nprintf '%s\\n' \"$@\"\n");
    let out = Command::new("sh")
        .args(["-c", &values])
        .output()
        .expect("sh runs");
    let mut expected = vec![odd.exe.display().to_string()];
    expected.extend(odd.args());
    let printed = String::from_utf8_lossy(&out.stdout);
    assert_eq!(printed.lines().collect::<Vec<_>>(), expected, "{script}");
}
