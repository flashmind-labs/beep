// The kept window frame: the copy of the window that is saved, without what must not show stale.

/// What the window drew, as `keep_home_frame` takes it.
export interface HomeFrame {
  skin: string | null;
  html: string;
}

/// `win` as a frame: an inert copy without what must not show stale or cannot work in a copy.
export function frameOf(win: Element, skin: string | null): HomeFrame {
  const copy = win.cloneNode(true);
  if (!(copy instanceof Element)) throw new Error("The window did not copy");

  copy.classList.add("kept");
  copy.setAttribute("inert", "");
  copy.setAttribute("aria-hidden", "true");

  // The window opens on a new conversation, so only the sidebar is kept beside an empty page. The
  // real page also holds `#bar`, which the copy must not hold twice.
  const main = copy.querySelector<HTMLElement>("#main");
  if (main) {
    delete main.dataset.timeline;
    main.innerHTML = '<div class="cc-top"></div><div class="cc-box"></div>';
  }
  for (const el of copy.querySelectorAll("#side [aria-current]")) el.removeAttribute("aria-current");
  for (const el of copy.querySelectorAll("iframe, video, audio, canvas")) el.remove();

  // Typed text stays out of the file.
  for (const el of copy.querySelectorAll("input, textarea")) {
    if (el instanceof HTMLInputElement) {
      el.value = "";
      el.removeAttribute("value");
    } else if (el instanceof HTMLTextAreaElement) {
      el.value = "";
      el.textContent = "";
    }
  }

  return { skin, html: copy.outerHTML };
}
