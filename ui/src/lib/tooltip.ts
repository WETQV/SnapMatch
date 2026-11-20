// Подсказка-«реплика»: появляется после 400 мс наведения мышью или сразу при фокусе
// с клавиатуры; Escape закрывает. На касание не реагирует (для телефона есть «Справка»).
import { HELP, type HelpId } from "./help";

/** Подсказка из каталога или своя (заголовок + пояснение). */
export type TipSource = HelpId | { title: string; text: string };

let bubble: HTMLDivElement | null = null;
let timer = 0;

function ensureBubble(): HTMLDivElement {
  if (bubble) return bubble;
  bubble = document.createElement("div");
  bubble.className = "tip";
  bubble.id = "tip";
  bubble.setAttribute("role", "tooltip");
  bubble.hidden = true;
  document.body.append(bubble);
  return bubble;
}

function show(anchor: HTMLElement, id: TipSource): void {
  const b = ensureBubble();
  const h = typeof id === "string" ? HELP[id] : id;
  b.replaceChildren();
  const title = document.createElement("strong");
  title.textContent = h.title;
  const text = document.createElement("span");
  text.textContent = h.text;
  b.append(title, text);
  b.hidden = false;
  b.classList.remove("on");
  const r = anchor.getBoundingClientRect();
  const w = b.offsetWidth, hgt = b.offsetHeight, gap = 8, pad = 8;
  const below = r.bottom + gap + hgt <= innerHeight - pad;
  b.dataset.side = below ? "below" : "above";
  b.style.left = `${Math.min(Math.max(r.left, pad), innerWidth - w - pad)}px`;
  b.style.top = `${below ? r.bottom + gap : r.top - gap - hgt}px`;
  anchor.setAttribute("aria-describedby", "tip");
  requestAnimationFrame(() => b.classList.add("on"));
}

function hide(anchor?: HTMLElement): void {
  clearTimeout(timer);
  anchor?.removeAttribute("aria-describedby");
  if (bubble) {
    bubble.classList.remove("on");
    bubble.hidden = true;
  }
}

export function tip(node: HTMLElement, id: TipSource) {
  let current = id;
  const enter = (e: PointerEvent) => {
    if (e.pointerType !== "mouse") return;
    clearTimeout(timer);
    timer = window.setTimeout(() => show(node, current), 400);
  };
  const leave = () => hide(node);
  const focus = () => {
    if (node.matches(":focus-visible")) show(node, current);
  };
  const key = (e: KeyboardEvent) => {
    if (e.key === "Escape") hide(node);
  };
  node.addEventListener("pointerenter", enter);
  node.addEventListener("pointerleave", leave);
  node.addEventListener("pointerdown", leave);
  node.addEventListener("focus", focus);
  node.addEventListener("blur", leave);
  node.addEventListener("keydown", key);
  return {
    update(next: TipSource) {
      current = next;
    },
    destroy() {
      hide(node);
      node.removeEventListener("pointerenter", enter);
      node.removeEventListener("pointerleave", leave);
      node.removeEventListener("pointerdown", leave);
      node.removeEventListener("focus", focus);
      node.removeEventListener("blur", leave);
      node.removeEventListener("keydown", key);
    },
  };
}
