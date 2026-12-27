//! Bare 2x HiDPI vector SVG harness marks, UI glyphs, project/machine color swatches,
//! and compact disk/time formatters ported from `icons.tsx` and `antigravity.svg`.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

use gpui_kit::{
    AnyElement, Hsla, IntoElement as _, ParentElement as _, RenderImage, Rgba, Styled as _, div,
    img, px, rgb,
};

use crate::theme::{BeepPalette, swatch_color};

/// Default bare vector mark size for harness icons (`16px`, rasterized at `32x32` 2x HiDPI).
pub const HARNESS_BADGE_SIZE_PX: f32 = 16.0;

/// Default size of rounded-square project swatches (`7px`, `2px` corner radius, zero border).
pub const PROJECT_SQUARE_SIZE_PX: f32 = 7.0;

/// Default diameter of circular project and machine status dots (`7px`, zero border).
pub const STATUS_DOT_SIZE_PX: f32 = 7.0;

// Exact harness marks from `f53195ef8^:apps/desktop/src/ui/icons.tsx` and `antigravity.svg`.
// Monochrome marks use `#000` as an anti-aliased coverage mask tinted to exact brand `Hsla`
// at 2x Retina resolution via `resvg`. Antigravity and OpenCode keep their native fills.

const SVG_HARNESS_CLAUDE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path fill="#000" d="m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z"/></svg>"##;

const SVG_HARNESS_CODEX: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path fill="#000" d="M22.2819 9.8211a5.9847 5.9847 0 0 0-.5157-4.9108 6.0462 6.0462 0 0 0-6.5098-2.9A6.0651 6.0651 0 0 0 4.9807 4.1818a5.9847 5.9847 0 0 0-3.9977 2.9 6.0462 6.0462 0 0 0 .7427 7.0966 5.98 5.98 0 0 0 .511 4.9107 6.051 6.051 0 0 0 6.5146 2.9001A5.9847 5.9847 0 0 0 13.2599 24a6.0557 6.0557 0 0 0 5.7718-4.2058 5.9894 5.9894 0 0 0 3.9977-2.9001 6.0557 6.0557 0 0 0-.7475-7.0729zm-9.022 12.6081a4.4755 4.4755 0 0 1-2.8764-1.0408l.1419-.0804 4.7783-2.7582a.7948.7948 0 0 0 .3927-.6813v-6.7369l2.02 1.1686a.071.071 0 0 1 .038.052v5.5826a4.504 4.504 0 0 1-4.4945 4.4944zm-9.6607-4.1254a4.4708 4.4708 0 0 1-.5346-3.0137l.142.0852 4.783 2.7582a.7712.7712 0 0 0 .7806 0l5.8428-3.3685v2.3324a.0804.0804 0 0 1-.0332.0615L9.74 19.9502a4.4992 4.4992 0 0 1-6.1408-1.6464zM2.3408 7.8956a4.485 4.485 0 0 1 2.3655-1.9728V11.6a.7664.7664 0 0 0 .3879.6765l5.8144 3.3543-2.0201 1.1685a.0757.0757 0 0 1-.071 0l-4.8303-2.7865A4.504 4.504 0 0 1 2.3408 7.872zm16.5963 3.8558L13.1038 8.364 15.1192 7.2a.0757.0757 0 0 1 .071 0l4.8303 2.7913a4.4944 4.4944 0 0 1-.6765 8.1042v-5.6772a.79.79 0 0 0-.407-.667zm2.0107-3.0231l-.142-.0852-4.7735-2.7818a.7759.7759 0 0 0-.7854 0L9.409 9.2297V6.8974a.0662.0662 0 0 1 .0284-.0615l4.8303-2.7866a4.4992 4.4992 0 0 1 6.6802 4.66zM8.3065 12.863l-2.02-1.1638a.0804.0804 0 0 1-.038-.0567V6.0742a4.4992 4.4992 0 0 1 7.3757-3.4537l-.142.0805L8.704 5.459a.7948.7948 0 0 0-.3927.6813zm1.0976-2.3654l2.602-1.4998 2.6069 1.4998v2.9994l-2.5974 1.4997-2.6067-1.4997Z"/></svg>"##;

