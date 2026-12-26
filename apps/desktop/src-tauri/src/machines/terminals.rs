//! Terminals for the window, of a project or on every machine: commands
//! kept running on the user's machines, their output, starting and closing them, and following
//! an interactive one live while typing into it.

use crate::{
    beep::epoch_ms,
    error::{DesktopError, Result},
    fleet::{
        Fleet, Machines,
        jobs::{FAST_JOB_WAIT, JobKind},
        outbox::WindowOutbox,
        terminal_rows::{self, Row, find, forget, rows, save},
    },
    machines::{
        Registry, Unfollow,
        list::{MachineLists, TerminalRow},
    },
    store::lock,
};
use beep_app::App;
use beep_mesh::machine::{
    Tasks,
    terminals::{self, Heard, field, heard, optional, state_of},
};
use beep_proto::{
    ApiError, MAX_TERMINAL_INPUT, TerminalEvent, TerminalInput, TerminalState,
    node::{
        LinkRx, LinkTx,
        events::{Topic, Value},
        mesh_state::TerminalRecord,
        process::{Reply as TaskReply, Request as TaskRequest, Task, TaskId},
        terminal::{Reply as PtyReply, Request as PtyRequest, Size},
    },
};
use futures::{StreamExt, stream};
use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use serde_bytes::ByteBuf;
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, SystemTime},
};
use tauri::{
    AppHandle, Manager, State, WebviewWindow,
    ipc::{Channel, InvokeResponseBody},
};
use tokio::{
    sync::mpsc,
    time::{Instant, timeout},
};
use uuid::Uuid;

const HOME: &str = "~";
const MACHINE_LIMIT: Duration = Duration::from_secs(5);
const IN_FLIGHT: usize = 4;
const INPUT_QUEUE: usize = 256;
const INPUT_WAIT: Duration = Duration::from_millis(250);
const WRITE_LIMIT: Duration = Duration::from_secs(10);
const BATCH_BYTES: usize = 256 * 1024;
const BATCH_WAIT: Duration = Duration::from_millis(4);

fn not_found() -> DesktopError {
    DesktopError::Api(ApiError::NotFound {})
}

fn view(fleet: &Fleet, row: &Row, state: TerminalState) -> TerminalRow {
    let record = &row.record;
    let code = match state {
        TerminalState::Exited { code } => code,
        _ => None,
    };
    TerminalRow {
        id: row.id,
        project: record.project.clone(),
        machine_id: record.machine.to_string(),
        machine_name: fleet.name_of(record.machine),
        name: record.name.clone(),
        command: record.command.clone(),
        cwd: record.cwd.clone(),
        state: state.into(),
        code,
        started_at: record.started_at,
        session_id: record.session_id.clone(),
    }
}

/// A terminal with the last of its output.
#[derive(Debug, Serialize)]
pub struct OutputView {
    terminal: TerminalRow,
    lines: Vec<String>,
    earlier: bool,
}

fn bare(terminal: TerminalRow) -> OutputView {
    OutputView {
        terminal,
        lines: Vec::new(),
        earlier: false,
    }
}

#[derive(Default)]
struct Listed {
    tasks: Option<Vec<Task>>,
    ptys: Option<Vec<Task>>,
    pushed: bool,
}

#[derive(Default)]
struct Want {
    tasks: bool,
    ptys: bool,
}

