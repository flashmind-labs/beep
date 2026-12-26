use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use boa_engine::{
    Context, JsData, JsError, JsNativeError, JsObject, JsResult, JsValue, NativeFunction, Source,
    builtins::promise::PromiseState,
    context::HostHooks,
    job::{FutureJob, JobQueue, NativeJob},
    js_string,
    object::FunctionObjectBuilder,
};
use boa_gc::{Finalize, Trace};
use cpu_time::ThreadTime;
use log::Level;
use thiserror::Error;

use crate::asset::{Asset, Assets, ImageError};
use crate::console::Console;
use crate::event::UiEvent;
use crate::ident::{Permission, PluginId, Slot};
use crate::instance::Instance;
use crate::lock::locked;
use crate::manifest::{Manifest, ManifestError};
use crate::meter::{BUDGET, Meter};
use crate::net::{FetchReply, NetClient};
use crate::source::Imports;
use crate::store::{DATA_DIR, Store};
use crate::tool::{ToolCall, Tools};
use crate::topic::{Delivery, Subscriptions, Topic};
use crate::ui::{
    MAX_FRAMES, Motion, Node, Placement, RawNode, RawPlace, RawPlacement, RawRepeat, RawStep,
    Repeat, SpriteError, Step, check_motions,
};

const PRELUDE: &str = include_str!("prelude.js");