const SVG_HARNESS_AGY: &[u8] = br##"<svg viewBox="23 23 89 89" fill="none" xmlns="http://www.w3.org/2000/svg">
  <g transform="translate(12 10)">
    <path d="M89.6992 93.695C94.3659 97.195 101.366 94.8617 94.9492 88.445C75.6992 69.7783 79.7825 18.445 55.8659 18.445C31.9492 18.445 36.0325 69.7783 16.7825 88.445C9.78251 95.445 17.3658 97.195 22.0325 93.695C40.1159 81.445 38.9492 59.8617 55.8659 59.8617C72.7825 59.8617 71.6159 81.445 89.6992 93.695Z" fill="#3186FF"/>
    <mask id="ag_fav_m" style="mask-type:alpha" maskUnits="userSpaceOnUse" x="13" y="18" width="85" height="78">
      <path d="M89.6992 93.695C94.3659 97.195 101.366 94.8617 94.9492 88.445C75.6992 69.7783 79.7825 18.445 55.8659 18.445C31.9492 18.445 36.0325 69.7783 16.7825 88.445C9.78251 95.445 17.3658 97.195 22.0325 93.695C40.1159 81.445 38.9492 59.8617 55.8659 59.8617C72.7825 59.8617 71.6159 81.445 89.6992 93.695Z" fill="black"/>
    </mask>
    <g mask="url(#ag_fav_m)">
      <g filter="url(#ag_fav_f0)"><ellipse cx="22.7873" cy="26.8098" rx="22.7873" ry="26.8098" transform="matrix(-0.112784 0.99362 -0.99362 -0.112781 66.2473 -15.5344)" fill="#FFE432"/></g>
      <g filter="url(#ag_fav_f1)"><ellipse cx="96.491" cy="35.1231" rx="29.5007" ry="30.1492" transform="rotate(76.9243 96.491 35.1231)" fill="#FC413D"/></g>
      <g filter="url(#ag_fav_f2)"><ellipse cx="9.02988" cy="41.6647" rx="30.832" ry="39.9417" transform="rotate(74.1257 9.02988 41.6647)" fill="#00B95C"/></g>
      <g filter="url(#ag_fav_f3)"><ellipse cx="11.2212" cy="42.8915" rx="30.22" ry="33.2695" transform="rotate(45.6065 11.2212 42.8915)" fill="#00B95C"/></g>
      <g filter="url(#ag_fav_f4)"><ellipse cx="75.7546" cy="104.822" rx="29.0177" ry="27.943" transform="rotate(76.9243 75.7546 104.822)" fill="#3186FF"/></g>
      <g filter="url(#ag_fav_f5)"><ellipse cx="33.5661" cy="35.4043" rx="33.5661" ry="35.4043" transform="matrix(-0.409539 0.912293 -0.912294 -0.409537 101.25 -15.1674)" fill="#FBBC04"/></g>
      <g filter="url(#ag_fav_f6)"><path d="M2.56802 149.695C-15.8116 142.48 15.5987 83.1163 23.4093 63.2203C31.22 43.3244 52.4514 33.0447 70.831 40.26C89.2107 47.4753 110.996 87.2162 103.185 107.112C95.3742 127.008 20.9477 156.91 2.56802 149.695Z" fill="#3186FF"/></g>
      <g filter="url(#ag_fav_f7)"><path d="M113.934 75.8079C109.013 81.5509 96.1724 78.6224 85.253 69.2667C74.3335 59.911 69.4704 47.6711 74.391 41.928C79.3116 36.185 92.1525 39.1136 103.072 48.4692C113.991 57.8249 118.855 70.0648 113.934 75.8079Z" fill="#749BFF"/></g>
      <g filter="url(#ag_fav_f8)"><ellipse cx="92.611" cy="23.7962" rx="44.2411" ry="27.5016" transform="rotate(34.0763 92.611 23.7962)" fill="#FC413D"/></g>
      <g filter="url(#ag_fav_f9)"><ellipse cx="23.4949" cy="29.5887" rx="23.7071" ry="13.7869" transform="rotate(112.516 23.4949 29.5887)" fill="#FFEE48"/></g>
    </g>
  </g>
  <defs>
    <filter id="ag_fav_f0" x="2.49348" y="-26.5423" width="69.0899" height="61.2525" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB"><feGaussianBlur stdDeviation="3.89034"/></filter>
    <filter id="ag_fav_f1" x="28.7524" y="-32.0333" width="135.477" height="134.313" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB"><feGaussianBlur stdDeviation="18.8078"/></filter>
    <filter id="ag_fav_f2" x="-62.2884" y="-21.9253" width="142.637" height="127.18" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB"><feGaussianBlur stdDeviation="15.9884"/></filter>
    <filter id="ag_fav_f3" x="-52.5697" y="-20.8346" width="127.582" height="127.452" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB"><feGaussianBlur stdDeviation="15.9884"/></filter>
    <filter id="ag_fav_f4" x="17.3619" y="45.4646" width="116.786" height="118.715" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB"><feGaussianBlur stdDeviation="15.1937"/></filter>
    <filter id="ag_fav_f5" x="-7.44765" y="-60.4737" width="125.303" height="122.858" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB"><feGaussianBlur stdDeviation="13.7698"/></filter>
    <filter id="ag_fav_f6" x="-27.7086" y="13.3597" width="157.119" height="162.029" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB"><feGaussianBlur stdDeviation="12.297"/></filter>
    <filter id="ag_fav_f7" x="50.4638" y="16.981" width="87.3973" height="83.7738" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB"><feGaussianBlur stdDeviation="11.0036"/></filter>
    <filter id="ag_fav_f8" x="34.2604" y="-28.457" width="116.701" height="104.506" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB"><feGaussianBlur stdDeviation="9.29385"/></filter>
    <filter id="ag_fav_f9" x="-15.1522" y="-15.9493" width="77.2941" height="91.076" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB"><feGaussianBlur stdDeviation="11.5027"/></filter>
  </defs>
</svg>"##;

const SVG_HARNESS_HERMES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 18.5c4.6-1.1 8.7-4.1 11.7-8.6L21 4.5l-1.7 6.8c-1.5 3.6-4.6 6.1-8.8 7.2"/><path d="M8 14h6.5"/><path d="M10.5 10h6"/></svg>"##;

const SVG_HARNESS_PI: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path fill="#000" fill-rule="evenodd" d="M3 2h13v3h3v8h-3v3H9v6H3zM9 7v4h5V7zM17 18h4v4h-4z"/></svg>"##;

const SVG_HARNESS_FLSH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="28" height="28" viewBox="0 0 28 28"><path fill="#000" d="M14 1 27 27h-3.1L15.4 10v17h-2.8V10L4.1 27H1Z"/></svg>"##;

const SVG_HARNESS_OPENCODE_DARK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="320" viewBox="96 96 320 320"><path fill="#5A5858" d="M320 224v128H192V224z"/><path fill="#F1ECEC" fill-rule="evenodd" d="M384 416H128V96h256zM320 160H192v192h128z"/></svg>"##;

const SVG_HARNESS_OPENCODE_LIGHT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="320" viewBox="96 96 320 320"><path fill="#9A9696" d="M320 224v128H192V224z"/><path fill="#2C2A2A" fill-rule="evenodd" d="M384 416H128V96h256zM320 160H192v192h128z"/></svg>"##;

// Credit provider paths from PROVIDER_MARKS in `icons.tsx`.
const SVG_OPENROUTER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="19.8 17.2 365.6 258.3"><path fill="currentColor" d="M303.9475 17.19926c42.79734 0 77.48933 34.69327 77.48933 77.48933s-34.69199 77.48933-77.48933 77.48933l76.86166 76.86244c9.76367 9.76313 2.84903 26.45667-10.95697 26.45667h-220.88335c-71.32686 0-129.14889-57.82202-129.14889-129.14889S77.64197 17.19926 148.96884 17.19926h154.97866ZM148.96884 68.85881c-42.79607 0-77.48933 34.69327-77.48933 77.48933s34.69327 77.48933 77.48933 77.48933 77.48933-34.69327 77.48933-77.48933-34.69327-77.48933-77.48933-77.48933Z"/></svg>"##;

const SVG_ELEVENLABS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path fill="currentColor" d="M8 3h3v18H8zM13 3h3v18h-3z"/></svg>"##;

// Meshy has no mark in PROVIDER_MARKS. Use a wireframe cube for 3D credits.
const SVG_MESHY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"><path d="M12 2 22 7.5v9L12 22 2 16.5v-9L12 2ZM2 7.5 12 13l10-5.5M12 13v9"/></svg>"##;

// Exact UI vector glyphs from `f53195ef8^:apps/desktop/src/ui/icons.tsx` and `side-toggle.tsx`.

const SVG_SEARCH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round"><circle cx="11" cy="11" r="7"/><path d="M20 20l-4-4"/></svg>"##;

const SVG_HOME: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linejoin="round"><path d="M3 11l9-7 9 7v9a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z"/></svg>"##;

const SVG_TERMINALS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M7 9l3 3-3 3M13 15h4"/></svg>"##;