#[tracing::instrument(skip_all, fields(peer = %machine.fmt_short()))]
async fn ask_with(
    fleet: &Fleet,
    machine: EndpointId,
    want: &Want,
    pushed: Option<Vec<Task>>,
) -> Listed {
    let want = Want {
        tasks: want.tasks,
        ptys: want.ptys && pushed.is_none(),
    };
    let asked = async {
        if !want.tasks && !want.ptys {
            return Listed {
                ptys: pushed,
                pushed: true,
                ..Listed::default()
            };
        }
        let Ok(client) = fleet.client(machine).await else {
            return Listed::default();
        };
        let (tasks, ptys) = tokio::join!(
            async {
                if want.tasks {
                    terminals::list_tasks(&client).await.ok()
                } else {
                    None
                }
            },
            async {
                if want.ptys {
                    terminals::list_ptys_fresh(&client).await.ok()
                } else {
                    None
                }
            }
        );
        let pushed_ptys = pushed.is_some() && ptys.is_none();
        Listed {
            tasks,
            ptys: ptys.or(pushed),
            pushed: pushed_ptys,
        }
    };
    timeout(MACHINE_LIMIT, asked).await.unwrap_or_default()
}

fn state_of_row(row: &Row, listed: Option<&Listed>) -> TerminalState {
    let answer = listed.and_then(|listed| {
        if row.record.pty {
            listed.ptys.as_ref()
        } else {
            listed.tasks.as_ref()
        }
    });
    match answer {
        Some(tasks) => state_of(&row.kept(), tasks),
        None => TerminalState::Offline {},
    }
}

async fn with_states(fleet: &Fleet, rows: Vec<Row>) -> Result<Vec<TerminalRow>> {
    let mut wants: HashMap<EndpointId, Want> = HashMap::new();
    for row in &rows {
        let want = wants.entry(row.record.machine).or_default();
        if row.record.pty {
            want.ptys = true;
        } else {
            want.tasks = true;
        }
    }
    let asks = wants.into_iter().map(|(machine, want)| async move {
        let listed = if fleet.member(&machine.to_string()).is_some() {
            let pushed = fleet.projections().terminal_pushes.get(machine);
            ask_with(fleet, machine, &want, pushed).await
        } else {
            Listed::default()
        };
        (machine, listed)
    });
    let mut listed: HashMap<EndpointId, Listed> = stream::iter(asks)
        .buffer_unordered(IN_FLIGHT)
        .collect()
        .await;
    let mut out = Vec::with_capacity(rows.len());

    for row in rows {
        let mut state = state_of_row(&row, listed.get(&row.record.machine));
        if terminals::ended_for_good(&row.kept(), &state)
            && listed.get(&row.record.machine).is_some_and(|l| l.pushed)
        {
            let want = Want {
                tasks: false,
                ptys: true,
            };
            let fresh = ask_with(fleet, row.record.machine, &want, None).await;
            if let Some(held) = listed.get_mut(&row.record.machine) {
                held.ptys = fresh.ptys;
                held.pushed = false;
            }
            state = state_of_row(&row, listed.get(&row.record.machine));
        }

        if terminals::ended_for_good(&row.kept(), &state) {
            if let Err(e) = forget(fleet, row.id).await {
                log::warn!("could not forget an exited terminal id={}: {e}", row.id);
            }
            continue;
        }
        out.push(view(fleet, &row, state));
    }
    Ok(out)
}

fn rows_on(fleet: &Fleet, mine: bool) -> Vec<Row> {
    rows(fleet)
        .into_iter()
        .filter(|row| {
            (row.record.machine == fleet.id()) == mine
                && !fleet.node_ops().is_closing_terminal(row.id)
        })
        .collect()
}

async fn local(fleet: &Fleet) -> Result<Vec<TerminalRow>> {
    with_states(fleet, rows_on(fleet, true)).await
}

async fn remote(fleet: &Fleet) -> Result<Vec<TerminalRow>> {
    with_states(fleet, rows_on(fleet, false)).await
}

fn remote_now(fleet: &Fleet, last: &[TerminalRow]) -> Vec<TerminalRow> {
    rows_on(fleet, false)
        .into_iter()
        .map(|row| {
            last.iter()
                .find(|seen| seen.id == row.id)
                .cloned()
                .unwrap_or_else(|| view(fleet, &row, TerminalState::Offline {}))
        })
        .collect()
}

fn same_terminal(old: &TerminalRow, new: &TerminalRow) -> bool {
    old.id == new.id && old.state == new.state && old.code == new.code
}

