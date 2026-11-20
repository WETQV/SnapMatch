// Общие форматтеры чисел и времени.

/** 1 284 · 12 тыс. · 1,3 млн */
export function compact(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1).replace(".", ",")} млн`;
  if (n >= 10_000) return `${Math.round(n / 1000)} тыс.`;
  return n.toLocaleString("ru-RU");
}

/** Время из базы: UTC `YYYY-MM-DD HH:MM:SS` (сообщения) или локальное с микросекундами (активность). */
function parse(at: string, utc: boolean): number {
  const iso = at.replace(" ", "T").replace(/(\.\d{3})\d+$/, "$1");
  return Date.parse(utc ? `${iso}Z` : iso);
}

/** «только что», «5 мин назад», «3 ч назад», «12 ноября». */
export function ago(at: string | null, utc = true): string {
  if (!at) return "";
  const t = parse(at, utc);
  if (Number.isNaN(t)) return "";
  const s = Math.max(0, Math.round((Date.now() - t) / 1000));
  if (s < 60) return "только что";
  if (s < 3600) return `${Math.floor(s / 60)} мин назад`;
  if (s < 86400) return `${Math.floor(s / 3600)} ч назад`;
  return new Date(t).toLocaleDateString("ru-RU", { day: "numeric", month: "long" });
}

/** 2 ч 14 мин */
export function duration(secs: number): string {
  const h = Math.floor(secs / 3600), m = Math.floor((secs % 3600) / 60);
  if (h > 0) return `${h} ч ${m} мин`;
  if (m > 0) return `${m} мин`;
  return "меньше минуты";
}
