import { bindPromptStash } from "./stash.tsx";
import { draftText } from "./compose.tsx";
import { stashFile } from "../../stores/chat/stash-state.ts";
import { sessionProject } from "../project/sessionproject.ts";
import { AG } from "../../stores/agents/agents-state.ts";
import type { Attached } from "../../stores/agents/agentqueue.ts";
import { uploadDropped } from "./workdrop.ts";
import { drawAgentAttached } from "./attachments-view.tsx";
import { MN, releaseFile, setAttached } from "../../stores/agents/mentions.ts";

const boundStash = new WeakSet<HTMLTextAreaElement>();

export function bindSessionStash(field: HTMLTextAreaElement) {
  if (boundStash.has(field)) return;
  boundStash.add(field);
  bindPromptStash(field, {
    project: () => AG.open && AG.page ? sessionProject(AG.page.session)?.name ?? null : null,
    hasAttachments: () => !!AG.att.length || !!MN.paths.length,
    capture: async () => {
      if (MN.uploads.length || MN.reading || MN.ask) throw new Error("Wait for the attachments to finish loading");
      return {
        text: draftText(field.value),
        images: AG.att.filter(image => image.original === null).map(({ name, mime, size, data }) => ({ name, mime, size, data })),
        // Uploaded files are mentions: the stash keeps their paths.
        files: [],
        paths: [...MN.paths],
      };
    },
    clear: () => {
      field.value = ""; setAttached([]); MN.paths = []; MN.reveals = []; MN.files.forEach(releaseFile); MN.files.clear();
      drawAgentAttached();
    },
    prepare: async message => {
      message.images.forEach(stashFile);
      // Files stashed with their bytes, before attachments uploaded at once, upload now.
      const legacy = message.files.map(stashFile);
      const images: Attached[] = message.images.map(file => ({ ...file, url: `data:${file.mime};base64,${file.data}`, original: null }));

      return () => {
        field.value = message.text;
        setAttached(images);
        MN.paths = [...message.paths];
        MN.files = new Map();
        drawAgentAttached();
        if (legacy.length) void uploadDropped(legacy);
        field.dispatchEvent(new Event("input", { bubbles: true }));
      };
    },
  });
}
