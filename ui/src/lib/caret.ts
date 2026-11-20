// Координаты курсора в <textarea> относительно самого поля: «зеркальный» div
// с теми же стилями, текст до курсора и маркер на месте курсора.
const COPY = [
  "boxSizing", "width", "height", "overflowX", "overflowY", "borderTopWidth", "borderRightWidth", "borderBottomWidth",
  "borderLeftWidth", "paddingTop", "paddingRight", "paddingBottom", "paddingLeft", "fontStyle", "fontVariant",
  "fontWeight", "fontStretch", "fontSize", "lineHeight", "fontFamily", "textAlign", "textTransform", "textIndent",
  "letterSpacing", "wordSpacing", "tabSize",
] as const;

export function caretXY(el: HTMLTextAreaElement, pos: number): { x: number; y: number; line: number } {
  const div = document.createElement("div");
  const cs = getComputedStyle(el);
  for (const p of COPY) div.style[p] = cs[p];
  div.style.position = "absolute";
  div.style.visibility = "hidden";
  div.style.whiteSpace = "pre-wrap";
  div.style.overflowWrap = "break-word";
  div.textContent = el.value.slice(0, pos);
  const mark = document.createElement("span");
  mark.textContent = el.value.slice(pos) || ".";
  div.append(mark);
  document.body.append(div);
  const line = parseFloat(cs.lineHeight) || parseFloat(cs.fontSize) * 1.4;
  const out = { x: mark.offsetLeft - el.scrollLeft, y: mark.offsetTop - el.scrollTop, line };
  div.remove();
  return out;
}
