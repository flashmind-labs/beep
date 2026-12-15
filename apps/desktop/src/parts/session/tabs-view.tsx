import { useLayoutEffect, useRef, type MouseEvent, type PointerEvent, type Ref } from "react";
import { Icon, type IconName } from "../../ui/icons.tsx";

export interface PaneTabItem { id: string; name: string; icon: IconName; count: number | null; closeIcon: IconName | null; shortcut?: string | null }

export function PhonePaneTabs({ tabs, selected, select }: { tabs: readonly { id: string; name: string }[]; selected: string; select(id: string): void }) {
  return <>{tabs.map(tab => <button key={tab.id} type="button" data-mnav={tab.id} aria-selected={tab.id === selected} onClick={() => select(tab.id)}>{tab.name}</button>)}</>;
}

/// What a dock's tab strip does with its tabs.
export interface PaneTabActions {
  pick(id: string): void;
  close(id: string): void;
  menu(event: MouseEvent, id: string): void;
  down(event: PointerEvent<HTMLButtonElement>, id: string): void;
}

const FADE_EDGE = 18;

function syncTabFade(strip: HTMLElement) {
  const left = strip.scrollLeft > 1;
  const right = strip.scrollLeft + strip.clientWidth < strip.scrollWidth - 1;
  const fade = left && right ? "both" : left ? "left" : right ? "right" : null;
  if (fade) strip.dataset.fade = fade;
  else delete strip.dataset.fade;
}

/// Scrollable header tab strip: keeps the selected tab clear of clipped edges
/// and marks overflowing edges for CSS fading.
export function PaneTabStrip({ tabs, selected, dragging, actions }: { tabs: readonly PaneTabItem[]; selected: string; dragging: string | null; actions: PaneTabActions }) {
  const ref = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const strip = ref.current;
    if (!strip) return;
    if (strip.scrollWidth > strip.clientWidth) {
      const active = strip.querySelector<HTMLElement>('[aria-selected="true"]');
      if (active) {
        const area = strip.getBoundingClientRect();
        const rect = active.getBoundingClientRect();
        if (rect.left < area.left + FADE_EDGE) strip.scrollLeft += rect.left - area.left - FADE_EDGE;
        else if (rect.right > area.right - FADE_EDGE) strip.scrollLeft += rect.right - area.right + FADE_EDGE;
      }
    }
    syncTabFade(strip);
  }, [selected]);

  useLayoutEffect(() => {
    if (ref.current) syncTabFade(ref.current);
  }, [tabs]);

  useLayoutEffect(() => {
    const strip = ref.current;
    if (!strip || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => syncTabFade(strip));
    observer.observe(strip);
    return () => observer.disconnect();
  }, []);

  return <div ref={ref} className="agtabs" role="tablist" onScroll={event => syncTabFade(event.currentTarget)}>
    <PaneTabs tabs={tabs} selected={selected} dragging={dragging} actions={actions} />
  </div>;
}

export function PaneTabs({ tabs, selected, dragging, actions }: { tabs: readonly PaneTabItem[]; selected: string; dragging: string | null; actions: PaneTabActions }) {
  return <>{tabs.map(tab => <PaneTab key={tab.id} tab={tab} className={`agtab${tab.id === selected ? " on" : ""}${tab.id === dragging ? " dragging" : ""}`} selected={tab.id === selected} actions={actions} />)}</>;
}

/// One tab of a strip, or with no actions the ghost of one being dragged.
export function PaneTab({ tab, className, selected, actions, ref }: { tab: PaneTabItem; className: string; selected: boolean; actions?: PaneTabActions; ref?: Ref<HTMLButtonElement> }) {
  return <button ref={ref} type="button" className={className} role="tab" aria-selected={selected} data-mtab={tab.id} title={tab.shortcut ? `${tab.name} (${tab.shortcut})` : tab.name}
    onClick={actions && (() => actions.pick(tab.id))} onContextMenu={actions && (event => actions.menu(event, tab.id))} onPointerDown={actions && (event => actions.down(event, tab.id))}
    onMouseDown={event => { if (event.button === 1) event.preventDefault(); }} onAuxClick={actions && tab.closeIcon !== null ? (event => { if (event.button === 1) actions.close(tab.id); }) : undefined}>
    <i style={{ display: "contents" }}><Icon name={tab.icon} /></i><span>{tab.name}</span>{tab.count !== null && <small>{tab.count}</small>}{tab.shortcut && <kbd className="agtab-key" aria-hidden="true" data-key={tab.shortcut} />}{tab.closeIcon !== null && <em data-mclose={tab.id} aria-label={`Close ${tab.name}`} title="Close (⌘W)"
      onClick={actions && (event => { event.stopPropagation(); actions.close(tab.id); })} onPointerDown={event => event.stopPropagation()}><Icon name={tab.closeIcon} /></em>}
  </button>;
}
