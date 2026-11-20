// Оформление: тема, акцент, анимации. Применяется сразу, сохраняется в config.json.
import { api, inApp, type Appearance, type Theme } from "./api";
import { applyAccent, resolveAccent } from "./accent";

const LOCAL = "snapmatch.appearance";

function readLocal(): Appearance | null {
  try {
    const raw = localStorage.getItem(LOCAL);
    return raw ? (JSON.parse(raw) as Appearance) : null;
  } catch {
    return null;
  }
}

export const look = $state<Appearance>(readLocal() ?? { theme: "system", accent: "brand", animations: true, frameless: true });

export function apply(): void {
  const root = document.documentElement;
  if (look.theme === "system") root.removeAttribute("data-mode");
  else root.setAttribute("data-mode", look.theme);
  root.classList.toggle("no-motion", !look.animations);
  applyAccent(resolveAccent(look.accent));
}

/** Анимации разрешены (настройка и системное «уменьшить движение»). */
export function motionOn(): boolean {
  return look.animations && !matchMedia("(prefers-reduced-motion: reduce)").matches;
}

export async function load(): Promise<void> {
  apply();
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", apply);
  if (!inApp) return;
  try {
    Object.assign(look, await api.appearance());
    apply();
  } catch {
    // оформление не прочиталось: остаётся то, что было (локальная копия или по умолчанию)
  }
}

export async function update(patch: Partial<Appearance>): Promise<string | null> {
  Object.assign(look, patch);
  apply();
  try {
    localStorage.setItem(LOCAL, JSON.stringify(look));
  } catch {
    // локальная копия — только удобство
  }
  if (!inApp) return null;
  try {
    await api.setAppearance({ ...look });
    return null;
  } catch (e) {
    return `Не удалось сохранить оформление: ${String(e)}`;
  }
}

export const THEMES: { id: Theme; name: string }[] = [
  { id: "system", name: "Системная" },
  { id: "dark", name: "Тёмная" },
  { id: "light", name: "Светлая" },
  { id: "oled", name: "OLED" },
];