async fn load_all(
    app: &AppHandle,
    fleet: &Arc<Fleet>,
    held: &MachineLists,
    now: bool,
) -> Result<Vec<TerminalRow>> {
    let f = fleet.clone();
    let remote = if now {
        held.terminals
            .read_now(app, async move { remote(&f).await }, same_terminal)
            .await
    } else {
        held.terminals
            .refreshed(app, async move { remote(&f).await }, same_terminal)
    };
    let mut rows = local(fleet).await?;
    rows.extend(remote_now(fleet, &remote));
    Ok(rows)
}

/// Every terminal on every machine, each machine asked now: what the terminals view pushes.
pub(crate) async fn all_now(
    app: &AppHandle,
    fleet: &Arc<Fleet>,
    held: &MachineLists,
) -> Result<Vec<TerminalRow>> {
    load_all(app, fleet, held, true).await
}

#[tauri::command]
pub async fn terminals_list(
    app: AppHandle,
    fleet: Machines<'_>,
    held: State<'_, MachineLists>,
    project: String,
) -> Result<Option<Vec<TerminalRow>>> {
    let rows = load_all(&app, &fleet, &held, false).await?;
    Ok(Some(
        rows.into_iter().filter(|t| t.project == project).collect(),
    ))
}

#[tauri::command]
pub async fn terminals_all(
    app: AppHandle,
    fleet: Machines<'_>,
    held: State<'_, MachineLists>,
) -> Result<Option<Vec<TerminalRow>>> {
    Ok(Some(load_all(&app, &fleet, &held, false).await?))
}

/// The terminals owned by coding agent session `session_id`, checked against
/// their machines.
#[tauri::command]
pub async fn terminals_for_session(
    fleet: Machines<'_>,
    session_id: String,
) -> Result<Option<Vec<TerminalRow>>> {
    let session_id = session_id.trim();
    if session_id.is_empty() {
        return Ok(Some(Vec::new()));
    }

    let matching: Vec<Row> = rows(&fleet)
        .into_iter()
        .filter(|row| {
            row.record.session_id.as_deref() == Some(session_id)
                && !fleet.node_ops().is_closing_terminal(row.id)
        })
        .collect();
    if matching.is_empty() {
        return Ok(Some(Vec::new()));
    }

    Ok(Some(with_states(&fleet, matching).await?))
}

/// Links terminal `id` to coding agent session `session_id`, such as when a
/// project draft starts its session with a terminal tab already open.
#[tauri::command]
pub async fn terminal_bind_session(
    fleet: Machines<'_>,
    id: Uuid,
    session_id: String,
) -> Result<()> {
    let session_id = field("session", &session_id)?.to_owned();
    let Some(mut row) = find(&fleet, id) else {
        return Ok(());
    };
    if row.record.session_id.as_deref() == Some(session_id.as_str()) {
        return Ok(());
    }
    row.record.session_id = Some(session_id);
    save(&fleet, &row).await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewShell {
    project: String,
    machine_id: String,
    name: String,
    command: String,
    cwd: String,
    cols: u32,
    rows: u32,
    #[serde(default)]
    session_id: Option<String>,
}

#[tauri::command]
pub async fn terminal_open(fleet: Machines<'_>, terminal: NewShell) -> Result<Option<TerminalRow>> {
    fleet.machine(&terminal.machine_id)?;
    let command = match terminal.command.trim() {
        "" => None,
        command => Some(field("command", command)?),
    };
    let project = optional("project", &terminal.project)?;
    let session_id = match terminal.session_id.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(id) => Some(field("session", id)?.to_owned()),
    };
    let name = match terminal.name.trim() {
        "" => command.unwrap_or("shell").to_owned(),
        name => field("name", name)?.to_owned(),
    };
    let machine = fleet.member(&terminal.machine_id).ok_or_else(not_found)?;
    let machine_name = fleet.name_of(machine);
    let client = fleet.client(machine).await?;
    let cwd = Some(optional("folder", &terminal.cwd)?)
        .filter(|cwd| !cwd.is_empty())
        .map(str::to_owned);
    let task = terminals::open(
        &client,
        command.map(str::to_owned),
        cwd.clone(),
        Size::clamped(terminal.cols, terminal.rows),
    )
    .await
    .map_err(|e| DesktopError::BadRequest(format!("{machine_name}: {e:#}")))?;
    let row = Row {
        id: Uuid::new_v4(),
        record: TerminalRecord {
            project: project.to_owned(),
            machine,
            task: task.id.0,
            pty: true,
            name,
            command: task.command,
            cwd: cwd.unwrap_or_else(|| HOME.to_owned()),
            started_at: epoch_ms(SystemTime::now()),
            session_id,
        },
    };
    if let Err(e) = save(&fleet, &row).await {
        if let Err(stop) = terminals::stop(&client, &row.kept()).await {
            log::warn!("an unsaved terminal was not stopped: {stop:#}");
        }
        return Err(e);
    }
    Ok(Some(view(&fleet, &row, TerminalState::Running {})))
}