const SVG_TIMELINE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round"><path d="M3 6h7M14 6h7M3 12h11M6 18h14M16 3v18"/></svg>"##;

const SVG_SETTINGS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/></svg>"##;

const SVG_PR: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="5" r="2.2"/><circle cx="6" cy="19" r="2.2"/><circle cx="18" cy="19" r="2.2"/><path d="M6 7.2v9.6M18 16.8V10a3 3 0 0 0-3-3h-4M13 4.5L10.5 7 13 9.5"/></svg>"##;

const SVG_BELL: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9a6 6 0 0 1 12 0c0 5 2 6.5 2 6.5H4S6 14 6 9"/><path d="M10 19a2 2 0 0 0 4 0"/></svg>"##;

const SVG_EXTERNAL_LINK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 4h6v6M20 4l-9 9M19 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1h5"/></svg>"##;

const SVG_SIDEBAR_TOGGLE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/></svg>"##;

const SVG_CHEVRON_RIGHT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6l6 6-6 6"/></svg>"##;

const SVG_CHEVRON_LEFT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><path d="M15 6l-6 6 6 6"/></svg>"##;

const SVG_CHEVRON_UP: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><path d="M6 15l6-6 6 6"/></svg>"##;

const SVG_CHEVRON_DOWN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9l6 6 6-6"/></svg>"##;

const SVG_ARROW_LEFT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M19 12H5M11 6l-6 6 6 6"/></svg>"##;

const SVG_PLUS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round"><path d="M12 5v14M5 12h14"/></svg>"##;

const SVG_FOLDER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linejoin="round"><path d="M3 6.5A1.5 1.5 0 0 1 4.5 5H10l2 2.5h7.5A1.5 1.5 0 0 1 21 9v9.5a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18.5z"/></svg>"##;

const SVG_FOLDER_OPEN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v2"/><path d="M3 19h15.5a2 2 0 0 0 1.9-1.4l1.6-5.6H6.2L4 19z"/></svg>"##;

const SVG_FILE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linejoin="round"><path d="M6 2.5h8l4.5 4.5v14.5H6z"/><path d="M14 2.5V7h4.5"/></svg>"##;

const SVG_CHANGES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round"><path d="M12 4v8M8 8h8M8 18h8"/></svg>"##;

const SVG_ARTIFACTS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2"/><path d="M3 9h18M9 21V9"/></svg>"##;

const SVG_SUBAGENTS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="6" r="2.5"/><circle cx="18" cy="18" r="2.5"/><path d="M6 8.5V13a5 5 0 0 0 5 5h4.5"/></svg>"##;

const SVG_MIC: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5.5 11a6.5 6.5 0 0 0 13 0M12 17.5V21"/></svg>"##;

const SVG_STOP: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="#000"><rect x="5" y="5" width="14" height="14" rx="2.5"/></svg>"##;

const SVG_SEND: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 19V5M6 11l6-6 6 6"/></svg>"##;

const SVG_CLOSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2.2" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>"##;

const SVG_REFRESH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 11a8 8 0 0 0-14-4L4 9M4 5v4h4M4 13a8 8 0 0 0 14 4l2-2M20 19v-4h-4"/></svg>"##;

const SVG_CHECK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg>"##;

const SVG_ALERT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10.3 3.9 2.6 17.5a2 2 0 0 0 1.7 3h15.4a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z"/><path d="M12 9v4.5"/><circle cx="12" cy="17" r="1" fill="#000" stroke="none"/></svg>"##;
const SVG_WRITE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-6"/><path d="M18.5 3.5a2.1 2.1 0 0 1 3 3L13 15l-4 1 1-4z"/></svg>"##;
const SVG_UNDO: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 14L4 9l5-5M4 9h11a5 5 0 0 1 0 10h-4"/></svg>"##;
const SVG_REDO: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 14l5-5-5-5M20 9H9a5 5 0 000 10h2"/></svg>"##;
const SVG_TRASH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18M8 6V4h8v2M19 6l-1 14H6L5 6"/></svg>"##;
const SVG_SLIDERS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6h16M4 12h16M4 18h16"/><circle cx="9" cy="6" r="2" fill="#000"/><circle cx="15" cy="12" r="2" fill="#000"/><circle cx="10" cy="18" r="2" fill="#000"/></svg>"##;
const SVG_LAPTOP: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="5" width="16" height="11" rx="1.5"/><path d="M2 19h20"/></svg>"##;
const SVG_MACHINES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3 4h18v6H3z M3 14h18v6H3z M7 7h.1M7 17h.1"/></svg>"##;
const SVG_USER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="8" r="4"/><path d="M4.5 20a7.5 7.5 0 0 1 15 0"/></svg>"##;
const SVG_KEY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="7.5" cy="15.5" r="5.5"/><path d="m21 2-9.6 9.6M15.5 7.5l3 3L22 7l-3-3"/></svg>"##;
const SVG_BOOK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20V3H6.5A2.5 2.5 0 0 0 4 5.5z"/><path d="M4 19.5A2.5 2.5 0 0 0 6.5 22H20v-5"/></svg>"##;
const SVG_SKILL: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 19l9-9"/><path d="M14 4l1.2 2.8L18 8l-2.8 1.2L14 12l-1.2-2.8L10 8l2.8-1.2z"/><path d="M19 13l.6 1.4L21 15l-1.4.6L19 17l-.6-1.4L17 15l1.4-.6z"/></svg>"##;
const SVG_PLUGIN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10 4a2 2 0 1 1 4 0v2h4a1 1 0 0 1 1 1v4h-2a2 2 0 1 0 0 4h2v4a1 1 0 0 1-1 1h-4v-2a2 2 0 1 0-4 0v2H6a1 1 0 0 1-1-1v-4h2a2 2 0 1 0 0-4H5V7a1 1 0 0 1 1-1h4z"/></svg>"##;
const SVG_VOICE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 10v4M8 6.5v11M12 3.5v17M16 7.5v9M20 10v4"/></svg>"##;
const SVG_ERASER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M8 20l-4.4-4.4a2 2 0 010-2.8l9.2-9.2a2 2 0 012.8 0l4.8 4.8a2 2 0 010 2.8L11.6 20zM8.2 8.2l7.6 7.6M8 20h13"/></svg>"##;
const SVG_MORE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="#000"><circle cx="5" cy="12" r="1.8"/><circle cx="12" cy="12" r="1.8"/><circle cx="19" cy="12" r="1.8"/></svg>"##;

/// Supported coding-agent harnesses with dedicated bare vector SVG marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HarnessKind {
    Claude,
    Codex,
    Antigravity,
    Hermes,
    Pi,
    Flsh,
    OpenCode,
    Other,
}

