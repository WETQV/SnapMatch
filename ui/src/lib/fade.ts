// Растворяющийся край у прокручиваемого блока: показывает, что есть продолжение.
export function fadeScroll(node: HTMLElement) {
  node.classList.add("fade-scroll");
  const update = () => {
    const top = node.scrollTop > 2;
    const bottom = node.scrollTop + node.clientHeight < node.scrollHeight - 2;
    node.style.setProperty("--fade-top", top ? "24px" : "0px");
    node.style.setProperty("--fade-bottom", bottom ? "24px" : "0px");
  };
  const ro = new ResizeObserver(update);
  ro.observe(node);
  const mo = new MutationObserver(update);
  mo.observe(node, { childList: true, subtree: true, characterData: true });
  node.addEventListener("scroll", update, { passive: true });
  // Текст в поле ввода меняется без изменений DOM: следим и за вводом.
  node.addEventListener("input", update);
  update();
  return {
    destroy() {
      ro.disconnect();
      mo.disconnect();
      node.removeEventListener("scroll", update);
      node.removeEventListener("input", update);
    },
  };
}
