// The sheets and screens that views ask for with `openScreen`: this opens them, so a view
// never imports the screen it wants.
import type { ProjectRow } from "../../stores/project/projects-state.ts";
import { MACHINES } from "../../stores/machines/machine-store.ts";
import { landed } from "../../parts/project/addflow.ts";
import { screenWanted, type ScreenRequest } from "../../parts/center/nav.ts";
import { openSettings } from "../settings/sheet.ts";
import { state } from "../../stores/center/state.ts";

screenWanted.follow(open);

function open(request: ScreenRequest) {
  switch (request.screen) {
    case "addmachine": return void import("../../screens/machines/addmachine.tsx").then(m => m.openAddMachine());
    case "importproject": return importSheet(request.repo, request.machine, request.openAfter ? landed : null);
    case "addproject": return addProject(request.after);
    case "teamjoin": return void import("../../screens/project/teamjoin.tsx").then(m => m.openTeamJoin(null));
    case "machines": return void import("../../screens/machines/machines.tsx").then(m => m.renderMachines());
    case "settings": return openSettings(request.section);
    default: return request satisfies never;
  }
}

function importSheet(repo: string | null, machine: string | null, onDone: ((project: ProjectRow) => void) | null) {
  void import("../../screens/addproject/importproject.tsx").then(m => m.openImportProject({
    machines: state.home?.machines || [],
    macId: MACHINES.mac?.id || null,
    repo,
    machine,
    onDone,
  }));
}

function addProject(after: "project" | "draft") {
  const onDone = (project: ProjectRow) => landed(project, after);
  const onBack = () => addProject(after);
  const onClone = (repo?: string | null) => importSheet(repo ?? null, null, onDone);

  void import("../../screens/addproject/addproject.tsx").then(m => m.openAddProject({
    machines: (state.home?.machines || []).filter(mac => mac.can_host !== false),
    onImported: onDone,
    onChoose: () => void import("../../screens/addproject/addfolder.tsx").then(f => f.openAddFolder({
      machines: state.home?.machines || [],
      macId: MACHINES.mac?.id || null,
      onDone,
      onBack,
    })),
    onClone,
    onNew: () => void import("../../screens/addproject/newproject.tsx").then(n => n.openNewProject({
      machines: state.home?.machines || [],
      onDone,
      onBack,
      onClone,
    })),
  }));
}