impl HarnessKind {
    const fn svg_bytes(self, dark: bool) -> Option<&'static [u8]> {
        match self {
            Self::Claude => Some(SVG_HARNESS_CLAUDE),
            Self::Codex => Some(SVG_HARNESS_CODEX),
            Self::Antigravity => Some(SVG_HARNESS_AGY),
            Self::Hermes => Some(SVG_HARNESS_HERMES),
            Self::Pi => Some(SVG_HARNESS_PI),
            Self::Flsh => Some(SVG_HARNESS_FLSH),
            Self::OpenCode => Some(if dark {
                SVG_HARNESS_OPENCODE_DARK
            } else {
                SVG_HARNESS_OPENCODE_LIGHT
            }),
            Self::Other => None,
        }
    }

    const fn uses_native_colors(self) -> bool {
        matches!(self, Self::Antigravity | Self::OpenCode)
    }

    fn brand_color(self, palette: &BeepPalette) -> Hsla {
        match self {
            Self::Claude => Hsla::from(rgb(0xD97757)),
            Self::Codex => {
                if palette.dark {
                    Hsla::from(rgb(0xD4D6DC))
                } else {
                    palette.fg
                }
            }
            Self::Antigravity => Hsla::from(rgb(0x7C86F5)),
            Self::Hermes => {
                if palette.dark {
                    Hsla::from(rgb(0xE9A84A))
                } else {
                    Hsla::from(rgb(0xC88418))
                }
            }
            Self::Pi => Hsla::from(rgb(0xB18CE0)),
            Self::Flsh => Hsla::from(rgb(0x3B9B7A)),
            Self::OpenCode => {
                if palette.dark {
                    Hsla::from(rgb(0xF1ECEC))
                } else {
                    Hsla::from(rgb(0x2C2A2A))
                }
            }
            Self::Other => palette.muted,
        }
    }
}

/// Normalizes an agent/harness identifier (`"claude"`, `"codex"`, `"agy"`, etc.) to [`HarnessKind`].
pub fn classify_harness(agent: &str) -> HarnessKind {
    let trimmed = agent.trim();
    if trimmed.eq_ignore_ascii_case("claude")
        || trimmed.eq_ignore_ascii_case("claude-code")
        || trimmed.eq_ignore_ascii_case("claude_code")
    {
        HarnessKind::Claude
    } else if trimmed.eq_ignore_ascii_case("codex") || trimmed.eq_ignore_ascii_case("openai") {
        HarnessKind::Codex
    } else if trimmed.eq_ignore_ascii_case("agy") || trimmed.eq_ignore_ascii_case("antigravity") {
        HarnessKind::Antigravity
    } else if trimmed.eq_ignore_ascii_case("hermes") {
        HarnessKind::Hermes
    } else if trimmed.eq_ignore_ascii_case("pi") {
        HarnessKind::Pi
    } else if trimmed.eq_ignore_ascii_case("flsh")
        || trimmed.eq_ignore_ascii_case("flashmind")
        || trimmed.eq_ignore_ascii_case("beep")
    {
        HarnessKind::Flsh
    } else if trimmed.eq_ignore_ascii_case("opencode") || trimmed.eq_ignore_ascii_case("open-code")
    {
        HarnessKind::OpenCode
    } else {
        HarnessKind::Other
    }
}

/// Brand color associated with a coding-agent harness mark.
pub fn harness_color(agent: &str, palette: &BeepPalette) -> Hsla {
    classify_harness(agent).brand_color(palette)
}

/// Returns the cached 2x HiDPI [`RenderImage`] for a bare coding-agent harness vector mark.
pub fn harness_icon_image(
    agent: &str,
    size_px: f32,
    palette: &BeepPalette,
) -> Option<Arc<RenderImage>> {
    let kind = classify_harness(agent);
    let svg_bytes = kind.svg_bytes(palette.dark)?;
    let color = kind.brand_color(palette);
    cached_raster_svg(
        RasterIconKey::Harness(kind, palette.dark),
        svg_bytes,
        size_px,
        color,
        kind.uses_native_colors(),
    )
}

/// Renders a bare `16px` crisp 2x HiDPI harness vector SVG mark (zero box border, zero background).
pub fn render_harness_icon(agent: &str, palette: &BeepPalette) -> AnyElement {
    render_harness_icon_sized(agent, HARNESS_BADGE_SIZE_PX, palette)
}

/// Renders a bare `size_px` crisp 2x HiDPI harness vector SVG mark (zero box border, zero background).
pub fn render_harness_icon_sized(agent: &str, size_px: f32, palette: &BeepPalette) -> AnyElement {
    render_mark(harness_icon_image(agent, size_px, palette), size_px, || {
        harness_color(agent, palette)
    })
}

/// Renders a credit provider's mark, or a muted dot for an unknown provider.
pub fn render_provider_credit_icon(
    provider: &str,
    size_px: f32,
    palette: &BeepPalette,
) -> AnyElement {
    render_mark(
        provider_credit_image(provider, size_px, palette),
        size_px,
        || palette.muted,
    )
}

fn provider_credit_image(
    provider: &str,
    size_px: f32,
    palette: &BeepPalette,
) -> Option<Arc<RenderImage>> {
    let provider = provider.trim();
    let (key, svg) = if provider.eq_ignore_ascii_case("openrouter") {
        (RasterIconKey::OpenRouter, SVG_OPENROUTER)
    } else if provider.eq_ignore_ascii_case("elevenlabs") {
        (RasterIconKey::ElevenLabs, SVG_ELEVENLABS)
    } else if provider.eq_ignore_ascii_case("meshy") {
        (RasterIconKey::Meshy, SVG_MESHY)
    } else {
        let agent = if provider.eq_ignore_ascii_case("ai_credits")
            || provider.eq_ignore_ascii_case("google")
        {
            "agy"
        } else if provider.eq_ignore_ascii_case("anthropic") {
            "claude"
        } else {
            provider
        };
        return harness_icon_image(agent, size_px, palette);
    };

    cached_raster_svg(key, svg, size_px, palette.fg, false)
}

fn render_mark(
    image: Option<Arc<RenderImage>>,
    size_px: f32,
    fallback_color: impl FnOnce() -> Hsla,
) -> AnyElement {
    if let Some(rendered) = image {
        img(rendered)
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .into_any_element()
    } else {
        let color = fallback_color();
        let dot_px = (size_px * 0.42).round().max(5.0);
        div()
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(div().w(px(dot_px)).h(px(dot_px)).rounded_full().bg(color))
            .into_any_element()
    }
}

