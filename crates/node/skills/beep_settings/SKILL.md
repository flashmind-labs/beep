---
name: beep_settings
description: Use when the user wants to read or change a Beep setting: ZDR or zero data retention, OpenRouter routing, quantization, provider sort, flsh or pi model rules, a coding agent's launch arguments or default model, auto-compaction, instructions, theme, or any "settings" question. Uses the beep_settings MCP tool.
---

# Beep settings

Use the `beep_settings` MCP tool. Never edit flsh's `config.toml` or pi's `models.json` for these settings: Beep rewrites both on online machines as soon as a setting changes and before every flsh and pi start.

## How it works

- Most settings are shared by every machine of the user's mesh. Desktops write them and nodes read them.
- `theme`, `theme.system`, `layout.project` and `layout.pane` belong to one desktop. They can be set, not read.
- Online machines write flsh's `config.toml` and pi's `models.json` right away (running flsh sessions pick up `config.toml` on the next turn). Agent launch arguments, environment variables, default models and other harnesses' routing apply from the next session start.

## Read first

Call `beep_settings` with `action: "get"`. It returns every key with its value, and what each key takes. Pass `key` to list only the keys that start with it, such as `flsh.`.

## Change one

Call it with `action: "set"`, a `key` and a `value`. The value is JSON: `true`, `"throughput"`, `["fp8", "bf16"]`. `null` puts a key back to Beep's default, but only where `get` lists "null" among the values the key takes. Other keys refuse it: use `[]` to empty a list and `false` to turn a switch off.

The user is asked every time, on their desktop or phone. For a theme or layout they also pick the desktop it applies to. If they decline, nothing changes. Do not retry a declined change.

Set one key per call. List-like values (`flsh.models`, `harness.<agent>.args`) are replaced whole, so read the current list first and send it with your change.

## Examples

- Zero data retention on: `key: "flsh.zdr"`, `value: true`.
- Fp8 or better: `key: "flsh.quantizations"`, `value: ["fp8", "bf16", "fp16", "fp32"]`. `[]` allows any.
- Fastest provider first: `key: "flsh.sort"`, `value: "throughput"`.
- Linear theme: `key: "theme"`, `value: "linear"`. The `get` result lists the theme ids.
- Turn a coding agent off: `key: "harness.codex.enabled"`, `value: false`.
- An environment variable for an agent: `key: "harness.claude.env.HTTPS_PROXY"`, `value: "..."`. Values are write-only, `get` lists names. `null` removes it.

## Troubleshooting

- **"No Beep desktop is online"**: only a desktop writes settings. Ask the user to open Beep on a desktop, then ask again.
- **"does not take that value"** or a message about the value: read the allowed values from `get` and fix it. Nothing was asked or changed.
- **"Could not reach a desktop... too old for this tool"**: every desktop online is on a Beep from before this tool, or could not be reached. Ask the user to update Beep on one desktop.
- **"changed since the user was asked"**: someone changed that setting while the question was open. Run `get` and ask again if it is still needed.
- **"went offline"**: the desktop the user picked for a theme or layout went offline. Nothing changed. Ask again.
- **Per-machine paths** (an agent's program and home folder) are not settings here. The user sets them in Beep's settings for that machine.
