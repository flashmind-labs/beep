// The phone layout (spec: tauri-mobile): a bottom tab bar, Back in the top bar in place of
// the sidebar, and long-press for the menus the desktop opens on right-click. The CSS is
// mobile.css, scoped to `body.mobile`; this file sets the class and draws the bars.
import { openDialogs } from "../../ui/parts.tsx";
import { Icon, type IconName } from "../../ui/icons.tsx";
import { APPLE, isMobile, onPhone } from "../../ui/platform.ts";
import { EASE_OUT } from "../../ui/motion.ts";
import { invoke, useBuildCapabilities } from "../../ui/tauri.ts";
import { placeWindowParts, removeWindowPart, showWindowParts } from "../../parts/center/window-root.tsx";
import { windowHost } from "../../parts/center/window-shell.tsx";
import { allTerms } from "../../parts/center/allterms.ts";
import { openTile } from "../../screens/project/tiles.tsx";
import { pa, projectChanged } from "../../stores/project/barstate.ts";
import { HOME_TAB_EVENT, homeTab, jump } from "../../screens/center/home.tsx";
import { currentLocation, drawTop, go, goHistory, asBack } from "../../parts/center/nav.ts";
import { drawSide, paneOn } from "./sidebar.tsx";
import { openProjects } from "../../parts/project/addflow.ts";
import { openSettings } from "../settings/sheet.ts";
import { activeTab, backTo, fullScreen, TABS, type MobileAt, type MobileTab } from "./mobile-state.ts";
import { state } from "../../stores/center/state.ts";
import { atBottom } from "../../stores/agents/logscroll.ts";

const TAB_ICONS: Record<MobileTab, IconName> = { home: "tabHome", projects: "tabProjects", agents: "tabAgents", terminals: "tabTerminals", machines: "tabMachines" };

function MobileTabs({ active, needsReply, open }: { active: MobileTab | null; needsReply: boolean; open(tab: MobileTab): void }) {
  return <>{TABS.map(tab => <button type="button" key={tab.id} aria-current={tab.id === active ? "true" : undefined} className={tab.id === "home" && needsReply && active !== "home" ? "dot" : ""} onClick={() => open(tab.id)}><span className="ic"><Icon name={TAB_ICONS[tab.id]} /></span>{tab.label}</button>)}</>;
}
function MobileBack({ hidden, back: onBack }: { hidden: boolean; back(): void }) {
  return <button type="button" className="mb-back" aria-label="Back" hidden={hidden} onClick={onBack}><Icon name="back" /></button>;
}
function MobileSettings({ hidden, open }: { hidden: boolean; open(): void }) {
  return <button type="button" className="mb-set" aria-label="Settings" hidden={hidden} onClick={open}><Icon name="gear" /></button>;
}
function HideKeyboard({ dismiss }: { dismiss(): void }) {
  return <button type="button" className="mb-kbdhide" aria-label="Hide the keyboard" onPointerDown={event => event.preventDefault()} onClick={dismiss}><Icon name="hideKeyboard" /></button>;
}

const OPEN: Record<MobileTab, () => void> = {
  home: () => jump(),
  projects: () => void openProjects(),
  agents: () => void go("pane", "agents"),
  terminals: () => void go("terminals"),
  machines: () => jump("sec-machines"),
};

function at(): MobileAt {
  return {
    page: currentLocation()?.view ?? null,
    paneView: currentLocation()?.view === "pane" ? paneOn().view : null,
    homeTab,
    picked: state.picked,
    tile: !!pa.tile,
    terminal: !!document.querySelector(".tl > .tm-panel, .tl > .tm-form"),
  };
}

/// The page showing has a Back.
export function canGoBack() {
  return backTo(at()) !== null;
}

function back() {
  asBack(up);
}

function up() {
  switch (backTo(at())) {
    case "overview": return jump();
    case "tile": return openTile(null);
    case "projects": return void openProjects();
    case "terminals": return allTerms.unselect();
    case "history":
      if (goHistory(false)) return;
      return void (currentLocation()?.view === "pane" ? go("pane", "agents") : go("home"));
  }
}

let mounted = false;

function drawMobile(now: MobileAt) {
  if (!mounted) return;
  placeWindowParts({
    "mobile-tabs": <MobileTabs active={activeTab(now)} needsReply={!!state.home?.needs_you.length} open={tab => OPEN[tab]()} />,
    "mobile-back": <MobileBack hidden={backTo(now) === null} back={back} />,
    "mobile-settings": <MobileSettings hidden={backTo(now) !== null} open={() => openSettings()} />,
  });
}