/// Renders a deterministic colored project swatch (`7x7` rounded `2px` square when `square == true`,
/// or `7x7` circular dot when `square == false`, with zero border).
pub fn render_project_swatch(color_index: u8, square: bool) -> AnyElement {
    let color = swatch_color(color_index);
    if square {
        div()
            .w(px(PROJECT_SQUARE_SIZE_PX))
            .h(px(PROJECT_SQUARE_SIZE_PX))
            .flex_shrink_0()
            .rounded(px(2.0))
            .bg(color)
            .into_any_element()
    } else {
        div()
            .w(px(STATUS_DOT_SIZE_PX))
            .h(px(STATUS_DOT_SIZE_PX))
            .flex_shrink_0()
            .rounded_full()
            .bg(color)
            .into_any_element()
    }
}

/// Resolves the indicator dot color for a paired machine (swatch color when online, dim gray offline).
pub fn machine_dot_color(online: bool, color_index: u8, palette: &BeepPalette) -> Hsla {
    if online {
        swatch_color(color_index)
    } else {
        palette.dim.opacity(0.65)
    }
}

/// Renders a `7x7` machine connectivity status dot (swatch color when online, dim gray when offline).
pub fn render_machine_dot(online: bool, color_index: u8, palette: &BeepPalette) -> AnyElement {
    div()
        .w(px(STATUS_DOT_SIZE_PX))
        .h(px(STATUS_DOT_SIZE_PX))
        .flex_shrink_0()
        .rounded_full()
        .bg(machine_dot_color(online, color_index, palette))
        .into_any_element()
}

/// Named UI vector glyphs available across sidebar, top bar, composer, and workspace panes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UiGlyph {
    Search,
    Home,
    Terminals,
    Timeline,
    Settings,
    Pr,
    Bell,
    ExternalLink,
    SplitDown,
    SidebarToggle,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    ChevronDown,
    ArrowLeft,
    Plus,
    Folder,
    FolderOpen,
    File,
    Changes,
    Artifacts,
    Subagents,
    Mic,
    Stop,
    Send,
    Close,
    Refresh,
    Check,
    Alert,
    Write,
    More,
    Undo,
    Redo,
    Trash,
    Eraser,
    Sliders,
    Laptop,
    Machines,
    User,
    Key,
    Book,
    Skill,
    Plugin,
    Voice,
}

impl UiGlyph {
    /// Backwards-compatible alias for [`UiGlyph::Pr`].
    #[allow(non_upper_case_globals)]
    pub const PullRequest: Self = Self::Pr;

    /// Every glyph.
    pub const ALL: [Self; 44] = [
        Self::Search,
        Self::Home,
        Self::Terminals,
        Self::Timeline,
        Self::Settings,
        Self::Pr,
        Self::Bell,
        Self::ExternalLink,
        Self::SplitDown,
        Self::SidebarToggle,
        Self::ChevronLeft,
        Self::ChevronRight,
        Self::ChevronUp,
        Self::ChevronDown,
        Self::ArrowLeft,
        Self::Plus,
        Self::Folder,
        Self::FolderOpen,
        Self::File,
        Self::Changes,
        Self::Artifacts,
        Self::Subagents,
        Self::Mic,
        Self::Stop,
        Self::Send,
        Self::Close,
        Self::Refresh,
        Self::Check,
        Self::Alert,
        Self::Write,
        Self::More,
        Self::Undo,
        Self::Redo,
        Self::Trash,
        Self::Eraser,
        Self::Sliders,
        Self::Laptop,
        Self::Machines,
        Self::User,
        Self::Key,
        Self::Book,
        Self::Skill,
        Self::Plugin,
        Self::Voice,
    ];

