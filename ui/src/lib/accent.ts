// Акцент: из одного цвета пользователя получаем вариант под текущую тему,
// доводим контраст с фоном до 4.5:1 и выбираем читаемый цвет текста на акценте.

export const BRAND = "#E8643F";

export const PRESETS: { hex: string; name: string }[] = [
  { hex: BRAND, name: "Коралл, фирменный" },
  { hex: "#4C8DFF", name: "Синий" },
  { hex: "#8A6BFF", name: "Фиолетовый" },
  { hex: "#F29D38", name: "Оранжевый" },
  { hex: "#E866A8", name: "Розовый" },
  { hex: "#22C58B", name: "Изумрудный, как в 1.0" },
];

type Rgb = [number, number, number];

const hexToRgb = (h: string): Rgb => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16) / 255) as Rgb;

function lum(rgb: Rgb): number {
  const c = rgb.map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
}

export function contrast(a: Rgb, b: Rgb): number {
  const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}

function rgbToHsl([r, g, b]: Rgb): Rgb {
  const max = Math.max(r, g, b), min = Math.min(r, g, b);
  let h = 0, s = 0;
  const l = (max + min) / 2;
  if (max !== min) {
    const d = max - min;
    s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
    h = max === r ? (g - b) / d + (g < b ? 6 : 0) : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
    h /= 6;
  }
  return [h, s, l];
}

function hslToRgb([h, s, l]: Rgb): Rgb {
  if (!s) return [l, l, l];
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s, p = 2 * l - q;
  const f = (t: number) => {
    t = (t + 1) % 1;
    return t < 1 / 6 ? p + (q - p) * 6 * t : t < 1 / 2 ? q : t < 2 / 3 ? p + (q - p) * (2 / 3 - t) * 6 : p;
  };
  return [f(h + 1 / 3), f(h), f(h - 1 / 3)];
}

const css = (rgb: Rgb, alpha?: number) =>
  `rgb(${rgb.map((v) => Math.round(v * 255)).join(" ")}${alpha === undefined ? "" : ` / ${alpha}`})`;

export const isHex = (v: string) => /^#[0-9a-fA-F]{6}$/.test(v);

/** Системный акцент (если движок окна его знает), иначе фирменный. */
function systemAccent(): string {
  const probe = document.createElement("span");
  probe.style.color = "AccentColor";
  document.body.append(probe);
  const c = getComputedStyle(probe).color;
  probe.remove();
  const m = c.match(/\d+/g);
  if (!probe.style.color || !m || m.length < 3) return BRAND;
  return "#" + m.slice(0, 3).map((x) => Number(x).toString(16).padStart(2, "0")).join("");
}

/** `ui_accent` из настроек: "brand", "system" или hex. */
export function resolveAccent(setting: string): string {
  if (setting === "system") return systemAccent();
  return isHex(setting) ? setting : BRAND;
}

export function applyAccent(hex: string): void {
  const root = document.documentElement;
  const bgHex = getComputedStyle(root).getPropertyValue("--bg").trim();
  const bg = isHex(bgHex) ? hexToRgb(bgHex) : ([0.07, 0.07, 0.08] as Rgb);
  const dark = lum(bg) < 0.2;
  let [h, s, l] = rgbToHsl(hexToRgb(hex));
  s = Math.min(Math.max(s, 0.45), 0.9);
  l = dark ? Math.min(Math.max(l, 0.55), 0.7) : Math.min(Math.max(l, 0.3), 0.46);
  for (let i = 0; i < 20 && contrast(hslToRgb([h, s, l]), bg) < 4.5; i++) l += dark ? 0.02 : -0.02;
  const base = hslToRgb([h, s, l]);
  const hover = hslToRgb([h, s, dark ? Math.min(l + 0.06, 0.85) : Math.max(l - 0.06, 0.15)]);
  const ink = hexToRgb("#1D1B19");
  const on = contrast(base, [1, 1, 1]) >= contrast(base, ink) ? "#FFFFFF" : "#1D1B19";
  root.style.setProperty("--accent", css(base));
  root.style.setProperty("--accent-hover", css(hover));
  root.style.setProperty("--on-accent", on);
  root.style.setProperty("--accent-soft", css(base, dark ? 0.16 : 0.1));
}
