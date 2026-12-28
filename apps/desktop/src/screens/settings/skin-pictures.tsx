// Appearance on a desktop: the mode and the skins as small drawings of the window.
import { useEffect, useLayoutEffect, useRef } from "react";
import { useStore } from "zustand";
import { SectionTitle } from "../../ui/kit.tsx";
import { previewSkin, setSkin, setSystemSkin, skinLook, skinPreference } from "../../ui/skin.ts";
import { usePointed } from "./overview-view.tsx";

export interface SkinGroup {
  kind: "dark" | "light" | "plugin";
  label: string;
  skins: readonly { id: string; name: string; swatch: string }[];
}

type Mode = "system" | "light" | "dark";

const MODES: readonly { id: Mode; label: string }[] = [{ id: "system", label: "System" }, { id: "light", label: "Light" }, { id: "dark", label: "Dark" }];
const TITLES: Record<SkinGroup["kind"], string> = { dark: "Dark skins", light: "Light skins", plugin: "Plugins" };

/// A window in skin `id`'s own tokens: a sidebar, some text and the message box.
function Drawing({ id }: { id: string }) {
  const look = skinLook(id);
  const art = useRef<HTMLSpanElement>(null);
  // A plugin skin's tokens go over its base skin, as on the window.
  useLayoutEffect(() => {
    for (const [token, value] of look.tokens) art.current?.style.setProperty(token, value);
  });
  return <span ref={art} className="dskin-art" data-skin={look.attr ?? undefined} aria-hidden="true">
    <span><i /><i /><i /><i /></span>
    <span><i /><i /><i /><i /><b><i /><i /></b></span>
  </span>;
}

function Modes({ note }: { note: string }) {
  const pref = useStore(skinPreference);
  const block = useRef<HTMLDivElement>(null);
  usePointed("Mode", block);

  // A plugin skin is neither: no card is checked.
  const mode: Mode | null = pref.system ? "system" : pref.active === pref.light ? "light" : pref.active === pref.dark ? "dark" : null;
  const pick = (next: Mode) => {
    if (next === "system") return setSystemSkin(true);
    const id = next === "light" ? pref.light : pref.dark;
    if (pref.system) setSystemSkin(false);
    setSkin(id);
  };

  return <div ref={block}>
    <SectionTitle>Mode</SectionTitle>
    <div className="dskin-grid modes" role="radiogroup" aria-label="Mode">{MODES.map(({ id, label }) => <label className="dskin-tile" key={id}>
      <input type="radio" name="skin-mode" id={`skinMode-${id}`} checked={mode === id} onChange={() => pick(id)} />
      <span className="dskin-frame">{id !== "light" && <Drawing id={pref.dark} />}{id !== "dark" && <Drawing id={pref.light} />}</span>
      <span>{label}</span>
    </label>)}</div>
    {pref.system && <p className="dskin-note">{note}</p>}
  </div>;
}

/// The skin tiles. Pointing at one shows the window in it until the pointer leaves.
function Skins({ groups, pressed, pick }: { groups: readonly SkinGroup[]; pressed(kind: SkinGroup["kind"], id: string): boolean; pick(id: string): void }) {
  const shown = useRef<string | null>(null);
  const preview = (id: string | null) => {
    if (shown.current === id) return;
    shown.current = id;
    previewSkin(id);
  };

  useEffect(() => {
    const end = () => preview(null);
    window.addEventListener("blur", end);
    return () => { window.removeEventListener("blur", end); end(); };
  }, []);

  return groups.map((group, index) => <div key={group.kind}>
    {/* A group that moves draws its title again, so the left column keeps the page's order. */}
    <SectionTitle key={index}>{TITLES[group.kind]}</SectionTitle>
    {index === 0 && <p className="dskin-note">Point at a skin to see this window in it.</p>}
    <div className="dskin-grid">{group.skins.map(skin => <button type="button" className="dskin-tile" key={skin.id} data-skin-pick={skin.id} aria-pressed={pressed(group.kind, skin.id)}
      onClick={() => pick(skin.id)} onPointerMove={e => { if (e.pointerType === "mouse") preview(skin.id); }} onPointerLeave={() => preview(null)} onBlur={() => preview(null)}>
      <span className="dskin-frame"><Drawing id={skin.id} /></span>
      <span>{skin.name}</span>
    </button>)}</div>
  </div>);
}

export function SkinPictures({ groups, pressed, note }: { groups: readonly SkinGroup[]; pressed(kind: SkinGroup["kind"], id: string): boolean; note: string }) {
  const { system, active, light } = useStore(skinPreference);
  const lightFirst = !system && active === light;
  const ordered = lightFirst ? [...groups].sort((a, b) => Number(b.kind === "light") - Number(a.kind === "light")) : groups;

  // A pick that moves its group keeps the picked tile in view. WebKit does not focus a clicked button.
  const picked = useRef<string | null>(null);
  useLayoutEffect(() => {
    if (picked.current === active) document.querySelector(`[data-skin-pick="${CSS.escape(active)}"]`)?.scrollIntoView({ block: "nearest" });
    picked.current = null;
  }, [lightFirst, active]);

  return <><Modes note={note} /><Skins groups={ordered} pressed={pressed} pick={id => { picked.current = id; setSkin(id); }} /></>;
}