    const fn svg_bytes(self) -> &'static [u8] {
        match self {
            Self::Search => SVG_SEARCH,
            Self::Home => SVG_HOME,
            Self::Terminals => SVG_TERMINALS,
            Self::Timeline => SVG_TIMELINE,
            Self::Settings => SVG_SETTINGS,
            Self::Pr => SVG_PR,
            Self::Bell => SVG_BELL,
            Self::ExternalLink => SVG_EXTERNAL_LINK,
            Self::SplitDown => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 12h18 M12 14.5v3.5m-2-1.8l2 1.8 2-1.8"/></svg>"##,
            Self::SidebarToggle => SVG_SIDEBAR_TOGGLE,
            Self::ChevronLeft => SVG_CHEVRON_LEFT,
            Self::ChevronRight => SVG_CHEVRON_RIGHT,
            Self::ChevronUp => SVG_CHEVRON_UP,
            Self::ChevronDown => SVG_CHEVRON_DOWN,
            Self::ArrowLeft => SVG_ARROW_LEFT,
            Self::Plus => SVG_PLUS,
            Self::Folder => SVG_FOLDER,
            Self::FolderOpen => SVG_FOLDER_OPEN,
            Self::File => SVG_FILE,
            Self::Changes => SVG_CHANGES,
            Self::Artifacts => SVG_ARTIFACTS,
            Self::Subagents => SVG_SUBAGENTS,
            Self::Mic => SVG_MIC,
            Self::Stop => SVG_STOP,
            Self::Send => SVG_SEND,
            Self::Close => SVG_CLOSE,
            Self::Refresh => SVG_REFRESH,
            Self::Check => SVG_CHECK,
            Self::Alert => SVG_ALERT,
            Self::Write => SVG_WRITE,
            Self::More => SVG_MORE,
            Self::Undo => SVG_UNDO,
            Self::Redo => SVG_REDO,
            Self::Trash => SVG_TRASH,
            Self::Eraser => SVG_ERASER,
            Self::Sliders => SVG_SLIDERS,
            Self::Laptop => SVG_LAPTOP,
            Self::Machines => SVG_MACHINES,
            Self::User => SVG_USER,
            Self::Key => SVG_KEY,
            Self::Book => SVG_BOOK,
            Self::Skill => SVG_SKILL,
            Self::Plugin => SVG_PLUGIN,
            Self::Voice => SVG_VOICE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum RasterIconKey {
    Glyph(UiGlyph),
    Harness(HarnessKind, bool),
    OpenRouter,
    ElevenLabs,
    Meshy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct IconCacheKey {
    key: RasterIconKey,
    raster_px: u32,
    color_rgba: u32,
}

static ICON_CACHE: OnceLock<RwLock<HashMap<IconCacheKey, Arc<RenderImage>>>> = OnceLock::new();

fn icon_cache() -> &'static RwLock<HashMap<IconCacheKey, Arc<RenderImage>>> {
    ICON_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn quantize_hsla_rgba(color: Hsla) -> ([u8; 4], u32) {
    let rgba = Rgba::from(color);
    let bytes = [
        (rgba.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    ];
    (bytes, u32::from_be_bytes(bytes))
}

fn hidpi_raster_px(size_px: f32) -> u32 {
    if !size_px.is_finite() || size_px <= 0.0 {
        return 2;
    }
    ((size_px * 2.0).round() as u32).clamp(2, 512)
}

fn cached_raster_svg(
    key: RasterIconKey,
    svg_bytes: &[u8],
    size_px: f32,
    color: Hsla,
    preserve_native_colors: bool,
) -> Option<Arc<RenderImage>> {
    let raster_px = hidpi_raster_px(size_px);
    let (tint_rgba, packed_rgba) = quantize_hsla_rgba(color);
    let cache_key = IconCacheKey {
        key,
        raster_px,
        color_rgba: if preserve_native_colors {
            u32::from(tint_rgba[3])
        } else {
            packed_rgba
        },
    };

    {
        let guard = icon_cache()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = guard.get(&cache_key) {
            return Some(Arc::clone(existing));
        }
    }

    let rendered = rasterize_svg_2x(svg_bytes, raster_px, tint_rgba, preserve_native_colors)?;

    let mut guard = icon_cache()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard
        .entry(cache_key)
        .or_insert_with(|| Arc::clone(&rendered));
    Some(Arc::clone(entry))
}

/// Rasterizes `svg_bytes` at `raster_px x raster_px` (`2x` HiDPI) into a straight-alpha `BGRA8` [`RenderImage`].
fn rasterize_svg_2x(
    svg_bytes: &[u8],
    raster_px: u32,
    tint_rgba: [u8; 4],
    preserve_native_colors: bool,
) -> Option<Arc<RenderImage>> {
    if svg_bytes.is_empty() || raster_px == 0 {
        return None;
    }

    let options = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(svg_bytes, &options).ok()?;
    let src_w = tree.size().width();
    let src_h = tree.size().height();
    if !(src_w > 0.0 && src_h > 0.0) {
        return None;
    }

    let mut pixmap = resvg::tiny_skia::Pixmap::new(raster_px, raster_px)?;
    let scale = (raster_px as f32 / src_w).min(raster_px as f32 / src_h);
    let offset_x = (raster_px as f32 - src_w * scale) * 0.5;
    let offset_y = (raster_px as f32 - src_h * scale) * 0.5;
    let transform =
        resvg::tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, offset_x, offset_y);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    let mut raw = pixmap.take();
    let [tr, tg, tb, ta] = tint_rgba;

    if preserve_native_colors {
        for px_bytes in raw.as_chunks_mut::<4>().0 {
            let pm_a = u32::from(px_bytes[3]);
            if pm_a == 0 || ta == 0 {
                *px_bytes = [0, 0, 0, 0];
            } else {
                let r = ((u32::from(px_bytes[0]) * 255 + pm_a / 2) / pm_a).min(255) as u8;
                let g = ((u32::from(px_bytes[1]) * 255 + pm_a / 2) / pm_a).min(255) as u8;
                let b = ((u32::from(px_bytes[2]) * 255 + pm_a / 2) / pm_a).min(255) as u8;
                let out_a = ((pm_a * u32::from(ta) + 127) / 255) as u8;
                *px_bytes = [b, g, r, out_a];
            }
        }
    } else {
        for px_bytes in raw.as_chunks_mut::<4>().0 {
            let mask_a = u32::from(px_bytes[3]);
            let out_a = ((mask_a * u32::from(ta) + 127) / 255) as u8;
            if out_a == 0 {
                *px_bytes = [0, 0, 0, 0];
            } else {
                *px_bytes = [tb, tg, tr, out_a];
            }
        }
    }

    let buffer = image::RgbaImage::from_raw(raster_px, raster_px, raw)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

/// Returns the cached 2x HiDPI [`RenderImage`] for any [`UiGlyph`] at `size_px` tinted with `color`.
pub fn glyph_image(glyph: UiGlyph, size_px: f32, color: Hsla) -> Option<Arc<RenderImage>> {
    cached_raster_svg(
        RasterIconKey::Glyph(glyph),
        glyph.svg_bytes(),
        size_px,
        color,
        false,
    )
}

/// Renders any [`UiGlyph`] at `size_px` (rasterized at 2x HiDPI via `resvg`) tinted with `color`.
pub fn render_glyph(glyph: UiGlyph, size_px: f32, color: Hsla) -> AnyElement {
    if let Some(rendered) = glyph_image(glyph, size_px, color) {
        img(rendered)
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .into_any_element()
    } else {
        div()
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .into_any_element()
    }
}

/// Magnifying-glass search glyph (`14px`).
pub fn search(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Search, 14.0, color)
}

/// Home house glyph (`14px`).
pub fn home(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Home, 14.0, color)
}

/// Terminals prompt window glyph (`14px`).
pub fn terminals(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Terminals, 14.0, color)
}

/// Timeline lanes glyph (`14px`).
pub fn timeline(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Timeline, 14.0, color)
}

/// Settings gear glyph (`14px`).
pub fn settings(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Settings, 14.0, color)
}

/// Pull request branch glyph (`13px`).
pub fn pr(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Pr, 13.0, color)
}

/// Notification bell glyph (`14px`).
pub fn bell(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Bell, 14.0, color)
}

/// Open external link / window glyph (`13px`).
pub fn external_link(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::ExternalLink, 13.0, color)
}

/// Sidebar collapse/expand rail glyph (`15px`).
pub fn sidebar_toggle(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::SidebarToggle, 15.0, color)
}

/// Collapsible tree twist chevron (`10px`): points down when `expanded`, right when folded.
pub fn chevron(expanded: bool, color: Hsla) -> AnyElement {
    let glyph = if expanded {
        UiGlyph::ChevronDown
    } else {
        UiGlyph::ChevronRight
    };
    render_glyph(glyph, 10.0, color)
}

/// Small downward dropdown chevron (`10px`).
pub fn chevron_down(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::ChevronDown, 10.0, color)
}

/// Small leftward chevron (`11px`).
pub fn chevron_left(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::ChevronLeft, 11.0, color)
}

/// Small upward chevron (`10px`).
pub fn chevron_up(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::ChevronUp, 10.0, color)
}

/// Back arrow glyph (`13px`).
pub fn arrow_left(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::ArrowLeft, 13.0, color)
}

/// Plus action glyph (`13px`).
pub fn plus(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Plus, 13.0, color)
}

/// Folder directory glyph (`13px`).
pub fn folder(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Folder, 13.0, color)
}

/// Expanded folder directory glyph (`13px`).
pub fn folder_open(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::FolderOpen, 13.0, color)
}

/// Document file glyph (`13px`).
pub fn file(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::File, 13.0, color)
}

/// Diff / changes plus-minus glyph (`13px`).
pub fn changes(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Changes, 13.0, color)
}

