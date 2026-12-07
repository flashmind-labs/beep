import { JSDOM, type DOMWindow } from "jsdom";

type InvokeFn = (cmd: string, args: Record<string, unknown>) => Promise<unknown>;

export function startDom(invoke?: InvokeFn) {
  const dom = new JSDOM("<!doctype html><body><div id='bar'></div><div id='root'></div><div id='host'></div></body>", { url: "https://app.test" });
  const tauri = invoke
    ? {
        core: { invoke: (cmd: string, args: Record<string, unknown> = {}) => invoke(cmd, args), Channel: class {} },
        event: { listen: async () => () => {} },
        webviewWindow: { getCurrentWebviewWindow: () => ({ listen: async () => () => {} }) },
      }
    : Reflect.get(globalThis, "__TAURI__") ?? {
        core: { invoke: async () => null, Channel: class {} },
        event: { listen: async () => () => {} },
        webviewWindow: { getCurrentWebviewWindow: () => ({ listen: async () => () => {} }) },
      };
  Reflect.set(dom.window, "__TAURI__", tauri);
  Object.assign(dom.window.HTMLElement.prototype, { attachEvent() {}, detachEvent() {} });
  // jsdom has no media queries: answer as a desktop with a mouse.
  Reflect.set(dom.window, "matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {} }));
  const previous = new Map<string, PropertyDescriptor | undefined>();
  const globals: Record<string, unknown> = {
    ...routerWindowGlobals(dom.window),
    window: dom.window,
    document: dom.window.document,
    navigator: dom.window.navigator,
    localStorage: dom.window.localStorage,
    HTMLElement: dom.window.HTMLElement,
    HTMLTextAreaElement: dom.window.HTMLTextAreaElement,
    HTMLInputElement: dom.window.HTMLInputElement,
    Element: dom.window.Element,
    Node: dom.window.Node,
    NodeFilter: dom.window.NodeFilter,
    CustomEvent: dom.window.CustomEvent,
    CSS: { escape: (value: string) => value.replace(/[^a-zA-Z0-9_-]/g, "\\$&") },
    MutationObserver: dom.window.MutationObserver,
    ResizeObserver: class { observe() {} unobserve() {} disconnect() {} },
    IntersectionObserver: class { observe() {} unobserve() {} disconnect() {} },
    IS_REACT_ACT_ENVIRONMENT: true,
  };
  for (const [key, value] of Object.entries(globals)) {
    previous.set(key, Object.getOwnPropertyDescriptor(globalThis, key));
    Object.defineProperty(globalThis, key, { value, configurable: true, writable: true });
  }
  return {
    dom,
    close() {
      dom.window.close();
      for (const [key, descriptor] of previous) {
        if (descriptor) Object.defineProperty(globalThis, key, descriptor);
        else Reflect.deleteProperty(globalThis, key);
      }
    },
  };
}

export function routerWindowGlobals(view: DOMWindow) {
  return {
    self: view, history: view.history, localStorage: view.localStorage, sessionStorage: view.sessionStorage,
    addEventListener: view.addEventListener.bind(view), removeEventListener: view.removeEventListener.bind(view),
    Element: view.Element, Node: view.Node, HTMLButtonElement: view.HTMLButtonElement, SVGElement: view.SVGElement, HTMLTextAreaElement: view.HTMLTextAreaElement,
    requestAnimationFrame: (callback: FrameRequestCallback) => setTimeout(() => callback(performance.now()), 0),
    cancelAnimationFrame: (id: number) => clearTimeout(id),
  };
}
