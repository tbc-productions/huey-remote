// User-facing text. The strings come from the app (ui/locales/<lang>.json, picked
// to match the system language, with English filling any gaps), so the window,
// tray menu and error messages always use the same language.
//
// In the page:  <span data-i18n="tabs.controls"></span>
//               data-i18n-title / data-i18n-aria-label / data-i18n-placeholder
// In code:      t("status.syncing", { mode, input })

let messages = {};
let locale = "en";

export async function loadStrings(invoke) {
  try {
    const r = await invoke("ui_strings");
    messages = r.messages || {};
    locale = r.locale || "en";
  } catch {
    // Outside the app (or an old backend): fall back to the English file.
    messages = await fetch("locales/en.json").then((r) => r.json()).catch(() => ({}));
  }
  document.documentElement.lang = locale;
}

export function t(key, vars) {
  let s = messages[key] ?? key;
  if (vars) for (const [k, v] of Object.entries(vars)) s = s.replaceAll(`{${k}}`, v);
  return s;
}

export function getLocale() {
  return locale;
}

const ATTRS = { "data-i18n-title": "title", "data-i18n-aria-label": "aria-label", "data-i18n-placeholder": "placeholder" };

export function translatePage(root = document) {
  root.querySelectorAll("[data-i18n]").forEach((el) => (el.textContent = t(el.dataset.i18n)));
  for (const [data, attr] of Object.entries(ATTRS)) {
    root.querySelectorAll(`[${data}]`).forEach((el) => el.setAttribute(attr, t(el.getAttribute(data))));
  }
}

const percentFormat = () => new Intl.NumberFormat(locale, { style: "percent", maximumFractionDigits: 0 });
export function percent(fraction) {
  return percentFormat().format(fraction);
}