/// Artifacts split layout glyph (`13px`).
pub fn artifacts(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Artifacts, 13.0, color)
}

/// Subagents branch graph glyph (`13px`).
pub fn subagents(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Subagents, 13.0, color)
}

/// Microphone dictation glyph (`14px`).
pub fn mic(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Mic, 14.0, color)
}

/// Stop square glyph (`14px`).
pub fn stop(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Stop, 14.0, color)
}

/// Send upward arrow glyph (`15px`).
pub fn send(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Send, 15.0, color)
}

/// Close cross glyph (`12px`).
pub fn close(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Close, 12.0, color)
}

/// Sync / refresh arrows glyph (`14px`).
pub fn refresh(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Refresh, 14.0, color)
}

/// Checkmark glyph (`13px`).
pub fn check(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Check, 13.0, color)
}

/// Warning alert triangle glyph (`14px`).
pub fn alert(color: Hsla) -> AnyElement {
    render_glyph(UiGlyph::Alert, 14.0, color)
}

/// Formats byte counts in compact decimal disk units matching Beep's `format.ts`
/// (`54 GB`, `6.5 GB`, `1.1 TB`, `512 B`).
pub fn format_bytes_compact(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if bytes < 1_000 {
        return format!("{bytes} B");
    }

    let mut value = bytes as f64;
    let mut unit_idx = 0usize;
    while value >= 999.5 && unit_idx < UNITS.len() - 1 {
        value /= 1_000.0;
        unit_idx += 1;
    }

    if value >= 10.0 {
        format!("{} {}", value.round() as u64, UNITS[unit_idx])
    } else {
        let tenths = (value * 10.0).round() as u64;
        if tenths >= 100 || tenths.is_multiple_of(10) {
            format!("{} {}", tenths / 10, UNITS[unit_idx])
        } else {
            format!("{}.{} {}", tenths / 10, tenths % 10, UNITS[unit_idx])
        }
    }
}