async fn get(fleet: &Fleet, id: Uuid) -> Result<OutputView> {
    let row = find(fleet, id).ok_or_else(not_found)?;
    let offline = |fleet: &Fleet, row: &Row| bare(view(fleet, row, TerminalState::Offline {}));
    let Some(machine) = fleet.member(&row.record.machine.to_string()) else {
        return Ok(offline(fleet, &row));
    };

    if row.record.pty
        && let Some(tasks) = fleet.projections().terminal_pushes.get(machine)
    {
        let state = state_of(&row.kept(), &tasks);
        if !terminals::ended_for_good(&row.kept(), &state) {
            return Ok(bare(view(fleet, &row, state)));
        }
    }

    let Ok(Ok(client)) = timeout(MACHINE_LIMIT, fleet.client(machine)).await else {
        return Ok(offline(fleet, &row));
    };

    if row.record.pty {
        let state = match timeout(MACHINE_LIMIT, terminals::list_ptys_fresh(&client)).await {
            Ok(Ok(tasks)) => state_of(&row.kept(), &tasks),
            _ => TerminalState::Offline {},
        };
        return Ok(bare(view(fleet, &row, state)));
    }

    let Ok(status) = timeout(
        MACHINE_LIMIT,
        Tasks(&client).ask(&TaskRequest::Status {
            id: TaskId(row.record.task),
        }),
    )
    .await
    else {
        return Ok(offline(fleet, &row));
    };
    Ok(match status {
        Ok(TaskReply::Status {
            task,
            lines,
            earlier,
        }) if task.command == row.record.command => OutputView {
            terminal: view(fleet, &row, terminals::state(task.state)),
            lines,
            earlier,
        },
        Ok(_) => bare(view(fleet, &row, TerminalState::Gone {})),
        Err(e) => {
            return Err(DesktopError::BadRequest(format!(
                "{}: {e:#}",
                fleet.name_of(machine)
            )));
        }
    })
}

fn pushed(fleet: &Fleet, id: Uuid, value: &Value) -> Result<OutputView> {
    let row = find(fleet, id).ok_or_else(not_found)?;
    Ok(match value {
        Value::Terminals(PtyReply::Terminals { terminals }) => {
            bare(view(fleet, &row, state_of(&row.kept(), terminals)))
        }
        Value::Process(TaskReply::Status {
            task,
            lines,
            earlier,
        }) if task.command == row.record.command => OutputView {
            terminal: view(fleet, &row, terminals::state(task.state)),
            lines: lines.clone(),
            earlier: *earlier,
        },
        Value::Missing | Value::Terminals(_) | Value::Process(_) => {
            bare(view(fleet, &row, TerminalState::Gone {}))
        }
        _ => {
            return Err(DesktopError::BadRequest(
                "a node pushed another value than a terminal's screen".into(),
            ));
        }
    })
}

