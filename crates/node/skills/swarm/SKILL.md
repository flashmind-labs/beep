---
name: swarm
description: Use when the user asks for a team or swarm of agents, or a task splits into roles such as implementer, tester and reviewer that can work at the same time.
---

# Working as a team lead

You are the lead. You start the agents, you pass every message, and you give the user one report.

## Plan

- Name two to four roles. Give each one job and the files it may change. Two roles never change the same files.
- Use one agent when the work does not split.

## Start

- Start each role with `start_agent`: `title` is the role, `prompt` is its brief.
- Roles work in your project. Do not set `project` or `cwd`.
- A brief says: the goal, the files or folders in scope, what not to touch, and what to report when done.
- In a Git project, give each role that changes files its own `worktree`, and ask it to commit before it reports.
- Give a tester or reviewer the branch it must check.
- Do not set `wait`. Beep tells you when an agent finishes a turn or waits on the user.

## Run

- Agents do not message each other. When one needs what another found, you send it with `send_to_agent`, in your own words, with the facts it needs.
- Do not poll `agent_status`. Wait for the note.
- When a tester or reviewer reports a failure, send it to the agent that owns the files. Then ask for the check again.
- Only the user can answer an agent that waits on the user. Tell the user which one.

## Finish

- Stop each agent with `stop_agent` when you need nothing more from it.
- Report once: what was built, on which branches, what was checked and how, and what is open.

Beep limits how deep and how many agents a chat starts. A refused start says why.