/// Formats a millisecond timestamp relative to `now_ms` in compact form
/// (`now`, `2m ago`, `15h ago`, `1d ago`).
pub fn format_relative_time_compact(updated_ms: i64, now_ms: i64) -> String {
    if updated_ms <= 0 || now_ms <= updated_ms {
        return "now".to_owned();
    }

    let delta_secs = (now_ms - updated_ms) / 1_000;
    if delta_secs < 60 {
        "now".to_owned()
    } else if delta_secs < 3_600 {
        format!("{}m ago", delta_secs / 60)
    } else if delta_secs < 86_400 {
        format!("{}h ago", delta_secs / 3_600)
    } else if delta_secs < 86_400 * 30 {
        format!("{}d ago", delta_secs / 86_400)
    } else if delta_secs < 86_400 * 365 {
        format!("{}mo ago", delta_secs / (86_400 * 30))
    } else {
        format!("{}y ago", delta_secs / (86_400 * 365))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{
        HarnessKind, PROJECT_SQUARE_SIZE_PX, STATUS_DOT_SIZE_PX, SVG_HARNESS_AGY,
        SVG_HARNESS_CLAUDE, SVG_HARNESS_CODEX, SVG_HARNESS_FLSH, SVG_HARNESS_HERMES,
        SVG_HARNESS_OPENCODE_DARK, SVG_HARNESS_OPENCODE_LIGHT, SVG_HARNESS_PI, UiGlyph,
        classify_harness, format_bytes_compact, format_relative_time_compact, glyph_image,
        harness_color, harness_icon_image, machine_dot_color, provider_credit_image,
    };
    use crate::theme::{BeepPalette, swatch_color};
    use gpui_kit::{Hsla, rgb};

    #[test]
    fn classifies_harnesses_and_maps_brand_colors() {
        let dark = BeepPalette::dark();
        let light = BeepPalette::light();

        assert_eq!(classify_harness("claude"), HarnessKind::Claude);
        assert_eq!(classify_harness("Claude-Code"), HarnessKind::Claude);
        assert_eq!(classify_harness("codex"), HarnessKind::Codex);
        assert_eq!(classify_harness("openai"), HarnessKind::Codex);
        assert_eq!(classify_harness("agy"), HarnessKind::Antigravity);
        assert_eq!(classify_harness("antigravity"), HarnessKind::Antigravity);
        assert_eq!(classify_harness("hermes"), HarnessKind::Hermes);
        assert_eq!(classify_harness("pi"), HarnessKind::Pi);
        assert_eq!(classify_harness("flsh"), HarnessKind::Flsh);
        assert_eq!(classify_harness("opencode"), HarnessKind::OpenCode);
        assert_eq!(classify_harness("custom-agent"), HarnessKind::Other);

        assert_eq!(harness_color("claude", &dark), Hsla::from(rgb(0xD97757)));
        assert_eq!(harness_color("codex", &dark), Hsla::from(rgb(0xD4D6DC)));
        assert_eq!(harness_color("codex", &light), light.fg);
        assert_eq!(harness_color("agy", &dark), Hsla::from(rgb(0x7C86F5)));
        assert_eq!(harness_color("hermes", &dark), Hsla::from(rgb(0xE9A84A)));
        assert_eq!(harness_color("pi", &dark), Hsla::from(rgb(0xB18CE0)));
        assert_eq!(harness_color("flsh", &dark), Hsla::from(rgb(0x3B9B7A)));
        assert_eq!(harness_color("unknown", &dark), dark.muted);

        assert_eq!(PROJECT_SQUARE_SIZE_PX, 7.0);
        assert_eq!(STATUS_DOT_SIZE_PX, 7.0);
    }

    #[test]
    fn machine_dot_uses_swatch_when_online_and_dim_offline() {
        let palette = BeepPalette::dark();
        assert_eq!(machine_dot_color(true, 3, &palette), swatch_color(3));
        assert_eq!(
            machine_dot_color(false, 3, &palette),
            palette.dim.opacity(0.65)
        );
    }

    #[test]
    fn all_embedded_svg_glyphs_and_harnesses_parse_and_rasterize_at_2x_hidpi() {
        let options = resvg::usvg::Options::default();
        let harness_svgs: &[&[u8]] = &[
            SVG_HARNESS_CLAUDE,
            SVG_HARNESS_CODEX,
            SVG_HARNESS_AGY,
            SVG_HARNESS_HERMES,
            SVG_HARNESS_PI,
            SVG_HARNESS_FLSH,
            SVG_HARNESS_OPENCODE_DARK,
            SVG_HARNESS_OPENCODE_LIGHT,
        ];

        for (idx, bytes) in harness_svgs.iter().enumerate() {
            let tree = resvg::usvg::Tree::from_data(bytes, &options);
            assert!(tree.is_ok(), "Harness SVG #{idx} failed to parse: {tree:?}");
        }

        let dark = BeepPalette::dark();
        let light = BeepPalette::light();

        for agent in ["claude", "codex", "agy", "hermes", "pi", "flsh", "opencode"] {
            for palette in [&dark, &light] {
                let img_first = harness_icon_image(agent, 16.0, palette)
                    .unwrap_or_else(|| panic!("harness {agent} failed to rasterize"));
                let size = img_first.size(0);
                assert_eq!((i32::from(size.width), i32::from(size.height)), (32, 32));

                let bytes = img_first.as_bytes(0).expect("harness bytes");
                let visible = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|px| px[3] > 0)
                    .count();
                assert!(
                    visible > 32,
                    "harness {agent} should have crisp visible pixels at 32x32, got {visible}"
                );

                // Bare transparent corners (zero ugly square box background or border around mark).
                assert_eq!(
                    &bytes[0..4],
                    &[0, 0, 0, 0],
                    "harness {agent} top-left corner must be transparent (no box border/fill)"
                );

                let img_cached =
                    harness_icon_image(agent, 16.0, palette).expect("cached harness image");
                assert!(Arc::ptr_eq(&img_first, &img_cached));
            }
        }

        assert_eq!(UiGlyph::PullRequest, UiGlyph::Pr);
        let tint = Hsla::from(rgb(0xD97757));
        for glyph in UiGlyph::ALL {
            let tree = resvg::usvg::Tree::from_data(glyph.svg_bytes(), &options);
            assert!(tree.is_ok(), "UiGlyph {glyph:?} failed to parse: {tree:?}");

            let img_first = glyph_image(glyph, 14.0, tint)
                .unwrap_or_else(|| panic!("UiGlyph {glyph:?} failed to rasterize"));
            let size = img_first.size(0);
            assert_eq!((i32::from(size.width), i32::from(size.height)), (28, 28));

            let bytes = img_first.as_bytes(0).expect("glyph bytes");
            let lit_px = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .find(|px| px[3] == 255)
                .or_else(|| bytes.as_chunks::<4>().0.iter().find(|px| px[3] > 64))
                .unwrap_or_else(|| panic!("UiGlyph {glyph:?} had no visible strokes"));
            // Straight BGRA8 for `#D97757`: B=0x57, G=0x77, R=0xD9.
            assert_eq!(
                [lit_px[0], lit_px[1], lit_px[2]],
                [0x57, 0x77, 0xD9],
                "UiGlyph {glyph:?} BGRA tint mismatch"
            );

            let img_cached = glyph_image(glyph, 14.0, tint).expect("cached glyph");
            assert!(Arc::ptr_eq(&img_first, &img_cached));
        }
    }

    #[test]
    fn antigravity_keeps_its_blended_colors_at_usage_strip_size() {
        let palette = BeepPalette::dark();
        let image = harness_icon_image("agy", 14.0, &palette).expect("Antigravity");
        let pixels = image.as_bytes(0).expect("BGRA pixels").as_chunks::<4>().0;
        // Only sample the opaque interior so edge coverage cannot count as a hue.
        for channel in 0..3 {
            assert!(
                pixels.iter().any(|pixel| {
                    pixel[3] == 255
                        && (0..3).all(|other| {
                            other == channel || pixel[channel] > pixel[other].saturating_add(15)
                        })
                }),
                "missing dominant BGRA channel {channel}"
            );
        }
    }

    #[test]
    fn provider_marks_render_at_2x_in_both_themes() {
        for palette in [BeepPalette::dark(), BeepPalette::light()] {
            for provider in ["openrouter", "elevenlabs", "meshy", "ai_credits"] {
                let image = provider_credit_image(provider, 14.0, &palette)
                    .unwrap_or_else(|| panic!("failed to rasterize {provider}"));
                let size = image.size(0);
                assert_eq!((i32::from(size.width), i32::from(size.height)), (28, 28));
                let pixels = image.as_bytes(0).expect("BGRA pixels").as_chunks::<4>().0;
                assert!(pixels.iter().any(|pixel| pixel[3] == 255), "{provider}");
            }

            for (provider, agent) in [
                ("ai_credits", "agy"),
                ("google", "agy"),
                ("antigravity", "agy"),
                ("openai", "codex"),
                ("anthropic", "claude"),
            ] {
                let mark = provider_credit_image(provider, 14.0, &palette).expect("provider");
                let harness = harness_icon_image(agent, 14.0, &palette).expect("harness");
                assert!(Arc::ptr_eq(&mark, &harness), "{provider}");
            }
            assert!(provider_credit_image("unknown", 14.0, &palette).is_none());
        }
    }

    #[test]
    fn formats_compact_disk_bytes_and_relative_timestamps() {
        assert_eq!(format_bytes_compact(0), "0 B");
        assert_eq!(format_bytes_compact(512), "512 B");
        assert_eq!(format_bytes_compact(850_000_000), "850 MB");
        assert_eq!(format_bytes_compact(6_500_000_000), "6.5 GB");
        assert_eq!(format_bytes_compact(54_000_000_000), "54 GB");
        assert_eq!(format_bytes_compact(512_000_000_000), "512 GB");
        assert_eq!(format_bytes_compact(1_000_000_000_000), "1 TB");
        assert_eq!(format_bytes_compact(1_100_000_000_000), "1.1 TB");

        let now = 1_700_000_000_000i64;
        assert_eq!(format_relative_time_compact(now, now), "now");
        assert_eq!(format_relative_time_compact(now - 45_000, now), "now");
        assert_eq!(format_relative_time_compact(now - 120_000, now), "2m ago");
        assert_eq!(
            format_relative_time_compact(now - 15 * 3_600_000, now),
            "15h ago"
        );
        assert_eq!(
            format_relative_time_compact(now - 86_400_000, now),
            "1d ago"
        );
    }

    #[test]
    fn rwlock_icon_cache_serves_repeated_frames_without_rerasterizing() {
        let palette = BeepPalette::dark();
        let first_glyph = glyph_image(UiGlyph::Search, 14.0, palette.muted).expect("search glyph");
        let first_harness =
            harness_icon_image("claude", 15.0, &palette).expect("claude harness icon");

        // Repeated lookups must return the exact cached `Arc<RenderImage>` (pointer equality),
        // independent of other tests rasterizing different keys concurrently.
        for _ in 0..64 {
            let g = glyph_image(UiGlyph::Search, 14.0, palette.muted).expect("cached search");
            let h = harness_icon_image("Claude", 15.0, &palette).expect("cached claude");
            assert!(Arc::ptr_eq(&first_glyph, &g));
            assert!(Arc::ptr_eq(&first_harness, &h));
        }
    }
}
