import { createStore } from "zustand";
import { getItem, onStorageChange, setItem } from "./storage.ts";

interface ConversationAppearance { scrollbar: boolean; promptMarks: boolean }
type Preference = keyof ConversationAppearance;
const key = (preference: Preference) => `beep.conversation.${preference}`;
const read = (preference: Preference): boolean => getItem(key(preference)) !== "false";

/// Local appearance preferences shared by settings and every open conversation.
export const conversationAppearance = createStore<ConversationAppearance>(() => ({ scrollbar: read("scrollbar"), promptMarks: read("promptMarks") }));

export function setConversationAppearance(preference: Preference, enabled: boolean) {
  setItem(key(preference), String(enabled));
  conversationAppearance.setState({ [preference]: enabled });
}

// Other app windows use the same preferences.
onStorageChange(changed => {
  if (changed === null || changed === key("scrollbar") || changed === key("promptMarks")) {
    conversationAppearance.setState({ scrollbar: read("scrollbar"), promptMarks: read("promptMarks") });
  }
});
