//! `/mcp`: the Model Context Protocol over HTTP, without sessions. Each request proves its
//! assistant, and a tool runs only when that assistant may call it.

use super::{Access, Caller, store::Call, tools};
use crate::Web;
use axum::http::request::Parts;
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, Implementation,
        ListResourcesResult, ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams,
        ReadResourceResponse, ReadResourceResult, ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
    },
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::Arc;

/// The most text of one result.
const LONGEST_RESULT: usize = 64 * 1024;
const CUT: &str = "The result is cut at 64 KiB. For the rest, ask for less at a time: a \
    smaller last or limit, a narrower filter, before for older entries, or for a command \
    write to a file and print it in parts.";

/// What an assistant is told of the server, for one that knows nothing of Beep.
const INSTRUCTIONS: &str = "Beep runs coding agents on the owner's computers. A machine is one \
computer. A project is a code folder or repository, checked out on one or more machines. A \
session is one agent conversation on a machine, with an id, a status and messages.\n\
Start with list_machines, then list_projects (where each project is) and list_sessions.\n\
To have work done: start_agent {machine, project or cwd, harness, prompt} (harness_info \
lists a harness's models), then wait_for_session {machine, session}, then \
read_session_transcript {machine, session, assistant_only: true, last: 1} for the answer. \
send_to_agent with wait: true continues a session. To look at a project yourself: \
project_status, list_files, read_file, work_diff and git_history. You cannot answer an agent's permission \
question: ask the owner to answer it in Beep.\n\
This is Beep web, a server of the owner's: send_files sends files of that server, not of \
your computer. A wait ends after 50 s and its result says how to go on. A connection allowed \
to Read sees only the tools that read; to use the others, connect again and allow Control. \
Ask the owner before beep_settings with set, and before beep_report.";

const SEND_FILES: &str = "Transfer files of the Beep web server (not of your computer) to a \
    mesh machine.";

pub(super) fn service(web: Web) -> StreamableHttpService<Server, NeverSessionManager> {
    // The host and the origin are checked before: rmcp cannot know the server's public name.
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(false)
        .disable_allowed_hosts();

    StreamableHttpService::new(
        move || Ok(Server { web: web.clone() }),
        Arc::default(),
        config,
    )
}

/// Every tool there is here: the companion's and the project tools.
fn catalog() -> Vec<Value> {
    let mut all = beep_sdk::tool_catalog();
    for tool in &mut all {
        if tool["name"] == "send_files" {
            tool["description"] = SEND_FILES.into();
        }
    }
    all.extend(tools::catalog());

    all
}

/// What `tool` needs when called with `args`. None for a tool there is not.
fn needs(tool: &str, args: &Value) -> Option<Access> {
    beep_sdk::access(tool, args).or_else(|| tools::access(tool))
}

/// Which of the assistant's limits a call counts against.
fn kind(tool: &str, args: &Value) -> Call {
    match tool {
        "wait_for_session" | "wait_for_event" => Call::Wait,
        "send_to_agent" if args["wait"] == true => Call::Wait,
        _ => Call::Work,
    }
}

/// An assistant with its most calls hears it in the answer: the status is sent by then.
const BUSY: &str = "This connection has its most calls of this kind running, so this one did \
    not run. Wait for one of them to end, then call again.";

fn refusal(why: String) -> Value {
    json!({ "content": [{ "type": "text", "text": why }], "isError": true })
}

/// Cuts each text of `items` to [`LONGEST_RESULT`], and says whether it did.
fn cut(items: &mut Value) -> bool {
    let mut any = false;
    for item in items.as_array_mut().into_iter().flatten() {
        if let Some(Value::String(text)) = item.get_mut("text")
            && text.len() > LONGEST_RESULT
        {
            text.truncate(text.floor_char_boundary(LONGEST_RESULT));
            any = true;
        }
    }

    any
}

/// A value of the companion's as the type `rmcp` sends.
fn typed<T: DeserializeOwned>(value: Value) -> Result<T, ErrorData> {
    serde_json::from_value(value).map_err(|e| {
        log::error!("an MCP value does not read: {e}");
        ErrorData::internal_error("Beep web could not answer. Call again.", None)
    })
}

