// Where a diff's review comments wait to be sent: one entry per diff id.
import { getItem, removeItem, setItem } from "../../ui/storage.ts";
import { type ReviewComment, parseDraft } from "./diff-state.ts";

export function loadDraft(id: string) {
  return parseDraft(getItem(`beep.diffReview.${id}`));
}

export function saveDraft(id: string, draft: readonly ReviewComment[]) {
  if (draft.length) setItem(`beep.diffReview.${id}`, JSON.stringify(draft));
  else removeItem(`beep.diffReview.${id}`);
}