#[cfg(test)]
pub(crate) async fn close(fleet: &Arc<Fleet>, id: Uuid) -> Result<()> {
    close_with(None, fleet, id).await
}

async fn close_with(app: Option<App>, fleet: &Arc<Fleet>, id: Uuid) -> Result<()> {
    let Some(row) = find(fleet, id) else {
        return Ok(());
    };
    let Some(machine) = fleet.member(&row.record.machine.to_string()) else {
        return forget(fleet, id).await;
    };
    fleet
        .node_ops()
        .submit(
            app,
            fleet.clone(),
            machine,
            JobKind::TerminalStop {
                id,
                task: row.record.task,
                pty: row.record.pty,
                command: row.record.command,
            },
            FAST_JOB_WAIT,
        )
        .await?;
    Ok(())
}

#[allow(clippy::large_enum_variant)]
pub(crate) enum Opened {
    Live { tx: LinkTx, rx: LinkRx },
    Over(TerminalEvent),
}

pub(crate) async fn attach(
    fleet: &Fleet,
    id: Uuid,
    from: u64,
    cols: u32,
    rows: u32,
) -> Result<Opened> {
    let Some(row) = find(fleet, id) else {
        return Ok(Opened::Over(TerminalEvent::Ended {
            state: TerminalState::Gone {},
        }));
    };
    if !row.record.pty {
        return Ok(Opened::Over(TerminalEvent::ViewOnly {}));
    }
    let ended = |state| Ok(Opened::Over(TerminalEvent::Ended { state }));
    let Some(machine) = fleet.member(&row.record.machine.to_string()) else {
        return ended(TerminalState::Offline {});
    };
    let Ok(Ok(client)) = timeout(MACHINE_LIMIT, fleet.client(machine)).await else {
        return ended(TerminalState::Offline {});
    };
    let Ok(Ok(listed)) = timeout(MACHINE_LIMIT, terminals::list_ptys_fresh(&client)).await else {
        return ended(TerminalState::Offline {});
    };
    let now = state_of(&row.kept(), &listed);
    if now == (TerminalState::Gone {}) {
        return ended(now);
    }
    let size = Size::clamped(cols, rows);
    let (tx, rx) = timeout(
        MACHINE_LIMIT,
        terminals::attach(&client, TaskId(row.record.task), from, size),
    )
    .await
    .map_err(|_| {
        DesktopError::TimedOut(format!(
            "{} did not answer in time.",
            fleet.name_of(machine)
        ))
    })?
    .map_err(|e| DesktopError::BadRequest(format!("{}: {e:#}", fleet.name_of(machine))))?;
    Ok(Opened::Live { tx, rx })
}

pub(crate) fn output_pushed(app: &AppHandle, machine: EndpointId, topic: &Topic, value: &Value) {
    let Some(task) = topic.key().and_then(|key| key.parse::<u32>().ok()) else {
        return;
    };
    let pty = topic.name() == "terminal-output";
    let fleet = app.state::<Arc<Fleet>>();
    let followed = app
        .state::<App>()
        .state::<WindowOutbox>()
        .terminals_followed();

    for place in terminal_rows::places(&fleet) {
        if place.machine == machine
            && place.task == task
            && place.pty == pty
            && followed.contains(&place.id)
        {
            publish_output(app, &fleet, place.id, pushed(&fleet, place.id, value));
        }
    }
}

