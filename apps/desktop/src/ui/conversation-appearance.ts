import { createStore } from "zustand";
import { getItem, onStorageChange, setItem } from "./storage.ts";

/// `hideSidebar`: a conversation opened from another page has the window to itself.
interface ConversationAppearance { scrollbar: boolean; promptMarks: boolean; hideSidebar: boolean }
type Preference = keyof ConversationAppearance;
const key = (preference: Preference) => `beep.conversation.${preference}`;
const read = (preference: Preference): boolean => getItem(key(preference)) !== "false";
const readAll = (): ConversationAppearance => ({ scrollbar: read("scrollbar"), promptMarks: read("promptMarks"), hideSidebar: read("hideSidebar") });

/// Local appearance preferences shared by settings and every open conversation.
export const conversationAppearance = createStore<ConversationAppearance>(readAll);

export function setConversationAppearance(preference: Preference, enabled: boolean) {
  setItem(key(preference), String(enabled));
  conversationAppearance.setState({ [preference]: enabled });
}

// Other app windows use the same preferences.
onStorageChange(changed => {
  if (changed === null || changed.startsWith("beep.conversation.")) conversationAppearance.setState(readAll());
});