/// Updates the phone controls without replacing their buttons or scroll hosts.
export function syncMobile() {
  if (!document.body.classList.contains("mobile") || !mounted) return;
  const now = at();
  drawMobile(now);
  document.body.classList.toggle("mb-full", fullScreen(now));
  document.body.classList.toggle("mb-home", now.page === "home");
  // The composer that showed the keyboard button may have gone with its page.
  if (keyboardHost && !keyboardHost.isConnected) dropKeyboard();
}

function apply() {
  const on = isMobile();
  if (on === document.body.classList.contains("mobile")) return;
  document.body.classList.toggle("mobile", on);
  watchPage(on);
  syncMobile();
  drawSide();
  // Projects has cards in one layout and a list in the other, each with its own head.
  drawTop();
  projectChanged.notify();
}

/// A long press opens the menu a right-click does, in either layout on a phone: the touch webviews send no `contextmenu`
/// of their own (iOS) or send it late (Android).
function longPress() {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let swallow = 0;
  let from = { x: 0, y: 0 };
  document.addEventListener("touchstart", e => {
    clearTimeout(timer);
    const t = e.touches[0], target = e.target;
    if (e.touches.length !== 1 || !(target instanceof Element) || !(onPhone() || document.body.classList.contains("mobile"))) return;
    if (target.closest("input, textarea, .tm-term, .tm-keys, .cc-menu")) return;
    from = { x: t.clientX, y: t.clientY };
    timer = setTimeout(() => {
      swallow = Date.now() + 700;
      target.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: from.x, clientY: from.y }));
    }, 500);
  }, { passive: true });
  document.addEventListener("touchmove", e => {
    const t = e.touches[0];
    if (Math.hypot(t.clientX - from.x, t.clientY - from.y) > 10) clearTimeout(timer);
  }, { passive: true });
  for (const end of ["touchend", "touchcancel"]) document.addEventListener(end, () => clearTimeout(timer), { passive: true });
  // The release after a long press is not a tap.
  document.addEventListener("click", e => {
    if (Date.now() < swallow) { e.preventDefault(); e.stopPropagation(); swallow = 0; }
  }, true);
}

/// How near the left edge a swipe back starts, how far or fast right it must go to count, and
/// the minimum drag distance for a flick.
const EDGE_PX = 24, BACK_PX = 80, FLICK_VX = 0.11, FLICK_MIN_PX = 20;