fn caller(context: &RequestContext<RoleServer>) -> Result<Arc<Caller>, ErrorData> {
    context
        .extensions
        .get::<Parts>()
        .and_then(|parts| parts.extensions.get::<Arc<Caller>>())
        .cloned()
        .ok_or_else(|| ErrorData::internal_error("Connect this server again.", None))
}

pub(super) struct Server {
    web: Web,
}

impl Server {
    /// Where every tool runs: the assistant's permission is checked here.
    async fn run(&self, caller: &Caller, name: &str, args: Value) -> Value {
        let assistant = &caller.assistant;
        let Some(needs) = needs(name, &args) else {
            return refusal(format!(
                "There is no tool `{name}`. List the tools with tools/list."
            ));
        };
        if needs > assistant.access {
            return refusal(format!(
                "This connection may only read, so {name} did not run. Ask the owner to \
                 connect this server again and allow Control."
            ));
        }
        if !caller.begin(kind(name, &args)) {
            return refusal(BUSY.into());
        }
        if needs == Access::Control {
            log::info!("assistant {:?} calls {name}", assistant.name);
        }

        let mut result = if tools::access(name).is_some() {
            // It cuts its own results, and says how to get the rest of each.
            tools::call(&self.web.app, name, args).await
        } else {
            let lease = match self.web.companion.lend().await {
                Ok(lease) => lease,
                Err(why) => return refusal(why),
            };
            let mut result = tokio::select! {
                result = lease.tools.call(name, args) => result,
                () = lease.closing.cancelled() => return refusal(
                    "Beep web left its mesh while this ran. Connect this server again.".into(),
                ),
            };
            if cut(&mut result["content"])
                && let Some(content) = result["content"].as_array_mut()
            {
                content.push(json!({ "type": "text", "text": CUT }));
            }

            result
        };
        // An agent has nobody to ask.
        if result["isError"] == true
            && let Some(content) = result["content"].as_array_mut()
        {
            let next = "To go on, correct what the text above names (list_machines, \
                        list_projects and list_sessions give the names and ids), then call \
                        again.";
            content.push(json!({ "type": "text", "text": next }));
        }

        result
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_server_info(Implementation::new("beep", env!("CARGO_PKG_VERSION")))
        .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let access = caller(&context)?.assistant.access;
        // A tool that reads with some arguments is listed for one that may only read.
        let reading = json!({ "action": "get" });
        let mut tools = catalog();
        tools.retain(|tool| {
            tool["name"]
                .as_str()
                .and_then(|name| needs(name, &reading))
                .is_some_and(|needs| needs <= access)
        });

        typed(json!({ "tools": tools }))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let caller = caller(&context)?;
        let assistant = &caller.assistant;
        let args = Value::Object(request.arguments.unwrap_or_default());
        // A revoked grant, a `notifications/cancelled` or a closed connection ends the call.
        let result = tokio::select! {
            biased;
            () = assistant.revoked.cancelled() => refusal(
                "This assistant was revoked while the call ran. Connect this server again \
                 and have its owner allow it.".into(),
            ),
            () = context.ct.cancelled() => refusal("The call was cancelled.".into()),
            result = self.run(&caller, &request.name, args) => result,
        };
        let result: CallToolResult = typed(result)?;

        Ok(result.into())
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        typed(json!({ "resources": beep_sdk::resource_catalog() }))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let caller = caller(&context)?;
        let assistant = &caller.assistant;
        if !caller.begin(Call::Work) {
            return Err(ErrorData::internal_error(BUSY, None));
        }
        let read = async {
            let lease = self
                .web
                .companion
                .lend()
                .await
                .map_err(|why| ErrorData::internal_error(why, None))?;

            lease.tools.read_resource(&request.uri).ok_or_else(|| {
                let why = "There is no such resource. List them with resources/list.";
                ErrorData::resource_not_found(why, None)
            })
        };
        let mut result = tokio::select! {
            biased;
            () = assistant.revoked.cancelled() => Err(ErrorData::internal_error(
                "This assistant was revoked. Connect this server again.", None,
            )),
            () = context.ct.cancelled() => Err(ErrorData::internal_error(
                "The read was cancelled.", None,
            )),
            result = read => result,
        }?;
        if cut(&mut result["contents"])
            && let Some(Value::String(text)) = result.pointer_mut("/contents/0/text")
        {
            text.push('\n');
            text.push_str(CUT);
        }
        let result: ReadResourceResult = typed(result)?;

        Ok(result.into())
    }
}
