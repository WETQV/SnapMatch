// Связь с Rust-частью приложения (команды и событие `status`).
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type BotState = "stopped" | "starting" | "running" | "stopping";

export interface Status {
  state: BotState;
  error: string | null;
  uptime_secs: number;
  requests: number;
  errors: number;
  tokens: number;
  queue_pending: number;
  queue_running: number;
  models_active: number;
  models_total: number;
  bot_username: string | null;
  token_set: boolean;
}

export interface Exchange {
  id: number;
  chat_id: number | null;
  chat_title: string | null;
  chat_type: string | null;
  author: string | null;
  question: string | null;
  answer: string;
  at: string | null;
  secretary: boolean;
}

export type Theme = "system" | "dark" | "light" | "oled";

export interface Appearance {
  theme: Theme;
  /** "brand", "system" или #rrggbb */
  accent: string;
  animations: boolean;
  /** Своя рамка окна вместо системной. */
  frameless: boolean;
}

export interface BotSettings {
  /** «123456789:…wxyz» или null, если токена нет */
  token_masked: string | null;
  admins: number[];
  running: boolean;
}

/** Окно открыто в обычном браузере (разработка интерфейса), а не в приложении. */
export const inApp = isTauri();

const NOT_IN_APP = "Интерфейс открыт вне приложения: данные бота доступны только в окне SnapMatch.";

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!inApp) throw new Error(NOT_IN_APP);
  return invoke<T>(cmd, args);
}

export const api = {
  status: () => call<Status>("status"),
  startBot: () => call<void>("start_bot"),
  stopBot: () => call<void>("stop_bot"),
  recentAnswers: (limit = 20) => call<Exchange[]>("recent_answers", { limit }),
  appearance: () => call<Appearance>("appearance"),
  setAppearance: (value: Appearance) => call<void>("set_appearance", { value }),
  botSettings: () => call<BotSettings>("bot_settings"),
  checkToken: (token: string) => call<string>("check_token", { token }),
  saveToken: (token: string) => call<BotSettings>("save_token", { token }),
  setAdmins: (admins: number[]) => call<BotSettings>("set_admins", { admins }),
  onStatus: (cb: (s: Status) => void): Promise<UnlistenFn> =>
    inApp ? listen<Status>("status", (e) => cb(e.payload)) : Promise.resolve(() => {}),
};