static REREADS: LazyLock<Mutex<HashMap<(EndpointId, bool), bool>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn list_changed(app: &AppHandle, machine: EndpointId, topic: &Topic) {
    let fleet = app.state::<Arc<Fleet>>();
    if !terminal_rows::old_node(&fleet, machine) {
        return;
    }
    let pty = topic.name() == "terminals";
    let key = (machine, pty);
    {
        let mut running = lock(&REREADS);
        if let Some(again) = running.get_mut(&key) {
            *again = true;
            return;
        }
        running.insert(key, false);
    }
    let app = app.clone();

    tauri::async_runtime::spawn(async move {
        loop {
            let fleet = app.state::<Arc<Fleet>>();
            let followed = app
                .state::<App>()
                .state::<WindowOutbox>()
                .terminals_followed();

            for place in terminal_rows::places(&fleet) {
                if place.machine == machine && place.pty == pty && followed.contains(&place.id) {
                    let output = get(&fleet, place.id).await;
                    publish_output(&app, &fleet, place.id, output);
                }
            }
            let mut running = lock(&REREADS);
            if running.insert(key, false) != Some(true) {
                running.remove(&key);
                return;
            }
        }
    });
}

fn publish_output(app: &AppHandle, fleet: &Arc<Fleet>, id: Uuid, output: Result<OutputView>) {
    let args = serde_json::json!({ "id": id });
    let view = match output {
        Ok(output) => crate::fleet::view_signal::View::new("terminal_output", args, output),
        Err(error) => Some(crate::fleet::view_signal::View::failed(
            "terminal_output",
            args,
            &error.to_string(),
        )),
    };
    app.state::<App>().state::<WindowOutbox>().publish_views(
        fleet.id(),
        Topic::keyed("terminal-output", id.to_string()),
        serde_json::json!({ "views": view.into_iter().collect::<Vec<_>>() }),
    );
}

#[tauri::command]
pub async fn terminal_output(fleet: Machines<'_>, id: Uuid) -> Result<OutputView> {
    get(&fleet, id).await
}