const MAX_BUFFER_BYTES: usize = 16 * 1024 * 1024;
const MAX_PENDING_JOBS: usize = 4096;
const CPU_BUDGET: Duration = Duration::from_millis(50);
const MAX_TIMERS: usize = 64;
const MIN_TIMER_MS: f64 = 16.0;
const MAX_TIMER_MS: f64 = 86_400_000.0;
/// Rendered placements, over all instances.
const MAX_ENTRIES: usize = 2000;
/// Nodes in one placement.
const MAX_NODES: usize = 64;
/// One placement, as JSON.
const MAX_RENDER_BYTES: usize = 64 * 1024;
/// All placements of one render, as JSON.
const MAX_TOTAL_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Error)]
pub(crate) enum SandboxError {
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    #[error("cannot read {}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("script error: {0}")]
    Script(String),
    #[error("placed {0} nodes, the limit is {MAX_NODES}")]
    TooManyNodes(usize),
    #[error("rendered {0} placements, the limit is {MAX_ENTRIES}")]
    TooManyPlacements(usize),
    #[error("rendered {0} bytes, the limit is {MAX_RENDER_BYTES} for one placement")]
    TooLarge(usize),
    #[error("rendered {0} bytes in all, the limit is {MAX_TOTAL_BYTES}")]
    TooLargeInAll(usize),
    #[error("placed something without the ui.add permission")]
    MayNotPlace,
    #[error("the {0} slot takes no buttons, toggles or inputs")]
    NotInteractive(Slot),
    #[error("invalid tree: {0}")]
    Tree(#[from] serde_json::Error),
    #[error("image {src:?}: {reason}")]
    Image { src: String, reason: ImageError },
    #[error("invalid sprite: {0}")]
    Sprite(#[from] SpriteError),
    #[error("tools declared in the manifest but never registered with beep.tool: {0}")]
    Unregistered(String),
    #[error("used {used_ms} ms of CPU time in the last minute, the budget is {budget_ms} ms")]
    OverBudget { used_ms: u64, budget_ms: u64 },
}

/// One plugin in its own Boa runtime. It has no threads or clocks of its
/// own: the caller passes the current time to `load` and `fire_due`.
pub(crate) struct Sandbox {
    api: JsObject,
    context: Context,
    id: PluginId,
    /// Whether the manifest has `ui.add`. Checked here too, because a script can
    /// replace the built-ins the prelude's own check relies on.
    can_place: bool,
    timers: Arc<Mutex<Timers>>,
    subscriptions: Arc<Mutex<Subscriptions>>,
    tools: Arc<Mutex<Tools>>,
    jobs: Rc<Jobs>,
    meter: Meter,
    images: Resolver,
    /// The images the last render used.
    shown_assets: Vec<Asset>,
    store: Arc<Mutex<Store>>,
}

impl From<JsError> for SandboxError {
    fn from(error: JsError) -> Self {
        Self::Script(error.to_string())
    }
}

struct Hooks;
impl HostHooks for Hooks {
    fn max_buffer_size(&self, _: &mut Context) -> u64 {
        MAX_BUFFER_BYTES as u64
    }
}

#[derive(Default)]
struct Jobs {
    pending: RefCell<VecDeque<NativeJob>>,
    failed: Cell<bool>,
}

impl JobQueue for Jobs {
    fn enqueue_promise_job(&self, job: NativeJob, _: &mut Context) {
        let mut queue = self.pending.borrow_mut();
        if queue.len() >= MAX_PENDING_JOBS {
            self.failed.set(true)
        } else {
            queue.push_back(job)
        }
    }

    fn enqueue_future_job(&self, _: FutureJob, _: &mut Context) {
        self.failed.set(true)
    }

    fn run_jobs(&self, ctx: &mut Context) {
        let cpu = Cpu::start();
        while let Some(job) = {
            let mut queue = self.pending.borrow_mut();
            queue.pop_front()
        } {
            if self.failed.get()
                || cpu.elapsed().is_none_or(|t| t > CPU_BUDGET)
                || job.call(ctx).is_err()
            {
                self.failed.set(true);
                self.pending.borrow_mut().clear();
                break;
            }
        }
    }
}

struct Timers {
    now: Instant,
    pending: Vec<(u32, Instant)>,
}

/// CPU time the calling thread has used since `start`. A plugin waiting for a
/// busy machine is not charged for the wait.
struct Cpu(Option<ThreadTime>);

impl Cpu {
    fn start() -> Self {
        Self(ThreadTime::try_now().ok())
    }

    /// `None` when the thread's clock cannot be read.
    fn elapsed(&self) -> Option<Duration> {
        self.0.as_ref().map(ThreadTime::elapsed)
    }

    /// Time to record, zero when the clock cannot be read.
    fn spent(&self) -> Duration {
        self.elapsed().unwrap_or_default()
    }
}

impl Sandbox {
    /// Reads the plugin folder and runs its compiled JavaScript entry.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn load(dir: &Path, now: Instant) -> Result<Self, SandboxError> {
        Self::load_with_net(dir, now, Arc::new(|_| {}))
    }

    /// Reads the plugin folder, wiring `beep.fetch` replies to `deliver`.
    pub(crate) fn load_with_net(
        dir: &Path,
        now: Instant,
        deliver: Arc<dyn Fn(FetchReply) + Send + Sync>,
    ) -> Result<Self, SandboxError> {
        let mut meter = Meter::new(BUDGET);
        let manifest = Manifest::read(dir)?;
        let root = dir.canonicalize().map_err(|source| SandboxError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        let imports = Rc::new(Imports::new(root.clone()));
        let jobs = Rc::new(Jobs::default());
        let mut context = Context::builder()
            .module_loader(imports.clone())
            .host_hooks(&Hooks)
            .job_queue(jobs.clone())
            .build()?;
        let limits = context.runtime_limits_mut();
        limits.set_loop_iteration_limit(20_000);
        limits.set_recursion_limit(128);
        limits.set_stack_size_limit(4096);
        let timers = Arc::new(Mutex::new(Timers {
            now,
            pending: Vec::new(),
        }));

        let subscriptions = Arc::new(Mutex::new(Subscriptions::new(&manifest.permissions)));

        let data = root.parent().unwrap_or(&root).join(DATA_DIR);
        let store = Arc::new(Mutex::new(Store::load(
            manifest.id.clone(),
            data.join(format!("{}.json", manifest.id)),
        )));
        let console = Arc::new(Mutex::new(Console::new(manifest.id.clone())));
        let tools = Arc::new(Mutex::new(Tools::new(&manifest.tools)));
        let allowed_net = if manifest.allows(Permission::Net) {
            manifest.net.clone()
        } else {
            Vec::new()
        };
        let net = Arc::new(NetClient::new(allowed_net, deliver));

        let can_place = manifest.allows(Permission::UiAdd);
        let entry = format!("./{}", manifest.entry.to_string_lossy().replace('\\', "/"));
        context.insert_data(Bindings {
            timers: timers.clone(),
            subscriptions: subscriptions.clone(),
            store: store.clone(),
            console,
            tools: tools.clone(),
            net,
        });
        let api = run_script(&mut context, &jobs, &mut meter, |ctx| {
            let native = JsObject::with_null_proto();
            for method in ["log", "get", "set", "remove", "tool", "settle", "fetch"] {
                native.set(js_string!(method), binding(ctx, method), true, ctx)?;
            }
            native.set(js_string!("tools_available"), true, true, ctx)?;
            let factory = ctx.eval(Source::from_bytes(PRELUDE))?;
            let args = [
                binding(ctx, "schedule"),
                can_place.into(),
                binding(ctx, "listen"),
                binding(ctx, "unlisten"),
                binding(ctx, "check_place"),
                native.into(),
            ];
            let api = call(factory, &args, ctx)?
                .as_object()
                .cloned()
                .ok_or_else(|| SandboxError::Script("invalid plugin API".into()))?;
            let imported = imports.load("", &entry, ctx)?.load_link_evaluate(ctx);
            ctx.run_jobs();
            match imported.state() {
                PromiseState::Fulfilled(_) => Ok(api),
                PromiseState::Rejected(reason) => Err(SandboxError::Script(
                    reason.to_string(ctx)?.to_std_string_escaped(),
                )),
                PromiseState::Pending => {
                    Err(SandboxError::Script("module did not finish loading".into()))
                }
            }
        })?;
        if let Some(missing) = locked(&tools).unregistered() {
            return Err(SandboxError::Unregistered(missing));
        }

        Ok(Self {
            api,
            context,
            jobs,
            id: manifest.id,
            can_place,
            timers,
            subscriptions,
            tools,

            meter,
            images: Resolver::new(Assets::new(root)),
            shown_assets: Vec::new(),
            store,
        })
    }

    /// When the earliest pending timer is due, or a tool call's time runs out,
    /// or the store's changes are.
    pub(crate) fn next_timer(&self) -> Option<Instant> {
        let timer = locked(&self.timers)
            .pending
            .iter()
            .map(|(_, due)| *due)
            .min();

        [
            timer,
            locked(&self.tools).next_due(),
            locked(&self.store).due(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Runs every timer due at `now`, in due order, and writes the store if its
    /// changes are due. Timers they set land after `now`.
    pub(crate) fn fire_due(&mut self, now: Instant) -> Result<(), SandboxError> {
        locked(&self.store).flush_due(now);
        locked(&self.tools).expire(now);

        let due = {
            let mut timers = locked(&self.timers);
            timers.now = now;

            let mut due: Vec<(u32, Instant)> = timers
                .pending
                .iter()
                .filter(|(_, at)| *at <= now)
                .copied()
                .collect();
            timers.pending.retain(|(_, at)| *at > now);
            due.sort_by_key(|(id, at)| (*at, *id));
            due
        };

        for (id, _) in due {
            self.enter("fire", &[id.into()])?;
        }

        Ok(())
    }

    /// Runs a tool's handler. A value or a settled promise answers the call at
    /// once; a pending promise answers when it settles, or times out.
    pub(crate) fn call_tool(&mut self, call: ToolCall, now: Instant) -> Result<(), SandboxError> {
        let name = call.name.to_string();
        let input = call.input.clone();
        let id = locked(&self.tools).start(call, now);

        self.enter("tool", &[id.into(), js(&name), js(&input)])
            .map(|_| ())
    }

    /// Settles a pending `beep.fetch` promise and drains any resulting microtasks.
    pub(crate) fn settle_fetch(&mut self, reply: FetchReply) -> Result<(), SandboxError> {
        let (ok, payload) = match reply.result {
            Ok(response) => (true, serde_json::to_string(&response)?),
            Err(error) => (false, error),
        };

        self.enter("settleFetch", &[reply.id.into(), ok.into(), js(&payload)])
            .map(|_| ())
    }

    /// Hands an update to the callbacks subscribed to its topic.
    pub(crate) fn deliver(&mut self, delivery: &Delivery) -> Result<(), SandboxError> {
        self.enter("emit", &[js(delivery.json())]).map(|_| ())
    }

    /// The distinct topics the plugin follows, once after each change.
    pub(crate) fn take_wanted(&mut self) -> Option<Vec<Topic>> {
        locked(&self.subscriptions).take_changed()
    }

    /// Tells the plugin which instances of its slots are on the page. They name
    /// sessions, so a plugin that may not place anything never gets them.
    pub(crate) fn set_instances(&mut self, instances: &[Instance]) -> Result<(), SandboxError> {
        if !self.can_place {
            return Ok(());
        }

        let json = serde_json::to_string(instances)?;

        self.enter("instances", &[js(&json)]).map(|_| ())
    }

    /// Runs the callback an event names. A callback from an older render, or one
    /// that takes another kind of value, is ignored.
    pub(crate) fn handle(&mut self, event: &UiEvent) -> Result<(), SandboxError> {
        let id = Into::<f64>::into(event.id);
        let argument = event.action.argument();

        self.enter("invoke", &[id.into(), js(&argument)])?;

        Ok(())
    }

    /// The placements to show, or `None` when nothing changed since the last call.
    pub(crate) fn render(&mut self) -> Result<Option<Vec<Placement>>, SandboxError> {
        let entries = self.enter("render", &[])?;
        if entries.is_null() {
            return Ok(None);
        };

        let entries: Vec<String> = entries.try_js_into(&mut self.context)?;
        if !self.can_place && !entries.is_empty() {
            return Err(SandboxError::MayNotPlace);
        }
        if entries.len() > MAX_ENTRIES {
            return Err(SandboxError::TooManyPlacements(entries.len()));
        }
        let total: usize = entries.iter().map(String::len).sum();
        if total > MAX_TOTAL_BYTES {
            return Err(SandboxError::TooLargeInAll(total));
        }

        let mut placements = Vec::with_capacity(entries.len());
        let mut used = Used::default();
        for json in &entries {
            if json.len() > MAX_RENDER_BYTES {
                return Err(SandboxError::TooLarge(json.len()));
            }

            let raw: RawPlacement = serde_json::from_str(json)?;
            let (slot, position, enter, leave) = raw.place.into_parts();
            used.nodes = 0;
            let node = self.images.resolve(raw.node, &mut used)?;
            if !slot.is_interactive() && node.is_interactive() {
                return Err(SandboxError::NotInteractive(slot));
            }

            placements.push(Placement {
                plugin: self.id.clone(),
                slot,
                instance: raw.instance,
                position,
                enter,
                leave,
                node,
            });
        }

        self.shown_assets = used.assets.into_values().collect();

        Ok(Some(placements))
    }

    /// The images the last render used, each once.
    pub(crate) fn assets(&self) -> &[Asset] {
        &self.shown_assets
    }

    /// Runs script code under the CPU budget, then drains promise jobs.
    fn enter(&mut self, method: &str, args: &[JsValue]) -> Result<JsValue, SandboxError> {
        run_script(&mut self.context, &self.jobs, &mut self.meter, |ctx| {
            let f = self.api.get(js_string!(method), ctx)?;
            Ok(call(f, args, ctx)?)
        })
    }
}

fn call(value: JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    value
        .as_callable()
        .ok_or_else(|| JsNativeError::typ().with_message("expected function"))?
        .call(&JsValue::undefined(), args, ctx)
}

fn run_script<R>(
    context: &mut Context,
    jobs: &Jobs,
    meter: &mut Meter,
    work: impl FnOnce(&mut Context) -> Result<R, SandboxError>,
) -> Result<R, SandboxError> {
    let started = Cpu::start();
    // Boa 0.20 panics when module evaluation tries to reject a promise
    // with an uncatchable runtime limit. Discard that sandbox on unwind.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let result = work(context)?;
        context.run_jobs();
        Ok(result)
    }))
    .unwrap_or_else(|_| Err(SandboxError::Script("plugin execution interrupted".into())));
    let now = Instant::now();
    meter.record(now, started.spent());
    if jobs.failed.get() {
        return Err(SandboxError::Script(
            "promise job failed or exceeded its budget".into(),
        ));
    }
    let used = meter.used(now);
    if used > meter.budget() {
        return Err(SandboxError::OverBudget {
            used_ms: u64::try_from(used.as_millis()).unwrap_or(u64::MAX),
            budget_ms: u64::try_from(meter.budget().as_millis()).unwrap_or(u64::MAX),
        });
    }
    result
}

// These host resources never contain Boa values.
#[derive(Trace, Finalize, JsData)]
#[boa_gc(unsafe_empty_trace)]
struct Bindings {
    timers: Arc<Mutex<Timers>>,
    subscriptions: Arc<Mutex<Subscriptions>>,
    store: Arc<Mutex<Store>>,
    tools: Arc<Mutex<Tools>>,
    console: Arc<Mutex<Console>>,
    net: Arc<NetClient>,
}

fn js(text: &str) -> JsValue {
    js_string!(text).into()
}

fn binding(ctx: &Context, method: &'static str) -> JsValue {
    let function = NativeFunction::from_copy_closure(move |_, args, ctx| {
        let host = ctx
            .get_data::<Bindings>()
            .ok_or_else(|| JsNativeError::typ().with_message("missing host"))?;
        let arg = |i: usize| {
            args.get(i)
                .ok_or_else(|| JsNativeError::typ().with_message("missing argument"))
        };
        let string = |i| {
            arg(i)?
                .as_string()
                .map(|s| s.to_std_string_escaped())
                .ok_or_else(|| JsNativeError::typ().with_message("expected string"))
        };
        let number = |i| {
            arg(i)?
                .as_number()
                .ok_or_else(|| JsNativeError::typ().with_message("expected number"))
        };
        let id = || number(0).map(|n| n as u32);
        match method {
            "log" => locked(&host.console).line(
                Instant::now(),
                string(0)?.parse().unwrap_or(Level::Info),
                &string(1)?,
            ),
            "get" => {
                return Ok(locked(&host.store)
                    .get(&string(0)?)
                    .map_or_else(JsValue::undefined, |s| js(&s)));
            }
            "set" => {
                return Ok(js(&locked(&host.store)
                    .set(&string(0)?, &string(1)?, Instant::now())
                    .err()
                    .map(|e| e.to_string())
                    .unwrap_or_default()));
            }
            "remove" => locked(&host.store).delete(&string(0)?, Instant::now()),
            "tool" => return Ok(js(&locked(&host.tools).register(&string(0)?))),
            "settle" => locked(&host.tools).settle(id()?, arg(1)?.to_boolean(), string(2)?),
            "fetch" => return Ok(js(&host.net.start(id()?, &string(1)?, &string(2)?))),
            "schedule" => return Ok(schedule(&mut locked(&host.timers), id()?, number(1)?).into()),
            "listen" => {
                return Ok(js(&locked(&host.subscriptions)
                    .add(id()?, &string(1)?)
                    .err()
                    .map(|e| e.to_string())
                    .unwrap_or_default()));
            }
            "unlisten" => locked(&host.subscriptions).remove(id()?),
            "check_place" => return Ok(js(&check_place(string(0)?))),
            _ => {
                return Err(JsNativeError::typ()
                    .with_message("unknown host function")
                    .into());
            }
        }
        Ok(JsValue::undefined())
    });
    FunctionObjectBuilder::new(ctx.realm(), function)
        .build()
        .into()
}

fn schedule(timers: &mut Timers, id: u32, ms: f64) -> bool {
    timers.pending.retain(|(pending, _)| *pending != id);
    if ms < 0.0 {
        return true;
    }
    if timers.pending.len() >= MAX_TIMERS {
        return false;
    }

    let ms = if ms.is_nan() { 0.0 } else { ms };
    let delay = Duration::from_millis(ms.clamp(MIN_TIMER_MS, MAX_TIMER_MS) as u64);
    let due = timers.now + delay;
    timers.pending.push((id, due));

    true
}

/// The native function behind `beep.place`: "" when the options are valid, else why not.
fn check_place(options: String) -> String {
    match serde_json::from_str::<RawPlace>(&options) {
        Ok(_) => String::new(),
        Err(error) => format!("invalid beep.place options: {error}"),
    }
}

impl Drop for Sandbox {
    /// Writes the store's changes when the plugin stops, reloads or fails.
    fn drop(&mut self) {
        locked(&self.store).flush();
    }
}

/// What a render has used so far: nodes, and the images they name.
#[derive(Default)]
struct Used {
    nodes: usize,
    assets: BTreeMap<crate::asset::AssetHash, Asset>,
}

/// Turns the raw tree a plugin drew into nodes, naming each image file by its hash.
struct Resolver {
    assets: Assets,
}

impl Resolver {
    fn new(assets: Assets) -> Self {
        Self { assets }
    }

    fn resolve(&mut self, raw: RawNode, used: &mut Used) -> Result<Node, SandboxError> {
        used.nodes += 1;
        if used.nodes > MAX_NODES {
            return Err(SandboxError::TooManyNodes(used.nodes));
        }

        Ok(match raw {
            RawNode::Image {
                asset: src,
                width,
                height,
                pixelated,
            } => Node::Image {
                asset: self.asset(&src, used)?.reference(),
                width,
                height,
                pixelated,
            },
            RawNode::Sprite {
                frames: (),
                rest,
                width,
                height,
                pixelated,
                motions,
                reactions,
                play,
            } => {
                check_motions(&motions, &reactions, play.as_ref())?;

                let mut paths = vec![rest.as_str()];
                let steps = motions
                    .iter()
                    .flat_map(|motion| &motion.steps)
                    .chain(reactions.values().flat_map(|reaction| &reaction.steps));
                for step in steps {
                    if !paths.contains(&step.frame.as_str()) {
                        paths.push(&step.frame);
                    }
                }
                if paths.len() > MAX_FRAMES {
                    return Err(SpriteError::TooManyFrames(paths.len()).into());
                }

                let mut frames = Vec::with_capacity(paths.len());
                for path in &paths {
                    frames.push(self.asset(path, used)?.reference());
                }
                // Every step's path is in `paths`, and there are at most `MAX_FRAMES`.
                let index = |path: &str| {
                    paths
                        .iter()
                        .position(|known| *known == path)
                        .and_then(|at| u16::try_from(at).ok())
                        .unwrap_or(0)
                };
                let steps = |steps: &[RawStep]| -> Vec<Step> {
                    steps
                        .iter()
                        .map(|step| Step {
                            frame: index(&step.frame),
                            ms: step.ms,
                        })
                        .collect()
                };
                let motions = motions
                    .iter()
                    .map(|motion| Motion {
                        steps: steps(&motion.steps),
                        repeat: match &motion.repeat {
                            RawRepeat::Loop => Repeat::Loop,
                            RawRepeat::Once => Repeat::Once,
                            RawRepeat::Every(range) => Repeat::Every {
                                min_ms: range.min,
                                max_ms: range.max,
                            },
                        },
                    })
                    .collect();
                let reactions = reactions
                    .iter()
                    .map(|(name, reaction)| (name.clone(), steps(&reaction.steps)))
                    .collect();

                Node::Sprite {
                    frames,
                    rest: 0,
                    width,
                    height,
                    pixelated,
                    motions,
                    reactions,
                    play,
                }
            }
            RawNode::Text { text, tone } => Node::Text { text, tone },
            RawNode::Row { gap, children } => Node::Row {
                gap,
                children: self.resolve_all(children, used)?,
            },
            RawNode::Button {
                label,
                children,
                on_press,
            } => Node::Button {
                label,
                children: self.resolve_all(children, used)?,
                on_press,
            },
            RawNode::Toggle {
                label,
                value,
                on_change,
            } => Node::Toggle {
                label,
                value,
                on_change,
            },
            RawNode::Input {
                label,
                value,
                placeholder,
                on_change,
                on_submit,
            } => Node::Input {
                label,
                value,
                placeholder,
                on_change,
                on_submit,
            },
            RawNode::OpenUi { source, on_action } => Node::OpenUi { source, on_action },
        })
    }

    fn resolve_all(
        &mut self,
        children: Vec<RawNode>,
        used: &mut Used,
    ) -> Result<Vec<Node>, SandboxError> {
        children
            .into_iter()
            .map(|child| self.resolve(child, used))
            .collect()
    }

    /// Loads an image, and counts it as used by this render.
    fn asset(&mut self, src: &str, used: &mut Used) -> Result<Asset, SandboxError> {
        let asset = self
            .assets
            .load(src)
            .map_err(|reason| SandboxError::Image {
                src: src.to_owned(),
                reason,
            })?;
        used.assets
            .entry(asset.hash().clone())
            .or_insert_with(|| asset.clone());

        Ok(asset)
    }
}

#[cfg(test)]
#[path = "tests/sandbox.rs"]
mod tests;