function currentShift(page: HTMLElement): number {
  const tr = getComputedStyle(page).transform;
  if (!tr || tr === "none") return 0;
  if (typeof DOMMatrixReadOnly === "function") return Math.max(0, new DOMMatrixReadOnly(tr).m41);
  const m = /matrix\([^,]+,[^,]+,[^,]+,[^,]+,\s*([-\d.]+)/.exec(tr) ?? /translateX\(\s*([-\d.]+)/.exec(tr);
  return m ? Math.max(0, Number(m[1]) || 0) : 0;
}

/// A swipe right from the left edge goes back, as the Back button does. The page follows the
/// primary finger on its own layer, ignores extra touches, accepts flick velocity, and can be
/// caught mid-settle.
export function swipeBack() {
  let start: { id: number; x: number; y: number; baseX: number } | null = null;
  let dragging = false, lastX = 0, lastAt = 0, vx = 0, dx = 0;
  let stopSettle: (() => void) | null = null;
  const main = () => document.querySelector<HTMLElement>(".cc-main");
  const findTouch = (list: TouchList, id: number) => {
    for (let i = 0; i < list.length; i++) {
      if (list[i].identifier === id) return list[i];
    }
    return null;
  };
  const reset = (animate: boolean) => {
    const page = main();
    stopSettle?.();
    start = null;
    dragging = false;
    vx = 0;
    dx = 0;
    if (!page) return;
    if (animate) {
      const done = () => {
        page.removeEventListener("transitionend", done);
        if (stopSettle === done) stopSettle = null;
        page.style.transition = "";
        page.style.willChange = "";
      };
      stopSettle = done;
      page.addEventListener("transitionend", done);
      page.style.transition = `transform 180ms ${EASE_OUT}`;
      page.style.transform = "";
    } else {
      page.style.transition = "";
      page.style.transform = "";
      page.style.willChange = "";
    }
  };

  document.addEventListener("touchstart", e => {
    if (start || e.touches.length !== 1 || !document.body.classList.contains("mobile") || backTo(at()) === null) return;
    const t = e.touches[0], page = main();
    const baseX = stopSettle && page ? currentShift(page) : 0;
    if (t.clientX > EDGE_PX + baseX) return;
    stopSettle?.();
    start = { id: t.identifier, x: t.clientX, y: t.clientY, baseX };
    lastX = t.clientX;
    lastAt = e.timeStamp;
    vx = 0;
    dx = baseX;
    if (baseX > 1 && page) {
      dragging = true;
      page.style.transition = "";
      page.style.willChange = "transform";
      page.style.transform = `translateX(${baseX}px)`;
    }
  }, { passive: true });
  document.addEventListener("touchmove", e => {
    if (!start) return;
    const t = findTouch(e.touches, start.id);
    if (!t) return;
    const raw = start.baseX + t.clientX - start.x, dy = t.clientY - start.y;
    if (!dragging && Math.abs(dy) > Math.max(10, raw)) { reset(false); return; }
    if (raw < 10 && !dragging) return;
    const page = main();
    if (!page) return;
    const dt = e.timeStamp - lastAt;
    if (dt > 0) vx = (t.clientX - lastX) / dt;
    lastX = t.clientX;
    lastAt = e.timeStamp;
    dragging = true;
    const max = page.clientWidth || innerWidth;
    dx = raw <= 0 ? 0 : raw <= max ? raw : max + (raw - max) * 0.25;
    page.style.willChange = "transform";
    page.style.transform = `translateX(${dx}px)`;
  }, { passive: true });
  document.addEventListener("touchend", e => {
    if (!start) return;
    const t = findTouch(e.changedTouches, start.id);
    if (!t) return;
    const endVx = e.timeStamp - lastAt > 80 ? 0 : vx;
    const finalDx = Math.max(dx, start.baseX + t.clientX - start.x);
    const went = dragging && ((finalDx >= BACK_PX && endVx >= -0.05) || (finalDx >= FLICK_MIN_PX && endVx > FLICK_VX));
    reset(!went);
    if (went) back();
  }, { passive: true });
  document.addEventListener("touchcancel", e => {
    if (start && findTouch(e.changedTouches, start.id)) reset(true);
  }, { passive: true });
}

const TEXT_FIELD = "textarea, input:not([type]), input[type=text], input[type=search], input[type=url], input[type=email], [contenteditable=true]";
/// The buttons that send or start what a composer's field holds.
const SEND = "#agsend, .cc-pjc button[type=submit]";
/// Session controls whose first tap acts at once instead of only dismissing the keyboard.
const SESSION_TAP = ".dbody :is(button, a[href], summary, [role=button], code.fref), .agpane :is(button, a[href], [role=button])";

/// The soft keyboard takes the tab bar's place instead of squeezing the page, and the window
/// shrinks to what the keyboard leaves visible, so the composer sits right on top of it.
/// While it is up, the composer being typed in shows a button that puts it away, and dragging
/// the page down puts it away too.
function keyboard() {
  const vv = window.visualViewport;
  if (!vv) return;
  const touch = window.matchMedia("(pointer: coarse)");
  const typing = () => document.activeElement instanceof Element && document.activeElement.matches(TEXT_FIELD);
  const dismiss = () => (document.activeElement as HTMLElement | null)?.blur();
  // iOS shrinks innerHeight with the keyboard but not the layout viewport, so the keyboard shows
  // as the visual viewport falling short of it. Android resizes both and has only `typing()`.
  let covered = false;
  const check = () => {
    const short = document.documentElement.clientHeight - vv.height > 150;
    // iOS can put the keyboard away and leave the field focused, as when another app or the
    // system takes it. The page would stay laid out for the keyboard, offset by where the
    // window had scrolled, so the field lets go and the window scrolls back.
    if (covered && !short && typing()) {
      covered = false;
      dismiss();
      window.scrollTo(0, 0);
    }
    covered = short;
    const up = short || (touch.matches && typing());
    const top = `${vv.offsetTop}px`, height = `${vv.height}px`, root = document.documentElement.style;
    if (up === document.body.classList.contains("mb-kbd") && root.getPropertyValue("--mb-vv-top") === top && root.getPropertyValue("--mb-vv-height") === height) return;

    // A log read to its end stays at its end when the window shrinks or grows.
    const ends = [...document.querySelectorAll<HTMLElement>(".dbody")].filter(log => log.clientHeight && atBottom(log));
    document.body.classList.toggle("mb-kbd", up);
    root.setProperty("--mb-vv-top", top);
    root.setProperty("--mb-vv-height", height);
    for (const log of ends) log.scrollTop = log.scrollHeight;
    // The window moved under any open menu: they place themselves again on a resize.
    window.dispatchEvent(new Event("resize"));

    if (up) unscroll();
  };
  // iOS scrolls boxes that clip their overflow to bring a focused field into view, which
  // moves the composer off its place; the window already ends at the keyboard.
  const unscroll = () => {
    const field = document.activeElement instanceof HTMLElement && document.activeElement.matches(TEXT_FIELD) ? document.activeElement : null;
    for (let box = field?.parentElement ?? null; box && box !== document.body; box = box.parentElement) {
      if (box.scrollTop && getComputedStyle(box).overflowY === "hidden") box.scrollTop = 0;
    }
  };
  // The keyboard slides in over a few frames, and WebKit does not always report where it
  // stopped, so the window follows it until it settles. Focus moving between fields with the
  // keyboard up leaves the window as it was, but iOS still scrolls toward the new field.
  let settle = 0;
  // Only the phone layout has a soft keyboard to follow.
  const follow = () => {
    if (!document.body.classList.contains("mobile")) return;
    const until = performance.now() + 800;
    cancelAnimationFrame(settle);
    const step = () => {
      check();
      if (document.body.classList.contains("mb-kbd")) unscroll();
      if (performance.now() < until) settle = requestAnimationFrame(step);
    };
    step();
  };
  vv.addEventListener("resize", check);
  vv.addEventListener("scroll", check);
  document.addEventListener("focusin", follow);
  document.addEventListener("focusout", follow);

  // A tap on a send button, a button in the field, or an interactive control in the session keeps
  // the field focused until the click lands. Losing focus on mousedown puts the keyboard away and
  // shifts the log before mouseup, so the first tap misses the control.
  document.addEventListener("mousedown", e => {
    if (document.body.classList.contains("mobile") && typing() && e.target instanceof Element && e.target.closest(`${SEND}, .dinput button, ${SESSION_TAP}`)) e.preventDefault();
  }, true);

  document.addEventListener("focusin", e => {
    const field = e.target instanceof Element ? e.target.closest<HTMLElement>(".dinput") : null;
    if (!field || keyboardHost === field || !document.body.classList.contains("mobile")) return;
    keyboardHost = field;
    showWindowParts([{ part: "mobile-keyboard", host: field, content: <HideKeyboard dismiss={dismiss} /> }]);
  });

  // A downward drag outside the field, as when scrolling back through the log.
  let startY: number | null = null;
  document.addEventListener("touchstart", e => {
    const inField = e.target instanceof Element && e.target.closest(".dinput, .tm-keys");
    startY = inField || !typing() ? null : e.touches[0].clientY;
  }, { passive: true });
  document.addEventListener("touchmove", e => {
    if (startY !== null && e.touches[0].clientY - startY > 40) { startY = null; dismiss(); }
  }, { passive: true });
}

/// Tooltips that name a shortcut lose it; the key handlers stay for a connected keyboard.
const SHORTCUT_TIP = /\s*\((?:[⌘⌃⌥⇧]|Ctrl|esc\b|⏎)[^)]*\)/;

function tips(root: ParentNode) {
  for (const e of root.querySelectorAll<HTMLElement>("[title*='(']")) {
    const t = e.title.replace(SHORTCUT_TIP, "");
    if (t !== e.title) e.title = t;
  }
}

/// The composer showing the button that puts the keyboard away.
let keyboardHost: Element | null = null;
let terminalsQueued = false;

/// Connected only in the phone layout, and only on the page's main area and the overlays: strips shortcuts from
/// new tooltips there and follows the Terminals page, which opens and closes a terminal without
/// a page change. The rest of the window, and the desktop layout, cost it nothing.
const page = new MutationObserver(list => {
  for (const m of list) for (const n of m.addedNodes) if (n instanceof Element) tips(n);

  if (terminalsQueued || currentLocation()?.view !== "terminals") return;
  terminalsQueued = true;
  requestAnimationFrame(() => { terminalsQueued = false; syncMobile(); });
});

/// Sheets, menus and the palette open outside the main area, as children of the body or
/// of the window: each that opens loses its shortcuts, and so does what it draws later.
const overlays = new MutationObserver(list => {
  for (const m of list) for (const n of m.addedNodes) {
    if (!(n instanceof Element)) continue;
    tips(n);
    page.observe(n, { childList: true, subtree: true });
  }
});

function watchPage(on: boolean) {
  if (!on) { page.disconnect(); overlays.disconnect(); dropKeyboard(); return; }

  const main = windowHost("main");
  page.observe(main, { childList: true, subtree: true });
  overlays.observe(document.body, { childList: true });
  if (main.parentElement && main.parentElement !== document.body) overlays.observe(main.parentElement, { childList: true });
}

function dropKeyboard() {
  if (!keyboardHost) return;
  keyboardHost = null;
  removeWindowPart("mobile-keyboard");
}

/// A phone that moves to another network dials its machines again: Android tells native code
/// nothing, and links over the old network can look open while dead. A quality estimate that
/// changes on the same network is no move.
function watchNetwork() {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const moved = () => {
    clearTimeout(timer);
    timer = setTimeout(() => void invoke("mobile_network_changed").catch(e => console.warn("network change:", e)), 1000);
  };
  window.addEventListener("online", moved);

  const connection: unknown = Reflect.get(navigator, "connection");
  if (!(connection instanceof EventTarget)) return;
  let kind: unknown = Reflect.get(connection, "type");
  connection.addEventListener("change", () => {
    const now: unknown = Reflect.get(connection, "type");
    if (now === kind) return;
    kind = now;
    moved();
  });
}

export function initMobile() {
  mounted = true;
  // Styles that differ on a phone in either layout, such as the narrower folded sidebar.
  document.documentElement.toggleAttribute("data-phone", onPhone());
  drawMobile(at());
  apply();
  window.addEventListener("resize", apply);
  window.matchMedia("(pointer: coarse)").addEventListener("change", apply);
  document.addEventListener(HOME_TAB_EVENT, syncMobile);
  longPress();
  // Safari on a phone or tablet has an edge swipe of its own, which would go back too.
  if (useBuildCapabilities.getState().app_window || !APPLE || matchMedia("(display-mode: standalone)").matches) swipeBack();
  keyboard();
  tips(document);
  if (onPhone()) {
    watchNetwork();
    void window.__TAURI__.app?.onBackButtonPress(systemBack);
  }
}

const FLOATING = '[role="dialog"], [role="menu"], [role="listbox"]';

/// What can lie over the page besides the dialogs: menus, the composer's `/`, `@` and `#` list,
/// and the notifications. A list that is part of a page is none of these.
const OVER = '[role="menu"], dialog[open], .cm-menu, .nt-pop';

const shows = (element: Element) => element.isConnected && element.checkVisibility() && !element.closest("[data-exiting]");

/// The one of them on top: the last in the page.
function topmost() {
  let top: Element | null = null;

  for (const element of [...openDialogs(), ...document.querySelectorAll(OVER)]) {
    if (shows(element) && (!top || top.compareDocumentPosition(element) & Node.DOCUMENT_POSITION_FOLLOWING)) top = element;
  }

  return top;
}

/// Presses Escape on `top`, and says whether it took it: it closed, or stepped back inside.
async function dismissed(top: Element) {
  const before = top.textContent, focused = document.activeElement;
  // A <dialog> closes on the browser's `cancel`, which a script's Escape does not raise.
  const native = top instanceof HTMLDialogElement;
  // The composer's list has its keys read by the field it belongs to.
  const at = !native && focused && (top.matches(".cm-menu") || top.contains(focused)) ? focused : top;
  const taken = !at.dispatchEvent(native ? new Event("cancel", { cancelable: true }) : new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
  await new Promise(drawn => requestAnimationFrame(() => requestAnimationFrame(drawn)));

  // A card that takes no Escape may still redraw itself, as one that counts down does.
  return !shows(top) || taken && top.textContent !== before;
}

/// What a browser tab's Back does before it leaves the page, as the phone's does: closes what
/// is on top of it, then steps out of an open tile or terminal. False when it did neither, so
/// Back goes on.
export async function closeTop() {
  const top = topmost();
  if (top) return dismissed(top);

  if (!document.body.classList.contains("mobile")) {
    if (currentLocation()?.view !== "projects" || !pa.tile || pa.tile === "overview") return false;
    openTile(null);
    return true;
  }

  const to = backTo(at());
  if (to !== "overview" && to !== "tile" && to !== "terminals") return false;
  back();
  return true;
}

/// Android's back button: closes what floats, then goes back a page, and
/// leaves the app from the first page.
function systemBack() {
  const open = document.querySelector<HTMLElement>(FLOATING);
  if (open) {
    (document.activeElement ?? open).dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    return;
  }

  if (document.body.classList.contains("mobile") && canGoBack()) return back();
  if (!goHistory(false)) void invoke("quit");
}