#[tauri::command]
pub async fn terminal_close(
    app: AppHandle,
    fleet: Machines<'_>,
    held: State<'_, MachineLists>,
    id: Uuid,
) -> Result<()> {
    close_with(Some(app.state::<App>().inner().clone()), &fleet, id).await?;
    held.terminals.replace(Vec::new(), |t| t.id == id);
    crate::fleet::view_signal::poke_home(&app.state::<App>());
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TermEvent {
    Attached,
    #[serde(skip)]
    Output {
        at: u64,
        data: Vec<u8>,
    },
    Ended {
        state: &'static str,
        code: Option<i32>,
    },
    ViewOnly,
}

impl TermEvent {
    pub fn body(self) -> Result<InvokeResponseBody> {
        if let Self::Output { at, data } = self {
            let mut bytes = Vec::with_capacity(8 + data.len());
            bytes.extend_from_slice(&at.to_le_bytes());
            bytes.extend_from_slice(&data);
            return Ok(InvokeResponseBody::Raw(bytes));
        }
        let json = serde_json::to_string(&self).map_err(anyhow::Error::from)?;
        Ok(InvokeResponseBody::Json(json))
    }
}

#[derive(Default)]
struct OutputBatch {
    at: u64,
    data: Vec<u8>,
    due: Option<Instant>,
    sent: Option<Instant>,
}

impl OutputBatch {
    fn add(&mut self, at: u64, data: &[u8], now: Instant) -> Vec<TermEvent> {
        let mut out = Vec::new();
        if !self.data.is_empty() && self.at + self.data.len() as u64 != at {
            out.extend(self.take(now));
        }
        if self.data.is_empty() {
            self.at = at;
        }
        self.data.extend_from_slice(data);
        let quiet = self
            .sent
            .is_none_or(|sent| now.duration_since(sent) >= BATCH_WAIT);

        if self.data.len() >= BATCH_BYTES || (quiet && self.due.is_none()) {
            out.extend(self.take(now));
        } else if self.due.is_none() {
            self.due = Some(now + BATCH_WAIT);
        }
        out
    }

    fn due(&self) -> Option<Instant> {
        self.due
    }

    fn take(&mut self, now: Instant) -> Option<TermEvent> {
        self.due = None;
        if self.data.is_empty() {
            return None;
        }
        self.sent = Some(now);
        Some(TermEvent::Output {
            at: self.at,
            data: std::mem::take(&mut self.data),
        })
    }

    fn send(&mut self, on_event: &Channel<InvokeResponseBody>, event: TerminalEvent) -> Result<()> {
        let now = Instant::now();
        let events = match event {
            TerminalEvent::Output { at, data } => self.add(at, &data, now),
            other => self
                .take(now)
                .into_iter()
                .chain([TermEvent::from(other)])
                .collect(),
        };
        for event in events {
            on_event.send(event.body()?).map_err(crate::host::failed)?;
        }
        Ok(())
    }

    fn flush(&mut self, on_event: &Channel<InvokeResponseBody>) -> Result<()> {
        if let Some(event) = self.take(Instant::now()) {
            on_event.send(event.body()?).map_err(crate::host::failed)?;
        }
        Ok(())
    }
}

async fn batch_due(batch: &OutputBatch) {
    match batch.due() {
        Some(due) => tokio::time::sleep_until(due).await,
        None => std::future::pending().await,
    }
}

impl From<TerminalEvent> for TermEvent {
    fn from(event: TerminalEvent) -> Self {
        match event {
            TerminalEvent::Output { at, data } => Self::Output {
                at,
                data: data.into_vec(),
            },
            TerminalEvent::Ended { state } => Self::Ended {
                code: match state {
                    TerminalState::Exited { code } => code,
                    _ => None,
                },
                state: state.into(),
            },
            TerminalEvent::ViewOnly {} => Self::ViewOnly,
        }
    }
}

pub(crate) type Attached = Registry<Viewer, mpsc::Sender<TerminalInput>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Viewer {
    terminal: Uuid,
    view: Uuid,
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn terminal_attach(
    window: WebviewWindow,
    fleet: Machines<'_>,
    attached: State<'_, Attached>,
    id: Uuid,
    view: Uuid,
    from: u64,
    cols: u32,
    rows: u32,
    on_event: Channel<InvokeResponseBody>,
) -> Result<()> {
    let (tx, mut rx) = match attach(&fleet, id, from, cols, rows).await? {
        Opened::Live { tx, rx } => (tx, rx),
        Opened::Over(event) => {
            on_event
                .send(TermEvent::from(event).body()?)
                .map_err(crate::host::failed)?;
            return Ok(());
        }
    };
    let (input_tx, input) = mpsc::channel(INPUT_QUEUE);
    let viewer = Viewer { terminal: id, view };
    let serial = attached.follow(viewer, window.label(), input_tx);
    let _unfollow = Unfollow {
        registry: &attached,
        key: viewer,
        serial,
    };

    if window
        .app_handle()
        .get_webview_window(window.label())
        .is_none()
    {
        return Ok(());
    }

    on_event
        .send(TermEvent::Attached.body()?)
        .map_err(crate::host::failed)?;
    let ended = |state| TerminalEvent::Ended { state };
    let mut batch = OutputBatch::default();
    let writes = send_pty_inputs(tx, input);
    tokio::pin!(writes);

    loop {
        tokio::select! {
            () = batch_due(&batch) => batch.flush(&on_event)?,
            heard_from_node = rx.recv::<PtyReply>() => match heard_from_node {
                Ok(Some(reply)) => match heard(reply) {
                    Heard::Show(event) => batch.send(&on_event, event)?,
                    Heard::End(state) => {
                        batch.send(&on_event, ended(state))?;
                        return Ok(());
                    }
                    Heard::Ignore => {}
                },
                Ok(None) | Err(_) => {
                    batch.send(&on_event, ended(TerminalState::Offline {}))?;
                    return Ok(());
                }
            },
            sent = &mut writes => {
                if !sent {
                    batch.send(&on_event, ended(TerminalState::Offline {}))?;
                }
                return Ok(());
            }
        }
    }
}

fn coalesce_pty_inputs(burst: impl IntoIterator<Item = TerminalInput>) -> Vec<PtyRequest> {
    let mut out = Vec::new();
    let mut pending_resize: Option<Size> = None;

    for item in burst {
        match item {
            TerminalInput::Resize { cols, rows } => {
                pending_resize = Some(Size::clamped(cols, rows));
            }
            TerminalInput::Keys { data } => {
                if let Some(size) = pending_resize.take() {
                    out.push(PtyRequest::Resize { size });
                }
                out.push(PtyRequest::Input { data });
            }
        }
    }
    if let Some(size) = pending_resize {
        out.push(PtyRequest::Resize { size });
    }
    out
}

async fn send_pty_inputs(mut tx: LinkTx, mut input: mpsc::Receiver<TerminalInput>) -> bool {
    while let Some(first) = input.recv().await {
        let mut burst = vec![first];
        while let Ok(more) = input.try_recv() {
            burst.push(more);
        }
        for request in coalesce_pty_inputs(burst) {
            match timeout(WRITE_LIMIT, tx.send(&request)).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) | Err(_) => return false,
            }
        }
    }
    true
}

