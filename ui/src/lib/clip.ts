// Мягкий край у текста в одну строку: растворяется, только если текст не влез (DESIGN.md).
export function fadeOverflow(node: HTMLElement) {
  node.classList.add("fade-end");
  const update = () => node.classList.toggle("is-clipped", node.scrollWidth > node.clientWidth + 1);
  const ro = new ResizeObserver(update);
  ro.observe(node);
  const mo = new MutationObserver(update);
  mo.observe(node, { childList: true, subtree: true, characterData: true });
  node.addEventListener("input", update);
  update();
  return {
    destroy() {
      node.removeEventListener("input", update);
      ro.disconnect();
      mo.disconnect();
    },
  };
}