#[tauri::command]
pub async fn terminal_input(
    attached: State<'_, Attached>,
    id: Uuid,
    view: Uuid,
    data: String,
) -> Result<()> {
    let input = attached.get(&Viewer { terminal: id, view }, "terminal")?;
    for piece in keys(data.as_bytes()) {
        match timeout(INPUT_WAIT, input.send(piece)).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) => {
                return Err(DesktopError::BadRequest(
                    "The terminal is no longer attached.".into(),
                ));
            }
            Err(_) => {
                return Err(DesktopError::TimedOut(
                    "The terminal connection is congested.".into(),
                ));
            }
        }
    }
    Ok(())
}

fn keys(data: &[u8]) -> Vec<TerminalInput> {
    data.chunks(MAX_TERMINAL_INPUT)
        .map(|piece| TerminalInput::Keys {
            data: ByteBuf::from(piece.to_vec()),
        })
        .collect()
}

static OVERFLOW_RESIZE: LazyLock<Mutex<HashMap<Viewer, (u32, u32)>>> =
    LazyLock::new(Mutex::default);

#[tauri::command]
pub async fn terminal_resize(
    attached: State<'_, Attached>,
    id: Uuid,
    view: Uuid,
    cols: u32,
    rows: u32,
) -> Result<()> {
    let viewer = Viewer { terminal: id, view };
    let input = attached.get(&viewer, "terminal")?;
    let mut overflow = lock(&OVERFLOW_RESIZE);

    match input.try_send(TerminalInput::Resize { cols, rows }) {
        Ok(()) => {
            overflow.remove(&viewer);
            Ok(())
        }
        Err(mpsc::error::TrySendError::Full(_)) => {
            let start_drainer = overflow.insert(viewer, (cols, rows)).is_none();
            drop(overflow);

            if start_drainer {
                tauri::async_runtime::spawn(async move {
                    loop {
                        let Ok(permit) = input.reserve().await else {
                            lock(&OVERFLOW_RESIZE).remove(&viewer);
                            return;
                        };
                        let mut overflow = lock(&OVERFLOW_RESIZE);
                        let Some((cols, rows)) = overflow.remove(&viewer) else {
                            return;
                        };
                        permit.send(TerminalInput::Resize { cols, rows });
                    }
                });
            }
            Ok(())
        }
        Err(mpsc::error::TrySendError::Closed(_)) => Err(DesktopError::BadRequest(
            "The terminal is no longer attached.".into(),
        )),
    }
}

#[tauri::command]
pub fn terminal_detach(attached: State<'_, Attached>, id: Uuid, view: Uuid) {
    attached.detach(&Viewer { terminal: id, view });
}

#[cfg(test)]
#[path = "../tests/machines_terminals.rs"]
mod tests;
